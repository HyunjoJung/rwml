# rwml-py

Native Python bindings (PyO3 + maturin, `abi3-py39`) for [`rwml`](https://github.com/HyunjoJung/rwml) — read legacy Word 97–2003 `.doc` (including Korean CP949), modern `.docx` (OOXML), and `.rtf` (including `.doc`-named RTF) documents, export Markdown/HTML/`.docx`, apply package-preserving `.docx` edits, and render PDF previews (when built with `render`).

No JVM, LibreOffice, or Rust toolchain is required when installing prebuilt wheels.

## Installation

```sh
pip install rwml-py
```

## Quick start

```python
import json
import rwml_py

# Open from path or bytes / bytearray / memoryview
doc = rwml_py.open_path("report.docx")
print(doc.format)          # "docx" | "doc" | "rtf"
print(doc.text())          # normalized plain text
print(doc.to_markdown())   # GitHub-Flavored Markdown
print(doc.to_html())       # semantic HTML
report = json.loads(doc.report_json())
model = json.loads(doc.model_json())

# Convert legacy .doc or .rtf to .docx
docx_bytes = doc.to_docx()

# Package-preserving .docx editing (untouched ZIP parts stay byte-identical)
doc.replace_body_substring("Draft", "Final")
doc.set_core_property("title", "Final Report")
doc.save_path("report-final.docx")

# Native PDF preview (available when built with the `render` feature)
if rwml_py.has_render_support():
    pdf_bytes = doc.to_pdf()
```

## Error handling

All document, limit, read-only, edit, feature, and I/O errors raise a single typed exception `rwml_py.RwmlError` with `.kind`, `.message`, and `.details`:

```python
try:
    doc = rwml_py.open(raw_bytes, max_input_bytes=16 * 1024 * 1024)
    doc.replace_body_text("old", "new")
except rwml_py.RwmlError as err:
    print(err.kind, err.message, err.details)
```

Common `.kind` values include:
- `malformed_document` — corrupt or unrecognized container/document bytes
- `encrypted_document` — encrypted or XOR-obfuscated legacy `.doc`
- `limit_exceeded` — input, decompression, text, nesting, export, or PDF page limit exceeded
- `read_only_document` — package-preserving edit attempted on `.doc`, `.rtf`, or a non-preservable `.docx`
- `edit_rejected` — invalid edit operation, out-of-range index, or edit constraint violation
- `unsupported_feature` — `to_pdf()` called on a wheel built without the `render` feature
- `no_text` — `extract_text()` found no indexable text
- `io_error` — filesystem read or write error in `open_path()` / `save_path()`

## Building from source

```sh
# Default build (docx + doc + rtf, core MSRV 1.88)
maturin build --release -m bindings/python/Cargo.toml

# Render-enabled build with bundled CJK/RTL fonts (requires Rust 1.92+)
maturin build --release -m bindings/python/Cargo.toml --features extension-module,render,bundled-fonts
```

See [`docs/python-release.md`](https://github.com/HyunjoJung/rwml/blob/main/docs/python-release.md) for wheel variants, verification, and PyPI OIDC Trusted Publishing details.
