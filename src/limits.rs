//! Unified resource limits and open/render configuration for multi-document hosts.
//!
//! [`Document::open`](crate::Document::open) applies the crate defaults from
//! [`DocumentLimits::default`]. Callers that process untrusted documents or many
//! documents concurrently can tighten individual budgets — or skip loading raw
//! picture payloads via [`DocumentLimits::skip_image_bytes`] — using
//! [`DocumentLimits`] and [`OpenOptions`].

use std::cell::Cell;

use crate::error::Result;
use crate::Document;

/// Default cumulative OPC/ZIP decompressed byte budget across a `.docx` package (512 MiB).
pub const DEFAULT_MAX_DECOMPRESSED_BYTES: u64 = 512 << 20;

/// Default per-part decompressed byte limit for individual `.docx` entries (64 MiB).
pub const DEFAULT_MAX_PART_BYTES: u64 = 64 << 20;

/// Default maximum number of ZIP entries accepted in a `.docx` container (65,536).
pub const DEFAULT_MAX_ARCHIVE_ENTRIES: usize = 1 << 16;

/// Default cumulative extracted UTF-8 text byte limit across one opened document (256 MiB).
pub const DEFAULT_MAX_TEXT_BYTES: usize = 256 << 20;

/// Default pre-parse cap on `&` entity/character references per XML part (1,048,576).
///
/// This guards XML readers against parts packed with millions of entity
/// references. Callers opening legitimate heavily-escaped XML documents can
/// raise this limit via [`DocumentLimits::with_max_xml_general_refs`] or
/// [`OpenOptions::with_max_xml_general_refs`].
pub const DEFAULT_MAX_XML_GENERAL_REFS: usize = 1 << 20;

/// Default cumulative raw picture byte budget loaded from a `.docx` document,
/// each unique media part counted once (256 MiB).
pub const DEFAULT_MAX_TOTAL_MEDIA_BYTES: u64 = 256 << 20;

/// Default cumulative repeated header/footer copy budget across sections (128 MiB).
pub const DEFAULT_MAX_REPEATED_HEADER_FOOTER_BYTES: usize = 128 << 20;

/// Default cumulative repeated picture copy budget across references (512 MiB).
pub const DEFAULT_MAX_REPEATED_PICTURE_BYTES: usize = 512 << 20;

/// Default cumulative repeated chart data copy budget across references (128 MiB).
pub const DEFAULT_MAX_REPEATED_CHART_BYTES: usize = 128 << 20;

/// Recommended maximum UTF-8 byte length for bounded Markdown and HTML exports (256 MiB).
///
/// [`Document::to_markdown`] and [`Document::to_html`] are unbounded by default
/// for backward compatibility; pass this constant (or a tighter cap) to
/// [`Document::to_markdown_with_max_bytes`] or [`Document::to_html_with_max_bytes`]
/// to bound in-memory export allocations.
pub const DEFAULT_MAX_EXPORT_BYTES: usize = 256 << 20;

/// Default maximum PDF page count emitted by [`RenderOptions`] (10,000 pages).
///
/// Applies to `*_with_options` rendering entry points; legacy `to_pdf*` and
/// `render_pdf*` entry points remain unbounded for backward compatibility.
#[cfg(feature = "render")]
pub const DEFAULT_MAX_RENDER_PAGES: usize = 10_000;

/// Default maximum PDF output size in bytes emitted by [`RenderOptions`] (256 MiB).
///
/// Applies to `*_with_options` rendering entry points; legacy `to_pdf*` and
/// `render_pdf*` entry points remain unbounded for backward compatibility.
#[cfg(feature = "render")]
pub const DEFAULT_MAX_PDF_BYTES: usize = 256 << 20;

/// Default maximum nested-table depth accepted by [`RenderOptions`] (64 levels).
#[cfg(feature = "render")]
pub const DEFAULT_MAX_RENDER_TABLE_DEPTH: usize = crate::model::MAX_MODEL_TABLE_DEPTH;

