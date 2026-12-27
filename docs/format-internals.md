# Format internals

[Back to README](../README.md) · [Compatibility](compatibility.md) · [Preservation and conversion](preservation.md)

`rwml` hides the differences between legacy Word 97–2003 binary `.doc`
([MS-DOC] / [MS-CFB]) and modern OOXML `.docx` ([ECMA-376]) behind one
application-facing `Document` API and one shared `DocModel`.

```text
 .doc  ── OLE2 / CFB ──► FIB + CLX + PAPX/CHPX/STSH/Lists/Data ──┐
                                                                 ├──► DocModel ──► text / Markdown / HTML
 .docx ── ZIP / OPC  ──► WordprocessingML parts + Rels + Media ──┘         └──► write_docx / to_docx / PDF preview
       └─ retained OPC Package + lazy XmlTree promotion ──────────────────────► bounded DOCX edits & save()
```

## Format detection

`Document::open(bytes)` inspects container magic bytes instead of trusting file
extensions:

1. **OLE2/CFB (`D0 CF 11 E0 A1 B1 1A E1`)** routes to the legacy `.doc` reader.
2. **ZIP (`PK\x03\x04`)** routes to the `.docx` reader when the default `docx`
   feature is enabled (or returns `Error::Docx` stating that `.docx` support is
   not compiled in when `default-features = false`).
3. Anything else returns `Error::NotOle2`.

## Legacy `.doc` pipeline (OLE2 / CFB / MS-DOC)

A `.doc` file is an OLE2 Compound File Binary container opened with `cfb`
(0.17). Opening a `.doc` performs the following stages:

1. **Container and stream integrity check (`src/ole.rs`):** Opens the CFB
   container, extracts the required `WordDocument` stream, chooses `0Table` or
   `1Table` from the FIB `fWhichTblStm` flag, and reads the optional `Data`
   stream (inline pictures and field operands). In parallel, `rwml` inspects
   the FAT and MiniFAT sector chains across all directory entries in linear
   time; if any stream is truncated, overlaps another chain, or has an
   unreachable directory link while required streams still opened, the first
   affected stream name is recorded and surfaced via
   `ContentWarning::DamagedStream`.
2. **File Information Block (`src/fib.rs`):** Validates `FibBase.wIdent`
   (`0xA5EC`), reads `nFib`, `lid` (language ID), and flags (`fComplex`,
   `fEncrypted`, `fWhichTblStm`, `fObfuscated`). Encrypted or XOR-obfuscated
   files return `Error::Encrypted { obfuscated }`; pre-Word-97 files
   (`nFib < 0x00C1`) return `Error::UnsupportedVersion(nfib)`. Instead of
   hard-coding fixed offsets, `Fib::parse` walks the variable-length
   `FibRgW97`, `FibRgLw97`, and `FibRgFcLcb` sections to locate the subdocument
   character counts (`ccpText`, `ccpFtn`, `ccpHdd`, `ccpAtn`, `ccpEdn`,
   `ccpTxbx`) and table pointers.
3. **Piece table (`src/clx.rs`):** Parses the `CLX` structure (`Prc` fast-save
   property patches plus `Pcdt` / `PlcPcd`), bounded to `MAX_PIECES = 1_048_576`,
   `MAX_PRCS = 32_768`, and `MAX_PRC_GRPPRL_LEN = 0x3FA2`. Each piece maps a
   character-position (CP) range to a byte offset in `WordDocument` and marks
   whether the slice is compressed 8-bit ANSI (`fCompressed`) or UTF-16LE.
4. **Text decoding and fast flat path (`src/text.rs`, `src/list.rs`):**
   Compressed pieces decode using `encoding_rs` based on the FIB language ID
   (for example `0x0412` → Korean cp949; Western default → cp1252). The flat
   text path (`extract_text` / `Document::text`) runs directly over the piece
   table, paragraph/list tables, and subdocument bounds without building the
   full rich `DocModel`.
