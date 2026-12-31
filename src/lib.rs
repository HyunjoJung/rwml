//! `rwml` — one native Rust reader for **both** Microsoft Word formats: legacy
//! `.doc` (Word 97–2003 binary, [MS-DOC]) and modern `.docx` (OOXML
//! WordprocessingML). No JVM, no Apache POI, no external `.docx` crate, no
//! shelling out — [`Document::open`] format-detects from the magic bytes and
//! both feed the **same** [`DocModel`] and Markdown/HTML exporters.
//!
//! * **`.doc`** is an OLE2/CFB compound file. The text lives in the
//!   `WordDocument` stream; the **piece table** (CLX) in the `0Table`/`1Table`
//!   stream maps character positions to byte offsets, and each piece is either
//!   UTF-16LE (Korean body text) or 8-bit text in the document's ANSI codepage
//!   (`fCompressed` — cp1252 for Western, cp949 for Korean, from the FIB language
//!   id).
//! * **`.docx`** is a ZIP of XML parts (`word/document.xml` + styles, numbering,
//!   relationships, media), parsed with `zip` + `quick-xml` behind the default
//!   `docx` feature. Disable it (`default-features = false`) for a
//!   dependency-light `.doc`-only build.
//!
//! ```no_run
//! // Works for either format — detection is automatic.
//! let bytes = std::fs::read("report.doc").unwrap();
//! let text = rwml::extract_text(&bytes).unwrap();
//! println!("{text}");
//! ```
//!
//! Two surfaces:
//!
//! * **Flat text** — [`extract_text`] / [`Document::text`], the same output as
//!   POI `WordExtractor.getText()` (fast, allocation-light).
//! * **A full document model** — [`Document::model`] (paragraphs, character runs
//!   with bold/italic/…, structured tables with colspan/rowspan, headings,
//!   lists, hyperlinks, and extracted images), plus [`Document::to_markdown`]
//!   and [`Document::to_html`]. Built lazily, so the flat path never pays for it.
//!
//! Parsing **untrusted input** is panic-free / bounds-checked: a malformed or hostile
//! `.doc`/`.docx` yields [`Error`], never a crash. Use [`Document::try_new`] when you
//! want an explicit `Result` when opening the bundled blank template.
//!
//! ---
//! `rwml` (from WordprocessingML) is an independent project, not affiliated with or
//! endorsed by Microsoft. Microsoft Word and the `.doc`/`.docx` formats are Microsoft
//! trademarks, referenced only to indicate format compatibility; the crate is built
//! solely from the public [MS-DOC]/[MS-CFB]/OOXML specifications.

#![forbid(unsafe_code)]
#![deny(missing_docs)]
#![warn(missing_debug_implementations, rust_2018_idioms)]
#![cfg_attr(test, allow(clippy::unreachable))]

mod annotation;
mod assemble;
mod builder;
mod chpx;
mod clx;
mod document;
#[cfg(feature = "docx")]
mod docx;
mod error;
mod export;
mod ffdata;
mod ffn;
mod fib;
mod image;
mod limits;
mod list;
#[cfg(feature = "docx")]
mod metafile;
mod model;
mod numfmt;
mod ole;
#[cfg(feature = "docx")]
mod opc;
#[cfg(any(feature = "docx", feature = "render"))]
mod page_number;
mod papx;
#[cfg(feature = "render")]
mod render;
mod report;
mod rtf;
mod stsh;
mod symbols;
mod table;
mod text;
mod util;
pub mod wasm;
mod word6;
#[cfg(feature = "docx")]
mod write;
#[cfg(feature = "docx")]
mod xmltree;

