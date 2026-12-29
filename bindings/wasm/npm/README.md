# rwml-wasm

Read legacy Word 97–2003 `.doc`, modern `.docx`, and Rich Text Format (`.rtf`)
files, convert any of them to `.docx`, and apply package-preserving edits to
`.docx` documents in Node.js and browsers. The package contains compiled
WebAssembly, JavaScript glue, and TypeScript declarations. No Rust compiler,
native executable, install script, or server is needed by consumers. PDF
rendering and bundled fonts are not included.

```sh
npm install rwml-wasm
```

## Node.js

Node.js 20+ loads and initializes the package synchronously. CommonJS and ESM
use the same named functions:

```js
import { readFileSync } from "node:fs";
import {
  extractText,
  toMarkdown,
  toHtml,
  reportJson,
  toDocx,
  inspectEditableParagraphs,
  editDocx,
  maxInputBytes,
  maxExportOutputBytes,
  maxEditOperationsJsonBytes,
  maxEditOperations,
} from "rwml-wasm";

const bytes = readFileSync("document.docx"); // Buffer is a Uint8Array
if (bytes.byteLength > maxInputBytes()) throw new Error("Document too large");
console.log(extractText(bytes));
console.log(toMarkdown(bytes));
console.log(JSON.parse(reportJson(bytes)).features);

// Convert legacy .doc or .rtf to .docx
const convertedDocx = toDocx(bytes);

// Inspect editable body paragraphs and apply a package-preserving edit batch
const editable = JSON.parse(inspectEditableParagraphs(bytes));
if (editable.package_preserving) {
  const edited = editDocx(
    bytes,
    JSON.stringify([
      { op: "set_core_property", property: "title", value: "Updated Title" },
      { op: "replace_body_substring", old: "Draft", new: "Final" },
    ]),
  );
  console.log(edited.editedParts, edited.appliedOperations);
}
```

CommonJS: `const { extractText, toDocx, editDocx } = require("rwml-wasm")`.

## Browser

Bundlers honoring the `browser` export condition choose the web module. The
explicit `rwml-wasm/web` entry also selects it. Initialize before calling any
document function:

```js
import init, { extractText, toDocx, editDocx, maxInputBytes } from "rwml-wasm/web";

await init();
if (file.size > maxInputBytes()) throw new Error("Document too large");
const bytes = new Uint8Array(await file.arrayBuffer());
const text = extractText(bytes);
document.querySelector("pre").textContent = text;
```

Serve the generated web `.js` and adjacent `_bg.wasm` over HTTP, with `.wasm`
served as `application/wasm`. If your bundler relocates assets, pass its WASM URL
to `init({ module_or_path: wasmUrl })`. The web declarations include the async
initializer; Node declarations do not. Treat exported HTML as document content;
use an appropriately sandboxed preview or your application's sanitization policy.

## Conversion and package-preserving editing

- `toDocx(bytes)` converts `.doc`, `.docx`, or `.rtf` bytes into a fresh `.docx`
  `Uint8Array`, bounded by `maxExportOutputBytes()` (16 MiB).
- `inspectEditableParagraphs(bytes)` returns compact JSON describing
  `package_preserving`, `read_only_reasons`, `core_properties`,
  `body_block_count`, and directly editable body `paragraphs`.
- `editDocx(bytes, operationsJson)` executes a JSON array of package-preserving
  edit operations inside an atomic `EditSession` and returns
  `{ bytes, reportJson, editedParts, appliedOperations }`. Untouched OOXML parts
  stay byte-for-byte intact. Read-only inputs (`.doc`, `.rtf`, incomplete or
  lossy `.docx`) fail closed with `kind: "read_only_document"` instead of
  silently rewriting the document.

Supported `editDocx` operations include `set_paragraph_text`,
`replace_body_text`, `replace_body_substring`, `replace_header_footer_text`,
`replace_note_text`, `set_core_property`, `insert_body_paragraph`,
`remove_body_block`, `move_body_block`, `set_table_cell_text`,
`accept_all_revisions`, and `reject_all_revisions`. See
`docs/wasm-response-contracts.md` for full schemas.

## Incomplete documents

A damaged file is read as far as possible instead of being refused, so the text,
Markdown and HTML can be partial without an error. Check the `warnings` array of
`reportJson` when completeness matters:

```js
const { warnings } = JSON.parse(reportJson(bytes));
const incomplete = warnings.filter(({ kind }) =>
  [
    "TruncatedPart", "MalformedPart", "UnreadablePart", "TooDeepPart",
    "OmittedRepeatedHeadersFooters", "OmittedPictures", "OmittedCharts", "DamagedStream",
  ].includes(kind));
```

## Errors and synchronous limits

Document functions accept `Uint8Array` and throw JavaScript `Error` objects with
`name: "RwmlError"`, `kind`, `location`, and nullable string `cause`. The
declarations include `RwmlErrorObject` and `RwmlEditResult` for TypeScript
narrowing. For example:

- `kind: "not_ole2"` — invalid container bytes.
- `kind: "input_too_large"` — input exceeds `maxInputBytes()` (32 MiB) or
  `operationsJson` exceeds `maxEditOperationsJsonBytes()` (1 MiB).
- `kind: "output_too_large"` — Markdown, HTML, or `.docx` output exceeds
  `maxExportOutputBytes()` (16 MiB).
- `kind: "read_only_document"` — `editDocx` was called on `.doc`, `.rtf`, or an
  incomplete/lossy `.docx`.
- `kind: "invalid_edit_operations"` — malformed `operationsJson`, unknown
  operation/field, or more than `maxEditOperations()` (1,000) operations.

Calls are synchronous, with no streaming or cancellation. Use a Web Worker for
large files and avoid concurrent large parses or edits on the UI thread.