/// Caller-configurable resource limits for opening and decoding a Word document.
///
/// [`DocumentLimits::default`] matches the built-in limits used by
/// [`Document::open`]. Multi-document hosts can tighten caps or enable
/// [`DocumentLimits::skip_image_bytes`] for lightweight text/structure extraction
/// and pass the configuration to [`Document::open_with_limits`] or
/// [`OpenOptions::with_limits`].
///
/// # Format applicability
///
/// - **`.docx` (OOXML/ZIP):** All fields apply. Note that opening a `.docx`
///   runs a read-model pass and a package-retention pass, each enforcing
///   `max_decompressed_bytes` independently. Package-preserving edits and
///   [`Document::save`] still enforce the crate's built-in OPC and XML write
///   ceilings (64 MiB per part / 512 MiB total, plus fixed XML nesting, node,
///   and entity-reference caps even if `max_xml_general_refs` was raised on
///   open).
/// - **`.doc` (OLE2/CFB):** Legacy `.doc` files are uncompressed compound files
///   already provided as an in-memory `&[u8]` slice, so `max_decompressed_bytes`,
///   `max_part_bytes`, and `max_archive_entries` do not apply to `.doc` inputs.
///   `max_text_bytes`, `skip_image_bytes`, `max_repeated_header_footer_bytes`,
///   `max_repeated_picture_bytes`, and tightened `max_total_media_bytes` apply
///   to `.doc` inputs.
/// - **`.rtf` (Rich Text Format):** RTF inputs are uncompressed single-stream
///   documents already provided as an in-memory `&[u8]` slice, so ZIP/OPC and
///   XML budgets (`max_decompressed_bytes`, `max_part_bytes`,
///   `max_archive_entries`, `max_xml_general_refs`) do not apply.
///   `max_text_bytes`, `skip_image_bytes`, and `max_total_media_bytes` are
///   enforced incrementally during parsing alongside built-in structural depth,
///   table cell, and picture count caps.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocumentLimits {
    /// Cumulative decompressed byte budget across OPC/ZIP entries read while
    /// opening a `.docx` package (default: [`DEFAULT_MAX_DECOMPRESSED_BYTES`]).
    ///
    /// Includes bytes decompressed from entries whose read later fails (for
    /// example due to a CRC mismatch). Not applied to uncompressed `.doc` inputs.
    pub max_decompressed_bytes: u64,
    /// Per-part decompressed byte limit for individual `.docx` entries
    /// (default: [`DEFAULT_MAX_PART_BYTES`]). Not applied to `.doc` inputs.
    pub max_part_bytes: u64,
    /// Maximum number of ZIP entries accepted in a `.docx` package
    /// (default: [`DEFAULT_MAX_ARCHIVE_ENTRIES`]). Not applied to `.doc` inputs.
    pub max_archive_entries: usize,
    /// Cumulative extracted UTF-8 text byte limit across the opened document,
    /// including body, footnotes/endnotes, headers/footers, comments, and
    /// deleted tracked-change text (default: [`DEFAULT_MAX_TEXT_BYTES`]).
    pub max_text_bytes: usize,
    /// Pre-parse cap on `&` entity/character references per XML part
    /// (default: [`DEFAULT_MAX_XML_GENERAL_REFS`]). Enforced across main,
    /// supplementary, metadata, and relationship XML parts.
    pub max_xml_general_refs: usize,
    /// Skip loading raw picture bytes into memory when `true` (default: `false`).
    ///
    /// Text, paragraph/table structure, and image placeholders (including
    /// raster and metafile figures) remain available without retaining image
    /// payloads. Because metafiles are not decoded in this mode, rasterless
    /// metafiles (WMF/EMF without an extractable single-raster fallback) remain
    /// as figure placeholders and increment `stats.figures`, whereas default
    /// open omits unrasterized metafiles from `stats.figures`. For `.docx`
    /// packages this skips decompressing and retaining
    /// image parts (identified by relationship type, content type, or media
    /// path), making package-preserving edits and [`Document::save`] read-only.
    /// For legacy `.doc` files, the OLE2 `Data` stream is shared with binary
    /// field operands (such as form checkbox state) and is still read when
    /// present, while per-picture extraction into [`crate::DocModel`] is skipped.
    pub skip_image_bytes: bool,
    /// Cumulative raw picture byte budget loaded from a document, each unique
    /// media part counted once (default: [`DEFAULT_MAX_TOTAL_MEDIA_BYTES`]).
    ///
    /// Always enforced for `.docx`. For legacy `.doc`, the default 256 MiB
    /// value preserves historical behavior, while any tighter value configured
    /// by the caller is enforced during picture extraction.
    pub max_total_media_bytes: u64,
    /// Cumulative repeated header/footer copy budget across sections
    /// (default: [`DEFAULT_MAX_REPEATED_HEADER_FOOTER_BYTES`]).
    pub max_repeated_header_footer_bytes: usize,
    /// Cumulative repeated picture copy budget across references
    /// (default: [`DEFAULT_MAX_REPEATED_PICTURE_BYTES`]).
    pub max_repeated_picture_bytes: usize,
    /// Cumulative repeated chart data copy budget across references
    /// (default: [`DEFAULT_MAX_REPEATED_CHART_BYTES`]).
    pub max_repeated_chart_bytes: usize,
}