pub use annotation::{
    Comment, Field, FieldContext, FieldKind, FloatingShape, HeaderFooter, HeaderFooterKind, Note,
    NoteKind, Revision, RevisionKind, RevisionView, ShapeDistance, ShapeEffectExtent, ShapeExtent,
    ShapePoint, ShapePosition, ShapeWrapping, TextAnchor, TextBox,
};
pub use builder::{
    CellBuilder, ChartBuilder, CommentBuilder, ContentControlBuilder, DocBuilder, ImageBuilder,
    ParagraphBuilder, ParagraphStyleBuilder, RevisionBuilder, RunBuilder, TableBuilder,
};
#[cfg(feature = "docx")]
pub(crate) use document::attach_authored_notes_to_paragraph;
#[cfg(feature = "docx")]
pub use document::EditSession;
#[cfg(feature = "docx")]
pub use document::{BodyBlockInfo, BodyBlockKind};
pub use document::{CoreProperties, CoreProperty, Document};
pub use error::{Error, Result};
pub use limits::{
    DocumentLimits, OpenOptions, DEFAULT_MAX_ARCHIVE_ENTRIES, DEFAULT_MAX_DECOMPRESSED_BYTES,
    DEFAULT_MAX_EXPORT_BYTES, DEFAULT_MAX_PART_BYTES, DEFAULT_MAX_REPEATED_CHART_BYTES,
    DEFAULT_MAX_REPEATED_HEADER_FOOTER_BYTES, DEFAULT_MAX_REPEATED_PICTURE_BYTES,
    DEFAULT_MAX_TEXT_BYTES, DEFAULT_MAX_TOTAL_MEDIA_BYTES, DEFAULT_MAX_XML_GENERAL_REFS,
};
#[cfg(feature = "render")]
pub use limits::{
    RenderLimits, RenderOptions, DEFAULT_MAX_PDF_BYTES, DEFAULT_MAX_RENDER_PAGES,
    DEFAULT_MAX_RENDER_TABLE_DEPTH,
};
pub use model::{
    Align, AuthoredComment, AuthoredContentControl, AuthoredNote, AuthoredRevision, Block, Cell,
    CellMargins, CharProps, Chart, ChartKind, ChartSeries, ChartShape, Color, DocGrid, DocGridType,
    DocMeta, DocModel, DocSetup, FieldRole, FieldUnsupportedReason, Image, Indent, ListInfo,
    PageNumberFormat, PageSetup, ParaProps, Paragraph, ParagraphStyle, Row, Run, SectionBreakKind,
    SectionSetup, SourceRegion, SourceRegionKind, Spacing, Stats, Table, TableBorderColors,
    TableBorderSide, TableBorderSizes, TableBorderStyle, TableBorderStyles, TextDirection, VCell,
    VertAlign, WebExtensionTaskPane,
};
#[cfg(feature = "render")]
pub use render::LayoutPages;
pub use report::{
    ContentWarning, DocumentFormat, DocumentReport, DocumentWarning, EditCapability,
    EditReadOnlyReason, FeatureInventory, FieldEvaluationReason, FieldEvaluationReasonCount,
    FieldKindCount, MetafileFormat, MetafileInfo, RenderReport, RenderWarning, RenderedPdf,
    DOCUMENT_REPORT_SCHEMA_VERSION, RENDER_REPORT_SCHEMA_VERSION,
};

/// Convenience: decode `.doc` or `.docx` bytes into normalized plain text (all
/// sub-documents — main body, then footnotes/endnotes/headers). Errors with
/// [`Error::NoText`] if nothing indexable was found.
///
/// A damaged document may yield only part of its text. Open it with
/// [`Document::open`] and check [`Document::content_warnings`] to find out.
///
/// For `.docx` inputs, this entry point uses a lightweight streaming path that
/// skips parsing formatting-only auxiliary parts not used for plain-text output
/// (such as `word/styles.xml`). Structural or XML nesting-depth validation on
/// those skipped formatting-only parts may therefore be omitted, while archive
/// entry counts, decompression budgets, XML entity-reference limits, text
/// budgets, and body XML nesting limits are enforced equivalently to
/// [`Document::open`].
///
/// # Errors
///
/// Returns [`Error::NotOle2`] if the bytes are neither a legacy `.doc` nor a
/// `.docx` container, [`Error::NoText`] if the document opens cleanly without
/// indexable text, or a format/limit [`Error`] for encrypted, malformed, or
/// over-budget input (except structural/nesting errors confined to skipped
/// formatting-only `.docx` auxiliary parts).
///
/// # Examples
///
/// ```no_run
/// # fn main() -> rwml::Result<()> {
/// let bytes = std::fs::read("report.docx").unwrap();
/// let text = rwml::extract_text(&bytes)?;
/// println!("{text}");
/// # Ok(())
/// # }
/// ```
pub fn extract_text(bytes: &[u8]) -> Result<String> {
    extract_text_with_limits(bytes, &DocumentLimits::for_default_open())
}