5. **Lazy rich-model assembly (`src/assemble.rs`):** Built on demand when the
   caller requests `model()`, `to_markdown()`, `to_html()`, `to_docx()`,
   `to_pdf*()`, `report()`, or symbol/repeat checks that require it. Combines:
   - `PAPX` FKP bin tables (`src/papx.rs`, `MAX_FKP_ENTRIES = 1_048_576`) for
     paragraph properties, section/table markers, and list membership;
   - `CHPX` FKP bin tables (`src/chpx.rs`, `MAX_FKP_ENTRIES = 1_048_576`) plus
     `Pcd` `prm1` patches for bold, italic, font index, size, color, hidden
     text, and caps;
   - `STSH` stylesheet (`src/stsh.rs`, `MAX_STYLE_BASE_DEPTH = 64`) for style
     inheritance and heading levels;
   - `SttbfFfn` font table (`src/ffn.rs`), inserted symbols (`sprmCSymbol`) and symbol-font mapping
     (`src/symbols.rs`);
   - `PlfLst` / `PlfLfo` (`src/list.rs`) for list numbering and bullet labels;
   - `PlcfHdd` header/footer stories, `PlcfandRef` + `GrpXstAtnOwners`
     annotations (`src/annotation.rs`), `PlcfSed` section definitions (up to
     44 legacy columns), tables (`src/table.rs`), and inline pictures from
     `Data` (`src/image.rs`).

## Modern `.docx` pipeline (OPC / ZIP / WordprocessingML)

A `.docx` file is an Open Packaging Conventions ZIP archive opened with `zip`
and parsed with `quick-xml`:

1. **OPC package retention (`src/opc.rs`):** Reads the ZIP archive into a
   retained `Package` storing every entry's raw payload bytes in order alongside
   parsed views of `[Content_Types].xml` and `_rels/*.rels`. Enforces
   per-part (`64 MiB`), whole-archive (`512 MiB`), entry-count (`65,536`),
   part-name length (`4,096`), metadata-record (`65,536`), namespace-declaration
   (`256` per element), and OPC metadata XML depth (`128`) bounds. Any
   unreadable entry marks the package incomplete (`IncompletePackage`), and
   lossy/ambiguous OPC metadata marks it `LossyOpcMetadata`; both keep the
   document readable while disabling package-preserving edits.
2. **XML depth preflight and markup diagnostics (`src/docx/xml_text.rs`,
   `src/docx/mod.rs`):** Before parsing WordprocessingML parts, a linear scan
   verifies element nesting stays within `MAX_WML_XML_DEPTH = 512` (unclosed
   tags count as nesting). Exceeding 512 in `word/document.xml`, styles,
   numbering, settings, or extended comment data rejects the document with
   `Error::Docx`; exceeding 512 (or missing/oversized/non-UTF-8 content) in
   header, footer, footnote, endnote, or comment parts emits
   `ContentWarning::UnreadablePart` while still reading the body. Truncated or
   ill-formed XML in parsed parts records `TruncatedPart` or `MalformedPart`
   with the exact uncompressed `byte_offset`.
3. **Supporting tables:** Parses `word/styles.xml` (style chain depth capped at
   `32`), `word/numbering.xml`, `word/settings.xml`, core/custom/extended
   properties, and per-part relationships (`MAX_REL_RECORDS = 65,536`).
4. **Shared media and chart loading (`src/docx/pictures.rs`, `src/docx/chart.rs`,
   `src/metafile.rs`):** Each unique embedded picture or chart part is read once
   per document, regardless of how many sections or paragraphs reference it:
   - Total unique embedded picture bytes across the whole `.docx` are capped at
     `MAX_TOTAL_MEDIA = 256 MiB` (after that, picture headers up to 64 KiB are
     still inspected for pixel dimensions while bytes are omitted and counted in
     `OmittedPictures`).
   - Bounded single-DIB WMF/EMF/EMZ/WMZ metafiles extract a raster fallback
     (`MAX_METAFILE_INFLATE = 1 MiB`, `MAX_METAFILE_RGBA = 64 MiB`); vector
     metafiles stay preserved with `MetafileInfo` diagnostics.
   - Core OOXML and ChartEx charts enforce depth (`64`), series (`256`),
     per-series points (`65,536`), total points (`1,048,576`), text bytes
     (`8 MiB`), and per-story chart count (`256`).