impl Default for DocumentLimits {
    fn default() -> Self {
        Self {
            max_decompressed_bytes: DEFAULT_MAX_DECOMPRESSED_BYTES,
            max_part_bytes: DEFAULT_MAX_PART_BYTES,
            max_archive_entries: DEFAULT_MAX_ARCHIVE_ENTRIES,
            max_text_bytes: DEFAULT_MAX_TEXT_BYTES,
            max_xml_general_refs: DEFAULT_MAX_XML_GENERAL_REFS,
            skip_image_bytes: false,
            max_total_media_bytes: DEFAULT_MAX_TOTAL_MEDIA_BYTES,
            max_repeated_header_footer_bytes: DEFAULT_MAX_REPEATED_HEADER_FOOTER_BYTES,
            max_repeated_picture_bytes: DEFAULT_MAX_REPEATED_PICTURE_BYTES,
            max_repeated_chart_bytes: DEFAULT_MAX_REPEATED_CHART_BYTES,
        }
    }
}

impl DocumentLimits {
    /// Create a new limit configuration with crate defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Set [`Self::max_decompressed_bytes`].
    pub fn with_max_decompressed_bytes(mut self, bytes: u64) -> Self {
        self.max_decompressed_bytes = bytes;
        self
    }

    /// Set [`Self::max_part_bytes`].
    pub fn with_max_part_bytes(mut self, bytes: u64) -> Self {
        self.max_part_bytes = bytes;
        self
    }

    /// Set [`Self::max_archive_entries`].
    pub fn with_max_archive_entries(mut self, entries: usize) -> Self {
        self.max_archive_entries = entries;
        self
    }

    /// Set [`Self::max_text_bytes`].
    pub fn with_max_text_bytes(mut self, bytes: usize) -> Self {
        self.max_text_bytes = bytes;
        self
    }

    /// Set [`Self::max_xml_general_refs`].
    pub fn with_max_xml_general_refs(mut self, refs: usize) -> Self {
        self.max_xml_general_refs = refs;
        self
    }

    /// Set [`Self::skip_image_bytes`].
    pub fn with_skip_image_bytes(mut self, skip: bool) -> Self {
        self.skip_image_bytes = skip;
        self
    }

    /// Set [`Self::max_total_media_bytes`].
    pub fn with_max_total_media_bytes(mut self, bytes: u64) -> Self {
        self.max_total_media_bytes = bytes;
        self
    }

