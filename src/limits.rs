//! Unified resource limits and open/render configuration for multi-document hosts.
//!
//! [`Document::open`](crate::Document::open) applies the crate defaults from
//! [`DocumentLimits::default`]. Callers that process untrusted documents or many
//! documents concurrently can tighten individual budgets — or skip loading raw
//! picture payloads via [`DocumentLimits::skip_image_bytes`] — using
//! [`DocumentLimits`] and [`OpenOptions`].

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
pub const DEFAULT_MAX_XML_GENERAL_REFS: usize = 1 << 20;

/// Default cumulative raw picture byte budget loaded from a document, each unique
/// media part counted once (256 MiB).
pub const DEFAULT_MAX_TOTAL_MEDIA_BYTES: u64 = 256 << 20;

/// Default cumulative repeated header/footer copy budget across sections (128 MiB).
pub const DEFAULT_MAX_REPEATED_HEADER_FOOTER_BYTES: usize = 128 << 20;

/// Default cumulative repeated picture copy budget across references (512 MiB).
pub const DEFAULT_MAX_REPEATED_PICTURE_BYTES: usize = 512 << 20;

/// Default cumulative repeated chart data copy budget across references (128 MiB).
pub const DEFAULT_MAX_REPEATED_CHART_BYTES: usize = 128 << 20;

/// Default maximum UTF-8 byte length for bounded Markdown and HTML exports (256 MiB).
pub const DEFAULT_EXPORT_MAX_BYTES: usize = 256 << 20;

/// Default maximum PDF page count emitted by [`RenderOptions`] (10,000 pages).
#[cfg(feature = "render")]
pub const DEFAULT_MAX_RENDER_PAGES: usize = 10_000;

/// Default maximum PDF output size in bytes emitted by [`RenderOptions`] (256 MiB).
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
/// [`OpenOptions::limits`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DocumentLimits {
    /// Cumulative decompressed byte budget across OPC/ZIP entries read while
    /// opening a `.docx` package (default: [`DEFAULT_MAX_DECOMPRESSED_BYTES`]).
    pub max_decompressed_bytes: u64,
    /// Per-part decompressed byte limit for individual `.docx` entries
    /// (default: [`DEFAULT_MAX_PART_BYTES`]).
    pub max_part_bytes: u64,
    /// Maximum number of ZIP entries accepted in a `.docx` package
    /// (default: [`DEFAULT_MAX_ARCHIVE_ENTRIES`]).
    pub max_archive_entries: usize,
    /// Cumulative extracted UTF-8 text byte limit across the opened document
    /// (default: [`DEFAULT_MAX_TEXT_BYTES`]).
    pub max_text_bytes: usize,
    /// Pre-parse cap on `&` entity/character references per XML part
    /// (default: [`DEFAULT_MAX_XML_GENERAL_REFS`]).
    pub max_xml_general_refs: usize,
    /// Skip loading raw picture bytes into memory when `true` (default: `false`).
    ///
    /// Text, paragraph/table structure, and image placeholders remain available
    /// without decompressing or retaining raw raster payloads. For `.docx`
    /// packages this also skips retaining media parts in the editing package,
    /// making package-preserving edits read-only.
    pub skip_image_bytes: bool,
    /// Cumulative raw picture byte budget loaded from a document, each unique
    /// media part counted once (default: [`DEFAULT_MAX_TOTAL_MEDIA_BYTES`]).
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
///     .max_decompressed_bytes(64 << 20)
///     .max_text_bytes(16 << 20)
///     .skip_image_bytes(true)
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
    pub fn limits(mut self, limits: DocumentLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Inspect the resource limits configured on this builder.
    pub fn document_limits(&self) -> &DocumentLimits {
        &self.limits
    }

    /// Set [`DocumentLimits::max_decompressed_bytes`].
    pub fn max_decompressed_bytes(mut self, bytes: u64) -> Self {
        self.limits.max_decompressed_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_part_bytes`].
    pub fn max_part_bytes(mut self, bytes: u64) -> Self {
        self.limits.max_part_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_archive_entries`].
    pub fn max_archive_entries(mut self, entries: usize) -> Self {
        self.limits.max_archive_entries = entries;
        self
    }

    /// Set [`DocumentLimits::max_text_bytes`].
    pub fn max_text_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_text_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_xml_general_refs`].
    pub fn max_xml_general_refs(mut self, refs: usize) -> Self {
        self.limits.max_xml_general_refs = refs;
        self
    }

    /// Set [`DocumentLimits::skip_image_bytes`].
    pub fn skip_image_bytes(mut self, skip: bool) -> Self {
        self.limits.skip_image_bytes = skip;
        self
    }

    /// Set [`DocumentLimits::max_total_media_bytes`].
    pub fn max_total_media_bytes(mut self, bytes: u64) -> Self {
        self.limits.max_total_media_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_repeated_header_footer_bytes`].
    pub fn max_repeated_header_footer_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_repeated_header_footer_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_repeated_picture_bytes`].
    pub fn max_repeated_picture_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_repeated_picture_bytes = bytes;
        self
    }

    /// Set [`DocumentLimits::max_repeated_chart_bytes`].
    pub fn max_repeated_chart_bytes(mut self, bytes: usize) -> Self {
        self.limits.max_repeated_chart_bytes = bytes;
        self
    }

    /// Open a `.doc` or `.docx` document using the configured limits.
    pub fn open(&self, bytes: &[u8]) -> Result<Document> {
        Document::open_with_limits(bytes, &self.limits)
    }

    /// Extract normalized plain text using the configured limits.
    ///
    /// Returns [`crate::Error::NoText`] when the document opens cleanly but
    /// contains no indexable text, matching [`crate::extract_text`].
    pub fn extract_text(&self, bytes: &[u8]) -> Result<String> {
        let doc = self.open(bytes)?;
        let text = doc.text();
        if crate::text::has_indexable(&text) {
            Ok(text)
        } else {
            Err(crate::Error::NoText)
        }
    }
}

/// Caller-configurable resource limits for native PDF rendering.
///
/// Available with the `render` feature.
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
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct RenderOptions {
    /// Resource limits enforced during layout and PDF emission.
    pub limits: RenderLimits,
    /// Additional font blobs registered before system fallback (or exclusively
    /// when [`Self::strict_fonts`] is `true`).
    pub fonts: Vec<Vec<u8>>,
    /// Disable system font fallback and require every rendered glyph to be
    /// covered by [`Self::fonts`].
    pub strict_fonts: bool,
}

#[cfg(feature = "render")]
impl RenderOptions {
    /// Create render options with default limits and system font fallback.
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace [`Self::limits`].
    pub fn with_limits(mut self, limits: RenderLimits) -> Self {
        self.limits = limits;
        self
    }

    /// Set [`Self::fonts`].
    pub fn with_fonts(mut self, fonts: Vec<Vec<u8>>) -> Self {
        self.fonts = fonts;
        self
    }

    /// Set [`Self::strict_fonts`].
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
    let mut remaining = limit;
    for &byte in xml {
        if byte == b'&' {
            if remaining == 0 {
                return Err(format!(
                    "XML entity/character references exceed limit ({limit})"
                ));
            }
            remaining -= 1;
        }
    }
    Ok(())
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