5. **Body, running surfaces, notes, comments, and fields (`src/docx/body.rs`,
   `src/docx/comments.rs`, `src/docx/revisions.rs`, `src/docx/fields.rs`):**
   Walks `word/document.xml` (and active section headers/footers, footnotes,
   endnotes, comments) into the shared `DocModel`, enforcing
   `MAX_MODEL_TABLE_DEPTH = 64` (emitting `TooDeepPart` when exceeded) and
   resolving deterministic fields and table formulas.
6. **Bounded copy placement (`src/model.rs`, `src/docx/pictures.rs`):**
   Because `DocModel` owns its data, repeated section headers/footers, charts,
   and pictures are copied into the public model up to document-wide copy
   budgets (`128 MiB` headers/footers, `128 MiB` charts, `512 MiB` pictures);
   the first copy of each item is always kept and does not count toward the
   budget. Excess copies emit `OmittedRepeatedHeadersFooters`, `OmittedCharts`,
   or `OmittedPictures`.
7. **Lazy `XmlTree` promotion for editing (`src/xmltree.rs`):** Untouched parts
   remain raw bytes in `opc::Package`. Only a part modified by an edit method is
   promoted into an `XmlTree` (bounded to depth `256`, `8,000,000` nodes,
   `65,536` attributes per element) and reserialized on `save()`.

## `DocModel` structure

Defined in `src/model.rs`, `DocModel` is the shared intermediate representation
consumed by exporters, `write_docx`, and the PDF renderer:

```text
DocModel
├── blocks: Vec<Block>               // ordered reading flow
│   ├── Block::Paragraph(Paragraph)  // ParaProps (style, heading, align, spacing, indent, list, shading, borders, tabs) + Vec<Run>
│   ├── Block::Table(Table)          // rows -> cells -> blocks (recursive, max depth 64), merges, widths, borders, margins
│   ├── Block::Image(Image)          // bytes, mime, width_px, height_px, alt
│   ├── Block::Chart(Chart)          // kind, title, categories, series, dimensions
│   ├── Block::PageBreak
│   └── Block::SectionBreak(SectionSetup) // page geometry, columns, headers/footers (default/first/even), break kind
├── regions: Vec<SourceRegion>       // source subdocument spans (Main, Footnote, HeaderFooter, Annotation, Endnote, TextBox)
├── meta: DocMeta                    // codepage, lid, Stats (paragraphs, tables, figures, text_chars)
├── custom_properties: BTreeMap<String, String>
├── custom_xml_items: Vec<CustomXmlItem>
└── setup: DocSetup                  // final section page setup, styles, running headers/footers, core properties, task panes
```

Each `Run` carries `text`, `CharProps` (font, size, bold, italic, underline,
strike, color, highlight, vertical alignment, caps, hidden, direction),
`FieldRole`, `field_dirty`, `field_unsupported_reason`, and optional authored
`revision`, `content_control`, `bookmark`, or `note` metadata.

## Security and memory-safety invariants

- `#![forbid(unsafe_code)]` across the entire crate and `bindings/wasm`.
- No DTD or external entity resolution in XML parsing (`quick-xml` resolves
  only numeric references and the five predefined XML entities; unknown
  entities stay literal).
- All byte reads, piece-table offsets, sector chains, ZIP decompression sizes,
  nesting depths, and repeated-content expansions are explicitly bounded so
  malformed inputs return typed `Error` values or `ContentWarning` diagnostics
  rather than panicking or exhausting memory.

[MS-DOC]: https://learn.microsoft.com/en-us/openspecs/office_file_formats/ms-doc/
[MS-CFB]: https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-cfb/
[ECMA-376]: https://ecma-international.org/publications-and-standards/standards/ecma-376/