    /// Set [`Self::max_repeated_header_footer_bytes`].
    pub fn with_max_repeated_header_footer_bytes(mut self, bytes: usize) -> Self {
        self.max_repeated_header_footer_bytes = bytes;
        self
    }

    /// Set [`Self::max_repeated_picture_bytes`].
    pub fn with_max_repeated_picture_bytes(mut self, bytes: usize) -> Self {
        self.max_repeated_picture_bytes = bytes;
        self
    }

    /// Set [`Self::max_repeated_chart_bytes`].
    pub fn with_max_repeated_chart_bytes(mut self, bytes: usize) -> Self {
        self.max_repeated_chart_bytes = bytes;
        self
    }

    #[cfg(test)]
    pub(crate) fn for_default_open() -> Self {
        let repeat = crate::model::repeat_limits();
        #[cfg(feature = "docx")]
        let max_total_media_bytes = crate::docx::test_max_total_media();
        #[cfg(not(feature = "docx"))]
        let max_total_media_bytes = DEFAULT_MAX_TOTAL_MEDIA_BYTES;
        #[cfg(feature = "docx")]
        let max_archive_entries = crate::opc::max_entries();
        #[cfg(not(feature = "docx"))]
        let max_archive_entries = DEFAULT_MAX_ARCHIVE_ENTRIES;
        #[cfg(feature = "docx")]
        let max_repeated_chart_bytes = repeat.charts;
        #[cfg(not(feature = "docx"))]
        let max_repeated_chart_bytes = DEFAULT_MAX_REPEATED_CHART_BYTES;
        Self {
            max_archive_entries,
            max_total_media_bytes,
            max_repeated_header_footer_bytes: repeat.header_footer,
            max_repeated_picture_bytes: repeat.pictures,
            max_repeated_chart_bytes,
            ..Self::default()
        }
    }

    #[cfg(not(test))]
    pub(crate) fn for_default_open() -> Self {
        Self::default()
    }
}

/// Builder for opening Word documents with custom [`DocumentLimits`].
///
/// ```no_run
/// # fn main() -> rwml::Result<()> {
/// let bytes = std::fs::read("report.docx").unwrap();
/// let doc = rwml::OpenOptions::new()
///     .with_max_decompressed_bytes(64 << 20)
///     .with_max_text_bytes(16 << 20)
///     .with_skip_image_bytes(true)
///     .open(&bytes)?;
/// println!("{}", doc.text());
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct OpenOptions {
    limits: DocumentLimits,
}