pub(crate) fn extract_text_with_limits(bytes: &[u8], limits: &DocumentLimits) -> Result<String> {
    #[cfg(feature = "docx")]
    let t = if docx::is_zip(bytes) {
        docx::extract_text_with_limits(bytes, limits)?
    } else {
        Document::open_with_limits(bytes, limits)?.text()
    };
    #[cfg(not(feature = "docx"))]
    let t = Document::open_with_limits(bytes, limits)?.text();
    if text::has_indexable(&t) {
        Ok(t)
    } else {
        Err(Error::NoText)
    }
}

/// Serialize a [`DocModel`] — one you built from data, built with [`DocBuilder`],
/// or read from a `.doc`/`.docx` — to a clean, Office-openable **`.docx`** byte
/// buffer. This is the authoring entry point: construct a model (paragraphs/runs
/// with fonts, sizes, colors; headings; styled/sized/shaded tables; images; page
/// setup) and write a styled Word document. Available with the default `docx`
/// feature.
///
/// Hyperlink targets beginning with `#` are emitted as internal bookmark anchors
/// without relationships when the bookmark name is referenceable. Malformed
/// internal targets remain visible plain text.
///
/// **Image bytes are trusted as-is:** an embedded [`Image`]'s `bytes` are written
/// verbatim under a part typed from its `mime` — the writer does not transcode or
/// validate the raster, so the caller must ensure `bytes` really are that format (a
/// mismatch produces a part Word can't render). The element-tree editor's
/// [`Document::add_image_png`] / [`Document::replace_image_png`] and
/// JPEG/GIF/BMP/TIFF/WebP counterparts do validate, since they accept arbitrary
/// caller input.
///
/// Returns an empty buffer when the model cannot be written, for example when it
/// nests more than 64 tables inside one another. Use [`try_write_docx`] to get the
/// reason.
#[cfg(feature = "docx")]
pub fn write_docx(model: &DocModel) -> Vec<u8> {
    write::to_docx(model)
}

/// Fallible variant of [`write_docx`]: returns the error instead of an empty buffer
/// if packaging fails or the model nests more than 64 tables inside one another.
/// Prefer this when you need to surface write failures rather than silently emit
/// nothing.
///
/// # Errors
///
/// Returns [`Error::Docx`] if ZIP packaging fails or the model exceeds the
/// maximum supported nested-table depth (64 levels).
///
/// # Examples
///
/// ```
/// # fn main() -> rwml::Result<()> {
/// let model = rwml::DocBuilder::new().paragraph("Hello").build();
/// let bytes = rwml::try_write_docx(&model)?;
/// assert!(!bytes.is_empty());
/// # Ok(())
/// # }
/// ```
#[cfg(feature = "docx")]
pub fn try_write_docx(model: &DocModel) -> Result<Vec<u8>> {
    write::try_to_docx(model)
}

/// Render a [`DocModel`] — one you built from data, or read from a `.doc`/`.docx`
/// — to a **PDF** with native typesetting (`parley` + `krilla`).
/// The rendering entry point for previews and generated reports: rich text
/// (color/size/font), lists, indentation, bordered tables with shaded cells, and
/// images. Available with the `render` feature.
///
/// Returns an empty buffer when rendering fails, for example when the model nests
/// more than 64 tables inside one another. Use [`try_render_pdf`] to get the reason.
#[cfg(feature = "render")]
pub fn render_pdf(model: &DocModel) -> Vec<u8> {
    render::to_pdf(model)
}

