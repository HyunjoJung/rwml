# rwml

**English** | [한국어](README.ko.md)

**One native Rust toolkit for legacy and modern Microsoft Word files.**

Read `.doc` and `.docx` through one document model. Create styled `.docx`,
modify existing DOCX packages while preserving untouched parts, export semantic
text, and render native preview PDFs. Try it directly in your browser (100%
local WebAssembly, no file upload) with the
[live web viewer](https://hyunjojung.github.io/rwml/) ([`viewer/README.md`](viewer/README.md)).

[![Crates.io](https://img.shields.io/crates/v/rwml.svg)](https://crates.io/crates/rwml)
[![Docs.rs](https://docs.rs/rwml/badge.svg)](https://docs.rs/rwml)
[![PyPI](https://img.shields.io/pypi/v/rwml-py.svg)](https://pypi.org/project/rwml-py/)
[![npm](https://img.shields.io/npm/v/rwml-wasm.svg)](https://www.npmjs.com/package/rwml-wasm)
[![Live viewer](https://img.shields.io/badge/live-viewer-176b3a.svg)](https://hyunjojung.github.io/rwml/)
[![CI](https://github.com/HyunjoJung/rwml/actions/workflows/ci.yml/badge.svg)](https://github.com/HyunjoJung/rwml/actions/workflows/ci.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![MSRV](https://img.shields.io/badge/MSRV-1.88%20(render%201.92)-orange.svg)

The core library requires no JVM, Apache POI, Microsoft Office automation, or
subprocess. It handles legacy codepages, including Korean cp949, in-process and
uses bounded parsers with typed errors for malformed or unsupported input.

```sh
cargo add rwml@0.3.0
```

## Why rwml

- **One model for both Word generations.** `Document::open` detects DOC or DOCX
  from its bytes and exposes the same paragraphs, runs, tables, images, fields,
  notes, metadata, diagnostics, and export surfaces.
- **Preservation-aware DOCX editing.** Supported edits reserialize only touched
  XML or media parts. A no-op open/save retains every package-part payload
  byte-for-byte.
- **Native Rust.** Legacy OLE2/FIB/piece-table parsing and OOXML/OPC parsing run
  without Office, LibreOffice, Java, or a helper executable.
- **Explicit fidelity.** Unsupported and layout-dependent content remains
  cached or preserved with typed reasons and renderer warnings instead of being
  silently presented as fully interpreted.
- **Native preview output.** The optional renderer shapes selectable text,
  embeds subsetted fonts, handles Korean/CJK and bounded RTL content, and emits
  PDF without launching an external converter.
- **Small core dependency set.** A legacy-DOC-only build uses `cfb`,
  `encoding_rs`, and `thiserror`; DOCX and rendering are additive features.

## Format support

| Input | Read into `DocModel` | Write or convert | Preserve and edit | Export and preview |
|---|:---:|---|:---:|---|
| `.doc` (Word 6.0 / 95 / 97–2003) | Yes | Convert to `.docx` | No | text, Markdown, HTML, PDF preview |
| `.docx` | Yes | Create styled `.docx` | Yes | text, Markdown, HTML, PDF preview |
| `DocModel` built in Rust | Already modeled | Create styled `.docx` | Not applicable | Markdown, HTML, PDF preview |

### Common document surfaces

The source format changes the parser, not the application-facing model:

| Need | API |
|---|---|
| Searchable text | `extract_text`, `Document::text` |
| Rich structure | `Document::model`, `DocModel`, `Block`, `Paragraph`, `Table` |
| Semantic export | `Document::to_markdown`, `Document::to_html` |
| Fields and images | `Document::fields`, `Document::images` |
| Feature diagnostics | `Document::report`, `rwml diagnose` |
| Fresh authoring | `DocBuilder`, `write_docx` |
| Package-preserving edits | `Document` edit methods, `EditSession`, `save` |
| Browser inspection | `rwml::wasm`, `examples/wasm-demo/` |

For Node.js, browser, and Python applications, published packages wrap the
same model without a Rust toolchain: `rwml-wasm` for Node.js and browsers,
`rwml-native` for native Node.js with PDF preview, and `rwml-py` for Python.
See the [WASM package API](bindings/wasm/npm/README.md),
[WASM response contracts](docs/wasm-response-contracts.md),
[native Node package guide](bindings/node/README.md),
[Python package guide](bindings/python/README.md), and
[npm publication guide](docs/npm-release.md).

## Quick start

### Read DOC or DOCX

```rust
let bytes = std::fs::read("report.docx")?;
let doc = rwml::Document::open(&bytes)?;

println!("{}", doc.to_markdown());
println!("{}", doc.report().to_json());

let model = doc.model();
for block in &model.blocks {
    // Paragraph, Table, Image, Chart, PageBreak, or SectionBreak
}
```

For plain-text indexing, use the shorter path:

```rust
let text = rwml::extract_text(&std::fs::read("legacy.doc")?)?;
```

### Images in Markdown and HTML

`Document::to_markdown()`, `to_html()`, and `rwml convert` embed extracted
PNG, JPEG, GIF, BMP, TIFF, and WebP bytes as base64 `data:` image targets.
Images retain their document order; Markdown tables containing images use HTML
tables to preserve mixed text and images. No asset files are written and the
string-returning APIs are unchanged.

The output includes each image occurrence, with base64 adding roughly one third
to its byte size. Display depends on the reader's image-format and data-URI
support; the exporter does not transcode images. Missing bytes and unsupported
media types (including SVG, metafiles, and internal raw pixels) produce visible
`[image unavailable: ...]` placeholders instead of empty image links. Applications
that need separate files can use `Document::images()` and assign their own safe
asset names and output paths.

### Create a styled DOCX

```rust
let model = rwml::DocBuilder::new()
    .title("Quarterly operations report")
    .heading(1, "Summary")
    .paragraph("Generated without Word, a JVM, or a template.")
    .numbered_list(["Open the source", "Build the model", "Write DOCX"])
    .build();

std::fs::write("report.docx", rwml::write_docx(&model))?;
```

### Edit an existing DOCX

```rust
let mut doc = rwml::Document::open(&std::fs::read("template.docx")?)?;

doc.replace_body_text("DRAFT", "FINAL")?;
doc.fill_template_fields([
    ("client-name", "Acme & Co"),
    ("report-period", "2026 Q3"),
])?;

let touched = doc.edited_parts();
std::fs::write("final.docx", doc.save()?)?;
println!("updated package parts: {touched:?}");
```

### CLI and PDF preview

```sh
cargo install rwml --version =0.3.0 --locked

rwml extract file.docx
rwml convert legacy.doc md
rwml diagnose file.docx
rwml to-docx legacy.doc converted.docx
```

PDF support is opt-in because it adds the shaping and PDF stack. The
`bundled-fonts` feature includes deterministic OFL Noto subsets for Korean and
hanja, Arabic, and Hebrew:

```sh
cargo install rwml --version =0.3.0 --locked --features bundled-fonts
rwml to-pdf file.docx preview.pdf --report-json render.json
```

The renderer is a deterministic preview/report renderer, not a Word layout
engine. See [Compatibility and limits](#compatibility-and-limits) before using
it for pagination-sensitive output.

Version 0.1.5 adds font-isolated diagnostics:
`try_render_pdf_with_fixed_fonts_and_report` and
`Document::try_to_pdf_with_fixed_fonts_and_report` use only caller-supplied fonts
and fail on missing visible glyph resources. The `to_pdf` example accepts ordered
`--font` paths; see the [diagnostic font contract](corpus/public/oracle/README.md#font-isolated-native-pdfs).
Ordinary and bundled-font rendering APIs still allow system fallback.

### Node.js and browsers

Install the WASM package. Node.js 20 and later can use the same API from
CommonJS or ESM, with no Rust toolchain or install script.

```sh
npm install rwml-wasm
```

```js
import { readFileSync } from "node:fs";
import { toMarkdown } from "rwml-wasm";

console.log(toMarkdown(readFileSync("report.docx")));
```

`rwml-wasm` reads `.doc`, `.docx`, and `.rtf`, and also provides text, HTML,
JSON diagnostics, `toDocx` conversion, and package-preserving `editDocx`
edits. It does not include PDF rendering. Browser code can initialize the
`rwml-wasm/web` entry. See the [package guide](bindings/wasm/npm/README.md) for
initialization, typed errors and input limits.

For PDF previews in Node.js, install the native bindings. `rwml-native` ships
prebuilt binaries for Linux (glibc, x64 and arm64), macOS (x64 and arm64), and
Windows (x64):

```sh
npm install rwml-native
```

```js
import { writeFileSync } from "node:fs";
import { openPath, hasRenderSupport } from "rwml-native";

const doc = openPath("report.docx");
console.log(doc.toMarkdown());
if (hasRenderSupport()) writeFileSync("report.pdf", doc.toPdf());
```

See the [native Node package guide](bindings/node/README.md) and
[release notes](docs/node-release.md). The `rwml` CLI also renders PDFs.

### Python

Prebuilt wheels on PyPI install with no Rust toolchain, JVM, or LibreOffice.
The distribution name is `rwml-py` and the import name is `rwml_py`.

```sh
pip install rwml-py
```

```python
import rwml_py

doc = rwml_py.open_path("report.docx")  # or rwml_py.open(bytes)
print(doc.text())                       # normalized plain text
print(doc.to_html())                    # semantic HTML
print(doc.to_markdown())                # GitHub-Flavored Markdown

# Package-preserving .docx edit (untouched ZIP parts stay byte-identical)
doc.replace_body_substring("Draft", "Final")
doc.set_core_property("title", "Final Report")
doc.save_path("report-final.docx")

# Convert a legacy .doc or .rtf document to .docx
docx_bytes = rwml_py.open_path("legacy.doc").to_docx()

# Native PDF preview (included in the prebuilt wheels)
if rwml_py.has_render_support():
    pdf_bytes = doc.to_pdf()
```

The module also exposes `rwml_py.open(data)`, `rwml_py.extract_text(data)`, and
`rwml_py.to_pdf(data)`. Document, limit, read-only, edit, feature, and I/O
errors raise `rwml_py.RwmlError` with `.kind`, `.message`, and `.details`.
Prebuilt `abi3` wheels cover Python 3.9+ on Linux (x86_64, aarch64), macOS
(x86_64, arm64), and Windows (x86_64), and include the `render` and
`bundled-fonts` features, so `to_pdf()` works out of the box. See the
[Python package guide](bindings/python/README.md) and
[release notes](docs/python-release.md).

## Preservation

Package-preserving editing is intentionally narrower than reading. An opened
DOCX keeps its OPC package and live XML trees alongside the common model.
Supported mutations update only the owning parts; unrelated fields, shapes,
content controls, comments, tracked changes, themes, custom XML, and other
unmodeled content remain in the package.

The edit surface covers focused text, field, content-control, comment, note,
image, metadata, table, hyperlink, and bounded body-block operations. Capability
checks reject edits that cannot preserve package structure. `edited_parts()`
reports the parts changed by the current document, and `EditSession` provides a
refreshing commit path for batches of supported edits.

Fresh DOCX generation is a separate path: `write_docx` serializes the supported
`DocModel`; it does not pretend to preserve unknown parts from another package.

## Validation

Version `0.3.0` is published on
[crates.io](https://crates.io/crates/rwml/0.3.0) and
[docs.rs](https://docs.rs/rwml/0.3.0/rwml/). Its exact crates, checksums,
public-hygiene result, extraction benchmark, render validation, and strict
revision-bound manifest are attached to the
[`v0.3.0` release](https://github.com/HyunjoJung/rwml/releases/tag/v0.3.0).

| Release | Safety and toolchain | Public release evidence |
|---|---|---|
| `0.3.0` / MIT | no `unsafe`; core MSRV 1.88; render MSRV 1.92 | 21 DOCX fixtures, 27 rendered pages, 3 generated DOC oracle fixtures, tag-bound package manifest |

The release contract uses only redistributable public inputs:

| Gate | Public input | Release check |
|---|---|---|
| DOCX parsing and preservation | 21 generated or permissively licensed documents | expected diagnostics, open/save part stability, bounded edit validation |
| Legacy DOC extraction | 3 generated Word 97-2003 documents | exact Apache POI 5.2.3 and LibreOffice 26.2.3.2 text oracles |
| PDF preview | the same 21-document manifest, 27 pages | text recall, page counts, visual summaries, zero skipped inputs |
| Public hygiene | source tree plus bounded Office-package inspection | filenames, metadata, text parts, corpus provenance, and license-clean inputs |

Inputs and provenance live under [`corpus/public/`](corpus/public). Run the fast
public checks with:

```sh
python3 scripts/gen_public_corpus.py --check
cargo test --test public_corpus
cargo test --features render --test public_corpus
```

<!-- public-corpus-summary:en:start -->
**External public corpus (2026-12-31):** 327 pinned Word files
(159 `.doc`, 168 `.docx` from Apache POI
and `python-docx`), 300 opened, 27 explicit
expected rejections, 0 unexpected failures, and
0 unexpected accepts (`rwml corpus-report`).
<!-- public-corpus-summary:en:end -->

Pull-request CI adds the feature/MSRV matrix, formatting, strict Clippy,
documentation, dependency audit, fuzz-target build, WASM smoke tests, and
Python release-tooling tests. Tag-only release validation adds release-mode
performance, external extraction/render oracles, exact package preflight, and
manifest verification. See
[CONTRIBUTING.md](CONTRIBUTING.md#validation-by-change-area) for the commands.

## Benchmarks

Head-to-head LTO measurements on **416 pinned public Word files** (34.39 MB from
`apache/poi@03550aa1` and `jgm/pandoc@8df700c4`: 248 `.docx`, 160 `.doc`, 4
`.docm`, 4 `.dotx`), single-threaded (`rustc 1.95.0`, Windows 10 x86_64, Intel
Core i7-6700). Full methodology, per-extension breakdowns, individual large
files, and reproducibility instructions live in
[`docs/benchmarks.md`](docs/benchmarks.md).

### Reliability and lossless preservation

| Crate | Word open (416) | OOXML open (256) | Read / save panics | No-op `open → save` 100% part-byte match (239 valid ZIPs) |
|---|---:|---:|---:|---:|
| **`rwml`** `0.3.0` (`4bab970b`) | **389 (93.5%)** | **240 (93.8%)** | **0 / 0** | **238 / 238 (100%)** |
| `office_oxide` `0.1.17` | 394 (94.7%) | 240 (93.8%) | 0 / 0 | 0 / 239 (0%) |
| `docx-rs` `0.4.22` | — *(no `.doc`)* | 232 (90.6%) | 1 / 64 | 0 / 169 (0%) |
| `docx-rust` `0.1.11` | — *(no `.doc`)* | 229 (89.5%) | 0 / 0 | 0 / 228 (0%) |

### Speed (7-repeat interleaved median, file I/O + parse + text extraction)

| Arm | Common OOXML (`N = 209`) p50 / mean / geomean | Large OOXML (`oo ≥ 5 ms`, `N = 12`) p50 / mean / geomean | Large Word (`oo ≥ 5 ms`, `N = 23`) p50 / mean |
|---|---:|---:|---:|
| **`rwml` (`extract_text`)** | **0.32** / **1.10** / **0.44 ms** | **3.73** / **10.45** / **5.60 ms** | **3.16** / **8.80 ms** |
| **`rwml` (`Document::open`)** | **0.77** / **1.96** / 0.90 ms | **6.49** / **18.76** / **8.06 ms** | **6.51** / **14.11 ms** |
| `office_oxide` `0.1.17` | 1.55 / 3.08 / 1.78 ms | 6.82 / 26.02 / 11.16 ms | 8.14 / 25.82 ms |
| `docx-rust` `0.1.11` | 0.77 / 3.09 / **0.87 ms** | 8.63 / 38.76 / 11.95 ms | — *(no `.doc`)* |
| `docx-rs` `0.4.22` | 1.11 / 5.40 / 1.35 ms | 18.10 / 68.34 / 23.66 ms | — *(no `.doc`)* |

`rwml::extract_text` returns 100% byte-identical text to `Document::open` on all
366 documents with indexable text. On Windows, `office_oxide` spawns a 16 MiB
stack thread per call (~0.5–0.9 ms fixed overhead on small files), so the
`oo ≥ 5 ms` columns isolate pure parsing throughput; see
[`docs/benchmarks.md`](docs/benchmarks.md) for all details.

## Architecture

```text
 .doc  -- OLE2 / FIB / piece table --\
                                      +--> DocModel --> text / Markdown / HTML
 .docx -- OPC / WordprocessingML ----/            \--> fresh DOCX / PDF preview
        \-- retained package + live XML ----------------> bounded DOCX edits
```

**DOC** parsing navigates the compound file, FIB, piece table, codepages,
formatting bins, styles, lists, tables, sections, fields, notes, annotations,
and images before assembling the shared model.

**DOCX** parsing walks the OPC package and WordprocessingML parts for body
content, styles, numbering, relationships, notes, comments, running surfaces,
fields, tables, drawings, revisions, charts, and supported metadata. The
retained package remains available for preservation-aware editing.

**Rendering** flows the model through deterministic section, column, paragraph,
list, table, image, chart, bidi, font-shaping, and page-placement stages before
emitting PDF. **Writing** serializes a fresh model into OOXML. Opening and saving
an existing DOCX uses the preservation path instead of regenerating that package
from the lossy common model.

## Documentation

| Resource | Contents |
|---|---|
| [First success](docs/first-success.md) | 5-minute quickstarts for the Rust library, `rwml` CLI, and `rwml-wasm` |
| [Compatibility](docs/compatibility.md) | `.doc`/`.docx` support matrix, MSRV, platforms, CLI, WASM, and PDF preview bounds |
| [Preservation](docs/preservation.md) | `EditSession` package-preserving edits and `to-docx` conversion guarantees |
| [Fields](docs/fields.md) | Word field & table formula evaluation, budgets, and `UnsupportedFieldEvaluation` |
| [Format internals](docs/format-internals.md) | OLE2/CFB (`.doc`) and OPC/OOXML (`.docx`) parsing pipeline and `DocModel` |
| [Validation](docs/validation.md) | Test matrix, public corpus, Render Oracle, WASM, fuzzing, and release gates |
| [Benchmarks](docs/benchmarks.md) | Multi-crate LTO benchmarks on 416 public Word files (open rate, panics, preservation, speed) |
| [Errors and warnings](docs/errors-and-warnings.md) | `Error`, all 9 `ContentWarning` variants, and incomplete-document detection |
| [WASM response contracts](docs/wasm-response-contracts.md) | `rwml-wasm` exports, size/budget limits, `RwmlErrorObject`, and `reportJson` schema |
| [Binary distribution](docs/binary-distribution.md) | Native binary candidates, crates.io / GitHub Release checksums, SLSA provenance, and local smoke checks |
| [npm release](docs/npm-release.md) | Building, verifying, and publishing `rwml-wasm` |
| [Native Node package](bindings/node/README.md) | `rwml-native` API, prebuilt platform packages, and limits |
| [Node release](docs/node-release.md) | Platform packages, verification, and npm OIDC Trusted Publishing |
| [Python package](bindings/python/README.md) | `rwml_py` API, error kinds, and wheel/sdist differences |
| [Python release](docs/python-release.md) | Wheel variants, verification, and PyPI OIDC Trusted Publishing |
| [Live Web Viewer](https://hyunjojung.github.io/rwml/) | 100% local browser `.doc`/`.docx` viewer powered by `rwml-wasm` ([`viewer/README.md`](viewer/README.md)) |
| [ROADMAP.md](ROADMAP.md) | Current `v0.3.0` scope and near-term direction |
| [docs.rs](https://docs.rs/rwml/latest/rwml/) | Public Rust API and feature-gated surfaces |
| [`examples/`](examples) | Read, write, convert, edit, diagnose, render, and WASM programs |
| [`corpus/public/`](corpus/public) | License-clean fixtures, manifests, oracles, and provenance |
| [CHANGELOG.md](CHANGELOG.md) | Release history and compatibility changes |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Public workflow, validation matrix, fixtures, and release preflight |
| [Security policy](.github/SECURITY.md) | Private vulnerability reporting |

## Features and status

| Cargo feature | Default | Surface |
|---|:---:|---|
| `docx` | Yes | DOCX read/write, conversion, CLI, and package-preserving editing |
| `render` | No | Native PDF rendering with `parley` and `krilla`; MSRV 1.92 |
| `bundled-fonts` | No | `render` plus OFL Noto subsets for Korean/hanja, Arabic, and Hebrew |

Use `default-features = false` for the dependency-light legacy DOC reader:

```toml
rwml = { version = "0.3.0", default-features = false }
```

On Rust 1.88, resolve dependencies with Cargo's MSRV-aware resolver, for
example `resolver = "3"` or `CARGO_RESOLVER_INCOMPATIBLE_RUST_VERSIONS=fallback`.
Without it Cargo selects the newest releases of `uuid` (1.27 and later, pulled in
through `cfb`) and `zip` (9.8 and later), which require Rust 1.89. The `render`
feature on Rust 1.92 to 1.95 needs the same setting, because `parlance` 0.1.2
(pulled in through `parley`) requires Rust 1.96.

### Built-in surfaces

- **Readers:** paragraphs, rich runs, styles, lists, tables, sections, notes,
  comments, revisions, fields, hyperlinks, images, charts, metadata, and
  diagnostic sidecars where the source format exposes them.
- **Field handling:** deterministic evaluation for a documented bounded subset;
  unsupported, external-state, and layout-dependent results preserve cached
  display text with typed fallback reasons.
- **DOCX authoring:** styled text, lists, tables, links, comments, notes,
  revisions, fields, content controls, images, charts, sections, running
  surfaces, and metadata represented by the public model/builders.
- **Export and diagnostics:** text, Markdown, HTML, image extraction, and
  machine-readable feature/report JSON.
- **Portable interfaces:** native library and CLI, `rwml-py` for Python and
  `rwml-native` for Node.js, `rwml-wasm` for Node.js and browsers, and a
  browser inspector example.

## Compatibility and limits

`rwml` distinguishes interpreted behavior, preserved content, and preview
approximations:

| Area | Current contract | Important boundary |
|---|---|---|
| Legacy `.doc` | read, inspect, export, convert, preview | no in-place editing or DOC writer; Word 6.0/95 and 97–2003 are read-only; encrypted and Word 2.0 files are rejected |
| `.docx` read | rich model plus diagnostics for major WordprocessingML surfaces | not every producer extension or layout-dependent field can be interpreted |
| Fresh `.docx` | styled model-backed document generation | output contains supported model content, not unknown parts from a source package |
| Package-preserving edit | focused, capability-checked mutations with untouched-part retention | no generic XML/DOM editor or silent package regeneration |
| PDF | selectable-text preview with page geometry, styles, lists, tables, images, charts, links, and bounded floating-shape hints | not Word-exact pagination, general floating-object reflow, or complete Office-Art rendering |
| WASM | extraction, Markdown/HTML, diagnostics, `.docx` conversion, and package-preserving edits | no PDF rendering or bundled fonts; the browser example is an inspector, not an editing UI |

Unknown DOCX parts remain in a safe retained package. Unsupported metafiles,
floating shapes, embedded objects, chart forms, and layout-dependent fields may
produce diagnostics, cached text, raster fallbacks, or preview placeholders. For
Word-exact or archival PDF conversion, use Word or LibreOffice as the renderer.

## Roadmap

Work is selected from public, reproducible inputs and focused regression tests:

- deepen bounded DOC/DOCX parsing and deterministic field evaluation;
- expand preservation-safe edits only where rollback and ownership are clear;
- improve model-backed PDF layout, complex scripts, tables, images, and sections;
- add license-clean producer fixtures and mature-tool oracles.

Values requiring Word layout or external state remain cached with a reason.
There is no planned generic DOM editor or promise of Word-exact pagination.
Open an [issue](https://github.com/HyunjoJung/rwml/issues) with a minimal public
file or structural reproducer when a real document exposes a missing case.

## Contributing

Issues and pull requests are welcome. [CONTRIBUTING.md](CONTRIBUTING.md) defines
the focused topic-branch workflow, red-test expectation, validation matrix,
public-fixture rules, release preflight, and optional AI/BMad guidance. Every
change must be understandable from public code, tests, issues, and pull-request
context; never upload a private document or planning artifact.

See also the [Code of Conduct](.github/CODE_OF_CONDUCT.md) and
[Security policy](.github/SECURITY.md).

### Contributors

Thank you to everyone who has contributed to `rwml`:

- [@zgndia](https://github.com/zgndia)

See the [contributors graph](https://github.com/HyunjoJung/rwml/graphs/contributors)
for the complete list.

## License

Licensed under the [MIT License](LICENSE). Third-party dependency licenses are
listed in [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). Bundled font
subsets retain their upstream OFL licenses and provenance under
[`rwml-fonts/`](rwml-fonts).

## Trademarks

`rwml` takes its name from WordprocessingML, the ECMA-376 markup for
word-processing documents. It is an independent open-source project, not
affiliated with, authorized by, or endorsed by Microsoft. Microsoft, Microsoft
Word, and the `.doc` / `.docx` file formats are trademarks or registered
trademarks of Microsoft Corporation, referenced only to indicate compatibility.

The implementation is based on publicly documented [MS-DOC], [MS-CFB], and
[ECMA-376] specifications and contains no Microsoft source code.

[MS-DOC]: https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-doc/
[MS-CFB]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-cfb/
[ECMA-376]: https://ecma-international.org/publications-and-standards/standards/ecma-376/