impl OpenOptions {
    /// Create a new builder configured with [`DocumentLimits::default`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the resource limits on this builder.
    pub fn with_limits(mut self, limits: DocumentLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Inspect the resource limits configured on this builder.
    pub fn limits(&self) -> &DocumentLimits {
        &self.limits
    }

    /// Set [`DocumentLimits::max_decompressed_bytes`].
    pub fn with_max_decompressed_bytes(mut self, bytes: u64) -> Self {
        self.limits.max_decompressed_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_part_bytes`].
    pub fn with_max_part_bytes(mut self, bytes: u64) -> Self {
        self.limits.max_part_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_archive_entries`].
    pub fn with_max_archive_entries(mut self, entries: usize) -> Self {
        self.limits.max_archive_entries = entries;
        self
    }

    /// Set [`DocumentLimits::max_text_bytes`].
    pub fn with_max_text_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_text_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_xml_general_refs`].
    pub fn with_max_xml_general_refs(mut self, refs: usize) -> Self {
        self.limits.max_xml_general_refs = refs;
        self
    }

    /// Set [`DocumentLimits::skip_image_bytes`].
    pub fn with_skip_image_bytes(mut self, skip: bool) -> Self {
        self.limits.skip_image_bytes = skip;
        self
    }

    /// Set [`DocumentLimits::max_total_media_bytes`].
    pub fn with_max_total_media_bytes(mut self, bytes: u64) -> Self {
        self.limits.max_total_media_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_repeated_header_footer_bytes`].
    pub fn with_max_repeated_header_footer_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_repeated_header_footer_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_repeated_picture_bytes`].
    pub fn with_max_repeated_picture_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_repeated_picture_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_repeated_chart_bytes`].
    pub fn with_max_repeated_chart_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_repeated_chart_bytes = bytes;
        self
    }

    /// Open a `.doc`, `.docx`, or `.rtf` document using the configured limits.
    ///
    /// # Errors
    ///
    /// Returns the same format and resource-limit errors as
    /// [`Document::open_with_limits`].
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> rwml::Result<()> {
    /// let bytes = std::fs::read("report.docx").unwrap();
    /// let doc = rwml::OpenOptions::new()
    ///     .with_skip_image_bytes(true)
    ///     .open(&bytes)?;
    /// println!("{}", doc.text());
    /// # Ok(())
    /// # }
    /// ```
    pub fn open(&self, bytes: &[u8]) -> Result<Document> {
        Document::open_with_limits(bytes, &self.limits)
    }

    /// Extract normalized plain text using the configured limits.
    ///
    /// Returns [`crate::Error::NoText`] when the document opens cleanly but
    /// contains no indexable text, matching [`crate::extract_text`].
    ///
    /// For `.docx` inputs, this entry point may stream plain text without
    /// parsing formatting-only auxiliary parts not used for text extraction
    /// (such as `word/styles.xml`). XML structure and nesting-depth checks on
    /// those skipped formatting-only parts may therefore be omitted, while
    /// archive, decompression, XML entity-reference, text-budget, and body XML
    /// nesting limits are enforced equivalently to [`Self::open`].
    ///
    /// # Errors
    ///
    /// Returns [`crate::Error::NoText`] when no indexable text is present, or
    /// any format/limit error returned by [`Self::open`] (except
    /// structural/nesting errors confined to skipped formatting-only `.docx`
    /// auxiliary parts).
    pub fn extract_text(&self, bytes: &[u8]) -> Result<String> {
        crate::extract_text_with_limits(bytes, &self.limits)
    }
}

/// Caller-configurable resource limits for native PDF rendering.
///
/// Enforced by `*_with_options` rendering entry points (`max_table_depth` before
/// layout, `max_pages` during pagination, and `max_pdf_bytes` on the emitted PDF
/// buffer). Available with the `render` feature.
#[cfg(feature = "render")]
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderLimits {
    /// Maximum number of PDF pages emitted for one render call
    /// (default: [`DEFAULT_MAX_RENDER_PAGES`]).
    pub max_pages: usize,
    /// Maximum emitted PDF byte length (default: [`DEFAULT_MAX_PDF_BYTES`]).
    pub max_pdf_bytes: usize,
    /// Maximum nested-table depth accepted by the renderer, capped at the
    /// crate's hard nesting floor (default: [`DEFAULT_MAX_RENDER_TABLE_DEPTH`]).
    pub max_table_depth: usize,
}

#[cfg(feature = "render")]
impl Default for RenderLimits {
    fn default() -> Self {
        Self {
            max_pages: DEFAULT_MAX_RENDER_PAGES,
            max_pdf_bytes: DEFAULT_MAX_PDF_BYTES,
            max_table_depth: DEFAULT_MAX_RENDER_TABLE_DEPTH,
        }
    }
}

#[cfg(feature = "render")]
impl RenderLimits {
    /// Create a new render limit configuration with crate defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Unbounded page and PDF-byte limits used by legacy `to_pdf*` / `render_pdf*`
    /// entry points to preserve v0.1.8 compatibility.
    pub(crate) fn unbounded() -> Self {
        Self {
            max_pages: usize::MAX,
            max_pdf_bytes: usize::MAX,
            max_table_depth: DEFAULT_MAX_RENDER_TABLE_DEPTH,
        }
    }

    /// Set [`Self::max_pages`].
    pub fn with_max_pages(mut self, pages: usize) -> Self {
        self.max_pages = pages;
        self
    }

