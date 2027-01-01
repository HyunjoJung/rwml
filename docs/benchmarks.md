# Benchmarks

[Back to README](../README.md) · [Validation](validation.md) · [Preservation](preservation.md) · [Compatibility](compatibility.md)

This document reports reproducible, head-to-head benchmarks comparing **`rwml` `0.3.0`**
against widely used Rust Word crates on a pinned 416-document public Word corpus
from Apache POI and Pandoc. All numbers below come directly from single-binary
LTO measurements on the same machine and corpus — no synthetic micro-benchmarks,
no extrapolated figures, and no private documents.

## Summary

- **Reliability (416 public Word files):** `rwml` opens **389 / 416 (93.5%)**
  files overall — **232 / 248 (93.5%)** `.docx` (tied with `office_oxide`),
  **149 / 160 (93.1%)** legacy `.doc` (including 14 / 14 Word 6.0/95 files), and
  100% of `.docm` (4/4) and `.dotx` (4/4) — with **0 read panics** and
  **0 save panics**.
- **Lossless preservation editing (239 valid OOXML ZIPs):** `rwml` is the only
  tested crate that preserves **100% of untouched ZIP part payloads
  byte-for-byte** on no-op `open → save` (**238 / 238** saved; 0% for
  `office_oxide`, `docx-rs`, and `docx-rust`; `docx-rs` panics on 63 valid ZIPs
  during `pack`).
- **Speed (full model and streaming extraction):**
  - `rwml::extract_text` (streaming fast path with 100% byte-identical output to
    `Document::open` on all 366 documents with indexable text) is the fastest
    path across all five arms: **0.32 ms** median on common OOXML (`N = 209`,
    **1.99×–4.05×** faster by geometric mean than `docx-rust`, `docx-rs`, and
    `office_oxide`), **3.73 ms** median on common large OOXML (`office_oxide ≥ 5 ms`,
    `N = 12`, **1.99×** faster than `office_oxide` and **4.22×** faster than
    `docx-rs`), and **4.52 ms** median on large `.docx` (`N = 14`, **1.93×**
    faster than `office_oxide`).
  - `rwml::Document::open` (full editable model with package preservation) runs
    in **0.58 ms** median across all 388 common Word files (**2.40×** faster
    than `office_oxide` overall — winning **381 / 388** — **3.47×** on `.doc`,
    **1.90×** on `.docx`), and on large files (`office_oxide ≥ 5 ms`) achieves
    **1.24×** on `.docx` (`N = 14`, winning **12 / 14**), **4.81×** on `.doc`
    (`N = 9`, winning **9 / 9**), **2.11×** across all large Word (`N = 23`,
    winning **21 / 23**), and **1.39×** across common large OOXML (`N = 12`,
    5-way).

## Environment and methodology

### Hardware, toolchain, and build profile

| Parameter | Value |
|---|---|
| CPU | Intel Core i7-6700 @ 3.40 GHz (4 cores / 8 logical processors) |
| OS | Windows 10 Pro (10.0.19045, x86_64) |
| Rust toolchain | `rustc 1.95.0 (59807616e 2026-04-14)` |
| Cargo release profile | `opt-level = 3`, `lto = true` (fat LTO), `codegen-units = 1`, single-threaded |
| Harness isolation | Single standalone external benchmark binary linking all compared crates; run sequentially with no concurrent load |

### Crates and APIs compared

| Arm | Crate & revision | Features | Measured operation (file I/O + parse + text extraction) |
|---|---|---|---|
| `rwml (Document::open)` | `rwml` `0.3.0` (`4bab970b`) | default (`docx`) | `fs::read(path)` + `Document::open(&bytes)` + `doc.text()` |
| `rwml (extract_text)` | `rwml` `0.3.0` (`4bab970b`) | default (`docx`) | `fs::read(path)` + `rwml::extract_text(&bytes)` |
| `office_oxide` | `office_oxide` `0.1.17` | default (`[]`, single-threaded) | `office_oxide::Document::open(path)` + `doc.plain_text()` |
| `docx-rs` | `docx-rs` `0.4.22` | default (`image`) | `fs::read(path)` + `docx_rs::read_docx(&bytes)` + full model text walk |
| `docx-rust` | `docx-rust` `0.1.11` | default | `fs::read(path)` + `DocxFile::from_reader()` + `parse()` + full model text walk |

