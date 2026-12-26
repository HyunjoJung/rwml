# rwml-wasm

Read legacy Word 97–2003 `.doc` and modern `.docx` files in Node.js and browsers.
The package contains compiled WebAssembly, JavaScript glue and TypeScript
declarations. No Rust compiler, native executable, install script or server is
needed by consumers. PDF rendering, fonts, writing and editing are not included.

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
  maxInputBytes,
  maxExportOutputBytes,
} from "rwml-wasm";

const bytes = readFileSync("document.docx"); // Buffer is a Uint8Array
if (bytes.byteLength > maxInputBytes()) throw new Error("Document too large");
console.log(extractText(bytes));
console.log(toMarkdown(bytes));
console.log(JSON.parse(reportJson(bytes)).features);
```

CommonJS: `const { extractText } = require("rwml-wasm")`.

## Browser

Bundlers honoring the `browser` export condition choose the web module. The
explicit `rwml-wasm/web` entry also selects it. Initialize before reading:

```js
import init, { extractText, maxInputBytes } from "rwml-wasm/web";

await init();
if (file.size > maxInputBytes()) throw new Error("Document too large");
const text = extractText(new Uint8Array(await file.arrayBuffer()));
document.querySelector("pre").textContent = text;
```

Serve the generated web `.js` and adjacent `_bg.wasm` over HTTP, with `.wasm`
served as `application/wasm`. If your bundler relocates assets, pass its WASM URL
to `init({ module_or_path: wasmUrl })`. The web declarations include the async
initializer; Node declarations do not. Treat exported HTML as document content;
use an appropriately sandboxed preview or your application's sanitization policy.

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

The first four name the damaged `part` of a DOCX: the body, a header or footer in use,
the footnotes, endnotes or comments. `TruncatedPart` means everything after
`byte_offset` is missing. `MalformedPart` means there is a markup error at
`byte_offset`, and content after it may be missing or out of place.
`UnreadablePart` means none of the part could be read; `reason` says why, for example
that its markup nests deeper than 512 XML elements.
`TooDeepPart` means the part nests content, such as more than 64 tables inside one
another, deeper than rwml reads; only that content is missing.
The next three report limits on content that a document holds or repeats too often.
`OmittedRepeatedHeadersFooters` gives the number of `sections` that lack a header or
footer an earlier section shows. `OmittedPictures` and `OmittedCharts` give the `count`
of pictures without their bytes and of charts without their data.
`DamagedStream` means a DOC file is damaged: its `stream` cannot be read in full, and
text or pictures may be missing or wrong.
`UnmappedSymbolCharacters` counts characters from fonts such as Webdings that
have no known Unicode form.

A document whose body, styles, numbering or settings nest deeper than 512 XML
elements, which includes parts with hundreds of unclosed tags, is refused with an
error instead.

## Errors and synchronous limits

The four read functions accept `Uint8Array` and return strings. Failures throw
JavaScript `Error` objects with `name: "RwmlError"`, `kind`, `location`, and
nullable string `cause`. The declarations include `RwmlErrorObject` for narrowing.
For example, invalid container bytes use `kind: "not_ole2"`; inputs larger than
32 MiB use `kind: "input_too_large"`; Markdown or HTML exports that would exceed
16 MiB (`maxExportOutputBytes()`) use `kind: "output_too_large"` with
`location: "output"`. A DOCX body, or its styles, numbering or
settings, nested deeper than 512 XML elements uses `kind: "docx"` with the part name
in `cause`. Rendering diagnostics are not part of this read-only API, and successful
extraction does not establish Word layout fidelity.

`maxInputBytes()` returns 33,554,432 (32 MiB) and `maxExportOutputBytes()`
returns 16,777,216 (16 MiB). The adapter checks the JavaScript typed
array's length before copying its contents into WASM memory. Check file size
before loading it as well. Parsing and string exports require additional memory;
this is not a total-memory
or execution-time limit. Calls are synchronous, with no streaming or cancellation.
Use a Web Worker for large files and avoid concurrent large parses on the UI thread.