    /// Set [`Self::max_pdf_bytes`].
    pub fn with_max_pdf_bytes(mut self, bytes: usize) -> Self {
        self.max_pdf_bytes = bytes;
        self
    }

    /// Set [`Self::max_table_depth`].
    pub fn with_max_table_depth(mut self, depth: usize) -> Self {
        self.max_table_depth = depth;
        self
    }
}

/// Options for rendering a document or [`crate::DocModel`] to PDF.
///
/// Available with the `render` feature.
#[cfg(feature = "render")]
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct RenderOptions {
    limits: RenderLimits,
    fonts: Vec<Vec<u8>>,
    strict_fonts: bool,
}

#[cfg(feature = "render")]
impl std::fmt::Debug for RenderOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let font_byte_lengths: Vec<usize> = self.fonts.iter().map(Vec::len).collect();
        f.debug_struct("RenderOptions")
            .field("limits", &self.limits)
            .field("font_count", &self.fonts.len())
            .field("font_byte_lengths", &font_byte_lengths)
            .field("strict_fonts", &self.strict_fonts)
            .finish()
    }
}

#[cfg(feature = "render")]
impl RenderOptions {
    /// Create render options with default limits and system font fallback.
    pub fn new() -> Self {
        Self::default()
    }

    /// Inspect the resource limits configured on these options.
    pub fn limits(&self) -> &RenderLimits {
        &self.limits
    }

    /// Inspect the caller-supplied font blobs registered on these options.
    pub fn fonts(&self) -> &[Vec<u8>] {
        &self.fonts
    }

    /// Return whether system font fallback is disabled.
    pub fn strict_fonts(&self) -> bool {
        self.strict_fonts
    }

    /// Replace the resource limits on these options.
    pub fn with_limits(mut self, limits: RenderLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Append one caller-supplied font blob.
    pub fn with_font(mut self, font: Vec<u8>) -> Self {
        self.fonts.push(font);
        self
    }

    /// Replace the caller-supplied font blobs registered before system fallback
    /// (or exclusively when [`Self::strict_fonts`] is `true`).
    pub fn with_fonts(mut self, fonts: impl IntoIterator<Item = Vec<u8>>) -> Self {
        self.fonts = fonts.into_iter().collect();
        self
    }

    /// Disable or enable system font fallback.
    pub fn with_strict_fonts(mut self, strict: bool) -> Self {
        self.strict_fonts = strict;
        self
    }

    /// Set [`RenderLimits::max_pages`].
    pub fn with_max_pages(mut self, pages: usize) -> Self {
        self.limits.max_pages = pages;
        self
    }

    /// Set [`RenderLimits::max_pdf_bytes`].
    pub fn with_max_pdf_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_pdf_bytes = bytes;
        self
    }

    /// Set [`RenderLimits::max_table_depth`].
    pub fn with_max_table_depth(mut self, depth: usize) -> Self {
        self.limits.max_table_depth = depth;
        self
    }
}

/// Pre-parse guard on `&` entity/character references in one XML part.
#[cfg(feature = "docx")]
pub(crate) fn check_xml_general_refs(xml: &[u8], limit: usize) -> std::result::Result<(), String> {
    // Each XML entity/character reference requires at least one `&` byte, so a
    // payload whose byte length is within `limit` can never exceed `limit`.
    if xml.len() <= limit {
        return Ok(());
    }
    let mut count = 0usize;
    for chunk in xml.chunks(4096) {
        let mut n = 0usize;
        // Accumulate into `u8` over 240-byte sub-chunks (< 256, divisible by 16)
        // so LLVM auto-vectorizes byte comparisons (`pcmpeqb` + `psubb`).
        for sub in chunk.chunks(240) {
            let mut sub_count: u8 = 0;
            for &byte in sub {
                sub_count = sub_count.wrapping_add(u8::from(byte == b'&'));
            }
            n += usize::from(sub_count);
        }
        count = count.saturating_add(n);
        if count > limit {
            return Err(format!(
                "XML entity/character references exceed limit ({limit})"
            ));
        }
    }
    Ok(())
}