/// Fallible variant of [`render_pdf`]: returns PDF serialization errors, and the
/// refusal of models that nest more than 64 tables, instead of collapsing them to an
/// empty byte buffer. Available with the `render` feature.
#[cfg(feature = "render")]
pub fn try_render_pdf(model: &DocModel) -> Result<Vec<u8>> {
    render::try_to_pdf(model)
}

/// Render a [`DocModel`] to PDF after registering caller-supplied fonts (e.g. a
/// bundled Korean face via `include_bytes!`). Use this in headless/server
/// environments that lack system CJK fonts: each blob is added to the layout font
/// collection, made available by its family name and used for script fallback.
/// Available with the `render` feature. Returns an empty buffer in the same cases as
/// [`render_pdf`].
#[cfg(feature = "render")]
pub fn render_pdf_with_fonts(model: &DocModel, fonts: &[Vec<u8>]) -> Vec<u8> {
    render::to_pdf_with_fonts(model, fonts)
}

/// Fallible variant of [`render_pdf_with_fonts`]. Available with the `render`
/// feature.
#[cfg(feature = "render")]
pub fn try_render_pdf_with_fonts(model: &DocModel, fonts: &[Vec<u8>]) -> Result<Vec<u8>> {
    render::try_to_pdf_with_fonts(model, fonts)
}

/// Return layout-derived page numbers from rwml's preview-grade pagination.
///
/// This matches rwml's own PDF output, not Microsoft Word's pagination. Page
/// indices are physical, 1-based page numbers; section page-number restarts and
/// formats are intentionally not applied. The supplied fonts are used strictly:
/// system fonts are disabled and only successfully registered caller bytes are
/// considered. Caller families also serve as script and emoji fallbacks in input
/// order. Available with the `render` feature.
#[cfg(feature = "render")]
pub fn layout_pages_with_fonts(model: &DocModel, fonts: &[Vec<u8>]) -> Result<LayoutPages> {
    render::layout_pages_with_fonts(model, fonts)
}

/// Render a [`DocModel`] to PDF with rwml's bundled Noto Sans subsets registered
/// first. The bundled faces cover KS X 1001 Hangul, 4,885 of 4,888 KS X 1001
/// hanja, common Arabic and Hebrew ranges, and Basic Latin. Other scripts fall
/// back to system fonts exactly like [`render_pdf_with_fonts`]. Available with
/// the `render` and `bundled-fonts` features. Returns an empty buffer in the same
/// cases as [`render_pdf`].
#[cfg(all(feature = "render", feature = "bundled-fonts"))]
pub fn render_pdf_bundled(model: &DocModel) -> Vec<u8> {
    let fonts = bundled_render_fonts();
    render_pdf_with_fonts(model, &fonts)
}

/// Fallible variant of [`render_pdf_bundled`]. Available with the `render` and
/// `bundled-fonts` features.
#[cfg(all(feature = "render", feature = "bundled-fonts"))]
pub fn try_render_pdf_bundled(model: &DocModel) -> Result<Vec<u8>> {
    let fonts = bundled_render_fonts();
    try_render_pdf_with_fonts(model, &fonts)
}

#[cfg(all(feature = "render", feature = "bundled-fonts"))]
fn bundled_render_fonts() -> [Vec<u8>; 3] {
    [
        rwml_fonts::noto_sans_kr_subset_with_hanja().to_vec(),
        rwml_fonts::noto_sans_arabic_subset().to_vec(),
        rwml_fonts::noto_sans_hebrew_subset().to_vec(),
    ]
}

/// Render a [`DocModel`] to PDF and return renderer metrics/warnings produced by
/// the same pagination pass. Available with the `render` feature.
#[cfg(feature = "render")]
pub fn render_pdf_with_report(model: &DocModel) -> RenderedPdf {
    render_pdf_with_fonts_and_report(model, &[])
}