> **Notes on compared APIs:**
> - Neither `docx-rs` nor `docx-rust` provides a single built-in full-document
>   `text()` method covering tables, headers, footers, footnotes, and SDTs
>   (`docx-rust`'s `Body::text()` skips tables). The harness walks their parsed
>   structures (body paragraphs, tables, SDTs, hyperlinks, headers, footers, and
>   notes) to measure full text extraction fairly.
> - `docx-rs` enables its `image` feature by default, which decodes embedded
>   raster images into preview buffers during `read_docx`. Both `docx-rs` and
>   `docx-rust` are benchmarked with their out-of-the-box default features.
> - Every read and save invocation is wrapped in `std::panic::catch_unwind` to
>   record panics without aborting the run.

### Pinned public Word corpus (416 files, 34.39 MB)

All 416 files are collected directly from pinned upstream commits (top-level
files per directory, 12 MiB cap):

| Upstream repository | Pinned commit | Directory | `.doc` | `.docx` | `.docm` | `.dotx` | Total |
|---|---|---|---:|---:|---:|---:|---:|
| `apache/poi` | `03550aa1` | `test-data/document` | 160 | 131 | 4 | 4 | 299 |
| `apache/poi` | `03550aa1` | `test-data/integration` | — | 21 | — | — | 21 |
| `jgm/pandoc` | `8df700c4` | `test/docx` | — | 96 | — | — | 96 |
| **Total** | | **34,394,084 bytes (34.39 MB)** | **160** | **248** | **4** | **4** | **416** |

### Timing protocol and Windows thread-spawn fairness note

- **Interleaved protocol:** 1 full warmup pass over all target files
  (discarded), followed by **7 interleaved repeats** per file with cyclic
  arm-order rotation (`(repeat + file_index) % arms`). Per-file time is the
  median of the 7 repeats (`median_ms`). Two independent suites are measured
  twice each (`run 1` reported as primary, `run 2` as reproducibility
  cross-check):
  1. **5-way OOXML suite** (`.docx`, `.docm`, `.dotx` — 256 files): all 5 arms.
  2. **3-way Word suite** (`.doc`, `.docx`, `.docm`, `.dotx` — 416 files):
     `rwml (Document::open)`, `rwml (extract_text)`, and `office_oxide`.
- **Platform fairness caveat (`office_oxide` thread spawn):** On non-WASM
  targets, `office_oxide::Document::open()` spawns and joins a 16 MiB OS stack
  thread per top-level call (`with_parse_stack`). On Windows, `CreateThread`
  adds roughly **0.5–0.9 ms** of fixed per-call overhead regardless of file
  size (versus ~0.05–0.1 ms for Linux `clone`). On sub-millisecond files this
  overhead penalizes `office_oxide` on Windows. To keep the comparison fair and
  transparent, **Section 4 separates out the large-file subset
  (`office_oxide ≥ 5 ms`)** — where fixed thread-spawn overhead is negligible —
  alongside individual large-file timings.

---

## 1. Format and capability comparison

| Capability | `rwml` `0.3.0` (`4bab970b`) | `office_oxide` `0.1.17` | `docx-rs` `0.4.22` | `docx-rust` `0.1.11` |
|---|:---:|:---:|:---:|:---:|
| `.docx` / `.docm` / `.dotx` read & write | Yes | Yes | Yes (read + rebuild) | Yes (read + rebuild) |
| Legacy `.doc` (Word 97–2003) | Yes | Yes | No | No |
| Legacy `.doc` (Word 6.0 / Word 95) | Yes | Yes | No | No |
| Rich Text Format (`.rtf`) | Yes | No | No | No |
| Lossless preservation editing (100% untouched ZIP part bytes) | **Yes** | No | No | No |
| Built-in native PDF preview renderer | **Yes** (`render` / `bundled-fonts`) | No | No | No |
| WebAssembly (browser / Node) | Yes (`rwml::wasm`, `rwml-wasm`, live viewer) | Yes (`wasm` feature) | Yes (`wasm` feature, `docx-wasm`) | No built-in bindings |
| `unsafe` code policy | `#![forbid(unsafe_code)]` | Uses `unsafe` (`ffi.rs`, optional `mmap`) | 0 `unsafe` in `src/` (not forbidden) | 0 `unsafe` in `src/` (not forbidden) |

---

## 2. Open rate, non-empty text, and panics (416 files)

| Extension | Files | `rwml` (`Document::open`) open / non-empty / panics | `rwml` (`extract_text`) ok / panics | `office_oxide` open / non-empty / panics | `docx-rs` open / non-empty / panics | `docx-rust` open / non-empty / panics |
|---|---:|---|---|---|---|---|
| `.docx` | 248 | **232 (93.5%)** / 220[^ann] / **0** | 218[^notext] / **0** | **232 (93.5%)** / 222 / **0** | 225 (90.7%) / 210 / **1**[^rs-panic] | 222 (89.5%) / 204 / **0** |
| `.doc` | 160 | **149 (93.1%)** / 142[^ws] / **0** | 140[^notext] / **0** | **154 (96.2%)** / 154[^ws] / **0** | — | — |
| `.docm` | 4 | **4 (100%)** / 4 / **0** | 4 / **0** | **4 (100%)** / 4 / **0** | 3 (75.0%) / 3 / **0** | 3 (75.0%) / 3 / **0** |
| `.dotx` | 4 | **4 (100%)** / 4 / **0** | 4 / **0** | **4 (100%)** / 4 / **0** | **4 (100%)** / 4 / **0** | **4 (100%)** / 4 / **0** |
| **OOXML subtotal** | **256** | **240 (93.8%)** / 228[^ann] / **0** | 226[^notext] / **0** | **240 (93.8%)** / 230 / **0** | 232 (90.6%) / 217 / **1** | 229 (89.5%) / 211 / **0** |
| **All Word total** | **416** | **389 (93.5%)** / 370[^ann] / **0** | 366[^notext] / **0** | **394 (94.7%)** / 384[^ws] / **0** | — | — |

[^ann]: **Comments separation (`comment.docx`):** By design, `rwml` separates review comments from body text via `Document::annotation_text()` so body round-trips do not mix annotations into body paragraphs. On `comment.docx`, `doc.text()` returns 0 chars while `doc.annotation_text()` extracts 46 chars (`office_oxide` merges comments into `plain_text()`). Including `annotation_text()` brings `rwml` non-empty counts to **221 / 248 (89.1%)** for `.docx` and **371 / 416 (89.2%)** overall.
[^notext]: **`extract_text` parity and `Error::NoText`:** `rwml::extract_text(&bytes)` intentionally returns `Err(Error::NoText)` when a valid document has no non-whitespace indexable text (`trim().is_empty()`), which covers 23 opened corpus files (empty, image-only, whitespace-only, or comment-only documents). Across all **366** documents with indexable text, `rwml::extract_text(&bytes)` produces **100% byte-identical text** (`0` hash mismatches) to `Document::open(&bytes)?.text()`.
[^ws]: **Whitespace-only `.doc` output:** Counting non-whitespace text (`trim().chars().count() > 0`), `.doc` non-empty extraction is **140 / 160 (87.5%)** for `rwml` versus **145 / 160 (90.6%)** for `office_oxide` (9 empty/image-only `.doc` fixtures return whitespace-only text in `office_oxide`).
[^rs-panic]: **`docx-rs` read panic:** Panics on `clusterfuzz-testcase-minimized-POIXWPFFuzzer-6733884933668864.docx` inside `read_zip.rs:20` (`called Result::unwrap() on an Err value: InvalidData("Invalid checksum")`).

### `rwml` rejections breakdown (27 / 416 files)

All 27 rejections in `rwml` are typed `Err(...)` returns with 0 panics:

- **`.docx` (16 / 248 rejected):** 13 corrupt/truncated ZIP archives, 2
  CFB-encrypted OOXML files (`bug53475-password-*.docx`), and **1 intentional
  security limit rejection** (`deep-table-cell.docx`, rejected by the bounded
  `MAX_WML_XML_DEPTH = 512` nesting cap; `office_oxide` opens it). Conversely,
  `rwml` opens `stress025.docx` where `office_oxide` fails, leaving `.docx`
  open counts tied at **232 / 248 (93.5%)**.
- **`.doc` (11 / 160 rejected):** 7 corrupt CFB directory/header ClusterFuzz
  inputs, 3 encrypted `.doc` files (`Error::Encrypted`), and 1 non-OLE Word 2.0
  file (`word2.doc`). All 14 Word 6.0 / Word 95 `.doc` fixtures open cleanly.

---

## 3. Preservation editing (no-op `open → save` ZIP part byte identity)

Across the 256 OOXML Word files (`.docx` 248, `.docm` 4, `.dotx` 4), **239**
are valid readable ZIP packages (`orig_zip_ok`; the other 17 are corrupt ZIPs,
truncated archives, or encrypted CFB containers). Each crate opens every file
and immediately saves it without edits; the harness then extracts every
non-directory ZIP entry from the original and saved archives and requires
**100% byte-for-byte payload equality across every part** (0 missing, 0 extra,
0 modified parts).

| Crate | Save API tested | Valid ZIPs saved | **100% part-payload byte match** | Panics (all 256 / valid 239) | Files with missing / extra / modified parts |
|---|---|---:|---:|---:|---|
| **`rwml`** | `Document::open` → `doc.save()` | 238 / 239[^deep] | **238 / 238 (100%)** | **0 / 0** | **0 / 0 / 0** |
| `office_oxide` `0.1.17` | `EditableDocument::open` → `write_to()` | 239 / 239 | 0 / 239 (0%) | 0 / 0 | 13 / 0 / 239[^oo-pres] |
| `docx-rs` `0.4.22` | `read_docx` → `docx.build().pack()` | 169 / 239 | 0 / 169 (0%) | **64 / 63**[^rs-save-panic] | 121 / 169 / 169 |
| `docx-rust` `0.1.11` | `DocxFile::from_reader` → `parse` → `write()` | 228 / 239 | 0 / 228 (0%) | 0 / 0 | 80 / 14 / 228 |

[^deep]: `deep-table-cell.docx` is intentionally refused at open time by the 512 XML nesting limit; every valid package `rwml` opens round-trips with 100% byte-identical part payloads.
[^oo-pres]: `office_oxide`'s `EditablePackage` retains untouched body/media parts but always reserializes `[Content_Types].xml`, `_rels/.rels`, and part `.rels` files on save, and drops empty part-level `.rels` files (13 files).
[^rs-save-panic]: `docx-rs` `pack()` panics on 63 valid ZIPs (64 across all 256 files): `unreachable!()` (38× in `run.rs`), `unimplemented!("Support shape writer.")` (12×), `unimplemented!()` (8× in `drawing.rs`), `unimplemented!("TODO: Support textBox writer")` (5×), plus 1 read panic on corrupt ZIP.

---

## 4. Speed benchmarks

All times are in **milliseconds (ms)**, measuring **file I/O + parsing + text
extraction** as the per-file median of 7 interleaved repeats after 1 warmup pass
(primary `run 1`; `run 2` cross-check ratios noted in parentheses).

### 4.1 Five-way OOXML comparison (common intersection, `N = 209`)

Files opened with indexable text by all five arms (`202 .docx + 3 .docm + 4 .dotx = 209`):

| Arm | Median (p50) | Mean | p95 | Geomean | Geomean vs `rwml (Document::open)` | Geomean vs `rwml (extract_text)` |
|---|---:|---:|---:|---:|---:|---:|
| **`rwml (extract_text)`** | **0.32 ms** | **1.10 ms** | **3.24 ms** | **0.44 ms** | **0.49× (2.05× faster)** *(r2: 2.03×)* | **1.00×** |
| **`rwml (Document::open)`** | **0.77 ms** | **1.96 ms** | **4.40 ms** | 0.90 ms | **1.00×** | 2.05× |
| `docx-rust` `0.1.11` | 0.77 ms | 3.09 ms | 4.75 ms | **0.87 ms** | 0.97× *(r2: 0.97×)* | 1.99× *(r2: 1.96×)* |
| `docx-rs` `0.4.22` | 1.11 ms | 5.40 ms | 10.01 ms | 1.35 ms | 1.50× *(r2: 1.50×)* | 3.08× *(r2: 3.04×)* |
| `office_oxide` `0.1.17` | 1.55 ms | 3.08 ms | 5.41 ms | 1.78 ms | 1.98× *(r2: 1.94×)* | 4.05× *(r2: 3.93×)* |

> **Per-extension breakdown (`N = 209`) and pairwise intersections:**
> - `.docx` (`N = 202`): `rwml extract_text` **0.32 ms** p50 / **1.10 ms** mean (`0.43 ms` gm) · `rwml Document::open` **0.77 ms** p50 / **1.98 ms** mean (`0.89 ms` gm) · `docx-rust` 0.77 ms p50 / 3.13 ms mean (`0.86 ms` gm) · `docx-rs` 1.11 ms p50 / 5.47 ms mean (`1.33 ms` gm) · `office_oxide` 1.54 ms p50 / 3.10 ms mean (`1.76 ms` gm).
> - `.docm` (`N = 3`): `rwml extract_text` **0.24 ms** p50 (`0.58 ms` gm) · `rwml Document::open` **0.68 ms** p50 (`1.08 ms` gm) · `docx-rust` 0.74 ms p50 (`1.33 ms` gm) · `docx-rs` 1.00 ms p50 (`2.23 ms` gm) · `office_oxide` 1.57 ms p50 (`2.25 ms` gm).
> - `.dotx` (`N = 4`): `rwml extract_text` **0.64 ms** p50 (`0.61 ms` gm) · `docx-rust` 1.50 ms p50 (`1.31 ms` gm) · `rwml Document::open` **1.72 ms** p50 (`1.42 ms` gm) · `docx-rs` 2.26 ms p50 (`1.94 ms` gm) · `office_oxide` 2.51 ms p50 (`2.27 ms` gm).
> - **4-way intersection including empty files (`N = 222`, excluding `extract_text`):** `rwml Document::open` **0.77 ms** p50 / **1.92 ms** mean / `0.91 ms` gm vs `docx-rust` 0.79 ms p50 / 2.98 ms mean / `0.88 ms` gm vs `docx-rs` 1.19 ms p50 / 5.82 ms mean / `1.42 ms` gm vs `office_oxide` 1.57 ms p50 / 3.01 ms mean / `1.78 ms` gm.
> - **Why `docx-rust` stays close to `Document::open` on small-file geomean:** `docx-rust` parses a thinner XML subset (no style-chain resolution, no field evaluation, no package preservation) and fails on 11 more OOXML files (including 3 of the 15 large OOXML files). `rwml (Document::open)` matches `docx-rust` on median (`0.77 vs 0.77 ms`) and leads decisively on mean (`1.96 vs 3.09 ms`) and large files (Section 4.3), while `rwml::extract_text` is **1.99×** faster by geomean (`0.32 vs 0.77 ms` p50).

### 4.2 Full Word comparison: `rwml` vs `office_oxide` (416-file corpus)

Measured in the dedicated 3-way interleaved Word suite (`.doc`, `.docx`,
`.docm`, `.dotx`).

#### Pairwise `rwml (Document::open)` vs `office_oxide` (all common opened files, `N = 388`)

| Extension | Common `N` | `rwml (Document::open)` p50 / mean / p95 (ms) | `office_oxide` p50 / mean / p95 (ms) | `rwml` wins | Geomean speedup (`oo / rwml`) |
|---|---:|---|---|---:|---:|
| `.doc` | 149 | **0.27** / **0.58** / **1.85** | 0.84 / 2.59 / 5.53 | **148 / 149** | **3.47×** *(r2: 3.27×)* |
| `.docx` | 231 | **0.74** / **2.11** / **4.99** | 1.48 / 3.11 / 5.67 | **225 / 231** | **1.90×** *(r2: 1.96×)* |
| `.docm` | 4 | **0.55** / **1.11** / **2.70** | 1.36 / 2.02 / 3.95 | **4 / 4** | **2.34×** *(r2: 2.17×)* |
| `.dotx` | 4 | **1.77** / **1.64** / **2.48** | 2.45 / 2.24 / 2.75 | **4 / 4** | **1.56×** *(r2: 1.62×)* |
| **All Word** | **388** | **0.58** / **1.50** / **3.14** | 1.33 / 2.89 / 5.66 | **381 / 388** | **2.40×** *(r2: 2.38×)* |

#### Three-way `rwml (Document::open)` vs `rwml (extract_text)` vs `office_oxide` (common indexable-text files, `N = 366`)

| Extension | Common `N` | `rwml (extract_text)` p50 / mean / p95 (ms) | `rwml (Document::open)` p50 / mean / p95 (ms) | `office_oxide` p50 / mean / p95 (ms) | `extract_text` vs `Document::open` (gm) | `extract_text` vs `office_oxide` (gm) |
|---|---:|---|---|---|---|---|
| `.doc` | 140 | **0.26** / **0.58** / **1.76** | 0.27 / 0.60 / 1.87 | 0.86 / 2.70 / 5.73 | 1.04× | **3.64×** *(138/140)* |
| `.docx` | 218 | **0.30** / **1.25** / **3.60** | 0.73 / 2.17 / 5.41 | 1.47 / 3.18 / 5.88 | **2.05×** | **3.89×** *(211/218)* |
| `.docm` | 4 | **0.24** / **1.05** / 3.03 | 0.55 / 1.11 / **2.70** | 1.36 / 2.02 / 3.95 | 1.61× | **3.76×** *(4/4)* |
| `.dotx` | 4 | **0.66** / **0.68** / **1.13** | 1.77 / 1.64 / 2.48 | 2.45 / 2.24 / 2.75 | **2.42×** | **3.76×** *(4/4)* |
| **All Word** | **366** | **0.28** / **0.99** / **2.78** | 0.58 / 1.55 / 3.15 | 1.33 / 2.98 / 5.79 | **1.58×** | **3.79×** *(357/366)* |

### 4.3 Large-file subset (`office_oxide ≥ 5 ms`, thread-spawn overhead negligible)

Filtering to files where `office_oxide` takes at least **5 ms** removes the
Windows `CreateThread` (~0.5–0.9 ms) effect and isolates pure parsing/extraction
throughput.

#### Five-way large OOXML (`office_oxide ≥ 5 ms`, all-5 common `N = 12`, 5-way suite)

| Arm | Median (p50) | Mean | p95 | Geomean | Geomean vs `office_oxide` (`oo / arm`) |
|---|---:|---:|---:|---:|---:|
| **`rwml (extract_text)`** | **3.73 ms** | **10.45 ms** | **37.85 ms** | **5.60 ms** | **1.99× faster** *(r2: 2.02×, N=11)* |
| **`rwml (Document::open)`** | **6.49 ms** | **18.76 ms** | **75.12 ms** | **8.06 ms** | **1.39× faster** *(r2: 1.34×, N=11)* |
| `office_oxide` `0.1.17` | 6.82 ms | 26.02 ms | 105.79 ms | 11.16 ms | 1.00× |
| `docx-rust` `0.1.11` | 8.63 ms | 38.76 ms | 172.10 ms | 11.95 ms | 0.93× *(r2: 0.91×; fails 3/15 large files[^rust-fail])* |
| `docx-rs` `0.4.22` | 18.10 ms | 68.34 ms | 291.74 ms | 23.66 ms | 0.47× *(2.12× slower)* |

[^rust-fail]: Of the 15 OOXML files with `office_oxide ≥ 5 ms` in the 5-way `run 1` suite, `rwml`, `office_oxide`, and `docx-rs` open all 15 (`rwml extract_text` **3.73 ms** p50 / **11.40 ms** mean / **1.93×** gm vs `office_oxide`; `rwml Document::open` **7.13 ms** p50 / **18.90 ms** mean / **1.33×** gm; `office_oxide` 7.80 ms p50 / 25.04 ms mean; `docx-rs` 20.84 ms p50 / 64.34 ms mean / 0.47× gm). `docx-rust` fails on 3 of the 15 (`stress004.docx`, `stress010.docx`, `stress011.docx`) with an XML enum error on `lowKashida`.

#### Three-way large Word (`office_oxide ≥ 5 ms`, 3-way Word suite)

| Subset | `N` | `rwml (extract_text)` p50 / mean (ms) | `rwml (Document::open)` p50 / mean (ms) | `office_oxide` p50 / mean (ms) | `open` vs `oo` (gm / wins) | `extract_text` vs `oo` (gm / wins) |
|---|---:|---|---|---|---|---|
| Large `.doc` | 9 | **2.78** / **4.11** | **2.67** / **4.19** | 8.14 / 25.22 | **4.81×** (9/9) *(r2: 4.66×)* | **4.87×** (9/9) *(r2: 5.08×)* |
| Large `.docx` | 14 | **4.52** / **11.82** | **8.09** / **20.49** | 9.60 / 26.20 | **1.24×** (12/14) *(r2: 1.23×, 13/15, N=15)* | **1.93×** (12/14) *(r2: 1.86×, 12/15, N=15)* |
| **All large Word** | **23** | **3.16** / **8.80** | **6.51** / **14.11** | 8.14 / 25.82 | **2.11×** (21/23) *(r2: 2.03×, 22/24, N=24)* | **2.77×** (21/23) *(r2: 2.71×, 21/24, N=24)* |

### 4.4 Representative large and tail-latency files

Individual per-file medians (ms, 7 interleaved repeats; OOXML files from 5-way
`run 1`, `.doc` file from 3-way Word `run 1`):

| File | Size | `rwml (extract_text)` | `rwml (Document::open)` | `office_oxide` | `docx-rs` | `docx-rust` | Notes |
|---|---:|---:|---:|---:|---:|---:|---|
| `poi-doc__bug65649.docx` | 463.7 KiB | **57.69 ms** | **140.41 ms** | 203.29 ms | 553.84 ms | 338.60 ms | Large dense text; `extract_text` **3.52×** faster and `Document::open` **1.45×** faster than `office_oxide` |
| `poi-int__stress004.docx` | 517.2 KiB | 30.68 ms | **29.81 ms** | 30.59 ms | 73.82 ms | FAIL | Complex fields/revisions; `extract_text` falls back to full open; `rwml` edges `office_oxide` in 5-way (30.58 vs 29.29 ms in 3-way) |
| `poi-int__stress010.docx` | 257.4 KiB | **11.59 ms** | **21.79 ms** | 24.89 ms | 58.92 ms | FAIL | Large structured document; `extract_text` **2.15×** faster and `Document::open` **1.14×** faster than `office_oxide` |
| `poi-int__stress008.docx` | 284.5 KiB | **13.98 ms** | **14.00 ms** | 15.13 ms | 31.68 ms | 18.10 ms | Complex XML; falls back to full open; `rwml` leads in both 5-way and 3-way (13.75 vs 14.75 ms) |
| `poi-doc__bug59058.docx` | 205.3 KiB | **21.61 ms** | **21.71 ms** | 26.02 ms | 77.29 ms | 35.87 ms | Large table/revision doc; `rwml` leads in both 5-way and 3-way (24.51 vs 25.77 ms) |
| `poi-doc__saut_page.docx` | 2,890.3 KiB | **1.50 ms** | 3.09 ms | 1.98 ms | 2.56 ms | 2.08 ms | Media-heavy (2.9 MiB embedded images); lazy ZIP decompression makes `extract_text` fastest |
| `poi-doc__delins.docx` | 17.3 KiB | 1.97 ms | 1.98 ms | 2.76 ms | 3.63 ms | **1.57 ms** | Tracked changes (`w:ins`/`w:del`); `docx-rust` extracts only 457 of 1,316 chars |
| `poi-doc__Bug50955.doc` | 589.0 KiB | **9.37 ms** | **10.29 ms** | 111.63 ms | — | — | Word 6.0/95 legacy `.doc` (502K chars); `rwml` **10.8×–11.9×** faster |

---

## Reproducing these benchmarks

1. **Collect the pinned 416-file corpus** (no modifications to `rwml`):
   - Clone `https://github.com/apache/poi` at commit `03550aa15dccae910fde11a45585cf3112892c58` and copy direct child `.doc`, `.docx`, `.docm`, and `.dotx` files (≤ 12 MiB) from `test-data/document/` (299 files) and `test-data/integration/` (21 files).
   - Clone `https://github.com/jgm/pandoc` at commit `8df700c457e0b0f9b6c9c6f475bdd58e5fb69d30` and copy direct child `.docx` files from `test/docx/` (96 files).
2. **Create a standalone benchmark crate outside the repository** with:
   - `rwml` `0.3.0` (`4bab970b`, default `docx` feature),
   - `office_oxide = "0.1.17"` (`default-features = false`),
   - `docx-rs = "0.4.22"` (default features),
   - `docx-rust = "0.1.11"` (default features),
   - `zip = { version = "~9.7.3", default-features = false, features = ["deflate-flate2-zlib-rs"] }`,
   - `[profile.release]`: `opt-level = 3`, `lto = true`, `codegen-units = 1`.
3. **Run sequentially on an idle machine:**
   - One full inspection pass with `std::panic::catch_unwind` to record open counts, character counts, trimmed character counts, and panics.
   - One preservation pass running no-op `open → save` on all 256 OOXML files and comparing every non-directory ZIP entry payload byte-for-byte against the original valid ZIPs (239 files).
   - One warmup pass followed by 7 interleaved repeats per file with cyclic arm rotation, taking per-file medians.

For continuous in-repo performance smoke checks and pinned public-corpus parity
gates, see [Validation and reproducibility](validation.md).