/// Auxiliary raw UTF-8 byte ceiling matching legacy `.doc` decoding
/// (`4 * max_text_bytes + 64 KiB`), bounding whitespace-only expansions before
/// `text::finalize` collapses them.
pub(crate) fn raw_text_ceiling(max_text_bytes: usize) -> usize {
    max_text_bytes.saturating_mul(4).saturating_add(64 << 10)
}

/// Incremental UTF-8 text budget shared while parsing `.docx` stories and
/// `.rtf` streams.
///
/// Tracks both a strict lower bound on finalized visible (non-whitespace) text
/// and an auxiliary raw-byte ceiling ([`raw_text_ceiling`]) so hostile
/// expansions (including repeated large or whitespace-only runs) abort during
/// parsing before allocating unbounded memory. Callers still check the exact
/// finalized total across the opened document.
#[derive(Debug)]
pub(crate) struct TextBudget {
    max_bytes: usize,
    raw_ceiling: usize,
    used_non_ws: Cell<usize>,
    used_raw: Cell<usize>,
    exceeded: Cell<bool>,
}

impl TextBudget {
    pub(crate) fn new(max_bytes: usize) -> Self {
        Self {
            max_bytes,
            raw_ceiling: raw_text_ceiling(max_bytes),
            used_non_ws: Cell::new(0),
            used_raw: Cell::new(0),
            exceeded: Cell::new(false),
        }
    }

    pub(crate) fn max_bytes(&self) -> usize {
        self.max_bytes
    }

    #[cfg(feature = "docx")]
    pub(crate) fn remaining_bytes(&self) -> usize {
        self.max_bytes.saturating_sub(self.used_non_ws.get())
    }

    pub(crate) fn charge_str(&self, text: &str) -> bool {
        if self.exceeded.get() {
            return false;
        }
        let next_non_ws = self
            .used_non_ws
            .get()
            .saturating_add(count_non_ws_bytes(text));
        let next_raw = self.used_raw.get().saturating_add(text.len());
        self.used_non_ws.set(next_non_ws);
        self.used_raw.set(next_raw);
        if next_non_ws > self.max_bytes || next_raw > self.raw_ceiling {
            self.exceeded.set(true);
            false
        } else {
            true
        }
    }

    /// Charge auxiliary structural/whitespace raw bytes against `raw_ceiling`
    /// without counting against visible non-whitespace text (`used_non_ws`).
    ///
    /// Prevents repeated empty paragraphs, page breaks, or empty table cells
    /// from bypassing `max_text_bytes` and allocating unbounded block trees.
    pub(crate) fn charge_raw_bytes(&self, bytes: usize) -> bool {
        if self.exceeded.get() {
            return false;
        }
        let next_raw = self.used_raw.get().saturating_add(bytes);
        self.used_raw.set(next_raw);
        if next_raw > self.raw_ceiling {
            self.exceeded.set(true);
            false
        } else {
            true
        }
    }

    #[cfg(feature = "docx")]
    pub(crate) fn is_exceeded(&self) -> bool {
        self.exceeded.get()
    }

    #[cfg(feature = "docx")]
    pub(crate) fn ensure_within_limit(&self) -> Result<()> {
        if self.exceeded.get() {
            Err(crate::Error::Docx(format!(
                "extracted text exceeds limit ({} bytes)",
                self.max_bytes
            )))
        } else {
            Ok(())
        }
    }

    pub(crate) fn ensure_within_rtf_limit(&self) -> Result<()> {
        if self.exceeded.get() {
            Err(crate::Error::Rtf(format!(
                "extracted text exceeds limit ({} bytes)",
                self.max_bytes
            )))
        } else {
            Ok(())
        }
    }
}