/// Fallible variant of [`render_pdf_with_report`]. Available with the `render`
/// feature.
#[cfg(feature = "render")]
pub fn try_render_pdf_with_report(model: &DocModel) -> Result<RenderedPdf> {
    try_render_pdf_with_fonts_and_report(model, &[])
}

/// Render a [`DocModel`] to PDF with caller-supplied fonts and return renderer
/// metrics/warnings produced by the same pagination pass. Available with the
/// `render` feature.
#[cfg(feature = "render")]
pub fn render_pdf_with_fonts_and_report(model: &DocModel, fonts: &[Vec<u8>]) -> RenderedPdf {
    let features = report::render_inventory_for_model(&model.blocks);
    render::to_pdf_with_fonts_and_report(model, fonts, features)
}

/// Fallible variant of [`render_pdf_with_fonts_and_report`]. Available with the
/// `render` feature.
#[cfg(feature = "render")]
pub fn try_render_pdf_with_fonts_and_report(
    model: &DocModel,
    fonts: &[Vec<u8>],
) -> Result<RenderedPdf> {
    let features = report::render_inventory_for_model(&model.blocks);
    render::try_to_pdf_with_fonts_and_report(model, fonts, features)
}

/// Render a model to PDF using only caller-supplied fonts, without system fallback.
///
/// Returns an error if no supplied font can be registered, a registered face
/// cannot be embedded, or a rendered glyph is missing from the supplied font set.
/// Registered caller families serve as script and emoji fallbacks in input order.
/// Undecodable blobs are ignored if another supplied font registers successfully.
/// The report comes from the same pagination pass as the PDF. Available with the
/// `render` feature.
#[cfg(feature = "render")]
pub fn try_render_pdf_with_fixed_fonts_and_report(
    model: &DocModel,
    fonts: &[Vec<u8>],
) -> Result<RenderedPdf> {
    let features = report::render_inventory_for_model(&model.blocks);
    render::try_to_pdf_with_fixed_fonts_and_report_and_shapes(
        model,
        fonts,
        features,
        &[],
        render::SourceRenderHints::default(),
    )
}

/// Render a [`DocModel`] to PDF under caller-supplied [`RenderOptions`]
/// (font registration, strict-font mode, and page/output/nesting limits).
/// Available with the `render` feature.
///
/// # Errors
///
/// Returns [`Error::Render`] if the model exceeds [`RenderLimits::max_table_depth`],
/// [`RenderLimits::max_pages`], or [`RenderLimits::max_pdf_bytes`] (checkable with
/// [`Error::is_limit_exceeded`]), if PDF serialization fails, or if
/// [`RenderOptions::strict_fonts`] is enabled and a required glyph cannot be
/// rendered from the supplied fonts.
///
/// # Examples
///
/// ```no_run
/// # fn main() -> rwml::Result<()> {
/// let model = rwml::DocBuilder::new().paragraph("Preview").build();
/// let options = rwml::RenderOptions::new().with_max_pages(20);
/// let pdf = rwml::render_pdf_with_options(&model, &options)?;
/// assert!(pdf.starts_with(b"%PDF"));
/// # Ok(())
/// # }
/// ```
#[cfg(feature = "render")]
pub fn render_pdf_with_options(model: &DocModel, options: &RenderOptions) -> Result<Vec<u8>> {
    render_pdf_with_options_and_report(model, options).map(|rendered| rendered.pdf)
}

/// Render a [`DocModel`] to PDF under caller-supplied [`RenderOptions`] and
/// return renderer metrics and warnings produced by the same pagination pass.
/// Available with the `render` feature.
#[cfg(feature = "render")]
pub fn render_pdf_with_options_and_report(
    model: &DocModel,
    options: &RenderOptions,
) -> Result<RenderedPdf> {
    let features = report::render_inventory_for_model(&model.blocks);
    render::try_to_pdf_with_options_and_report_and_shapes(
        model,
        options,
        features,
        &[],
        render::SourceRenderHints::default(),
    )
}

#[cfg(test)]
mod tests;
