# First successful document operation

[Back to README](../README.md) · [Compatibility](compatibility.md) · [Contributing](../CONTRIBUTING.md#validation-by-change-area)

Choose the surface you need: Rust library, `rwml` CLI, or the `rwml-wasm` npm
package. All three use the same `rwml 0.3.0` core parsers and document model.
Repository commands below run from the repository root and use either synthetic
documents created in memory or public fixtures under [`corpus/public/`](../corpus/public/README.md).

## Rust library: build, read, and edit a DOCX

Add `rwml 0.3.0` to a project (Rust 1.88+ for the default `docx` feature; see
[MSRV and resolver notes](compatibility.md#rust-version-and-cargo-features)):

```sh
cargo add rwml@0.3.0
```

This self-contained snippet creates a `.docx` in memory with `DocBuilder` and
`write_docx`, reopens it with `Document::open`, inspects `content_warnings()`
and `report()`, and applies a package-preserving edit through `EditSession`:

```rust
use rwml::{DocBuilder, Document, write_docx};

fn main() -> rwml::Result<()> {
    let model = DocBuilder::new()
        .title("Quarterly summary")
        .heading(1, "Status")
        .paragraph("Draft report for Q3.")
        .build();
    let original = write_docx(&model);

    let mut doc = Document::open(&original)?;
    assert!(doc.content_warnings().is_empty());
    println!("{}", doc.to_markdown());

    {
        let mut session = doc.edit_session()?;
        session.replace_body_text("Draft", "Final")?;
        session.commit()?;
    }

    let saved = doc.save()?;
    let reopened = Document::open(&saved)?;
    assert!(reopened.text().contains("Final report for Q3."));
    Ok(())
}
```

From a source checkout, you can run the checked-in examples directly without
bringing your own document:

```sh
cargo run --locked --example report -- target/first-success.docx
cargo run --locked --example extract -- target/first-success.docx
cargo run --locked --example diagnose -- target/first-success.docx
cargo run --locked --example roundtrip -- corpus/public/benchmark/sample/nested_tables.doc
```

`report` writes a multi-section Korean `.docx` using `DocBuilder`; `extract`
prints plain text; `diagnose` prints compact JSON from `DocumentReport::to_json()`;
`roundtrip` converts a legacy `.doc` fixture to `.docx`, reopens it, and reports
word recall and table counts.

For a dependency-light legacy `.doc`-only build (only `cfb`, `encoding_rs`, and
`thiserror`), disable default features:

```toml
rwml = { version = "0.3.0", default-features = false }
```

## CLI: extract, convert, diagnose, and preview

Install the released binary from crates.io:

```sh
cargo install rwml --version =0.3.0 --locked
```

Or run the binary directly from a source checkout with
`cargo run --locked --bin rwml -- <command> ...`.

Try the core subcommands against the public fixtures:

```sh
rwml extract corpus/public/synthetic/comments.docx
rwml convert corpus/public/benchmark/sample/nested_tables.doc md
rwml diagnose corpus/public/synthetic/comments.docx
rwml to-docx corpus/public/benchmark/sample/nested_tables.doc target/converted.docx
```

- `extract <file.doc|.docx>` writes normalized plain text to stdout and prints
  any `ContentWarning` items to stderr.
- `convert <file.doc|.docx> [txt|md|html]` defaults to `md` when the format
  argument is omitted.
- `diagnose <file.doc|.docx>` prints compact JSON containing `format`, `stats`,
  `core_properties`, `custom_properties`, `edit`, `edited_parts`, `features`,
  and `warnings` (both `DocumentWarning` and `ContentWarning`).
- `to-docx <input.doc|.docx> <output.docx>` writes a fresh `.docx` package.

### Optional PDF preview

PDF rendering requires Rust 1.92+ and the `render` feature (`bundled-fonts`
enables `render` and registers OFL Noto subsets for Korean/hanja, Arabic, and
Hebrew before system fallback):

```sh
cargo install rwml --version =0.3.0 --locked --features bundled-fonts
rwml to-pdf corpus/public/synthetic/comments.docx target/preview.pdf --report-json target/preview.json
```

From a source checkout, `cargo run --locked --features bundled-fonts --bin rwml -- to-pdf ...`
runs the same command. On Linux, install `libfontconfig1-dev` and `pkg-config`
before building with `render`. See
[PDF bounded preview](compatibility.md#pdf-bounded-preview) before relying on
PDF pagination.

## WASM and npm (`rwml-wasm`)

`rwml-wasm` provides synchronous read-only extraction, Markdown/HTML export,
and JSON diagnostics for `.doc` and `.docx` in Node.js 20+ and browsers, with
no Rust toolchain or native binary required.

Install the package:

```sh
npm install rwml-wasm
```

### Node.js (ESM or CommonJS)

```js
import { readFileSync } from "node:fs";
import { extractText, toMarkdown, reportJson, maxInputBytes } from "rwml-wasm";

const bytes = readFileSync("corpus/public/synthetic/comments.docx");
if (bytes.byteLength > maxInputBytes()) {
  throw new Error("Document exceeds the 32 MiB synchronous WASM input limit");
}

console.log(extractText(bytes));
console.log(toMarkdown(bytes));

const report = JSON.parse(reportJson(bytes));
console.log(report.format, report.stats, report.warnings);
```

CommonJS uses the same named exports:
`const { extractText, toMarkdown, toHtml, reportJson, maxInputBytes } = require("rwml-wasm")`.

### Browser

Import the explicit `rwml-wasm/web` entry (or let a bundler honor the `browser`
export condition) and call `await init()` once before reading bytes:

```js
import init, { toHtml, reportJson, maxInputBytes } from "rwml-wasm/web";

await init();

export async function inspectFile(file) {
  if (file.size > maxInputBytes()) {
    throw new Error("Document exceeds the 32 MiB synchronous WASM input limit");
  }
  const bytes = new Uint8Array(await file.arrayBuffer());
  return {
    html: toHtml(bytes),
    report: JSON.parse(reportJson(bytes)),
  };
}
```

Serve `.wasm` with the `application/wasm` MIME type. See the
[rwml-wasm package guide](../bindings/wasm/npm/README.md),
[WASM response contracts](wasm-response-contracts.md),
[Binary distribution and artifact verification](binary-distribution.md#post-install-local-smoke-verification),
and the static browser inspector in [`examples/wasm-demo/`](../examples/wasm-demo/README.md)
for bundler asset paths, schema details, and local verification.

## If the first operation fails

| Observed error or symptom | Cause and next action |
|---|---|
| `Cargo` selects a `uuid`, `zip`, or `parlance` version newer than your compiler | On Rust 1.88 (or 1.92–1.95 with `render`), use `resolver = "3"` or `CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback`, or pass `--locked` in a checkout. |
| `Error::Docx("`.docx` support not compiled in ...")` | Enable the default `docx` feature when opening `.docx` files. |
| `rwml to-pdf requires the render feature` | Reinstall or run with `--features render` or `--features bundled-fonts` on Rust 1.92+. |
| Linux link error building `render` | Install `libfontconfig1-dev` and `pkg-config`. |
| `Error::NotOle2` / WASM `kind: "not_ole2"` | Input is empty or lacks both OLE2 (`D0 CF 11 E0 A1 B1 1A E1`) and ZIP (`PK\x03\x04`) headers; verify the file bytes rather than the extension. |
| `Error::NoText` | `extract_text` and `rwml extract` require at least one alphanumeric character; open with `Document::open` to inspect image-only or warning-bearing files. |
| WASM `kind: "input_too_large"` | Input exceeds `maxInputBytes()` (`33,554,432` bytes / 32 MiB); use the native Rust library or CLI for larger files. |
| Output looks partial with no error | Check `doc.content_warnings()` or `report.warnings`; see [Errors and warnings](errors-and-warnings.md). |