/// Count UTF-8 bytes of visible (non-whitespace, non-control) characters in `s`.
pub(crate) fn count_non_ws_bytes(s: &str) -> usize {
    let mut total = 0usize;
    for ch in s.chars() {
        if !ch.is_whitespace() && !ch.is_control() {
            total = total.saturating_add(ch.len_utf8());
        }
    }
    total
}

/// Cumulative decompression budget shared across reads of one `.docx` archive.
#[cfg(feature = "docx")]
#[derive(Debug, Clone, Copy)]
pub(crate) struct DecompressionBudget {
    max_part: u64,
    max_total: u64,
    used: u64,
    exceeded: bool,
}

#[cfg(feature = "docx")]
impl DecompressionBudget {
    pub(crate) fn new(max_part: u64, max_total: u64) -> Self {
        Self {
            max_part,
            max_total,
            used: 0,
            exceeded: false,
        }
    }

    pub(crate) fn max_part(&self) -> u64 {
        self.max_part
    }

    pub(crate) fn remaining(&self) -> u64 {
        self.max_total.saturating_sub(self.used)
    }

    pub(crate) fn take_limit(&self) -> u64 {
        self.max_part.min(self.remaining()).saturating_add(1)
    }

    pub(crate) fn check_declared_total(&mut self, declared: u64) -> bool {
        if self.used.saturating_add(declared) > self.max_total {
            self.exceeded = true;
            false
        } else {
            true
        }
    }

    pub(crate) fn charge(&mut self, bytes: u64) -> bool {
        let next = self.used.saturating_add(bytes);
        if next > self.max_total {
            self.used = self.max_total;
            self.exceeded = true;
            false
        } else {
            self.used = next;
            true
        }
    }

    pub(crate) fn is_exceeded(&self) -> bool {
        self.exceeded
    }

    pub(crate) fn ensure_within_limit(&self) -> Result<()> {
        if self.exceeded {
            Err(crate::Error::Docx(format!(
                "decompressed package bytes exceed limit ({} bytes)",
                self.max_total
            )))
        } else {
            Ok(())
        }
    }
}

#[cfg(all(test, feature = "docx"))]
mod tests {
    use super::*;

    #[test]
    fn check_xml_general_refs_exact_chunk_boundaries() {
        let mut buf = vec![b'a'; 10_000];
        // Place `&` right around the 4096-byte chunk boundary and at the end.
        for pos in [0, 4095, 4096, 8191, 8192, 9999] {
            buf[pos] = b'&';
        }
        assert!(check_xml_general_refs(&buf, 6).is_ok());
        assert!(check_xml_general_refs(&buf, 5).is_err());
        assert!(check_xml_general_refs(&buf, 0).is_err());
        assert!(check_xml_general_refs(b"no refs here", 0).is_ok());
    }

    #[test]
    fn check_xml_general_refs_len_short_circuit_and_u8_subchunk_boundaries() {
        // Exact `xml.len() == limit` short-circuit (even all `&` bytes cannot exceed `limit`).
        let all_amps_8 = [b'&'; 8];
        assert!(check_xml_general_refs(&all_amps_8, 8).is_ok());
        assert!(check_xml_general_refs(&all_amps_8, 7).is_err());

        // `xml.len() == limit + 1`: `limit` ampersands allowed, `limit + 1` rejected.
        let mut nine = [b'&'; 9];
        assert!(check_xml_general_refs(&nine, 8).is_err());
        nine[8] = b'x';
        assert!(check_xml_general_refs(&nine, 8).is_ok());

        // 240-byte and 255-byte sub-chunk boundaries (ensuring u8 lane accumulator never overflows).
        for size in [239usize, 240, 241, 255, 256, 480, 512, 4096, 4097] {
            let all_amps = vec![b'&'; size];
            assert!(check_xml_general_refs(&all_amps, size).is_ok());
            assert!(check_xml_general_refs(&all_amps, size - 1).is_err());
        }
    }
}
