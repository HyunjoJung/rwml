//! The [`Document`] type: opening, reading, editing and saving Word
//! documents, plus the legacy `.doc` state behind it.

use crate::fib::Fib;
#[cfg(feature = "render")]
use crate::render;
use crate::*;
use crate::{
    annotation, assemble, chpx, clx, export, ffn, list, ole, papx, report, rtf, stsh, text, word6,
};
#[cfg(feature = "docx")]
use crate::{docx, opc, write, xmltree};

mod legacy;
#[cfg(feature = "docx")]
mod story;

#[cfg(feature = "docx")]
pub(crate) use legacy::attach_authored_notes_to_paragraph;
#[cfg(all(test, feature = "docx"))]
pub(crate) use legacy::legacy_doc_block_text;
#[cfg(feature = "docx")]
pub(crate) use legacy::legacy_project_promoted_running_surfaces;
use legacy::*;
#[cfg(all(test, feature = "docx"))]
pub(crate) use story::crc32;
#[cfg(feature = "docx")]
pub(crate) use story::CT_DOCUMENT_MAIN;
#[cfg(feature = "docx")]
use story::*;

/// A parsed Word document — either legacy `.doc` (OLE2/[MS-DOC]) or modern
/// `.docx` (OOXML). [`Document::open`] format-detects from the magic bytes and
/// both backends feed the **same** [`DocModel`] and exporters, so `text()`,
/// `to_markdown()`, `to_html()`, and `images()` behave identically regardless of
/// which Word format the bytes are in.
pub struct Document {
    pub(crate) backend: Backend,
    #[cfg(feature = "docx")]
    edit_session_active: bool,
}

/// A package-level transaction over an editable `.docx` [`Document`].
///
/// Existing `Document` edit methods are available through this guard via
/// `DerefMut`. Call [`EditSession::commit`] to retain all staged mutations and
/// rebuild the document's read views from the committed package.
/// Calling [`EditSession::rollback`], dropping the guard, or unwinding through
/// its scope restores the complete package snapshot from session creation,
/// including any touched-part state that existed before the session.
///
/// An individual edit error does not poison the session because every existing
/// edit method is independently transactional. A caller may handle that error
/// and continue, but a session that is not explicitly committed still rolls
/// back. External side effects, such as bytes already returned by
/// [`Document::save`] and written elsewhere by the caller, are outside this
/// in-memory transaction.
#[cfg(feature = "docx")]
#[must_use = "an edit session rolls back unless commit() is called"]
pub struct EditSession<'a> {
    pub(crate) document: &'a mut Document,
    original_package: Option<opc::Package>,
}

#[cfg(feature = "docx")]
impl std::fmt::Debug for EditSession<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EditSession")
            .field("pending", &self.original_package.is_some())
            .finish_non_exhaustive()
    }
}

#[cfg(feature = "docx")]
impl std::ops::Deref for EditSession<'_> {
    type Target = Document;

    fn deref(&self) -> &Self::Target {
        self.document
    }
}

#[cfg(feature = "docx")]
impl std::ops::DerefMut for EditSession<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.document
    }
}

#[cfg(feature = "docx")]
impl EditSession<'_> {
    /// Validate and retain every mutation staged through this session, then
    /// rebuild the document's model, text, metadata, and side-table read views.
    ///
    /// If final package validation or read-view refresh fails, the session is
    /// dropped and the original package is restored before the error is returned.
    pub fn commit(mut self) -> Result<()> {
        self.document.refresh_read_view_impl()?;
        self.original_package = None;
        Ok(())
    }

    /// Restore the package snapshot captured when this session was created.
    pub fn rollback(mut self) {
        self.restore();
    }

    fn restore(&mut self) {
        let Some(package) = self.original_package.take() else {
            return;
        };
        if let Backend::Docx(state) = &mut self.document.backend {
            state.package = package;
        }
    }
}

#[cfg(feature = "docx")]
impl Drop for EditSession<'_> {
    fn drop(&mut self) {
        self.restore();
        self.document.edit_session_active = false;
    }
}

/// Editable `.docx` core document properties supported by
/// [`Document::set_core_property`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CoreProperty {
    /// Dublin Core `dc:title`.
    Title,
    /// Dublin Core `dc:subject`.
    Subject,
    /// Dublin Core `dc:creator`.
    Creator,
    /// Dublin Core `dc:description`.
    Description,
    /// Core-properties `cp:keywords`.
    Keywords,
    /// Core-properties `cp:lastModifiedBy`.
    LastModifiedBy,
    /// Core-properties `cp:category`.
    Category,
    /// Core-properties `cp:contentStatus`.
    ContentStatus,
    /// Dublin Core Terms `dcterms:created`.
    Created,
    /// Dublin Core Terms `dcterms:modified`.
    Modified,
    /// Core-properties `cp:lastPrinted`.
    LastPrinted,
    /// Core-properties `cp:revision`.
    Revision,
    /// Core-properties `cp:version`.
    Version,
}

/// Kind of one conservative atomic direct `.docx` body block exposed by
/// [`Document::body_blocks`].
#[cfg(feature = "docx")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum BodyBlockKind {
    /// A direct WordprocessingML paragraph (`w:p`).
    Paragraph,
    /// A direct WordprocessingML table (`w:tbl`).
    Table,
    /// A direct block-level content control subtree (`w:sdt`).
    ContentControl,
}

/// Index and kind of one atomic direct `.docx` body block.
///
/// These descriptors intentionally are not persistent source handles. Indices
/// address the current retained package tree and should be enumerated again after
/// a structural edit or save/reopen cycle.
#[cfg(feature = "docx")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub struct BodyBlockInfo {
    /// Zero-based index used by [`Document::remove_body_block`] and
    /// [`Document::move_body_block`], and the position before which
    /// [`Document::insert_body_paragraph`] inserts.
    pub index: usize,
    /// Direct body element kind.
    pub kind: BodyBlockKind,
}

/// Core document properties extracted from `docProps/core.xml` or generated
/// document setup metadata.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoreProperties {
    /// Dublin Core `dc:title`.
    pub title: Option<String>,
    /// Dublin Core `dc:subject`.
    pub subject: Option<String>,
    /// Dublin Core `dc:creator`.
    pub creator: Option<String>,
    /// Dublin Core `dc:description`.
    pub description: Option<String>,
    /// Core-properties `cp:keywords`.
    pub keywords: Option<String>,
    /// Core-properties `cp:category`.
    pub category: Option<String>,
    /// Core-properties `cp:contentStatus`.
    pub content_status: Option<String>,
    /// Core-properties `cp:lastModifiedBy`.
    pub last_modified_by: Option<String>,
    /// Dublin Core Terms `dcterms:created`, typically an ISO-8601 timestamp.
    pub created: Option<String>,
    /// Dublin Core Terms `dcterms:modified`, typically an ISO-8601 timestamp.
    pub modified: Option<String>,
    /// Core-properties `cp:lastPrinted`, typically an ISO-8601 timestamp.
    pub last_printed: Option<String>,
    /// Core-properties `cp:revision`.
    pub revision: Option<String>,
    /// Core-properties `cp:version`.
    pub version: Option<String>,
}

impl CoreProperties {
    fn from_doc_setup(setup: &DocSetup) -> Self {
        CoreProperties {
            title: setup.title.clone(),
            subject: setup.subject.clone(),
            creator: setup.creator.clone(),
            description: setup.description.clone(),
            keywords: setup.keywords.clone(),
            category: setup.category.clone(),
            content_status: setup.content_status.clone(),
            last_modified_by: setup.last_modified_by.clone(),
            created: setup.created.clone(),
            modified: setup.modified.clone(),
            last_printed: setup.last_printed.clone(),
            revision: setup.revision.clone(),
            version: setup.version.clone(),
        }
    }
}

#[cfg(feature = "docx")]
impl CoreProperty {
    fn ns(self) -> &'static [u8] {
        match self {
            CoreProperty::Title
            | CoreProperty::Subject
            | CoreProperty::Creator
            | CoreProperty::Description => DC_NS,
            CoreProperty::Keywords
            | CoreProperty::LastModifiedBy
            | CoreProperty::Category
            | CoreProperty::ContentStatus
            | CoreProperty::LastPrinted
            | CoreProperty::Revision
            | CoreProperty::Version => CORE_PROPERTIES_NS,
            CoreProperty::Created | CoreProperty::Modified => DCTERMS_NS,
        }
    }

    fn local(self) -> &'static [u8] {
        match self {
            CoreProperty::Title => b"title",
            CoreProperty::Subject => b"subject",
            CoreProperty::Creator => b"creator",
            CoreProperty::Description => b"description",
            CoreProperty::Keywords => b"keywords",
            CoreProperty::LastModifiedBy => b"lastModifiedBy",
            CoreProperty::Category => b"category",
            CoreProperty::ContentStatus => b"contentStatus",
            CoreProperty::Created => b"created",
            CoreProperty::Modified => b"modified",
            CoreProperty::LastPrinted => b"lastPrinted",
            CoreProperty::Revision => b"revision",
            CoreProperty::Version => b"version",
        }
    }

    fn qname(self) -> &'static str {
        match self {
            CoreProperty::Title => "dc:title",
            CoreProperty::Subject => "dc:subject",
            CoreProperty::Creator => "dc:creator",
            CoreProperty::Description => "dc:description",
            CoreProperty::Keywords => "cp:keywords",
            CoreProperty::LastModifiedBy => "cp:lastModifiedBy",
            CoreProperty::Category => "cp:category",
            CoreProperty::ContentStatus => "cp:contentStatus",
            CoreProperty::Created => "dcterms:created",
            CoreProperty::Modified => "dcterms:modified",
            CoreProperty::LastPrinted => "cp:lastPrinted",
            CoreProperty::Revision => "cp:revision",
            CoreProperty::Version => "cp:version",
        }
    }

    fn fallback_attrs(self) -> &'static [(&'static str, &'static str)] {
        match self {
            CoreProperty::Created | CoreProperty::Modified => DCTERMS_W3CDTF_ATTRS,
            _ => &[],
        }
    }
}

/// The format-specific state behind a [`Document`]. Boxed so the enum isn't
/// dominated by the larger `.doc` variant.
pub(crate) enum Backend {
    Doc(Box<DocState>),
    Word6(Box<word6::Word6State>),
    #[cfg(feature = "docx")]
    Docx(Box<docx::DocxState>),
    Rtf(Box<rtf::RtfState>),
}

/// Legacy `.doc` state: decoded text plus the FIB and retained structures for
/// the lazy rich-model build.
pub(crate) struct DocState {
    /// Full render with reconstructed list autonumbers (used by `text()`).
    labeled: String,
    fib: Fib,
    // Retained for the lazy rich-model build ([`Document::model`]); none of this
    // is touched by the fast `text()` path.
    word: Vec<u8>,
    table: Vec<u8>,
    pieces: Vec<clx::Piece>,
    pub(crate) papx: papx::PapxTable,
    chpx: chpx::ChpxTable,
    prm1_patches: Vec<Option<chpx::PcdPrm1Patch>>,
    stylesheet: stsh::StyleSheet,
    lists: list::Lists,
    /// Font-name table (`SttbfFfn`), for resolving CHPX font indices to names.
    fonts: Vec<ffn::Font>,
    /// Legacy comment owner names from `GrpXstAtnOwners`.
    annotation_owners: Vec<String>,
    /// Legacy comment metadata from `PlcfandRef` ATRD records.
    annotation_metadata: Vec<annotation::LegacyDocCommentMetadata>,
    /// The `Data` stream bytes (inline pictures and field operands), empty if absent.
    data: Vec<u8>,
    enc: &'static encoding_rs::Encoding,
    /// Result of [`report::unmapped_symbol_characters`], kept because the model it
    /// comes from is expensive to build.
    unmapped_symbols: std::sync::OnceLock<usize>,
    /// [`assemble::LegacyBuildOutput::omitted_header_sections`], kept for the same reason.
    omitted_header_sections: std::sync::OnceLock<usize>,
    /// [`assemble::LegacyBuildOutput::omitted_pictures`], kept for the same reason.
    omitted_pictures: std::sync::OnceLock<usize>,
    /// The first stream of the file that cannot be read in full.
    damaged_stream: Option<String>,
    /// Resource limits this document was opened with, used during lazy model assembly.
    limits: DocumentLimits,
}

fn doc_model_from_doc_state(state: &DocState) -> DocModel {
    let assemble::LegacyBuildOutput {
        model,
        promoted_running_block_ranges: _promoted_running_block_ranges,
        pagination_hints: _pagination_hints,
        line_spacing_hints: _line_spacing_hints,
        #[cfg(any(feature = "docx", feature = "render"))]
            tab_stops: _tab_stops,
        #[cfg(feature = "render")]
            render_tab_stops: _render_tab_stops,
        #[cfg(feature = "docx")]
            note_reference_anchors: _note_reference_anchors,
        column_break_offsets: _column_break_offsets,
        #[cfg(feature = "docx")]
            table_cell_column_break_offsets: _table_cell_column_break_offsets,
        section_column_gap_pt: _section_column_gap_pt,
        final_section_column_gap_pt: _final_section_column_gap_pt,
        section_column_layouts: _section_column_layouts,
        final_section_column_layout: _final_section_column_layout,
        section_column_separators: _section_column_separators,
        final_section_column_separator: _final_section_column_separator,
        section_column_rtl: _section_column_rtl,
        final_section_column_rtl: _final_section_column_rtl,
        table_row_pagination: _table_row_pagination,
        table_cell_pagination: _table_cell_pagination,
        table_cell_line_spacing: _table_cell_line_spacing,
        #[cfg(any(feature = "docx", feature = "render"))]
            table_cell_tab_stops: _table_cell_tab_stops,
        #[cfg(feature = "render")]
            render_table_cell_tab_stops: _render_table_cell_tab_stops,
        #[cfg(any(feature = "docx", feature = "render"))]
            running_line_spacing_hints: _running_line_spacing_hints,
        #[cfg(any(feature = "docx", feature = "render"))]
            running_pagination_hints: _running_pagination_hints,
        #[cfg(feature = "docx")]
            running_column_break_offsets: _running_column_break_offsets,
        #[cfg(any(feature = "docx", feature = "render"))]
            running_tab_stops: _running_tab_stops,
        #[cfg(any(feature = "docx", feature = "render"))]
            running_table_cell_tab_stops: _running_table_cell_tab_stops,
        #[cfg(feature = "docx")]
            running_surface_parts: _running_surface_parts,
        running_surface_distances: _running_surface_distances,
        omitted_header_sections: _omitted_header_sections,
        omitted_pictures: _omitted_pictures,
    } = legacy_build_output_from_doc_state(state);
    model
}

pub(crate) fn legacy_build_output_from_doc_state(state: &DocState) -> assemble::LegacyBuildOutput {
    let mut numberer = list::Numberer::new(&state.lists);
    let output = assemble::build_model_with_render_hints(
        assemble::BuildInputs {
            word: &state.word,
            table: &state.table,
            pieces: &state.pieces,
            enc: state.enc,
            papx: &state.papx,
            chpx: &state.chpx,
            prm1_patches: &state.prm1_patches,
            stylesheet: &state.stylesheet,
            data: &state.data,
            fonts: &state.fonts,
            fib: &state.fib,
            limits: &state.limits,
        },
        &mut numberer,
    );
    let unmapped = state.unmapped_symbols.get_or_init(|| {
        report::unmapped_symbol_characters_excluding(
            &output.model.blocks,
            &output.promoted_running_block_ranges,
            &output.model.setup,
        )
    });
    debug_assert!(
        *unmapped == 0 || may_have_unmapped_symbols(state),
        "the quick check missed {unmapped} unmapped symbol characters"
    );
    let omitted = output.omitted_header_sections;
    debug_assert!(omitted == 0 || sections_may_share_header(state));
    state.omitted_header_sections.get_or_init(|| omitted);
    let omitted = output.omitted_pictures;
    debug_assert!(omitted == 0 || may_omit_pictures(state));
    state.omitted_pictures.get_or_init(|| omitted);
    output
}

fn sections_may_share_header(state: &DocState) -> bool {
    assemble::sections_may_share_header(&state.word, &state.table, &state.fib)
}

/// Count sections left without a header by the limit on repeated content, building the
/// model only for a document whose sections share one.
fn omitted_header_sections_from_doc_state(state: &DocState) -> usize {
    if let Some(count) = state.omitted_header_sections.get() {
        return *count;
    }
    if sections_may_share_header(state) {
        // Building the model stores the count.
        drop(legacy_build_output_from_doc_state(state));
    }
    *state.omitted_header_sections.get_or_init(|| 0)
}

fn may_omit_pictures(state: &DocState) -> bool {
    sections_may_share_header(state)
        || assemble::may_omit_pictures(
            &state.word,
            &state.pieces,
            state.enc,
            &state.chpx,
            &state.data,
            &state.limits,
        )
}

/// Count places where a picture lacks its bytes because of a limit, building the model
/// only for a document that can have some.
fn omitted_pictures_from_doc_state(state: &DocState) -> usize {
    if let Some(count) = state.omitted_pictures.get() {
        return *count;
    }
    if may_omit_pictures(state) {
        // Building the model stores the count.
        drop(legacy_build_output_from_doc_state(state));
    }
    *state.omitted_pictures.get_or_init(|| 0)
}

fn may_have_unmapped_symbols(state: &DocState) -> bool {
    assemble::may_have_unmapped_symbols(
        &state.word,
        &state.pieces,
        state.enc,
        &state.chpx,
        &state.prm1_patches,
        &state.fonts,
        &state.lists,
    )
}

/// Count symbol-font characters without a Unicode equivalent, building the model
/// only for a document that can have some.
fn unmapped_symbols_from_doc_state(state: &DocState) -> usize {
    if let Some(count) = state.unmapped_symbols.get() {
        return *count;
    }
    if may_have_unmapped_symbols(state) {
        // Building the model stores the count.
        drop(legacy_build_output_from_doc_state(state));
    }
    *state.unmapped_symbols.get_or_init(|| 0)
}

impl Document {
    /// Open and decode a Word document from its raw bytes, detecting the format:
    /// the OLE2/CFB magic (`D0CF11E0`) routes to the legacy `.doc` parser, the
    /// ZIP magic (`PK\x03\x04`) to the `.docx` parser (when the `docx` feature is
    /// enabled), and the RTF header (`{\rtf`) to the core `.rtf` parser (for both
    /// `.rtf` files and `.doc`-named RTF files). None of the above ⇒ [`Error::NotOle2`].
    ///
    /// Uses [`DocumentLimits::default`]. For custom budgets or lightweight
    /// text-only extraction, see [`Document::open_with_limits`] and [`OpenOptions`].
    ///
    /// # Errors
    ///
    /// Returns [`Error::NotOle2`] if the bytes are neither an OLE2 `.doc`, a
    /// ZIP `.docx`, nor an `.rtf` file, [`Error::Encrypted`] for encrypted/obfuscated legacy
    /// `.doc` files, [`Error::UnsupportedVersion`] for unsupported pre-Word-6 versions, or a
    /// format/limit [`Error`] when parsing fails or exceeds default limits.
    ///
    /// # Panics
    ///
    /// Never panics on malformed or hostile input; all parsing and bounds checks
    /// return typed [`Error`] values.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> rwml::Result<()> {
    /// let bytes = std::fs::read("report.docx").unwrap();
    /// let doc = rwml::Document::open(&bytes)?;
    /// println!("{}", doc.text());
    /// # Ok(())
    /// # }
    /// ```
    pub fn open(bytes: &[u8]) -> Result<Self> {
        Self::open_with_limits(bytes, &DocumentLimits::for_default_open())
    }

    /// Open and decode a Word document under caller-configured [`DocumentLimits`].
    ///
    /// Format detection matches [`Document::open`]. Tightening limits such as
    /// [`DocumentLimits::max_decompressed_bytes`], [`DocumentLimits::max_text_bytes`],
    /// or [`DocumentLimits::max_xml_general_refs`] rejects inputs that exceed the
    /// caller's budget with an [`Error`] (checkable with
    /// [`Error::is_limit_exceeded`]). Setting [`DocumentLimits::skip_image_bytes`]
    /// avoids loading raw image payloads into memory while preserving text and
    /// document structure.
    ///
    /// Format applicability:
    /// - For `.docx`, all archive, decompression, XML entity-reference, text,
    ///   media, and repetition limits apply.
    /// - For legacy `.doc` (OLE2/CFB, not ZIP/XML), `max_text_bytes`,
    ///   `skip_image_bytes` (skips image payload extraction; the OLE2 `Data`
    ///   stream is still read when fields are present), and explicitly lowered
    ///   `max_total_media_bytes` apply; `max_decompressed_bytes`,
    ///   `max_part_bytes`, and `max_archive_entries` are ZIP/OPC budgets and do
    ///   not alter OLE2 stream reading.
    ///
    /// # Errors
    ///
    /// Returns the same structural errors as [`Document::open`], plus a
    /// resource-limit [`Error`] (with [`Error::is_limit_exceeded`] equal to
    /// `true`) if the input exceeds `limits`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> rwml::Result<()> {
    /// let bytes = std::fs::read("report.docx").unwrap();
    /// let limits = rwml::DocumentLimits::new().with_skip_image_bytes(true);
    /// let doc = rwml::Document::open_with_limits(&bytes, &limits)?;
    /// println!("{}", doc.text());
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_with_limits(bytes: &[u8], limits: &DocumentLimits) -> Result<Self> {
        if ole::is_ole2(bytes) {
            let mut container = ole::Container::open(bytes)?;
            let word = container.required("WordDocument")?;
            if word6::is_word6_header(&word) {
                return Ok(Document {
                    backend: Backend::Word6(Box::new(word6::Word6State::open_from_container(
                        container, word, limits,
                    )?)),
                    #[cfg(feature = "docx")]
                    edit_session_active: false,
                });
            }
            return Ok(Document {
                backend: Backend::Doc(Box::new(DocState::open_from_container(
                    container, word, limits,
                )?)),
                #[cfg(feature = "docx")]
                edit_session_active: false,
            });
        }
        #[cfg(feature = "docx")]
        if docx::is_zip(bytes) {
            return Ok(Document {
                backend: Backend::Docx(Box::new(docx::open_with_limits(bytes, limits)?)),
                edit_session_active: false,
            });
        }
        #[cfg(not(feature = "docx"))]
        if bytes.starts_with(b"PK\x03\x04") {
            return Err(Error::Docx(
                "`.docx` support not compiled in (enable the `docx` cargo feature)".into(),
            ));
        }
        if rtf::is_rtf(bytes) {
            return Ok(Document {
                backend: Backend::Rtf(Box::new(rtf::open_with_limits(bytes, limits)?)),
                #[cfg(feature = "docx")]
                edit_session_active: false,
            });
        }
        Err(Error::NotOle2)
    }

    /// Open and decode a Word document using an [`OpenOptions`] builder.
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
    /// let options = rwml::OpenOptions::new().with_max_text_bytes(16 << 20);
    /// let doc = rwml::Document::open_with_options(&bytes, &options)?;
    /// println!("{}", doc.text());
    /// # Ok(())
    /// # }
    /// ```
    pub fn open_with_options(bytes: &[u8], options: &OpenOptions) -> Result<Self> {
        Self::open_with_limits(bytes, options.limits())
    }

    /// Create a new, empty `.docx`-backed document from the bundled blank template
    /// (one empty paragraph, default page setup) — mirroring how python-docx's
    /// `Document()` opens its `default.docx`. The returned document carries a full,
    /// valid OPC package, so [`Document::save`] produces an Office-openable file.
    ///
    /// Use [`Document::try_new`] for a fallible variant that surfaces any template-open
    /// error explicitly. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn new() -> Self {
        Document {
            backend: Backend::Docx(Box::new(docx::blank())),
            edit_session_active: false,
        }
    }

    /// Fallible [`Document::new`]: returns an error instead of panicking if the
    /// bundled blank template can't be opened. Available with the default `docx`
    /// feature.
    #[cfg(feature = "docx")]
    pub fn try_new() -> Result<Self> {
        Ok(Document {
            backend: Backend::Docx(Box::new(docx::try_blank()?)),
            edit_session_active: false,
        })
    }

    /// Build the rich document model — paragraphs, character runs (bold/italic/
    /// …), structured tables, lists, and fields. For `.doc` this is built lazily
    /// (the flat [`Document::text`] path never pays for it); for `.docx` the model
    /// is built eagerly at open and cloned here.
    ///
    /// **Stale after an in-place edit.** This (and everything derived from it —
    /// [`Document::to_markdown`], [`Document::to_html`], [`Document::images`],
    /// [`Document::to_docx`], `Document::to_pdf`) reflects the current parsed read view.
    /// Preservation edits ([`Document::replace_body_text`], [`Document::set_field_result`],
    /// [`Document::fill_content_control_by_tag`], [`Document::fill_content_controls_by_tag`],
    /// [`Document::fill_template_fields`],
    /// [`Document::accept_all_revisions`], [`Document::reject_all_revisions`],
    /// [`Document::insert_body_paragraph`], [`Document::remove_body_block`],
    /// [`Document::move_body_block`],
    /// [`Document::set_hyperlink_target`], [`Document::add_image_png`],
    /// [`Document::replace_image_png`]) mutate the package
    /// directly, not this model, so they are not visible here until
    /// [`Document::refresh_read_view`] runs or you [`Document::save`] and
    /// re-[`Document::open`] the result. [`EditSession::commit`] refreshes the read
    /// view automatically.
    pub fn model(&self) -> DocModel {
        match &self.backend {
            Backend::Doc(d) => doc_model_from_doc_state(d),
            Backend::Word6(w) => w.model().clone(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => {
                // The stored model is body-only; re-append footnote/endnote blocks for
                // the read/render view (they are kept separate because their parts are
                // preserved verbatim on save, never inlined into document.xml).
                let mut m = d.model.clone();
                m.blocks.extend(d.notes.iter().cloned());
                m
            }
            Backend::Rtf(r) => r.model.clone(),
        }
    }

    /// Render the document as GitHub-Flavored **Markdown** (headings, bold/italic,
    /// lists, hyperlinks, and tables).
    pub fn to_markdown(&self) -> String {
        export::markdown::render(&self.model())
    }

    /// Render the document as GitHub-Flavored **Markdown**, failing before
    /// returning partial output if the UTF-8 result would exceed `max_bytes`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Render`] (with [`Error::is_export_output_limit_exceeded`]
    /// and [`Error::is_limit_exceeded`] both `true`) when the Markdown output
    /// would exceed `max_bytes`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> rwml::Result<()> {
    /// let bytes = std::fs::read("report.docx").unwrap();
    /// let doc = rwml::Document::open(&bytes)?;
    /// let md = doc.to_markdown_with_max_bytes(rwml::DEFAULT_MAX_EXPORT_BYTES)?;
    /// println!("{md}");
    /// # Ok(())
    /// # }
    /// ```
    pub fn to_markdown_with_max_bytes(&self, max_bytes: usize) -> Result<String> {
        export::markdown::render_with_max_bytes(&self.model(), max_bytes)
    }

    /// Render the document as semantic **HTML** (`<h1>`–`<h6>`, `<strong>`,
    /// `<table>` with `colspan`/`rowspan`, nested `<ol>`/`<ul>`, `<a href>`).
    pub fn to_html(&self) -> String {
        export::html::render(&self.model())
    }

    /// Render the document as semantic **HTML**, failing before returning
    /// partial output if the UTF-8 result would exceed `max_bytes`.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Render`] (with [`Error::is_export_output_limit_exceeded`]
    /// and [`Error::is_limit_exceeded`] both `true`) when the HTML output would
    /// exceed `max_bytes`.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> rwml::Result<()> {
    /// let bytes = std::fs::read("report.docx").unwrap();
    /// let doc = rwml::Document::open(&bytes)?;
    /// let html = doc.to_html_with_max_bytes(rwml::DEFAULT_MAX_EXPORT_BYTES)?;
    /// println!("{html}");
    /// # Ok(())
    /// # }
    /// ```
    pub fn to_html_with_max_bytes(&self, max_bytes: usize) -> Result<String> {
        export::html::render_with_max_bytes(&self.model(), max_bytes)
    }

    /// Extract every embedded raster image (PNG/JPEG/GIF) with its bytes, in
    /// reading order — the equivalent of POI's `PicturesTable.getAllPictures()`.
    pub fn images(&self) -> Vec<Image> {
        fn walk(blocks: &[Block], out: &mut Vec<Image>) {
            for b in blocks {
                match b {
                    Block::Paragraph(p) => {
                        for r in &p.runs {
                            if let Some(img) = &r.image {
                                if img.bytes.is_some() {
                                    out.push(img.clone());
                                }
                            }
                        }
                    }
                    Block::Image(img) if img.bytes.is_some() => out.push(img.clone()),
                    Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
                    Block::Table(t) => {
                        for row in &t.rows {
                            for c in &row.cells {
                                walk(&c.blocks, out);
                            }
                        }
                    }
                    Block::Image(_) => {}
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.model().blocks, &mut out);
        out
    }

    /// Return whether package-preserving edit APIs are available for this opened
    /// document, with typed read-only reasons when they are not.
    ///
    /// This is the non-mutating counterpart to the edit APIs' own preflight
    /// checks: `.doc` sources, incomplete retained packages (verifying any
    /// lazily retained deferred OPC entries on demand without penalizing
    /// [`Document::open`]), and lossy OPC metadata are reported here before a
    /// caller attempts [`Document::replace_body_text`], [`Document::add_image_png`],
    /// or related preservation edits.
    pub fn edit_capability(&self) -> EditCapability {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => report::doc_edit_capability(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => report::docx_edit_capability(d),
            Backend::Rtf(_) => report::rtf_edit_capability(),
        }
    }

    /// Return package part names touched by preservation edits since this
    /// document was opened or created.
    ///
    /// The list is sorted, has no leading slash, and reflects the retained OPC
    /// package's authoritative dirty set: edited XML parts, replaced media parts,
    /// regenerated relationship parts, and regenerated `[Content_Types].xml` all
    /// appear when an edit dirties them. A freshly opened package returns an
    /// empty list. Legacy `.doc` documents are read-only for preservation edits
    /// and return an empty list.
    pub fn edited_parts(&self) -> Vec<String> {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) | Backend::Rtf(_) => Vec::new(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.package.touched_parts(),
        }
    }

    /// Return a machine-readable summary of the document's source format,
    /// visible model statistics, observed Word feature markers, and warnings.
    ///
    /// Feature counts are conservative: they mean rwml observed markers for a
    /// construct, not that every behavior of that construct is fully modeled,
    /// editable, or renderable.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> rwml::Result<()> {
    /// let bytes = std::fs::read("report.docx").unwrap();
    /// let doc = rwml::Document::open(&bytes)?;
    /// let report = doc.report();
    /// println!("{}", report.to_json());
    /// # Ok(())
    /// # }
    /// ```
    pub fn report(&self) -> DocumentReport {
        match &self.backend {
            Backend::Doc(d) => {
                let model = self.model();
                let features = report::feature_inventory_for_model(&model.blocks);
                let edit = self.edit_capability();
                let mut warnings = report::warnings_for(&features, &edit);
                if let Some(warning) = report::legacy_doc_flattened_subdocuments_warning(
                    d.fib.ccp_ftn as usize,
                    d.fib.ccp_hdd as usize,
                    d.fib.ccp_atn as usize,
                    d.fib.ccp_edn as usize,
                    d.fib.ccp_txbx as usize,
                ) {
                    warnings.push(warning);
                }
                DocumentReport {
                    format: DocumentFormat::Doc,
                    stats: model.meta.stats,
                    core_properties: CoreProperties::from_doc_setup(&model.setup),
                    custom_properties: Default::default(),
                    edit,
                    edited_parts: Vec::new(),
                    features,
                    warnings,
                }
            }
            Backend::Word6(w) => {
                let model = w.model();
                let features = report::feature_inventory_for_model(&model.blocks);
                let edit = self.edit_capability();
                let mut warnings = report::warnings_for(&features, &edit);
                if let Some(warning) = report::legacy_doc_flattened_subdocuments_warning(
                    w.fib.ccp_ftn as usize,
                    w.fib.ccp_hdd as usize,
                    w.fib.ccp_atn as usize,
                    w.fib.ccp_edn as usize,
                    w.fib.ccp_txbx as usize,
                ) {
                    warnings.push(warning);
                }
                DocumentReport {
                    format: DocumentFormat::Doc,
                    stats: model.meta.stats,
                    core_properties: CoreProperties::from_doc_setup(&model.setup),
                    custom_properties: Default::default(),
                    edit,
                    edited_parts: Vec::new(),
                    features,
                    warnings,
                }
            }
            #[cfg(feature = "docx")]
            Backend::Docx(d) => {
                let features = report::docx_features(d);
                let edit = self.edit_capability();
                let edited_parts = self.edited_parts();
                let warnings = report::warnings_for(&features, &edit);
                DocumentReport {
                    format: DocumentFormat::Docx,
                    stats: d.model.meta.stats,
                    core_properties: d.core_properties.clone(),
                    custom_properties: d.model.custom_properties.clone(),
                    edit,
                    edited_parts,
                    features,
                    warnings,
                }
            }
            Backend::Rtf(r) => {
                let mut features = report::feature_inventory_for_model(&r.model.blocks);
                features.ole_objects = features.ole_objects.saturating_add(r.features.ole_objects);
                features.unsupported_metafiles = features
                    .unsupported_metafiles
                    .saturating_add(r.features.unsupported_metafiles);
                features.footnotes = features.footnotes.saturating_add(r.features.footnotes);
                features.floating_shapes = features
                    .floating_shapes
                    .saturating_add(r.features.floating_shapes);
                features.nested_tables = features
                    .nested_tables
                    .saturating_add(r.features.nested_tables);
                let edit = self.edit_capability();
                let warnings = report::warnings_for(&features, &edit);
                DocumentReport {
                    format: DocumentFormat::Rtf,
                    stats: r.model.meta.stats,
                    core_properties: r.core_properties.clone(),
                    custom_properties: Default::default(),
                    edit,
                    edited_parts: Vec::new(),
                    features,
                    warnings,
                }
            }
        }
    }

    /// List document content that rwml could not read or represent faithfully.
    ///
    /// Empty when nothing is known to be missing. A damaged body, header, footer,
    /// note or comment part is read as far as possible instead of being refused,
    /// so check this before treating the text, exports or rendered pages as
    /// complete. Header and footer parts that no section uses are not read and
    /// not reported.
    ///
    /// DOCX markup nested deeper than 512 XML elements is not read, and unclosed tags
    /// count as nesting. A header, footer, note or comment part like that is reported
    /// here as [`ContentWarning::UnreadablePart`]; in the body, styles, numbering,
    /// settings or extended comment data, [`Document::open`] returns an error.
    pub fn content_warnings(&self) -> Vec<ContentWarning> {
        let mut warnings = Vec::new();
        let count = match &self.backend {
            Backend::Doc(d) => {
                if let Some(stream) = &d.damaged_stream {
                    warnings.push(ContentWarning::DamagedStream {
                        stream: stream.clone(),
                    });
                }
                let sections = omitted_header_sections_from_doc_state(d);
                if sections > 0 {
                    warnings.push(ContentWarning::OmittedRepeatedHeadersFooters { sections });
                }
                let count = omitted_pictures_from_doc_state(d);
                if count > 0 {
                    warnings.push(ContentWarning::OmittedPictures { count });
                }
                unmapped_symbols_from_doc_state(d)
            }
            Backend::Word6(w) => {
                if let Some(stream) = &w.damaged_stream {
                    warnings.push(ContentWarning::DamagedStream {
                        stream: stream.clone(),
                    });
                }
                0
            }
            #[cfg(feature = "docx")]
            Backend::Docx(d) => {
                warnings.extend_from_slice(&d.part_warnings);
                // The blocks of `Document::model`, without copying them.
                report::unmapped_symbol_characters(&[&d.model.blocks, &d.notes], &d.model.setup)
            }
            Backend::Rtf(r) => {
                warnings.extend_from_slice(&r.content_warnings);
                report::unmapped_symbol_characters(&[&r.model.blocks], &r.model.setup)
            }
        };
        if count > 0 {
            warnings.push(ContentWarning::UnmappedSymbolCharacters { count });
        }
        warnings
    }

    /// Extract core document metadata.
    ///
    /// For `.docx`, this reads `docProps/core.xml` when present and returns the
    /// supported Dublin Core/core-properties fields. For model-backed legacy
    /// documents, this surfaces the title and creator metadata available through
    /// [`DocSetup`].
    pub fn core_properties(&self) -> CoreProperties {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => {
                CoreProperties::from_doc_setup(&self.model().setup)
            }
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.core_properties.clone(),
            Backend::Rtf(r) => r.core_properties.clone(),
        }
    }

    /// Extract comments from a `.docx` comments part or recoverable legacy
    /// `.doc` annotation subdocument.
    ///
    /// The returned comments are a side table. `.docx` comments include
    /// metadata and body/note/header/footer anchors when present; legacy `.doc`
    /// annotation regions expose stable synthetic ids, visible comment text,
    /// recovered author/initials metadata when the annotation tables are
    /// present, and best-effort source-region anchors.
    pub fn comments(&self) -> Vec<Comment> {
        match &self.backend {
            Backend::Doc(d) => legacy_doc_comments_from_state(d),
            Backend::Word6(_) => Vec::new(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.comments.clone(),
            Backend::Rtf(_) => Vec::new(),
        }
    }

    /// Extract recovered footnote/endnote records where rwml has a semantic note
    /// side table.
    ///
    /// Legacy `.doc` notes are recovered from exact FIB footnote/endnote
    /// subdocument regions with synthetic ids, visible note text, and
    /// exact body-text anchors from `PlcffndRef`/`PlcfendRef` when those tables
    /// match the recovered note records. Malformed or mismatched tables keep
    /// source-region anchors, and documents without usable tables retain the
    /// single-marker body-anchor fallback. `.docx` notes are recovered from
    /// `word/footnotes.xml` and `word/endnotes.xml` with their Word ids, note
    /// kind, visible text, and reference id anchors when the body references
    /// them.
    pub fn notes(&self) -> Vec<Note> {
        match &self.backend {
            Backend::Doc(d) => legacy_doc_notes_from_state(d),
            Backend::Word6(_) => Vec::new(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.note_records.clone(),
            Backend::Rtf(_) => Vec::new(),
        }
    }

    /// Extract recovered text-box records where rwml has a semantic text-box
    /// side table.
    ///
    /// Legacy `.doc` text boxes are recovered from exact FIB text-box
    /// subdocument regions with synthetic ids, visible text, and exact body-text
    /// anchors from `PlcSpaMom` when the SPA count matches the recovered
    /// text-box records. Malformed or mismatched shape tables keep
    /// source-region anchors. `.docx` text boxes are recovered from
    /// body/note/header/footer `w:txbxContent` shapes with synthetic ids and
    /// visible text.
    pub fn text_boxes(&self) -> Vec<TextBox> {
        match &self.backend {
            Backend::Doc(d) => legacy_doc_text_boxes_from_state(d),
            Backend::Word6(_) => Vec::new(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.text_boxes.clone(),
            Backend::Rtf(_) => Vec::new(),
        }
    }

    /// Extract recovered floating-shape geometry records.
    ///
    /// `.docx` records are recovered from body/note/header/footer `wp:anchor` drawing
    /// markup with `wp:extent`, `wp:docPr`, and simple `wp:positionH`/
    /// `wp:positionV` metadata when present. Legacy `.doc` floating shape
    /// geometry is not decoded yet and returns an empty side table.
    pub fn floating_shapes(&self) -> Vec<FloatingShape> {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) | Backend::Rtf(_) => Vec::new(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.floating_shapes.clone(),
        }
    }

    /// Extract recovered running header/footer records.
    ///
    /// `.docx` records use the referenced package part plus `default`, `first`,
    /// or `even` reference type as stable ids, and distinguish default, even-page,
    /// and first-page header/footer variants where present. Legacy `.doc` records
    /// are recovered from the combined FIB header/footer subdocument region with
    /// synthetic ids, using `PlcfHdd` story indexes for exact even/odd/first-page
    /// variants when available.
    pub fn header_footers(&self) -> Vec<HeaderFooter> {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => {
                legacy_doc_header_footers_from_model(&self.model())
            }
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.header_footers.clone(),
            Backend::Rtf(_) => Vec::new(),
        }
    }

    /// Extract recovered field records.
    ///
    /// For `.docx`, the returned side table includes body, note, and modeled
    /// header/footer simple fields and common complex fields with their
    /// normalized instruction text and cached visible result. For legacy `.doc`,
    /// fields are reconstructed from the rich model's field-marked result runs
    /// where the binary field instruction was recoverable.
    pub fn fields(&self) -> Vec<Field> {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => report::fields_for_model(&self.model().blocks),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.fields.clone(),
            Backend::Rtf(r) => report::fields_for_model(&r.model.blocks),
        }
    }

    /// Extract the editable cached fields in one explicit `.docx`
    /// WordprocessingML story part.
    ///
    /// Supported parts are `word/document.xml`, the standard
    /// `word/footnotes.xml` and `word/endnotes.xml` parts, and existing header or
    /// footer parts with the corresponding OOXML content type. Header/footer
    /// parts do not need to be referenced by the current section graph. Note
    /// separator entries, rejected revision content, and untaken
    /// `mc:AlternateContent` branches are excluded.
    ///
    /// The returned zero-based order is the order accepted by
    /// [`Document::set_field_result_in_part`]. It inventories the live package,
    /// including staged edits, and exposes cached results only:
    /// [`Field::computed_result`] is always `None`. The document's general read
    /// views remain unchanged until explicitly refreshed or reopened.
    #[cfg(feature = "docx")]
    pub fn fields_in_part(&self, part_name: &str) -> Result<Vec<Field>> {
        let d = self.docx_tree_editable_ref()?;
        let target = explicit_field_story_target(&d.package, part_name, "fields_in_part")?;
        field_story_inventory(&d.package, &target, "fields_in_part")
    }

    /// Extract fields like [`Document::fields`], additionally computing
    /// volatile fields the caller-supplied [`FieldContext`] covers (`DATE`/
    /// `TIME` with an explicit `\@` picture, `USERNAME`/`USERINITIALS`/
    /// `USERADDRESS` without literal overrides).
    ///
    /// Results are deterministic given the same document and context: the
    /// context values are inputs. Fields the default evaluation already
    /// computes keep their document-derived results, and fields the context
    /// does not cover keep cached text only.
    #[cfg(feature = "docx")]
    pub fn fields_with_context(&self, context: &FieldContext) -> Vec<Field> {
        let mut fields = self.fields();
        docx::fields::apply_context_results(&mut fields, context);
        fields
    }

    /// Extract tracked revisions from `.docx` body/note/header/footer content.
    ///
    /// The returned side table includes insertion, deletion, and move markers
    /// with metadata and visible subtree text. Legacy `.doc` revisions are not
    /// exposed through this API yet.
    pub fn revisions(&self) -> Vec<Revision> {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) | Backend::Rtf(_) => Vec::new(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.revisions.clone(),
        }
    }

    /// Normalized main-body text under a tracked-revision view policy.
    ///
    /// For `.docx`, [`RevisionView::Accepted`] includes insertions and move
    /// destinations, [`RevisionView::Original`] includes deletions and move
    /// sources, and [`RevisionView::Annotated`] emits compact textual markers
    /// for both sides. Legacy `.doc` revision views are not modeled yet and
    /// return [`Document::main_text`].
    pub fn main_text_with_revision_view(&self, view: RevisionView) -> String {
        let _ = view;
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) | Backend::Rtf(_) => self.main_text(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => docx::main_text_with_revision_view(d, view),
        }
    }

    /// Serialize this document to a modern **`.docx`** (OOXML WordprocessingML)
    /// byte buffer — the inverse of the reader. `read → DocModel → write → read`
    /// preserves the structure (text, character runs, headings, alignment, lists,
    /// tables with colspan/rowspan, images, hyperlinks), so a legacy `.doc` can be
    /// converted to a clean, Office-openable `.docx` through the shared model.
    /// Opened DOCX inputs also retain every supported nonempty core property in
    /// the public model and regenerated `docProps/core.xml`: title, subject,
    /// creator, description, keywords, category, content status,
    /// last-modified-by, created/modified/last-printed timestamps, revision, and
    /// version.
    /// Opened legacy and DOCX documents also carry validated source-only section
    /// column gaps, complete unequal geometry, separator flags, right-to-left
    /// population, and running header/footer distances into the generated
    /// package. Opened legacy and DOCX documents additionally carry
    /// exact/minimum line rules and effective keep/widow pagination controls for
    /// aligned top-level body paragraphs and direct paragraph blocks in surviving
    /// cells of aligned top-level tables, plus effective no-split state for
    /// aligned top-level table rows. That direct body subset also carries
    /// reader-resolved explicit paragraph tab stops, while aligned top-level body
    /// paragraphs and aligned direct paragraph blocks in surviving cells of top-
    /// level body tables carry visible manual column breaks through independently
    /// validated source character offsets. Opened DOCX inputs additionally carry
    /// row no-split state, direct cell-paragraph keep/widow controls,
    /// exact/minimum line rules, explicit tabs, and visible column breaks
    /// recursively through nested descendants of those body tables; each
    /// recursive component is validated independently. Direct top-level
    /// paragraphs in selected default/first/even running headers and footers from
    /// opened DOCX and legacy DOC inputs also carry reader-resolved explicit tab
    /// stops through section-aligned private hints. Direct paragraph blocks in
    /// top-level tables on those running surfaces use a companion block/row/
    /// surviving-cell/paragraph-aligned bridge for explicit tabs. Opened DOCX and
    /// legacy DOC inputs both
    /// retain reader-resolved exact/minimum line rules on those direct table-cell
    /// paragraphs and on direct top-level running paragraphs through section-
    /// aligned source-only hints. Those same selected running surfaces retain
    /// effective `keepNext`, `keepLines`, and widow-off state on direct top-level
    /// paragraphs and direct paragraphs in surviving cells of top-level tables,
    /// plus effective no-split state for aligned top-level table rows. Opened DOCX
    /// and legacy DOC inputs also carry visible manual column breaks in ordinary
    /// top-level paragraphs across those six running variants through a separately
    /// validated section/variant/paragraph-aligned bridge. Legacy source-story
    /// offsets follow the same six-slot section ownership used by the other
    /// running-surface hints; opened DOCX hints follow default-surface inheritance
    /// and keep local relationships. Opened DOCX inputs carry visible manual
    /// column breaks in direct paragraphs of top-level running-table cells
    /// and recursively carry row no-split state,
    /// cell-paragraph keep/widow controls, exact/minimum line rules, explicit
    /// tabs, and visible column breaks through nested running-table descendants
    /// across all six variants. The private tree follows default-surface
    /// inheritance, validates each table slot and recursive component
    /// independently, and keeps header/footer-local relationships. Fresh
    /// legacy conversion excludes an exact nonempty HeaderFooter source region
    /// from the generated body only when assembly actually promoted that range
    /// into a selected section running slot; unselected running stories and all
    /// other unsupported subdocuments retain their flattened fallback. Opened
    /// legacy DOC inputs with exact nonempty
    /// `PlcffndRef`/`PlcfendRef` tables, one-to-one Main-story markers, and
    /// ordinary top-level paragraph anchors promote normalized footnote/endnote
    /// text into real references and note parts. Reopened DOCX inputs retain that
    /// exact body-reference subset through a private block/id/offset bridge and
    /// also retain mixed ordinary paragraphs and supported table trees
    /// rooted at top-level tables. Surviving cells may recursively contain
    /// ordinary paragraphs or further tables under the same constraint. The
    /// private payload preserves modeled table properties and merges,
    /// paragraph/run formatting, row no-split and cell keep/widow controls,
    /// exact/minimum line rules, explicit tabs, and visible manual column breaks
    /// at every table depth. Manual page breaks between top-level paragraph
    /// fragments and inside table cells at every selected depth are also retained.
    /// Relationship-backed external hyperlinks in those paragraphs retain
    /// relationships owned by the corresponding footnote or endnote part,
    /// including through nested tables. Simple HYPERLINK field syntax may
    /// normalize to a `w:hyperlink` element. Validator-approved internal-anchor
    /// links and run bookmarks likewise survive at every supported depth without
    /// note relationships, using paired bookmark IDs unique across body and note
    /// stories.
    /// Parser-modeled run content controls with a nonempty alias or tag, or a
    /// complete XPath/store-item data-binding pair, likewise survive at every
    /// supported depth with trimmed metadata and no additional relationships.
    /// A one-sided binding rejects that note atomically; property-empty source
    /// wrappers are normalized out by the reader and are not claimed.
    /// Parser-normalized cached result runs for nonempty compatibility/private,
    /// inserted-content, mail-merge-helper, and barcode fields reported as
    /// `NoComputedResult` likewise survive at every supported depth as non-dirty
    /// `w:fldSimple` fields with normalized instructions and modeled formatting.
    /// Complex source fields normalize to the same form; source simple/complex
    /// grouping and source update state are not preserved. Parser-validated,
    /// non-dirty `MERGEFIELD` cached results with valid names and bounded before/
    /// after and text-format switches also survive as normalized simple fields;
    /// no external merge data source is copied or evaluated. Parser-validated,
    /// non-dirty `FILENAME` cached results with bounded path-display and text-
    /// format switches likewise survive as normalized simple fields; no
    /// filesystem path is read and no destination filename is inferred.
    /// Parser-validated, non-dirty `RD`, `TA`, `XE`, and `TC` marker instructions
    /// also survive in source order as empty simple fields with modeled formatting
    /// while stale marker cache text stays hidden. This path transports markers
    /// only; it does not generate or update indexes, tables of authorities, tables
    /// of contents, or master-document references. Marker-only notes and generated
    /// `BIBLIOGRAPHY`/`CITATION`/`INDEX`/`TOA`/`TOC` fields remain excluded. Dirty
    /// modeled runs, malformed field syntax, and unknown or other context-
    /// sensitive/generated fields reject that note atomically.
    /// Parser-validated, non-dirty `SYMBOL` instructions that actually compute
    /// one character likewise survive as normalized simple fields with modeled
    /// formatting; stale cached characters stay replaced by the deterministic
    /// result. Malformed or unmapped symbols remain excluded. Context-free, non-
    /// dirty `EQ` and `ADVANCE` instructions with one modeled result run likewise
    /// survive. Supported EQ expressions retain deterministic plain-text
    /// approximations and modeled formatting; parser-valid ADVANCE instructions
    /// retain an empty current result and any modeled result-run formatting.
    /// Malformed or unsupported display syntax, split results, and action fields
    /// remain excluded. This does not add native PDF equation layout, ADVANCE
    /// displacement, or action execution.
    /// Parser-validated, non-dirty literal `QUOTE` instructions with one modeled
    /// result run likewise survive as normalized simple fields with computed
    /// text, supported text-format switches, and modeled formatting. Malformed
    /// or split-result `QUOTE` fields and other dynamic fields remain excluded.
    /// Context-free, non-dirty `IF` and `COMPARE` instructions with one modeled
    /// result run likewise survive when quoted-text or finite-number operands
    /// compute without bookmark or `SET` state, including compact comparisons
    /// and wildcard equality. Bookmark- or `SET`-backed, malformed or nonfinite,
    /// and split-result comparisons remain excluded.
    /// Context-free, non-dirty formula (`=`) instructions with one modeled result
    /// run likewise survive when finite literal arithmetic or scalar-function
    /// expressions compute without bookmark, `SET`, table-cell, or positional
    /// context and do not use `DEFINED`; supported numeric pictures, computed text,
    /// and modeled formatting are retained. Stateful or table-dependent,
    /// `DEFINED`, malformed or nonfinite, and split-result formulas remain
    /// excluded.
    /// Parser-validated, non-dirty `FILLIN` instructions with an explicit literal
    /// default and one modeled result run likewise retain quoted or bounded multi-
    /// token defaults, neutral `\o`, supported text formatting, and deterministic
    /// current results. This does not add interactive prompting or field updates;
    /// default-less or malformed prompts, split results, and stateful `ASK`, `SET`,
    /// and merge-control fields remain excluded.
    /// Parser-validated, non-dirty core-property and custom-string `DOCPROPERTY`
    /// fields with one modeled result run likewise survive when the referenced
    /// property exists and each core value already matches the fresh writer's
    /// nonempty trim normalization. Direct core-property and `INFO` aliases,
    /// supported text/date pictures, deterministic current results, and modeled
    /// formatting are retained. Extended application properties, document
    /// variables, `FILESIZE`, volatile date/user fields, `REVNUM`, malformed or
    /// dirty instructions, and split results remain excluded. This path uses the
    /// core/custom properties already carried by the fresh model; it does not
    /// copy app/settings parts or add field updates, user context, relationships,
    /// or layout behavior.
    /// Parser-validated, non-dirty `REVNUM` fields with one modeled result run
    /// likewise survive when the core revision exists and already matches the
    /// fresh writer's nonempty trim normalization. Normalized instructions,
    /// deterministic current results, supported text-format switches, and modeled
    /// formatting are retained. Missing, empty, trim-unstable, malformed, dirty,
    /// or split-result cases remain excluded. This does not add revision tracking,
    /// field updates, relationships, or layout behavior.
    /// Parser-validated, non-dirty explicit bookmark-text `REF` fields with one
    /// modeled result run likewise survive when the target is exactly one stable,
    /// nonempty, non-field run in the same note payload and the modeled result
    /// matches a fresh evaluation of that text. Neutral hyperlink/lock switches,
    /// supported text and integer number formats, numeric pictures, target
    /// bookmarks, and modeled formatting are retained. Note-mark, relative-
    /// position, paragraph/full/relative-context numbering, sequence-separator,
    /// cross-note, missing, empty, multi-run, field-backed, malformed, dirty,
    /// mismatched-result, or split-result cases remain excluded. This does not add
    /// global bookmark lookup, field updates, relationships, or layout behavior.
    /// Complete nonempty extracted PNG, JPEG, GIF, BMP, TIFF, and WebP inline
    /// runs also retain globally unique media parts and relationships owned by
    /// the corresponding note part, including through nested tables and under
    /// an external hyperlink.
    /// Parser-modeled native literal-cache core and ChartEx chart blocks in
    /// chart-only sibling paragraphs retain note-local relationships, globally
    /// unique chart/drawing IDs, and fresh chart package parts at the top level
    /// or through nested tables. Core chart data receives a regenerated embedded
    /// XLSX workbook; ChartEx literal data remains native.
    /// An unsupported opened-DOCX note body falls back independently to normalized
    /// one-paragraph text.
    /// Legacy nested-table descendants and note paragraph layout properties
    /// remain outside these layout-hint paths. Legacy manual breaks in running-
    /// table cells and nested running tables remain unsupported. Settings-defined
    /// default-tab intervals and legacy note manual breaks also remain outside the
    /// bounded paths. Opened DOCX typed manual page breaks in direct and
    /// recursively nested body and running-surface table cells survive fresh
    /// conversion through the ordered public block tree across all six selected
    /// running variants; preview table fragmentation and Word-exact pagination
    /// are not claimed. Missing/empty, unknown-MIME, raw-RGBA, floating, block,
    /// or image-only raster cases, chart-only notes, arbitrary Office chart
    /// grammars, source chart styling/formulas/external data, exact floating chart
    /// placement, vector metafiles, malformed internal-anchor or bookmark names,
    /// other fields, annotations, nested notes, source IDs and numbering,
    /// separators, custom marks, complex anchors, and page-bottom placement remain
    /// outside the bounded opened-DOCX note path.
    /// A header or footer part that several sections of the source share is
    /// written once and referenced by each of them. [`write_docx`] cannot tell a
    /// shared part from equal separate ones and writes a copy per section.
    /// Standalone [`write_docx`] remains model-only for all of these private
    /// hints and does not emit note parts; it does serialize modeled body/running
    /// internal anchors and bookmarks.
    /// Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn to_docx(&self) -> Vec<u8> {
        self.to_fresh_docx(true)
    }

    /// [`Document::to_docx`], except that footnotes and endnotes stay at the end
    /// of the body with their formatting, links, images and tables, as
    /// [`write_docx`] leaves them. Used by `rwml to-docx`. Not part of the
    /// supported API: it goes away once notes written by [`Document::to_docx`]
    /// keep all of that content.
    #[cfg(feature = "docx")]
    #[doc(hidden)]
    pub fn to_docx_with_notes_in_body(&self) -> Vec<u8> {
        self.to_fresh_docx(false)
    }

    #[cfg(feature = "docx")]
    fn to_fresh_docx(&self, promote_notes: bool) -> Vec<u8> {
        self.try_to_fresh_docx(promote_notes).unwrap_or_default()
    }

    #[cfg(feature = "docx")]
    pub(crate) fn try_to_fresh_docx(&self, promote_notes: bool) -> Result<Vec<u8>> {
        match &self.backend {
            Backend::Doc(state) => {
                let mut assembled = legacy_build_output_from_doc_state(state);
                legacy_project_promoted_running_surfaces(&mut assembled);
                let note_payloads = if promote_notes {
                    legacy_promote_exact_notes_for_fresh_conversion(state, &mut assembled)
                } else {
                    Vec::new()
                };
                write::try_to_docx_with_source_hints(
                    &assembled.model,
                    Some(write::SourceWriteHints {
                        gaps: &assembled.section_column_gap_pt,
                        layouts: &assembled.section_column_layouts,
                        separators: &assembled.section_column_separators,
                        rtl: &assembled.section_column_rtl,
                        final_gap: assembled.final_section_column_gap_pt,
                        final_layout: assembled.final_section_column_layout.as_ref(),
                        final_separator: assembled.final_section_column_separator,
                        final_rtl: assembled.final_section_column_rtl,
                        running_surface_parts: &assembled.running_surface_parts,
                        running_surface_distances: &assembled.running_surface_distances,
                        running_line_spacing: &assembled.running_line_spacing_hints,
                        running_pagination: &assembled.running_pagination_hints,
                        running_tab_stops: &assembled.running_tab_stops,
                        running_table_cell_tab_stops: &assembled.running_table_cell_tab_stops,
                        running_table_layout: &[],
                        running_column_break_offsets: &assembled.running_column_break_offsets,
                        note_payloads: &note_payloads,
                        paragraph_line_spacing: &assembled.line_spacing_hints,
                        paragraph_pagination: &assembled.pagination_hints,
                        paragraph_tab_stops: &assembled.tab_stops,
                        column_break_offsets: &assembled.column_break_offsets,
                        table_cell_column_break_offsets: &assembled.table_cell_column_break_offsets,
                        table_row_pagination: &assembled.table_row_pagination,
                        table_cell_pagination: &assembled.table_cell_pagination,
                        table_cell_line_spacing: &assembled.table_cell_line_spacing,
                        table_nested_pagination: &[],
                        table_cell_tab_stops: &assembled.table_cell_tab_stops,
                        table_cell_blank_paragraphs: &[],
                        blank_paragraphs: &[],
                        blank_paragraphs_source_blocks: 0,
                    }),
                )
            }
            Backend::Docx(state) => {
                let mut model = state.model.clone();
                let promoted_notes = state
                    .fresh_conversion_notes
                    .as_ref()
                    .filter(|_| promote_notes);
                let note_payloads = if let Some(notes) = promoted_notes {
                    model.blocks = notes.body_blocks(model.blocks);
                    notes.payloads(&state.notes)
                } else {
                    model.blocks.extend(state.notes.iter().cloned());
                    Vec::new()
                };
                write::try_to_docx_with_source_hints(
                    &model,
                    Some(write::SourceWriteHints {
                        gaps: &state.section_column_gap_pt,
                        layouts: &state.section_column_layouts,
                        separators: &state.section_column_separators,
                        rtl: &state.section_column_rtl,
                        final_gap: state.final_section_column_gap_pt,
                        final_layout: state.final_section_column_layout.as_ref(),
                        final_separator: state.final_section_column_separator,
                        final_rtl: state.final_section_column_rtl,
                        running_surface_parts: &state.running_surface_parts,
                        running_surface_distances: &state.running_surface_distances,
                        running_line_spacing: &state.running_line_spacing_hints,
                        running_pagination: &state.running_pagination_hints,
                        running_tab_stops: &state.running_tab_stops,
                        running_table_cell_tab_stops: &state.running_table_cell_tab_stops,
                        running_table_layout: &state.running_table_layout_hints,
                        running_column_break_offsets: &state.running_column_break_offsets,
                        note_payloads: &note_payloads,
                        paragraph_line_spacing: &state.line_spacing_hints,
                        paragraph_pagination: &state.pagination_hints,
                        paragraph_tab_stops: &state.tab_stops,
                        column_break_offsets: &state.column_break_offsets,
                        table_cell_column_break_offsets: &state.table_cell_column_break_offsets,
                        table_row_pagination: &state.table_row_pagination,
                        table_cell_pagination: &state.table_cell_pagination,
                        table_cell_line_spacing: &state.table_cell_line_spacing,
                        table_nested_pagination: &state.table_nested_pagination,
                        table_cell_tab_stops: &state.table_cell_tab_stops,
                        table_cell_blank_paragraphs: &state.table_cell_blank_paragraphs,
                        blank_paragraphs: &state.blank_paragraphs,
                        blank_paragraphs_source_blocks: state.model.blocks.len(),
                    }),
                )
            }
            Backend::Word6(w) => write::try_to_docx(w.model()),
            Backend::Rtf(r) => write::try_to_docx(&r.model),
        }
    }

    /// **Package-preserving save** — re-emit this document's `.docx` with every part
    /// it doesn't model preserved verbatim (themes, settings, fonts, comments,
    /// custom XML, charts, embeddings, unknown parts). A no-op `open → save` is
    /// byte-stable per part. Preservation edits ([`Document::replace_body_text`],
    /// [`Document::set_field_result`], [`Document::replace_header_footer_text`],
    /// [`Document::replace_text_in_part`], [`Document::add_footnote_on_text`],
    /// [`Document::add_endnote_on_text`], [`Document::add_image_png`],
    /// [`Document::fill_content_control_by_tag`], [`Document::fill_content_controls_by_tag`],
    /// [`Document::fill_template_fields`],
    /// [`Document::accept_all_revisions`], [`Document::reject_all_revisions`],
    /// [`Document::insert_body_paragraph`], [`Document::remove_body_block`],
    /// [`Document::move_body_block`],
    /// [`Document::set_hyperlink_target`], [`Document::replace_image_png`]) mutate only
    /// their target XML/media/relationship parts, so
    /// untouched **non-metadata** parts stay byte-for-byte;
    /// `[Content_Types].xml` is rewritten only when an edit must *repair* a touched
    /// part's content typing (e.g. the source lacked or mistyped the `word/document.xml`
    /// override) so the output stays Word-openable. This is distinct
    /// from [`Document::to_docx`], which regenerates a fresh package from the lossy
    /// model (use that to *convert* a `.doc`). `save()` requires a `.docx`-backed
    /// document (one from [`Document::open`] on a `.docx`, or [`Document::new`]); a
    /// `.doc`-backed document has no package to preserve and returns an error pointing
    /// to [`Document::to_docx`]. Available with the default `docx` feature.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Docx`] if the document was opened from a legacy `.doc`
    /// file, if the package was opened with [`DocumentLimits::skip_image_bytes`]
    /// or unreadable parts that prevented full retention, or if ZIP serialization
    /// fails.
    ///
    /// # Examples
    ///
    /// ```
    /// # fn main() -> rwml::Result<()> {
    /// let doc = rwml::Document::try_new()?;
    /// let saved = doc.save()?;
    /// assert!(saved.starts_with(b"PK\x03\x04"));
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "docx")]
    pub fn save(&self) -> Result<Vec<u8>> {
        match &self.backend {
            // Refuse to save a package that wasn't fully retained on open: either
            // `skip_image_bytes` intentionally omitted image parts, or `from_zip`
            // skipped an unreadable/corrupt entry. Saving would drop those parts.
            Backend::Docx(d) if !d.package.is_complete() => {
                if d.package.skipped_image_bytes() {
                    Err(Error::Docx(
                        "save() cannot preserve this package: it was opened with \
                         DocumentLimits::skip_image_bytes = true, so image parts were \
                         not retained — reopen with skip_image_bytes = false to edit or \
                         save, or use to_docx() to emit a fresh package from the model"
                            .into(),
                    ))
                } else {
                    Err(Error::Docx(
                        "save() cannot preserve this package: it was opened with one or more \
                         unreadable/corrupt parts that were not retained — re-acquire the source \
                         file, or use to_docx() to emit a fresh package from the model"
                            .into(),
                    ))
                }
            }
            // The retained package already holds every part (and any element-tree edit
            // is already applied to its `document.xml`); serializing it preserves them.
            Backend::Docx(d) => d.package.to_zip(),
            Backend::Doc(_) | Backend::Word6(_) => Err(Error::Docx(
                "save() preserves an opened .docx package; this document was opened \
                 from a legacy .doc — use to_docx() to convert it"
                    .into(),
            )),
            Backend::Rtf(_) => Err(Error::Docx(
                "save() preserves an opened .docx package; this document was opened \
                 from an .rtf file — use to_docx() to convert it"
                    .into(),
            )),
        }
    }

    /// Begin a package-level transaction for several `.docx` edit operations.
    ///
    /// The retained package is snapshotted after the same safety checks used by
    /// every package-preserving edit. Existing mutable `Document` methods can be
    /// called directly on the returned [`EditSession`]. Call
    /// [`EditSession::commit`] to keep the staged changes; explicit rollback,
    /// ordinary drop, and panic unwinding restore the exact pre-session package.
    ///
    /// This requires a safely editable `.docx` backend. Legacy `.doc`, incomplete
    /// retained packages, and lossy OPC metadata return the existing editability
    /// error before a session is created.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Docx`] if another edit session is already active on this
    /// document, if the document is not an editable `.docx` package, or if
    /// preservation checks fail.
    ///
    /// # Examples
    ///
    /// ```
    /// # fn main() -> rwml::Result<()> {
    /// let mut doc = rwml::Document::try_new()?;
    /// let mut session = doc.edit_session()?;
    /// session.set_core_property(rwml::CoreProperty::Title, "Draft")?;
    /// session.commit()?;
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "docx")]
    pub fn edit_session(&mut self) -> Result<EditSession<'_>> {
        if self.edit_session_active {
            return Err(Error::Docx(
                "cannot begin an edit session while another edit session is active".into(),
            ));
        }
        let original_package = self.docx_tree_editable_ref()?.package.clone();
        self.edit_session_active = true;
        Ok(EditSession {
            document: self,
            original_package: Some(original_package),
        })
    }

    /// Rebuild all `.docx` read views from the current retained package.
    ///
    /// Package-preserving edit methods update the authoritative OPC package
    /// without incrementally mutating the lossy model, text, metadata, notes,
    /// comments, fields, shapes, images, or renderer sidecars. This method
    /// validates and serializes that package to ephemeral bytes, reparses every
    /// read surface, and then restores the original retained package object so
    /// touched-part diagnostics and future package-preserving saves are kept.
    /// No read state changes unless both serialization and reparsing succeed.
    ///
    /// [`EditSession::commit`] calls this automatically. Direct edit callers may
    /// invoke it explicitly instead of saving and reopening. Calling it through
    /// an active edit session is rejected so a later rollback cannot leave staged
    /// read state behind. Legacy `.doc`, incomplete packages, and lossy OPC
    /// metadata return the existing editability error.
    #[cfg(feature = "docx")]
    pub fn refresh_read_view(&mut self) -> Result<()> {
        if self.edit_session_active {
            return Err(Error::Docx(
                "refresh_read_view cannot run during an active edit session; commit refreshes automatically"
                    .into(),
            ));
        }
        self.refresh_read_view_impl()
    }

    #[cfg(feature = "docx")]
    fn refresh_read_view_impl(&mut self) -> Result<()> {
        let d = self.docx_tree_editable()?;
        refresh_docx_read_view(d)
    }

    /// **Package-preserving edit: set a `.docx` core document property.**
    /// Updates or creates `docProps/core.xml`, ensures the package-root
    /// core-properties relationship and content type, and writes the selected
    /// property as text.
    ///
    /// This edits package metadata only; `word/document.xml` and other content parts
    /// remain untouched. Read views remain stale until explicitly refreshed or reopened.
    /// Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn set_core_property(&mut self, property: CoreProperty, value: &str) -> Result<()> {
        let d = self.docx_tree_editable()?;
        let mut pkg = d.package.clone();
        if !pkg.has_part("docProps/core.xml") {
            pkg.set_part(
                "docProps/core.xml",
                core_properties_skeleton().to_vec(),
                Some(CT_CORE_PROPERTIES),
            );
        } else {
            pkg.ensure_content_type("docProps/core.xml", CT_CORE_PROPERTIES);
        }
        pkg.ensure_relationship("", REL_CORE_PROPERTIES, "docProps/core.xml");
        {
            let tree = pkg.part_tree_mut("docProps/core.xml")?;
            let root = tree.part_root_strict_ns(
                "docProps/core.xml",
                CORE_PROPERTIES_NS,
                b"coreProperties",
                "cp",
            )?;
            tree.set_child_text_ns_local_with_attrs(
                root,
                property.ns(),
                property.local(),
                property.qname(),
                property.fallback_attrs(),
                value,
            )?;
        }
        pkg.ensure_content_type("docProps/core.xml", CT_CORE_PROPERTIES);
        commit_docx_package(d, pkg)?;
        Ok(())
    }

    /// **Element-tree editing: replace body text in place.** Finds
    /// every accepted-current text run (`w:t`) whose text equals `old` and rewrites it to `new`,
    /// editing the live `word/document.xml` element tree — so **everything else is
    /// preserved**, including content the model can't represent (fields, content
    /// controls, shapes, comments, tracked changes). Returns how many runs changed.
    ///
    /// This promotes `document.xml` to an editable tree; [`Document::save`] then
    /// re-serializes only that part (every other part stays byte-for-byte). Requires
    /// a `.docx`-backed document. Note: this edits the package directly, not the
    /// `model()`/`text()` views, which remain stale until explicitly refreshed or
    /// reopened. On any error the document is left untouched (the edit is
    /// transactional). Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn replace_body_text(&mut self, old: &str, new: &str) -> Result<usize> {
        // Backend/editability check FIRST (so a `.doc` or un-editable package gets the
        // documented error, not a misleading `Ok`), then short-circuit a same-value
        // no-op so we don't promote/canonicalize `document.xml` for no actual change.
        let d = self.docx_tree_editable()?;
        if old == new {
            return Ok(0);
        }
        let main_part = d.package.main_document_path();
        // Preflight on a throwaway parse (no promotion): confirm a body exists and
        // count matches. WordprocessingML `w:t` only (namespace-resolved), so
        // DrawingML `a:t`/default-ns `<t>` inside shapes is left alone while genuine
        // text-box `w:t` is still editable.
        let raw = d
            .package
            .part(&main_part)
            .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?;
        let probe = xmltree::XmlTree::parse(&raw)?;
        // Strict: a multi-root / non-`w:document` `document.xml` is malformed → passthrough-only.
        let probe_body = probe.wml_body_strict()?;
        // Anchored to the body, so a stray `w:t` sibling of `w:body` is never edited.
        let matched: Vec<_> = probe
            .wml_text_runs_under(probe_body)
            .into_iter()
            .filter(|&id| probe.text_of(id) == old)
            .collect();
        if matched.is_empty() {
            // Nothing to do: don't promote/canonicalize the part or change edit mode.
            return Ok(0);
        }
        // Part-size preflight before mutating or allocating replacement text so massive
        // run amplification fails closed without triggering an OOM allocation.
        let removed = matched.len().saturating_mul(old.len());
        let added = matched
            .len()
            .checked_mul(wml_encoded_run_text_bytes(new))
            .ok_or_else(|| Error::Docx(format!("part {main_part} exceeds the size budget")))?;
        let projected_part_bytes = raw
            .len()
            .saturating_sub(removed)
            .checked_add(added)
            .ok_or_else(|| Error::Docx(format!("part {main_part} exceeds the size budget")))?;
        if exceeds_part_byte_budget(projected_part_bytes) {
            return Err(Error::Docx(format!(
                "part {main_part} exceeds the size budget"
            )));
        }
        // Each match without a reusable text carrier (e.g. an empty `<w:t/>`) allocates a
        // new node; preflight that against the node budget so the commit can't exceed it.
        // Count against the LIVE arena (which includes any detached nodes a prior edit
        // left) — the throwaway `probe` re-parses the serialized form and would undercount.
        let new_nodes = wml_single_text_run_replacement_new_nodes(&probe, &matched, new)?;
        let live_count = d
            .package
            .part_tree_ref(&main_part)
            .map_or(probe.node_count(), |t| t.node_count());
        if live_count.saturating_add(new_nodes) > xmltree::node_budget() {
            return Err(Error::Docx(
                "replace_body_text: edit would exceed the node budget".into(),
            ));
        }
        // Attribute-budget preflight: if `new` carries significant edge whitespace,
        // `set_element_text` will add `xml:space="preserve"`. Reject up front (so the
        // commit stays transactional — never edits some runs then fails) any matched run
        // that is already at the attribute cap and lacks that attribute.
        if wml_replacement_needs_space_attr_preflight(new)
            && matched
                .iter()
                .any(|&id| !probe.can_set_attr(id, b"xml:space"))
        {
            return Err(Error::Docx(
                "replace_body_text: edit would exceed an element's attribute budget".into(),
            ));
        }
        // Commit on a CLONE, swapped in only after the whole edit succeeds. The budgets are
        // preflighted, but `set_element_text` is fallible (a no-carrier run allocates via
        // `try_reserve`), so a mid-loop out-of-memory could otherwise leave SOME runs
        // rewritten and others not. Building on a clone keeps the edit all-or-nothing.
        let mut pkg = d.package.clone();
        let tree = pkg.part_tree_mut(&main_part)?;
        let body = tree.wml_body_strict()?;
        let mut changed = 0;
        for id in tree.wml_text_runs_under(body) {
            if tree.text_of(id) == old {
                // Preflighted above (node budget + attribute budget), so this only ever
                // surfaces a genuine out-of-memory condition rather than a logic failure.
                set_wml_text_runs(tree, [id], new)?;
                changed += 1;
            }
        }
        // We've edited (touched) the main document part — guarantee the saved package types it as
        // the WML main document, so `save()` can't fail on a missing/generic override.
        pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
        commit_docx_package(d, pkg)?;
        Ok(changed)
    }

    #[cfg(all(
        feature = "docx",
        any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
    ))]
    pub(crate) fn replace_body_substring(&mut self, old: &str, new: &str) -> Result<usize> {
        let d = self.docx_tree_editable()?;
        if old.is_empty() {
            return Err(Error::Docx(
                "replace_body_substring: search text must not be empty".into(),
            ));
        }
        if old == new {
            return Ok(0);
        }
        let main_part = d.package.main_document_path();
        let raw = d
            .package
            .part(&main_part)
            .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?;
        let probe = xmltree::XmlTree::parse(&raw)?;
        let probe_body = probe.wml_body_strict()?;
        let new_xml_len = wml_encoded_run_text_bytes(new);
        let mut projected_part_bytes = raw.len();
        let mut matched_ids = Vec::new();
        for id in probe.wml_text_runs_under(probe_body) {
            let current = probe.text_of(id);
            let occurrences = current.matches(old).count();
            if occurrences == 0 {
                continue;
            }
            let removed = occurrences.saturating_mul(old.len());
            let added = occurrences
                .checked_mul(new_xml_len)
                .ok_or_else(|| Error::Docx(format!("part {main_part} exceeds the size budget")))?;
            let run_projected = current
                .len()
                .saturating_sub(removed)
                .checked_add(added)
                .ok_or_else(|| Error::Docx(format!("part {main_part} exceeds the size budget")))?;
            projected_part_bytes = projected_part_bytes
                .saturating_sub(removed)
                .checked_add(added)
                .ok_or_else(|| Error::Docx(format!("part {main_part} exceeds the size budget")))?;
            if exceeds_part_byte_budget(run_projected)
                || exceeds_part_byte_budget(projected_part_bytes)
            {
                return Err(Error::Docx(format!(
                    "part {main_part} exceeds the size budget"
                )));
            }
            matched_ids.push(id);
        }
        if matched_ids.is_empty() {
            return Ok(0);
        }
        let mut new_nodes = 0usize;
        for &id in &matched_ids {
            let replacement = probe.text_of(id).replace(old, new);
            let delta = wml_single_text_run_replacement_new_nodes(&probe, &[id], &replacement)?;
            new_nodes = new_nodes.saturating_add(delta);
            if wml_replacement_needs_space_attr_preflight(&replacement)
                && !probe.can_set_attr(id, b"xml:space")
            {
                return Err(Error::Docx(
                    "replace_body_substring: edit would exceed an element's attribute budget"
                        .into(),
                ));
            }
        }
        let live_count = d
            .package
            .part_tree_ref(&main_part)
            .map_or(probe.node_count(), |t| t.node_count());
        if live_count.saturating_add(new_nodes) > xmltree::node_budget() {
            return Err(Error::Docx(
                "replace_body_substring: edit would exceed the node budget".into(),
            ));
        }
        let mut pkg = d.package.clone();
        let tree = pkg.part_tree_mut(&main_part)?;
        let body = tree.wml_body_strict()?;
        let mut changed = 0usize;
        for id in tree.wml_text_runs_under(body) {
            let current = tree.text_of(id);
            if current.contains(old) {
                let replacement = current.replace(old, new);
                set_wml_text_runs(tree, [id], &replacement)?;
                changed += 1;
            }
        }
        pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
        commit_docx_package(d, pkg)?;
        Ok(changed)
    }

    #[cfg(feature = "docx")]
    pub(crate) fn editable_body_paragraphs(&self) -> Result<Vec<(usize, String)>> {
        let d = self.docx_tree_editable_ref()?;
        let main_part = d.package.main_document_path();
        let raw = d
            .package
            .part(&main_part)
            .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?;
        let tree = xmltree::XmlTree::parse(&raw)?;
        let body = tree.wml_body_strict()?;
        Ok(tree.wml_editable_direct_body_paragraphs_under(body))
    }

    #[cfg(all(
        feature = "docx",
        any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
    ))]
    pub(crate) fn set_body_paragraph_text(
        &mut self,
        paragraph_index: usize,
        text: &str,
    ) -> Result<bool> {
        let d = self.docx_tree_editable()?;
        let main_part = d.package.main_document_path();
        let raw = d
            .package
            .part(&main_part)
            .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?;
        let probe = xmltree::XmlTree::parse(&raw)?;
        let probe_body = probe.wml_body_strict()?;
        let probe_runs =
            probe.wml_direct_body_paragraph_text_runs_under(probe_body, paragraph_index)?;
        let mut current = String::new();
        for &id in &probe_runs {
            current.push_str(&probe.text_of(id));
        }
        if current == text {
            return Ok(false);
        }
        let projected_part_bytes = raw
            .len()
            .saturating_sub(current.len())
            .checked_add(wml_encoded_run_text_bytes(text))
            .ok_or_else(|| Error::Docx(format!("part {main_part} exceeds the size budget")))?;
        if exceeds_part_byte_budget(projected_part_bytes) {
            return Err(Error::Docx(format!(
                "part {main_part} exceeds the size budget"
            )));
        }
        let new_nodes = wml_grouped_text_run_replacement_new_nodes(&probe, &probe_runs, text)?;
        let live_count = d
            .package
            .part_tree_ref(&main_part)
            .map_or(probe.node_count(), |t| t.node_count());
        if live_count.saturating_add(new_nodes) > xmltree::node_budget() {
            return Err(Error::Docx(
                "set_body_paragraph_text: edit would exceed the node budget".into(),
            ));
        }
        if wml_replacement_needs_space_attr_preflight(text)
            && !probe.can_set_attr(probe_runs[0], b"xml:space")
        {
            return Err(Error::Docx(
                "set_body_paragraph_text: edit would exceed an element's attribute budget".into(),
            ));
        }
        let mut pkg = d.package.clone();
        {
            let tree = pkg.part_tree_mut(&main_part)?;
            let body = tree.wml_body_strict()?;
            let runs = tree.wml_direct_body_paragraph_text_runs_under(body, paragraph_index)?;
            set_wml_text_runs(tree, runs, text)?;
        }
        pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
        commit_docx_package(d, pkg)?;
        Ok(true)
    }

    /// Enumerate atomic direct body blocks addressable by the conservative
    /// package-preserving structural edit methods.
    ///
    /// The returned indices cover direct `w:p`, `w:tbl`, and `w:sdt` children in
    /// retained package order. They deliberately do not claim one-to-one parity
    /// with [`DocModel::blocks`]: a direct content control may contain several
    /// modeled blocks. The same structural hazard preflight used by move/remove is
    /// applied, so opaque direct children or cross-block ranges return an error.
    #[cfg(feature = "docx")]
    pub fn body_blocks(&self) -> Result<Vec<BodyBlockInfo>> {
        let d = self.docx_tree_editable_ref()?;
        let main_part = d.package.main_document_path();
        let raw = d
            .package
            .part(&main_part)
            .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?;
        let tree = xmltree::XmlTree::parse(&raw)?;
        let body = tree.wml_body_strict()?;
        let kinds = tree.wml_atomic_body_block_kinds_under(body)?;
        let mut blocks = Vec::new();
        blocks
            .try_reserve(kinds.len())
            .map_err(|_| Error::Docx("body block descriptor inventory: out of memory".into()))?;
        blocks.extend(
            kinds
                .into_iter()
                .enumerate()
                .map(|(index, kind)| BodyBlockInfo {
                    index,
                    kind: match kind {
                        xmltree::WmlAtomicBodyBlockKind::Paragraph => BodyBlockKind::Paragraph,
                        xmltree::WmlAtomicBodyBlockKind::Table => BodyBlockKind::Table,
                        xmltree::WmlAtomicBodyBlockKind::ContentControl => {
                            BodyBlockKind::ContentControl
                        }
                    },
                }),
        );
        Ok(blocks)
    }

    /// **Package-preserving structural edit: insert one plain top-level paragraph.**
    ///
    /// `block_index` is a position in the current [`Document::body_blocks`] space:
    /// `0..=body_blocks().len()`. A position below the block count inserts
    /// immediately before that atomic direct `w:p`, `w:tbl`, or `w:sdt`; the
    /// block-count position appends before direct final `w:sectPr`.
    ///
    /// `text` is encoded as one unstyled WordprocessingML paragraph using the same
    /// escaping and significant-whitespace rules as other package-preserving text
    /// edits. Tabs become `w:tab`, line feeds become `w:br`, carriage returns and
    /// XML-forbidden controls are omitted, and an empty result inserts a blank
    /// `w:p`. Rich paragraph properties, numbering, fields, bookmarks, revisions,
    /// relationships, nested containers, and other story parts are intentionally
    /// outside this method.
    ///
    /// The same conservative structural preflight as move/remove rejects opaque
    /// direct body elements and malformed or cross-block ranges/complex fields.
    /// Read views remain stale until explicitly refreshed or reopened. On any
    /// error the retained package is unchanged.
    #[cfg(feature = "docx")]
    pub fn insert_body_paragraph(&mut self, block_index: usize, text: &str) -> Result<()> {
        let d = self.docx_tree_editable()?;
        edit_docx_atomic_body_block(
            d,
            AtomicBodyBlockEdit::InsertParagraph { block_index, text },
        )
    }

    /// **Package-preserving structural edit: remove one atomic top-level body block.**
    /// `block_index` addresses direct `w:p`, `w:tbl`, and `w:sdt` children of the
    /// main `.docx` body in source order. The exact XML subtree is removed; every
    /// other package part and sibling subtree is preserved.
    ///
    /// The edit is intentionally conservative. It rejects opaque direct body
    /// elements, malformed or cross-block ranges/complex fields, and any block
    /// carrying section properties. The read model and text views remain stale
    /// until explicitly refreshed or reopened. When the removed subtree no longer
    /// references an internal image relationship, an unreachable `word/media/*`
    /// target is pruned only when no other retained relationship points at it;
    /// other relationship kinds and shared media remain preserved. On any error
    /// the document is unchanged.
    #[cfg(feature = "docx")]
    pub fn remove_body_block(&mut self, block_index: usize) -> Result<()> {
        let d = self.docx_tree_editable()?;
        edit_docx_atomic_body_block(d, AtomicBodyBlockEdit::Remove { block_index })
    }

    /// **Package-preserving structural edit: move one atomic top-level body block.**
    /// `from_index` and `to_index` address direct `w:p`, `w:tbl`, and `w:sdt`
    /// children in source order; `to_index` is the block's final zero-based
    /// position. The exact subtree moves without regenerating its content.
    ///
    /// Moves across blocks carrying section properties, opaque body children,
    /// and malformed or cross-block ranges/complex fields are rejected. A validated
    /// same-index move is a no-op and does not promote or dirty `document.xml`.
    /// Read views remain stale until explicitly refreshed or reopened. On any error
    /// the document is unchanged.
    #[cfg(feature = "docx")]
    pub fn move_body_block(&mut self, from_index: usize, to_index: usize) -> Result<()> {
        let d = self.docx_tree_editable()?;
        edit_docx_atomic_body_block(
            d,
            AtomicBodyBlockEdit::Move {
                from_index,
                to_index,
            },
        )
    }

    /// **Package-preserving edit: accept tracked body/note/header/footer revisions.** In
    /// `word/document.xml`'s body, existing footnote/endnote parts, and referenced
    /// header/footer parts, this
    /// unwraps accepted current-content revision containers (`w:ins`,
    /// `w:moveTo`), removes rejected old-content containers (`w:del`,
    /// `w:moveFrom`), and drops tracked property-change history such as
    /// `w:pPrChange`/`w:rPrChange` while preserving the current properties.
    ///
    /// This is a focused body/note/header/footer edit, not a full Word review engine for every
    /// package part. It is transactional and returns the number of revision
    /// elements removed or unwrapped. Read views remain stale until explicitly
    /// refreshed or reopened. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn accept_all_revisions(&mut self) -> Result<usize> {
        let d = self.docx_tree_editable()?;
        edit_docx_revisions(d, RevisionEditMode::Accept)
    }

    /// **Package-preserving edit: reject tracked body/note/header/footer revisions.** In
    /// `word/document.xml`'s body, existing footnote/endnote parts, and referenced
    /// header/footer parts, this
    /// removes inserted current-content revision containers (`w:ins`,
    /// `w:moveTo`), unwraps rejected old-content containers (`w:del`,
    /// `w:moveFrom`), normalizes kept `w:delText` nodes back to `w:t`, and drops
    /// tracked property-change history such as `w:pPrChange`/`w:rPrChange` while
    /// preserving the current properties.
    ///
    /// This is a focused body/note/header/footer edit, not a full Word review engine for every
    /// package part. It is transactional and returns the number of revision or
    /// revision-text elements removed, unwrapped, or normalized. Read views remain
    /// stale until explicitly refreshed or reopened. Available with the default
    /// `docx` feature.
    #[cfg(feature = "docx")]
    pub fn reject_all_revisions(&mut self) -> Result<usize> {
        let d = self.docx_tree_editable()?;
        edit_docx_revisions(d, RevisionEditMode::Reject)
    }

    /// **Element-tree editing: rewrite a body field's cached visible result.** The
    /// zero-based `field_index` is the same accepted-current order as the body
    /// field entries returned by [`Document::fields`]. Simple fields (`w:fldSimple`)
    /// and common complex fields (`begin` / `separate` / `end`) are supported; only
    /// cached result `w:t` nodes are changed, never the field instruction.
    ///
    /// This is a preservation edit: unmodeled field markup and surrounding package
    /// parts are kept, and the edit is transactional. Like other element-tree edits,
    /// read views remain stale until explicitly refreshed or reopened. Available with
    /// the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn set_field_result(&mut self, field_index: usize, result: &str) -> Result<()> {
        let d = self.docx_tree_editable()?;
        let target = FieldStoryTarget::body(d.package.main_document_path());
        set_field_result_in_story(
            d,
            &target,
            field_index,
            result,
            "set_field_result",
            "the editable body field range",
        )
    }

    /// **Element-tree editing: rewrite one explicit story part's cached field
    /// result.** The zero-based `field_index` is obtained from
    /// [`Document::fields_in_part`] for the same `part_name`.
    ///
    /// The supported story parts and accepted-current selection rules are the
    /// same as [`Document::fields_in_part`]. Only cached result `w:t` content is
    /// changed; instructions, note separator entries, untaken compatibility
    /// branches, and every other package part are preserved. The edit is
    /// transactional, and read views remain stale until explicitly refreshed or
    /// reopened.
    #[cfg(feature = "docx")]
    pub fn set_field_result_in_part(
        &mut self,
        part_name: &str,
        field_index: usize,
        result: &str,
    ) -> Result<()> {
        let d = self.docx_tree_editable()?;
        let target =
            explicit_field_story_target(&d.package, part_name, "set_field_result_in_part")?;
        let range = format!("the editable field range for {part_name:?}");
        set_field_result_in_story(
            d,
            &target,
            field_index,
            result,
            "set_field_result_in_part",
            &range,
        )
    }

    /// **Template-fill edit: replace body content-control text by tag.** Finds
    /// accepted-current body `w:sdt` content controls whose `w:sdtPr/w:tag/@w:val`
    /// exactly equals `tag`, replaces each matching control's visible
    /// WordprocessingML `w:t` content with `text`, and preserves the
    /// content-control metadata and surrounding package. Returns the number of
    /// content controls filled.
    ///
    /// This is intentionally focused on plain-text template fields represented by
    /// content controls. It does not remove the controls, alter aliases/tags, or
    /// evaluate data binding. Tabs and newlines become inline WordprocessingML
    /// `w:tab` and text-wrapping `w:br` elements in the first existing run;
    /// page/column breaks and other run objects are preserved. For a record of
    /// tag/value pairs, use
    /// [`Document::fill_content_controls_by_tag`]. Read views remain stale until
    /// explicitly refreshed or reopened. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn fill_content_control_by_tag(&mut self, tag: &str, text: &str) -> Result<usize> {
        self.fill_content_controls_by_tag_impl(
            vec![(tag.to_string(), text.to_string())],
            "fill_content_control_by_tag",
        )
    }

    /// **Template-fill edit: replace multiple body content controls by tag.**
    /// Each `(tag, text)` pair fills every accepted-current body `w:sdt` content
    /// control whose `w:sdtPr/w:tag/@w:val` exactly equals `tag`. All fills are
    /// validated first and then committed as one package-preserving edit. Missing
    /// tags are ignored, and the return value is the number of content controls
    /// filled.
    ///
    /// Duplicate input tags are rejected so callers do not accidentally depend on
    /// ordering. Use repeated content controls with the same tag when one value
    /// should populate several template locations. Tabs and newlines become inline
    /// `w:tab` and text-wrapping `w:br` elements; later fills clear those generated
    /// markers, and marker-only values retain an empty `w:t` refill anchor. Available
    /// with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn fill_content_controls_by_tag<I, K, V>(&mut self, values: I) -> Result<usize>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        let entries = values
            .into_iter()
            .map(|(tag, text)| (tag.as_ref().to_string(), text.as_ref().to_string()))
            .collect();
        self.fill_content_controls_by_tag_impl(entries, "fill_content_controls_by_tag")
    }

    /// **Template-fill edit: fill logical template fields by name.** Each
    /// `(name, text)` pair fills every body, real footnote/endnote, or
    /// accepted-current referenced header/footer content control whose
    /// `w:sdtPr/w:tag/@w:val` exactly equals `name` and every matching
    /// `MERGEFIELD` in those same story regions. Cached merge-field result text is
    /// replaced while the field instruction markup is preserved; note separator
    /// boilerplate is not edited.
    ///
    /// All fills are validated first and then committed as one
    /// package-preserving edit. Missing names are ignored, and the return value is
    /// the number of template locations filled. Duplicate input names are
    /// rejected so callers do not accidentally depend on ordering. Tabs and
    /// newlines become inline `w:tab` and text-wrapping `w:br` elements in the
    /// existing result run; repeated fills remove those generated markers while
    /// preserving page/column breaks and other run objects. Read views remain stale
    /// until explicitly refreshed or reopened. Available with the default `docx`
    /// feature.
    #[cfg(feature = "docx")]
    pub fn fill_template_fields<I, K, V>(&mut self, values: I) -> Result<usize>
    where
        I: IntoIterator<Item = (K, V)>,
        K: AsRef<str>,
        V: AsRef<str>,
    {
        let entries = values
            .into_iter()
            .map(|(name, text)| (name.as_ref().to_string(), text.as_ref().to_string()))
            .collect();
        self.fill_template_fields_impl(entries, "fill_template_fields")
    }

    #[cfg(feature = "docx")]
    fn fill_content_controls_by_tag_impl(
        &mut self,
        entries: Vec<(String, String)>,
        caller: &str,
    ) -> Result<usize> {
        if entries.is_empty() {
            return Ok(0);
        }

        let mut seen_tags = std::collections::HashSet::new();
        for (tag, _) in &entries {
            if tag.is_empty() {
                return Err(Error::Docx(format!("{caller}: tag must not be empty")));
            }
            if !seen_tags.insert(tag.as_str()) {
                return Err(Error::Docx(format!("{caller}: duplicate tag {tag:?}")));
            }
        }

        let d = self.docx_tree_editable()?;
        let main_part = d.package.main_document_path();
        let raw = d
            .package
            .part(&main_part)
            .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?;
        let probe = xmltree::XmlTree::parse(&raw)?;
        let probe_body = probe.wml_body_strict()?;
        let mut matched = Vec::new();
        for (entry_index, (tag, _)) in entries.iter().enumerate() {
            for group in probe.wml_content_control_text_groups_by_tag_under(probe_body, tag) {
                if group.text_runs().is_empty() {
                    return Err(Error::Docx(format!(
                        "{caller}: content control tag {tag:?} has no visible text"
                    )));
                }
                matched.push((entry_index, group));
            }
        }
        if matched.is_empty() {
            return Ok(0);
        }

        let mut seen_runs = std::collections::HashSet::new();
        for (_, group) in &matched {
            for &id in group.text_runs().iter().chain(group.marker_nodes().iter()) {
                if !seen_runs.insert(id) {
                    return Err(Error::Docx(format!(
                        "{caller}: requested tags overlap in nested content controls"
                    )));
                }
            }
        }

        let new_nodes = matched
            .iter()
            .try_fold(0usize, |total, (entry_index, group)| {
                wml_grouped_template_text_replacement_new_nodes(
                    &probe,
                    group,
                    &entries[*entry_index].1,
                )
                .map(|count| total.saturating_add(count))
            })?;
        let live_count = d
            .package
            .part_tree_ref(&main_part)
            .map_or(probe.node_count(), |t| t.node_count());
        if live_count.saturating_add(new_nodes) > xmltree::node_budget() {
            return Err(Error::Docx(format!(
                "{caller}: edit would exceed the node budget"
            )));
        }

        if matched.iter().any(|(entry_index, runs)| {
            let text = &entries[*entry_index].1;
            wml_replacement_needs_space_attr_preflight(text)
                && runs
                    .text_runs()
                    .first()
                    .is_some_and(|&id| !probe.can_set_attr(id, b"xml:space"))
        }) {
            return Err(Error::Docx(format!(
                "{caller}: edit would exceed an element's attribute budget"
            )));
        }

        let mut pkg = d.package.clone();
        {
            let tree = pkg.part_tree_mut(&main_part)?;
            let body = tree.wml_body_strict()?;
            let mut replacements = Vec::new();
            for (entry_index, (tag, _)) in entries.iter().enumerate() {
                for group in tree.wml_content_control_text_groups_by_tag_under(body, tag) {
                    if group.text_runs().is_empty() {
                        return Err(Error::Docx(format!(
                            "{caller}: content control tag {tag:?} has no visible text"
                        )));
                    }
                    replacements.push((entry_index, group));
                }
            }
            tree.prepare_wml_text_groups_for_replacement(
                replacements.iter().map(|(_, group)| group),
            )?;
            for (entry_index, group) in replacements {
                set_wml_template_text_runs(
                    tree,
                    group.into_replacement_text_runs(),
                    &entries[entry_index].1,
                )?;
            }
        }
        pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
        let changed = matched.len();
        commit_docx_package(d, pkg)?;
        Ok(changed)
    }

    #[cfg(feature = "docx")]
    fn fill_template_fields_impl(
        &mut self,
        entries: Vec<(String, String)>,
        caller: &str,
    ) -> Result<usize> {
        if entries.is_empty() {
            return Ok(0);
        }

        let mut seen_names = std::collections::HashSet::new();
        for (name, _) in &entries {
            if name.is_empty() {
                return Err(Error::Docx(format!(
                    "{caller}: field name must not be empty"
                )));
            }
            if !seen_names.insert(name.as_str()) {
                return Err(Error::Docx(format!(
                    "{caller}: duplicate field name {name:?}"
                )));
            }
        }

        let d = self.docx_tree_editable()?;
        let main_part = d.package.main_document_path();
        let raw = d
            .package
            .part(&main_part)
            .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?;
        let probe = xmltree::XmlTree::parse(&raw)?;
        let probe_body = probe.wml_body_strict()?;
        let body_field_instructions = probe.wml_field_instructions_under(probe_body);

        let mut matched_runs = Vec::new();
        for (entry_index, (name, _)) in entries.iter().enumerate() {
            for group in probe.wml_content_control_text_groups_by_tag_under(probe_body, name) {
                if group.text_runs().is_empty() {
                    return Err(Error::Docx(format!(
                        "{caller}: template field {name:?} has no visible text"
                    )));
                }
                matched_runs.push((entry_index, group));
            }
        }

        let mut matched_fields = Vec::new();
        for (field_index, instruction) in body_field_instructions.iter().enumerate() {
            let Some(name) = merge_field_name(instruction) else {
                continue;
            };
            let Some(entry_index) = entries
                .iter()
                .position(|(entry_name, _)| entry_name == &name)
            else {
                continue;
            };
            let group = probe
                .wml_field_result_text_group_under(probe_body, field_index)
                .ok_or_else(|| {
                    Error::Docx(format!(
                        "{caller}: merge field {name:?} has no cached result"
                    ))
                })?;
            if group.text_runs().is_empty() {
                return Err(Error::Docx(format!(
                    "{caller}: merge field {name:?} has no cached result text"
                )));
            }
            matched_fields.push((field_index, entry_index));
            matched_runs.push((entry_index, group));
        }

        let story_targets = note_part_targets()
            .into_iter()
            .map(StoryTemplateTarget::from)
            .chain(
                header_footer_targets(&d.package)
                    .into_iter()
                    .map(StoryTemplateTarget::from),
            );
        let mut matched_story_content_targets = Vec::new();
        let mut matched_story_content_count = 0usize;
        let mut matched_story_fields = Vec::new();
        for target in story_targets {
            let Some(part_match) =
                collect_story_template_match(&d.package, target, &entries, caller)?
            else {
                continue;
            };
            if part_match.content_count > 0 {
                matched_story_content_count += part_match.content_count;
                matched_story_content_targets.push(part_match.target.clone());
            }
            for (field_index, entry_index) in part_match.fields {
                matched_story_fields.push((part_match.target.clone(), field_index, entry_index));
            }
        }

        let changed = matched_runs.len() + matched_story_content_count + matched_story_fields.len();
        if changed == 0 {
            return Ok(0);
        }

        if !matched_runs.is_empty() {
            let mut seen_runs = std::collections::HashSet::new();
            for (_, group) in &matched_runs {
                for &id in group.text_runs().iter().chain(group.marker_nodes().iter()) {
                    if !seen_runs.insert(id) {
                        return Err(Error::Docx(format!(
                            "{caller}: requested template fields overlap"
                        )));
                    }
                }
            }

            let new_nodes =
                matched_runs
                    .iter()
                    .try_fold(0usize, |total, (entry_index, group)| {
                        wml_grouped_template_text_replacement_new_nodes(
                            &probe,
                            group,
                            &entries[*entry_index].1,
                        )
                        .map(|count| total.saturating_add(count))
                    })?;
            let live_count = d
                .package
                .part_tree_ref(&main_part)
                .map_or(probe.node_count(), |t| t.node_count());
            if live_count.saturating_add(new_nodes) > xmltree::node_budget() {
                return Err(Error::Docx(format!(
                    "{caller}: edit would exceed the node budget"
                )));
            }

            if matched_runs.iter().any(|(entry_index, group)| {
                let text = &entries[*entry_index].1;
                wml_replacement_needs_space_attr_preflight(text)
                    && group
                        .text_runs()
                        .first()
                        .is_some_and(|&id| !probe.can_set_attr(id, b"xml:space"))
            }) {
                return Err(Error::Docx(format!(
                    "{caller}: edit would exceed an element's attribute budget"
                )));
            }
        }

        let mut pkg = d.package.clone();
        if !matched_runs.is_empty() {
            {
                let tree = pkg.part_tree_mut(&main_part)?;
                let body = tree.wml_body_strict()?;
                let mut replacements = Vec::new();
                for (entry_index, (name, _)) in entries.iter().enumerate() {
                    for group in tree.wml_content_control_text_groups_by_tag_under(body, name) {
                        if group.text_runs().is_empty() {
                            return Err(Error::Docx(format!(
                                "{caller}: template field {name:?} has no visible text"
                            )));
                        }
                        replacements.push((entry_index, group));
                    }
                }
                for (field_index, entry_index) in &matched_fields {
                    let name = &entries[*entry_index].0;
                    let group = tree
                        .wml_field_result_text_group_under(body, *field_index)
                        .ok_or_else(|| {
                            Error::Docx(format!(
                                "{caller}: merge field {name:?} has no cached result"
                            ))
                        })?;
                    if group.text_runs().is_empty() {
                        return Err(Error::Docx(format!(
                            "{caller}: merge field {name:?} has no cached result text"
                        )));
                    }
                    replacements.push((*entry_index, group));
                }
                tree.prepare_wml_text_groups_for_replacement(
                    replacements.iter().map(|(_, group)| group),
                )?;
                for (entry_index, group) in replacements {
                    set_wml_template_text_runs(
                        tree,
                        group.into_replacement_text_runs(),
                        &entries[entry_index].1,
                    )?;
                }
            }
            pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
        }

        for target in &matched_story_content_targets {
            {
                let tree = pkg.part_tree_mut(&target.part)?;
                let root = tree.wml_part_root_strict(&target.part, target.root_local)?;
                let roots = story_template_roots(tree, target, root);
                let mut replacements = Vec::new();
                for (entry_index, (name, _)) in entries.iter().enumerate() {
                    for &story_root in &roots {
                        for group in
                            tree.wml_content_control_text_groups_by_tag_under(story_root, name)
                        {
                            if group.text_runs().is_empty() {
                                return Err(Error::Docx(format!(
                                    "{caller}: template field {name:?} has no visible text"
                                )));
                            }
                            replacements.push((entry_index, group));
                        }
                    }
                }
                tree.prepare_wml_text_groups_for_replacement(
                    replacements.iter().map(|(_, group)| group),
                )?;
                for (entry_index, group) in replacements {
                    set_wml_template_text_runs(
                        tree,
                        group.into_replacement_text_runs(),
                        &entries[entry_index].1,
                    )?;
                }
            }
            pkg.ensure_content_type(&target.part, target.content_type);
        }

        for (target, field_index, entry_index) in &matched_story_fields {
            {
                let tree = pkg.part_tree_mut(&target.part)?;
                let root = tree.wml_part_root_strict(&target.part, target.root_local)?;
                let roots = story_template_roots(tree, target, root);
                let name = &entries[*entry_index].0;
                let text = &entries[*entry_index].1;
                let group =
                    story_field_result_text_group(tree, &roots, *field_index).ok_or_else(|| {
                        Error::Docx(format!(
                            "{caller}: merge field {name:?} has no cached result"
                        ))
                    })?;
                if group.text_runs().is_empty() {
                    return Err(Error::Docx(format!(
                        "{caller}: merge field {name:?} has no cached result text"
                    )));
                }
                tree.prepare_wml_text_groups_for_replacement(std::iter::once(&group))?;
                set_wml_template_text_runs(tree, group.into_replacement_text_runs(), text)?;
            }
            pkg.ensure_content_type(&target.part, target.content_type);
        }
        commit_docx_package(d, pkg)?;
        Ok(changed)
    }

    /// **Package-preserving edit: retarget a body hyperlink.** The zero-based
    /// `hyperlink_index` is the accepted-current order of `w:hyperlink r:id="..."`
    /// elements in `word/document.xml` body order. Only relationship-backed external
    /// hyperlinks are supported; deleted/moved-from links, field-code hyperlinks,
    /// and internal anchors are left untouched.
    ///
    /// This rewrites the matching external hyperlink relationship target in
    /// `word/_rels/document.xml.rels` and leaves `word/document.xml` byte-preserved.
    /// If multiple body hyperlinks share the same relationship id, updating any one
    /// of those indexes updates the shared relationship. Read views remain stale
    /// until explicitly refreshed or reopened. Available with the default `docx`
    /// feature.
    #[cfg(feature = "docx")]
    pub fn set_hyperlink_target(&mut self, hyperlink_index: usize, target: &str) -> Result<()> {
        let d = self.docx_tree_editable()?;
        let main_part = d.package.main_document_path();
        let rids = body_hyperlink_rids(&d.package)?;
        let rid = rids.get(hyperlink_index).ok_or_else(|| {
            Error::Docx(format!("hyperlink index {hyperlink_index} out of range"))
        })?;

        let mut pkg = d.package.clone();
        pkg.set_external_relationship_target(&main_part, REL_HYPERLINK, rid.as_str(), target)?;
        commit_docx_package(d, pkg)?;
        Ok(())
    }

    /// **Element-tree editing: rewrite an existing `.docx` comment body.**
    /// Locates the `w:comment` with `w:id == comment_id` in `word/comments.xml`,
    /// replaces its cached visible `w:t` text with `text`, and preserves the
    /// comment's metadata, body anchors, and all other comments.
    ///
    /// This updates existing comments only. Creating a new comment requires
    /// coordinated body markers and relationships and is a separate edit surface.
    /// Read views remain stale until explicitly refreshed or reopened. Available with
    /// the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn set_comment_text(&mut self, comment_id: &str, text: &str) -> Result<()> {
        let d = self.docx_tree_editable()?;
        let mut pkg = d.package.clone();
        {
            let tree = pkg.part_tree_mut("word/comments.xml")?;
            let root = tree.wml_part_root_strict("word/comments.xml", b"comments")?;
            tree.set_wml_comment_text_under(root, comment_id, text)?;
        }
        pkg.ensure_content_type("word/comments.xml", CT_COMMENTS);
        commit_docx_package(d, pkg)?;
        Ok(())
    }

    /// **Package-preserving edit: add a `.docx` comment anchored to body text.**
    /// Finds the first accepted-current body `w:r` or adjacent body `w:r`
    /// sequence whose visible `w:t` text equals `anchor_text`, inserts comment
    /// range/reference markup around those runs, appends a new `w:comment` to
    /// `word/comments.xml`, and creates the comments part and document
    /// relationship if they are missing.
    ///
    /// This is intentionally conservative: it anchors whole adjacent runs, not an
    /// arbitrary character range inside a run. The returned string is the allocated
    /// comment id. Read views remain stale until explicitly refreshed or reopened.
    /// Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn add_comment_on_text(
        &mut self,
        anchor_text: &str,
        comment_text: &str,
        author: &str,
    ) -> Result<String> {
        if anchor_text.is_empty() {
            return Err(Error::Docx(
                "add_comment_on_text: anchor text must not be empty".into(),
            ));
        }
        let d = self.docx_tree_editable()?;
        let main_part = d.package.main_document_path();
        let id = next_comment_id(&d.package)?;
        let mut pkg = d.package.clone();

        if !pkg.has_part("word/comments.xml") {
            pkg.set_part(
                "word/comments.xml",
                comments_part_skeleton().to_vec(),
                Some(CT_COMMENTS),
            );
        } else {
            pkg.ensure_content_type("word/comments.xml", CT_COMMENTS);
        }
        pkg.ensure_relationship(&main_part, REL_COMMENTS, "word/comments.xml");

        {
            let tree = pkg.part_tree_mut(&main_part)?;
            let body = tree.wml_body_strict()?;
            tree.add_wml_comment_anchor_on_text(body, anchor_text, &id)?;
        }
        {
            let tree = pkg.part_tree_mut("word/comments.xml")?;
            let root = tree.wml_part_root_strict("word/comments.xml", b"comments")?;
            tree.append_wml_comment(root, &id, comment_text, author)?;
        }
        pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
        pkg.ensure_content_type("word/comments.xml", CT_COMMENTS);
        commit_docx_package(d, pkg)?;
        Ok(id)
    }

    /// **Element-tree editing: rewrite one existing `.docx` body table cell.**
    /// `table_index` and `row_index` are zero-based indexes into accepted-current
    /// top-level `w:tbl` elements in `word/document.xml`; `cell_index` is a
    /// zero-based logical column that accounts for horizontal `w:gridSpan`. A
    /// `row_index` inside a vertical `w:vMerge` continuation resolves to the
    /// restart/origin cell. The target cell's visible `w:t` content is replaced by
    /// `text` (or, for an empty cell with a `<w:p>` and no visible runs, a new
    /// `<w:r>` is appended to the first paragraph while preserving `<w:pPr>`);
    /// surrounding table structure and other cells are preserved.
    ///
    /// Cells containing fields, inline content controls, hyperlinks, comment
    /// anchors, or ruby annotations are rejected rather than silently
    /// overwritten. When a parent cell contains a nested table, only the parent's
    /// direct text is replaced; nested table content and structure remain
    /// untouched. Read views remain stale until explicitly refreshed or reopened.
    /// Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn set_table_cell_text(
        &mut self,
        table_index: usize,
        row_index: usize,
        cell_index: usize,
        text: &str,
    ) -> Result<()> {
        let d = self.docx_tree_editable()?;
        let main_part = d.package.main_document_path();
        let encoded_bytes = wml_encoded_run_text_bytes(text);
        if exceeds_part_byte_budget(encoded_bytes) {
            return Err(Error::Docx(format!(
                "part {main_part} exceeds the size budget"
            )));
        }
        let raw_len = d
            .package
            .part(&main_part)
            .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?
            .len();
        let mut pkg = d.package.clone();
        let mut mutated = false;
        {
            let tree = pkg.part_tree_mut(&main_part)?;
            let body = tree.wml_body_strict()?;
            match tree.wml_table_cell_edit_target_under(body, table_index, row_index, cell_index)? {
                xmltree::WmlTableCellEditTarget::Group(group) => {
                    let current_len: usize = group
                        .text_runs()
                        .iter()
                        .map(|&id| tree.text_of(id).len())
                        .sum();
                    let projected_part_bytes = raw_len
                        .saturating_sub(current_len)
                        .checked_add(encoded_bytes)
                        .ok_or_else(|| {
                            Error::Docx(format!("part {main_part} exceeds the size budget"))
                        })?;
                    if exceeds_part_byte_budget(projected_part_bytes) {
                        return Err(Error::Docx(format!(
                            "part {main_part} exceeds the size budget"
                        )));
                    }

                    let new_nodes =
                        wml_grouped_template_text_replacement_new_nodes(tree, &group, text)?;
                    if tree.node_count().saturating_add(new_nodes) > xmltree::node_budget() {
                        return Err(Error::Docx(
                            "set_table_cell_text: edit would exceed the node budget".into(),
                        ));
                    }

                    if wml_replacement_needs_space_attr_preflight(text)
                        && !tree.can_set_attr(group.text_runs()[0], b"xml:space")
                    {
                        return Err(Error::Docx(
                            "set_table_cell_text: edit would exceed an element's attribute budget"
                                .into(),
                        ));
                    }

                    tree.prepare_wml_text_groups_for_replacement(std::slice::from_ref(&group))?;
                    set_wml_template_text_runs(tree, group.into_replacement_text_runs(), text)?;
                    mutated = true;
                }
                xmltree::WmlTableCellEditTarget::EmptyParagraph {
                    paragraph,
                    marker_nodes,
                } => {
                    let projected_part_bytes =
                        raw_len.checked_add(encoded_bytes).ok_or_else(|| {
                            Error::Docx(format!("part {main_part} exceeds the size budget"))
                        })?;
                    if exceeds_part_byte_budget(projected_part_bytes) {
                        return Err(Error::Docx(format!(
                            "part {main_part} exceeds the size budget"
                        )));
                    }

                    let content_nodes = xmltree::wml_anchored_text_run_content_node_count(text)?;
                    if content_nodes > 0 {
                        let new_nodes = 1usize.saturating_add(content_nodes);
                        if tree.node_count().saturating_add(new_nodes) > xmltree::node_budget() {
                            return Err(Error::Docx(
                                "set_table_cell_text: edit would exceed the node budget".into(),
                            ));
                        }
                    }
                    if !marker_nodes.is_empty() {
                        tree.detach_wml_nodes(&marker_nodes)?;
                        mutated = true;
                    }
                    if content_nodes > 0 {
                        tree.insert_wml_run_into_paragraph(paragraph, text)?;
                        mutated = true;
                    }
                }
            }
        }
        if mutated {
            pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
            commit_docx_package(d, pkg)?;
        }
        Ok(())
    }

    /// **Package-preserving edit: add a `.docx` footnote anchored to body text.**
    /// Finds the first accepted-current body `w:r` or adjacent body `w:r`
    /// sequence whose visible `w:t` text equals `anchor_text`, inserts a
    /// `w:footnoteReference` run after the matched runs, appends a new real
    /// `w:footnote` to `word/footnotes.xml`, and creates the footnotes part,
    /// relationship, and content type if they are missing.
    ///
    /// This is intentionally conservative: it anchors whole adjacent runs, not an
    /// arbitrary character range inside a run. The returned string is the allocated
    /// footnote id. Read views remain stale until explicitly refreshed or reopened.
    /// Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn add_footnote_on_text(&mut self, anchor_text: &str, note_text: &str) -> Result<String> {
        if anchor_text.is_empty() {
            return Err(Error::Docx(
                "add_footnote_on_text: anchor text must not be empty".into(),
            ));
        }
        let d = self.docx_tree_editable()?;
        let main_part = d.package.main_document_path();
        let id = next_footnote_id(&d.package)?;
        let mut pkg = d.package.clone();

        if !pkg.has_part("word/footnotes.xml") {
            pkg.set_part(
                "word/footnotes.xml",
                footnotes_part_skeleton().to_vec(),
                Some(CT_FOOTNOTES),
            );
        } else {
            pkg.ensure_content_type("word/footnotes.xml", CT_FOOTNOTES);
        }
        pkg.ensure_relationship(&main_part, REL_FOOTNOTES, "word/footnotes.xml");

        {
            let tree = pkg.part_tree_mut(&main_part)?;
            let body = tree.wml_body_strict()?;
            tree.add_wml_footnote_reference_on_text(body, anchor_text, &id)?;
        }
        {
            let tree = pkg.part_tree_mut("word/footnotes.xml")?;
            let root = tree.wml_part_root_strict("word/footnotes.xml", b"footnotes")?;
            tree.append_wml_footnote(root, &id, note_text)?;
        }
        pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
        pkg.ensure_content_type("word/footnotes.xml", CT_FOOTNOTES);
        commit_docx_package(d, pkg)?;
        Ok(id)
    }

    /// **Package-preserving edit: add a `.docx` endnote anchored to body text.**
    /// Finds the first accepted-current body `w:r` or adjacent body `w:r`
    /// sequence whose visible `w:t` text equals `anchor_text`, inserts a
    /// `w:endnoteReference` run after the matched runs, appends a new real
    /// `w:endnote` to `word/endnotes.xml`, and creates the endnotes part,
    /// relationship, and content type if they are missing.
    ///
    /// This is intentionally conservative: it anchors whole adjacent runs, not an
    /// arbitrary character range inside a run. The returned string is the allocated
    /// endnote id. Read views remain stale until explicitly refreshed or reopened.
    /// Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn add_endnote_on_text(&mut self, anchor_text: &str, note_text: &str) -> Result<String> {
        if anchor_text.is_empty() {
            return Err(Error::Docx(
                "add_endnote_on_text: anchor text must not be empty".into(),
            ));
        }
        let d = self.docx_tree_editable()?;
        let main_part = d.package.main_document_path();
        let id = next_endnote_id(&d.package)?;
        let mut pkg = d.package.clone();

        if !pkg.has_part("word/endnotes.xml") {
            pkg.set_part(
                "word/endnotes.xml",
                endnotes_part_skeleton().to_vec(),
                Some(CT_ENDNOTES),
            );
        } else {
            pkg.ensure_content_type("word/endnotes.xml", CT_ENDNOTES);
        }
        pkg.ensure_relationship(&main_part, REL_ENDNOTES, "word/endnotes.xml");

        {
            let tree = pkg.part_tree_mut(&main_part)?;
            let body = tree.wml_body_strict()?;
            tree.add_wml_endnote_reference_on_text(body, anchor_text, &id)?;
        }
        {
            let tree = pkg.part_tree_mut("word/endnotes.xml")?;
            let root = tree.wml_part_root_strict("word/endnotes.xml", b"endnotes")?;
            tree.append_wml_endnote(root, &id, note_text)?;
        }
        pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
        pkg.ensure_content_type("word/endnotes.xml", CT_ENDNOTES);
        commit_docx_package(d, pkg)?;
        Ok(id)
    }

    /// **Element-tree editing: replace text in existing `.docx` footnotes and
    /// endnotes.** Finds visible `w:t` runs whose full text equals `old` in
    /// `word/footnotes.xml` and `word/endnotes.xml`, skips separator boilerplate
    /// notes, rewrites matches to `new`, and returns the number of runs changed.
    ///
    /// This edits existing notes only; creating notes and inserting body references
    /// is a separate structural edit surface. Read views remain stale until explicitly
    /// refreshed or reopened. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn replace_note_text(&mut self, old: &str, new: &str) -> Result<usize> {
        let d = self.docx_tree_editable()?;
        if old == new {
            return Ok(0);
        }

        let needs_space = new != new.trim_matches([' ', '\t', '\n', '\r']);
        let needs_markers = new.contains('\t') || new.contains('\n');
        let marker_node_count = if needs_markers {
            xmltree::wml_text_run_content_node_count(new)?
        } else {
            0
        };
        let mut editable_targets = Vec::new();
        let mut total_matches = 0usize;

        for target in note_part_targets() {
            let Some(raw) = d.package.part(target.part) else {
                continue;
            };
            let probe = xmltree::XmlTree::parse(&raw)?;
            let root = probe.wml_part_root_strict(target.part, target.root_local)?;
            let matched: Vec<_> = probe
                .wml_note_text_runs_under(root, target.note_local)
                .into_iter()
                .filter(|&id| probe.text_of(id) == old)
                .collect();
            if matched.is_empty() {
                continue;
            }

            let new_nodes = if needs_markers {
                marker_node_count.saturating_mul(matched.len())
            } else {
                matched
                    .iter()
                    .filter(|&&id| !probe.has_text_carrier(id))
                    .count()
            };
            let live_count = d
                .package
                .part_tree_ref(target.part)
                .map_or(probe.node_count(), |t| t.node_count());
            if live_count.saturating_add(new_nodes) > xmltree::node_budget() {
                return Err(Error::Docx(
                    "replace_note_text: edit would exceed the node budget".into(),
                ));
            }
            if !needs_markers
                && needs_space
                && matched
                    .iter()
                    .any(|&id| !probe.can_set_attr(id, b"xml:space"))
            {
                return Err(Error::Docx(
                    "replace_note_text: edit would exceed an element's attribute budget".into(),
                ));
            }

            total_matches += matched.len();
            editable_targets.push(target);
        }

        if total_matches == 0 {
            return Ok(0);
        }

        let mut pkg = d.package.clone();
        let mut changed = 0usize;
        for target in editable_targets {
            {
                let tree = pkg.part_tree_mut(target.part)?;
                let root = tree.wml_part_root_strict(target.part, target.root_local)?;
                for id in tree.wml_note_text_runs_under(root, target.note_local) {
                    if tree.text_of(id) == old {
                        if needs_markers {
                            tree.replace_wml_text_element_with_run_content(id, new)?;
                        } else {
                            tree.set_element_text(id, new)?;
                        }
                        changed += 1;
                    }
                }
            }
            pkg.ensure_content_type(target.part, target.content_type);
        }
        commit_docx_package(d, pkg)?;
        Ok(changed)
    }

    /// **Element-tree editing: replace text in accepted-current referenced headers and footers.**
    /// Finds `w:t` runs whose full text equals `old` in the header/footer parts
    /// accepted-current referenced from `word/document.xml`, rewrites them to
    /// `new`, and returns the number of runs changed. The main body and
    /// unreferenced or old-only header/footer parts are not touched.
    ///
    /// This uses the same package-preserving, transactional edit path as
    /// [`Document::replace_body_text`]. Read views such as [`Document::header_text`]
    /// remain stale until explicitly refreshed or reopened. Available with the
    /// default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn replace_header_footer_text(&mut self, old: &str, new: &str) -> Result<usize> {
        let d = self.docx_tree_editable()?;
        if old == new {
            return Ok(0);
        }

        let targets = header_footer_targets(&d.package);
        if targets.is_empty() {
            return Ok(0);
        }
        let mut editable_targets = Vec::new();
        let mut total_matches = 0usize;

        for target in &targets {
            let Some(raw) = d.package.part(&target.part) else {
                continue;
            };
            let probe = xmltree::XmlTree::parse(&raw)?;
            let root = probe.wml_part_root_strict(&target.part, target.root_local)?;
            let matched: Vec<_> = probe
                .wml_text_runs_under(root)
                .into_iter()
                .filter(|&id| probe.text_of(id) == old)
                .collect();
            if matched.is_empty() {
                continue;
            }

            let new_nodes = wml_single_text_run_replacement_new_nodes(&probe, &matched, new)?;
            let live_count = d
                .package
                .part_tree_ref(&target.part)
                .map_or(probe.node_count(), |t| t.node_count());
            if live_count.saturating_add(new_nodes) > xmltree::node_budget() {
                return Err(Error::Docx(
                    "replace_header_footer_text: edit would exceed the node budget".into(),
                ));
            }
            if wml_replacement_needs_space_attr_preflight(new)
                && matched
                    .iter()
                    .any(|&id| !probe.can_set_attr(id, b"xml:space"))
            {
                return Err(Error::Docx(
                    "replace_header_footer_text: edit would exceed an element's attribute budget"
                        .into(),
                ));
            }

            total_matches += matched.len();
            editable_targets.push(target.clone());
        }

        if total_matches == 0 {
            return Ok(0);
        }

        let mut pkg = d.package.clone();
        let mut changed = 0usize;
        for target in editable_targets {
            {
                let tree = pkg.part_tree_mut(&target.part)?;
                let root = tree.wml_part_root_strict(&target.part, target.root_local)?;
                for id in tree.wml_text_runs_under(root) {
                    if tree.text_of(id) == old {
                        set_wml_text_runs(tree, [id], new)?;
                        changed += 1;
                    }
                }
            }
            pkg.ensure_content_type(&target.part, target.content_type);
        }
        commit_docx_package(d, pkg)?;
        Ok(changed)
    }

    /// **Element-tree editing: replace text in one explicit existing
    /// WordprocessingML XML part.** `part_name` must be an existing conservative
    /// package path under `word/` ending in `.xml` and outside relationship parts
    /// (for example `word/header2.xml` or `word/styles.xml`). The method rewrites
    /// descendant WordprocessingML `w:t` runs whose full text equals `old` and returns
    /// the number of runs changed.
    ///
    /// Prefer specialized APIs such as [`Document::replace_body_text`] and
    /// [`Document::replace_header_footer_text`] when they match the job; this is an
    /// explicit escape hatch for parts the model does not yet expose semantically.
    /// The edit is transactional and does not infer or repair a part-specific content
    /// type. Read views remain stale until explicitly refreshed or reopened.
    /// Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn replace_text_in_part(&mut self, part_name: &str, old: &str, new: &str) -> Result<usize> {
        let d = self.docx_tree_editable()?;
        wml_xml_part_name(part_name, "replace_text_in_part")?;
        let raw = d.package.part(part_name).ok_or_else(|| {
            Error::Docx(format!("replace_text_in_part: missing part {part_name}"))
        })?;
        let probe = xmltree::XmlTree::parse(&raw)?;
        let root = probe.wml_any_part_root_strict(part_name)?;
        if old == new {
            return Ok(0);
        }

        let matched: Vec<_> = probe
            .wml_all_branch_text_runs_under(root)
            .into_iter()
            .filter(|&id| probe.text_of(id) == old)
            .collect();
        if matched.is_empty() {
            return Ok(0);
        }

        let new_nodes = wml_single_text_run_replacement_new_nodes(&probe, &matched, new)?;
        let live_count = d
            .package
            .part_tree_ref(part_name)
            .map_or(probe.node_count(), |t| t.node_count());
        if live_count.saturating_add(new_nodes) > xmltree::node_budget() {
            return Err(Error::Docx(
                "replace_text_in_part: edit would exceed the node budget".into(),
            ));
        }

        if wml_replacement_needs_space_attr_preflight(new)
            && matched
                .iter()
                .any(|&id| !probe.can_set_attr(id, b"xml:space"))
        {
            return Err(Error::Docx(
                "replace_text_in_part: edit would exceed an element's attribute budget".into(),
            ));
        }

        let mut pkg = d.package.clone();
        let tree = pkg.part_tree_mut(part_name)?;
        let root = tree.wml_any_part_root_strict(part_name)?;
        let mut changed = 0usize;
        for id in tree.wml_all_branch_text_runs_under(root) {
            if tree.text_of(id) == old {
                set_wml_text_runs(tree, [id], new)?;
                changed += 1;
            }
        }
        commit_docx_package(d, pkg)?;
        Ok(changed)
    }

    /// **Element-tree editing: append an inline PNG image** to the
    /// body, reconciling relationships transactionally — the media part, its
    /// `image/png` content-type, and a fresh non-colliding `rId` are added together,
    /// then a drawing paragraph referencing that `rId` (with a unique drawing id) is
    /// spliced into `w:body` **before** the final `w:sectPr`. Every existing
    /// part/relationship is preserved.
    ///
    /// `name` must be a plain `*.png` file name (no path separators or `..`) that does
    /// not already exist under `word/media/`. `png` is checked to be a structurally
    /// well-formed **PNG container** (signature/framing/CRCs/IHDR/ordering/zlib header,
    /// *not* a full image decode) so the declared `image/png` content type is honest.
    /// **Transactional:** all preconditions (name validity, PNG
    /// container validity, part not present, `w:body` exists, node budget) are checked
    /// before any mutation, so on error the document is unchanged. Like
    /// [`Document::replace_body_text`], this edits the package directly, so the
    /// `model()`/`images()`/`text()` read views remain stale until explicitly refreshed
    /// or reopened. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn add_image_png(&mut self, png: &[u8], name: &str) -> Result<()> {
        self.add_image_media(png, name, ImageMediaKind::Png, "add_image_png")
    }

    /// **Element-tree editing: append an inline JPEG image** to the body,
    /// reconciling the media part, `image/jpeg` content type, relationship, and
    /// drawing markup transactionally. This mirrors [`Document::add_image_png`]
    /// for plain `*.jpg`/`*.jpeg` names and structurally validated JPEG bytes.
    ///
    /// The validation is a bounded container check (SOI/EOI, segment framing,
    /// dimensions in a SOF marker, and an SOS scan start), not a full JPEG decode.
    /// Read views remain stale until explicitly refreshed or reopened. Available with
    /// the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn add_image_jpeg(&mut self, jpeg: &[u8], name: &str) -> Result<()> {
        self.add_image_media(jpeg, name, ImageMediaKind::Jpeg, "add_image_jpeg")
    }

    /// **Element-tree editing: append an inline GIF image** to the body,
    /// reconciling the media part, `image/gif` content type, relationship, and
    /// drawing markup transactionally. This mirrors [`Document::add_image_png`]
    /// for plain `*.gif` names and bounded structural GIF validation.
    ///
    /// The validation checks GIF87a/GIF89a framing, non-zero logical-screen
    /// dimensions, at least one image descriptor, and a final trailer; it does
    /// not decode LZW image data. Read views remain stale until explicitly refreshed
    /// or reopened. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn add_image_gif(&mut self, gif: &[u8], name: &str) -> Result<()> {
        self.add_image_media(gif, name, ImageMediaKind::Gif, "add_image_gif")
    }

    /// **Element-tree editing: append an inline BMP image** to the body,
    /// reconciling the media part, `image/bmp` content type, relationship, and
    /// drawing markup transactionally. This mirrors [`Document::add_image_png`]
    /// for plain `*.bmp` names and bounded structural BMP validation.
    ///
    /// The validation checks the BMP file header, BITMAPINFOHEADER dimensions,
    /// plane count, bit depth, and uncompressed pixel-data offset; it does not
    /// decode pixel rows. Read views remain stale until explicitly refreshed or
    /// reopened. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn add_image_bmp(&mut self, bmp: &[u8], name: &str) -> Result<()> {
        self.add_image_media(bmp, name, ImageMediaKind::Bmp, "add_image_bmp")
    }

    /// **Element-tree editing: append an inline TIFF image** to the body,
    /// reconciling the media part, `image/tiff` content type, relationship, and
    /// drawing markup transactionally. This mirrors [`Document::add_image_png`]
    /// for plain `*.tif` / `*.tiff` names and bounded structural TIFF dimension
    /// parsing.
    ///
    /// The validation checks a classic TIFF header and first IFD
    /// `ImageWidth`/`ImageLength` tags; it does not decode image data. Read
    /// views remain stale until explicitly refreshed or reopened. Available with the
    /// default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn add_image_tiff(&mut self, tiff: &[u8], name: &str) -> Result<()> {
        self.add_image_media(tiff, name, ImageMediaKind::Tiff, "add_image_tiff")
    }

    /// **Element-tree editing: append an inline WebP image** to the body,
    /// reconciling the media part, `image/webp` content type, relationship, and
    /// drawing markup transactionally. This mirrors [`Document::add_image_png`]
    /// for plain `*.webp` names and bounded structural WebP dimension parsing.
    ///
    /// The validation checks the RIFF/WebP container and supported VP8/VP8L/VP8X
    /// size headers; it does not decode image data. Read views remain stale until
    /// explicitly refreshed or reopened. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn add_image_webp(&mut self, webp: &[u8], name: &str) -> Result<()> {
        self.add_image_media(webp, name, ImageMediaKind::Webp, "add_image_webp")
    }

    /// **Package-preserving edit: replace an existing PNG media part.** `name`
    /// is the plain file name of an existing part under `word/media/` (for example
    /// `image1.png`). The new bytes must be a structurally valid PNG container; the
    /// existing body markup and relationships keep pointing at the same part.
    ///
    /// This is intentionally a media-part replacement, not a layout rewrite: drawing
    /// extents, alt text, captions, and relationship ids are preserved. Read views
    /// such as [`Document::images`] remain stale until explicitly refreshed or
    /// reopened. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn replace_image_png(&mut self, png: &[u8], name: &str) -> Result<()> {
        self.replace_image_media(png, name, ImageMediaKind::Png, "replace_image_png")
    }

    /// **Package-preserving edit: replace an existing JPEG media part.** `name`
    /// is the plain file name of an existing part under `word/media/` (for example
    /// `photo.jpg` or `photo.jpeg`). The new bytes must be a structurally valid
    /// JPEG container; existing drawing markup and relationships keep pointing at
    /// the same part. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn replace_image_jpeg(&mut self, jpeg: &[u8], name: &str) -> Result<()> {
        self.replace_image_media(jpeg, name, ImageMediaKind::Jpeg, "replace_image_jpeg")
    }

    /// **Package-preserving edit: replace an existing GIF media part.** `name`
    /// is the plain file name of an existing part under `word/media/` (for
    /// example `anim.gif`). The new bytes must be a structurally valid GIF
    /// container; existing drawing markup and relationships keep pointing at the
    /// same part. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn replace_image_gif(&mut self, gif: &[u8], name: &str) -> Result<()> {
        self.replace_image_media(gif, name, ImageMediaKind::Gif, "replace_image_gif")
    }

    /// **Package-preserving edit: replace an existing BMP media part.** `name`
    /// is the plain file name of an existing part under `word/media/` (for
    /// example `bitmap.bmp`). The new bytes must be a structurally valid BMP
    /// container; existing drawing markup and relationships keep pointing at the
    /// same part. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn replace_image_bmp(&mut self, bmp: &[u8], name: &str) -> Result<()> {
        self.replace_image_media(bmp, name, ImageMediaKind::Bmp, "replace_image_bmp")
    }

    /// **Package-preserving edit: replace an existing TIFF media part.** `name`
    /// is the plain file name of an existing part under `word/media/` (for
    /// example `scan.tiff`). The new bytes must be a structurally valid classic
    /// TIFF with first-IFD dimensions; existing drawing markup and relationships
    /// keep pointing at the same part. Available with the default `docx`
    /// feature.
    #[cfg(feature = "docx")]
    pub fn replace_image_tiff(&mut self, tiff: &[u8], name: &str) -> Result<()> {
        self.replace_image_media(tiff, name, ImageMediaKind::Tiff, "replace_image_tiff")
    }

    /// **Package-preserving edit: replace an existing WebP media part.** `name`
    /// is the plain file name of an existing part under `word/media/` (for
    /// example `picture.webp`). The new bytes must be a structurally valid WebP
    /// container; existing drawing markup and relationships keep pointing at the
    /// same part. Available with the default `docx` feature.
    #[cfg(feature = "docx")]
    pub fn replace_image_webp(&mut self, webp: &[u8], name: &str) -> Result<()> {
        self.replace_image_media(webp, name, ImageMediaKind::Webp, "replace_image_webp")
    }

    #[cfg(feature = "docx")]
    fn add_image_media(
        &mut self,
        bytes: &[u8],
        name: &str,
        kind: ImageMediaKind,
        op: &str,
    ) -> Result<()> {
        // Reject an oversized image FIRST — a cheap length check before the linear
        // format scan, matching the per-part budget `save()` enforces.
        if bytes.len() as u64 > opc::max_part() {
            return Err(Error::Docx(format!(
                "{op}: image exceeds the per-part size budget"
            )));
        }
        // Then validate the bytes are a structurally well-formed container, so the
        // declared image content type is not a lie.
        if !kind.is_valid(bytes) {
            return Err(Error::Docx(format!(
                "{op}: bytes are not a structurally-valid {} container",
                kind.label()
            )));
        }
        let d = self.docx_tree_editable()?;
        let part = image_media_part_name(name, kind, op)?;
        if d.package.has_part(&part) {
            return Err(Error::Docx(format!("media part {part} already exists")));
        }
        let (cx, cy) = kind.extent_emu(bytes);
        // Preflight WITHOUT promoting: read the live tree if `document.xml` is already
        // promoted (a prior edit) so the node count includes any detached nodes; else
        // parse a throwaway copy (a still-`Raw` part was never edited, so a fresh parse
        // has the same count). This keeps the budget accurate AND leaves a still-`Raw`
        // part untouched on failure (no canonicalizing promotion) — fully transactional.
        // `wml_body_strict` rejects a multi-root / non-`w:document` part before any mutation
        // (transactional preflight), so a malformed `document.xml` stays passthrough-only.
        let main_part = d.package.main_document_path();
        let (draw_id, live_count) = match d.package.part_tree_ref(&main_part) {
            Some(t) => {
                t.wml_body_strict()?;
                (t.fresh_drawing_id(), t.node_count())
            }
            None => {
                let raw = d
                    .package
                    .part(&main_part)
                    .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?;
                let t = xmltree::XmlTree::parse(&raw)?;
                t.wml_body_strict()?;
                (t.fresh_drawing_id(), t.node_count())
            }
        };
        // The fragment's node count is independent of the (not-yet-allocated) rId, so a
        // placeholder is fine for the budget check.
        let frag_probe = image_paragraph_xml("rIdPENDING", cx, cy, draw_id);
        let frag_nodes = xmltree::XmlTree::parse(frag_probe.as_bytes())?.node_count();
        if live_count.saturating_add(frag_nodes) > xmltree::node_budget() {
            return Err(Error::Docx(format!(
                "{op}: edit would exceed the node budget"
            )));
        }

        // Commit on a CLONE, swapped in only after every step succeeds. The budget is
        // preflighted, but the underlying tree edits are now fallible (`XmlTree::push` uses
        // `try_reserve`), so a genuine out-of-memory after `add_related_part` could
        // otherwise leave an orphaned media part + relationship. Building on a clone keeps
        // the documented guarantee literally true: on ANY error the document is unchanged.
        let mut pkg = d.package.clone();
        let rid = pkg.add_related_part(
            &main_part,
            REL_IMAGE,
            &part,
            Some(kind.content_type()),
            bytes.to_vec(),
        );
        let frag = image_paragraph_xml(&rid, cx, cy, draw_id);
        let tree = pkg.part_tree_mut(&main_part)?;
        let body = tree.wml_body_strict()?;
        tree.insert_fragment_before_ns_local(body, frag.as_bytes(), xmltree::WML_NS, b"sectPr")?;
        // Guarantee the edited main document part is typed as the WML main document on save.
        pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
        commit_docx_package(d, pkg)?;
        Ok(())
    }

    #[cfg(feature = "docx")]
    fn replace_image_media(
        &mut self,
        bytes: &[u8],
        name: &str,
        kind: ImageMediaKind,
        op: &str,
    ) -> Result<()> {
        if bytes.len() as u64 > opc::max_part() {
            return Err(Error::Docx(format!(
                "{op}: image exceeds the per-part size budget"
            )));
        }
        if !kind.is_valid(bytes) {
            return Err(Error::Docx(format!(
                "{op}: bytes are not a structurally-valid {} container",
                kind.label()
            )));
        }
        let d = self.docx_tree_editable()?;
        let part = image_media_part_name(name, kind, op)?;
        if !d.package.has_part(&part) {
            return Err(Error::Docx(format!("media part {part} does not exist")));
        }

        let mut pkg = d.package.clone();
        pkg.set_part(&part, bytes.to_vec(), Some(kind.content_type()));
        // Validate the touched part's content type and write-side budgets before the
        // clone becomes authoritative, so a failed replacement leaves the document unchanged.
        commit_docx_package(d, pkg)?;
        Ok(())
    }

    /// Mutable `.docx` state for element-tree editing, refusing a `.doc` backend (no
    /// package to edit) or a package whose OPC metadata parsed lossily (editing would
    /// regenerate `[Content_Types].xml`/`.rels` from an incomplete view — the document
    /// still opens and round-trips raw, just can't be safely edited).
    #[cfg(feature = "docx")]
    fn docx_tree_editable(&mut self) -> Result<&mut docx::DocxState> {
        match &mut self.backend {
            Backend::Docx(d) => {
                ensure_docx_tree_editable(d)?;
                Ok(d)
            }
            Backend::Doc(_) | Backend::Word6(_) | Backend::Rtf(_) => Err(Error::Docx(
                "element-tree editing requires a .docx-backed document".into(),
            )),
        }
    }

    #[cfg(feature = "docx")]
    fn docx_tree_editable_ref(&self) -> Result<&docx::DocxState> {
        match &self.backend {
            Backend::Docx(d) => {
                ensure_docx_tree_editable(d)?;
                Ok(d)
            }
            Backend::Doc(_) | Backend::Word6(_) | Backend::Rtf(_) => Err(Error::Docx(
                "element-tree editing requires a .docx-backed document".into(),
            )),
        }
    }

    /// Test-only: the live `word/document.xml` arena node count (promotes the part),
    /// including any detached nodes a prior edit left — used to set a precise node
    /// budget for transactional-rollback tests.
    #[cfg(all(test, feature = "docx"))]
    pub(crate) fn docx_node_count(&mut self) -> usize {
        match &mut self.backend {
            Backend::Docx(d) => d
                .package
                .part_tree_mut("word/document.xml")
                .map(|t| t.node_count())
                .unwrap_or(0),
            Backend::Doc(_) | Backend::Word6(_) | Backend::Rtf(_) => 0,
        }
    }

    #[cfg(all(test, feature = "docx", feature = "render"))]
    pub(crate) fn docx_render_blocks(&self) -> Option<(Vec<Block>, Vec<Block>)> {
        match &self.backend {
            Backend::Docx(document) => Some(document.render_blocks()),
            Backend::Doc(_) | Backend::Word6(_) | Backend::Rtf(_) => None,
        }
    }

    #[cfg(feature = "render")]
    fn render_floating_shapes(&self) -> Vec<FloatingShape> {
        #[cfg(feature = "docx")]
        if let Backend::Docx(document) = &self.backend {
            if let Some(body) = &document.render_body {
                return body.floating_shapes.clone();
            }
        }
        self.floating_shapes()
    }

    /// Render this document to a **PDF** with native typesetting
    /// — `parley` lays out and shapes the text (Korean/CJK line-breaking and font
    /// fallback included) and `krilla` emits the PDF with subsetted embedded fonts
    /// and selectable text. Tables render as a real bordered grid with rich,
    /// shaded, vertically-aligned cells; paragraphs honor color/size/font, lists,
    /// and indentation; images are drawn. Available with the `render` feature
    /// (which raises the MSRV to 1.92).
    #[cfg(feature = "render")]
    pub fn to_pdf(&self) -> Vec<u8> {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::to_pdf_with_fonts_and_features_and_shapes(
                model,
                &[],
                features,
                &shapes,
                source_hints,
            )
        })
    }

    /// Fallible variant of [`Document::to_pdf`]. Available with the `render`
    /// feature.
    #[cfg(feature = "render")]
    pub fn try_to_pdf(&self) -> Result<Vec<u8>> {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::try_to_pdf_with_fonts_and_features_and_shapes(
                model,
                &[],
                features,
                &shapes,
                source_hints,
            )
        })
    }

    /// Render this document to PDF after registering caller-supplied font blobs.
    /// This is the opened-document counterpart to [`render_pdf_with_fonts`]: it
    /// keeps the same parsed-document model and lets callers provide fonts for
    /// headless/server environments. Available with the `render` feature.
    #[cfg(feature = "render")]
    pub fn to_pdf_with_fonts(&self, fonts: &[Vec<u8>]) -> Vec<u8> {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::to_pdf_with_fonts_and_features_and_shapes(
                model,
                fonts,
                features,
                &shapes,
                source_hints,
            )
        })
    }

    /// Fallible variant of [`Document::to_pdf_with_fonts`]. Available with the
    /// `render` feature.
    #[cfg(feature = "render")]
    pub fn try_to_pdf_with_fonts(&self, fonts: &[Vec<u8>]) -> Result<Vec<u8>> {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::try_to_pdf_with_fonts_and_features_and_shapes(
                model,
                fonts,
                features,
                &shapes,
                source_hints,
            )
        })
    }

    /// Return layout-derived page numbers from rwml's preview-grade pagination.
    ///
    /// This matches rwml's own PDF output, not Microsoft Word's pagination. Page
    /// indices are physical, 1-based page numbers; section page-number restarts
    /// and formats are intentionally not applied. The supplied fonts are used
    /// strictly: system fonts are disabled and only successfully registered
    /// caller bytes are considered. Available with the `render` feature.
    #[cfg(feature = "render")]
    pub fn layout_pages_with_fonts(&self, fonts: &[Vec<u8>]) -> Result<LayoutPages> {
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::layout_pages_with_fonts_and_pagination(model, fonts, source_hints, &shapes)
        })
    }

    /// Render this document to PDF and return renderer metrics/warnings produced
    /// by the same pagination pass. Uses the opened document's feature inventory
    /// so warnings can include unsupported preserved features that are not fully
    /// represented in [`DocModel`]. Available with the `render` feature.
    #[cfg(feature = "render")]
    pub fn to_pdf_with_report(&self) -> RenderedPdf {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::to_pdf_with_fonts_and_report_and_shapes(
                model,
                &[],
                features,
                &shapes,
                source_hints,
            )
        })
    }

    /// Render this document to PDF with caller-supplied fonts and return
    /// renderer metrics/warnings produced by the same pagination pass. Uses the
    /// opened document's feature inventory for unsupported preserved constructs.
    /// Available with the `render` feature.
    #[cfg(feature = "render")]
    pub fn to_pdf_with_fonts_and_report(&self, fonts: &[Vec<u8>]) -> RenderedPdf {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::to_pdf_with_fonts_and_report_and_shapes(
                model,
                fonts,
                features,
                &shapes,
                source_hints,
            )
        })
    }

    /// Fallible variant of [`Document::to_pdf_with_report`]. Available with the
    /// `render` feature.
    #[cfg(feature = "render")]
    pub fn try_to_pdf_with_report(&self) -> Result<RenderedPdf> {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::try_to_pdf_with_fonts_and_report_and_shapes(
                model,
                &[],
                features,
                &shapes,
                source_hints,
            )
        })
    }

    /// Fallible variant of [`Document::to_pdf_with_fonts_and_report`].
    /// Available with the `render` feature.
    #[cfg(feature = "render")]
    pub fn try_to_pdf_with_fonts_and_report(&self, fonts: &[Vec<u8>]) -> Result<RenderedPdf> {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::try_to_pdf_with_fonts_and_report_and_shapes(
                model,
                fonts,
                features,
                &shapes,
                source_hints,
            )
        })
    }

    /// Render this document using only caller-supplied fonts, without system fallback.
    ///
    /// Preserves the opened document's source layout hints and feature report.
    /// Returns an error if no supplied font can be registered, a registered face
    /// cannot be embedded, or a rendered glyph is missing from the font set.
    /// Caller families serve as script and emoji fallbacks in input order;
    /// undecodable blobs are ignored if another supplied font registers successfully.
    /// Available with the `render` feature.
    #[cfg(feature = "render")]
    pub fn try_to_pdf_with_fixed_fonts_and_report(&self, fonts: &[Vec<u8>]) -> Result<RenderedPdf> {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::try_to_pdf_with_fixed_fonts_and_report_and_shapes(
                model,
                fonts,
                features,
                &shapes,
                source_hints,
            )
        })
    }

    /// Render this document to PDF under caller-supplied [`RenderOptions`].
    /// Available with the `render` feature.
    ///
    /// # Errors
    ///
    /// Returns [`Error::Render`] if rendering exceeds the configured
    /// [`RenderLimits`], if PDF serialization fails, or if strict font mode
    /// rejects missing glyphs.
    ///
    /// # Examples
    ///
    /// ```no_run
    /// # fn main() -> rwml::Result<()> {
    /// let bytes = std::fs::read("report.docx").unwrap();
    /// let doc = rwml::Document::open(&bytes)?;
    /// let pdf = doc.to_pdf_with_options(&rwml::RenderOptions::new().with_max_pages(20))?;
    /// assert!(pdf.starts_with(b"%PDF"));
    /// # Ok(())
    /// # }
    /// ```
    #[cfg(feature = "render")]
    pub fn to_pdf_with_options(&self, options: &RenderOptions) -> Result<Vec<u8>> {
        self.to_pdf_with_options_and_report(options)
            .map(|rendered| rendered.pdf)
    }

    /// Render this document to PDF under caller-supplied [`RenderOptions`] and
    /// return renderer metrics and warnings produced by the same pagination pass.
    /// Available with the `render` feature.
    #[cfg(feature = "render")]
    pub fn to_pdf_with_options_and_report(&self, options: &RenderOptions) -> Result<RenderedPdf> {
        let features = self.report().features;
        let shapes = self.render_floating_shapes();
        self.with_render_model_and_hints(|model, source_hints| {
            render::try_to_pdf_with_options_and_report_and_shapes(
                model,
                options,
                features,
                &shapes,
                source_hints,
            )
        })
    }

    #[cfg(feature = "render")]
    pub(crate) fn with_render_model_and_hints<R>(
        &self,
        render_document: impl FnOnce(&DocModel, render::SourceRenderHints<'_>) -> R,
    ) -> R {
        match &self.backend {
            Backend::Doc(d) => {
                let assembled = legacy_build_output_from_doc_state(d);
                render_document(
                    &assembled.model,
                    render::SourceRenderHints {
                        pagination: &assembled.pagination_hints,
                        line_spacing: &assembled.line_spacing_hints,
                        column_break_offsets: &assembled.column_break_offsets,
                        section_column_gap_pt: &assembled.section_column_gap_pt,
                        section_column_layouts: &assembled.section_column_layouts,
                        section_column_separators: &assembled.section_column_separators,
                        section_column_rtl: &assembled.section_column_rtl,
                        final_section_column_gap_pt: assembled.final_section_column_gap_pt,
                        final_section_column_layout: assembled.final_section_column_layout.as_ref(),
                        final_section_column_separator: assembled.final_section_column_separator,
                        final_section_column_rtl: assembled.final_section_column_rtl,
                        table_row_pagination: &assembled.table_row_pagination,
                        table_cell_pagination: &assembled.table_cell_pagination,
                        table_cell_line_spacing: &assembled.table_cell_line_spacing,
                        tab_stops: &assembled.render_tab_stops,
                        table_cell_tab_stops: &assembled.render_table_cell_tab_stops,
                        running_line_spacing: &assembled.running_line_spacing_hints,
                        running_pagination: &assembled.running_pagination_hints,
                        running_tab_stops: &assembled.running_tab_stops,
                        running_table_cell_tab_stops: &assembled.running_table_cell_tab_stops,
                        running_surface_distances: &assembled.running_surface_distances,
                        // Word lays out binary documents in a compatibility mode.
                        table_headers_break_alone: true,
                        ..render::SourceRenderHints::default()
                    },
                )
            }
            #[cfg(feature = "docx")]
            Backend::Docx(d) => {
                let note_body = d.render_body.as_ref();
                let (body_blocks, note_blocks) = d.render_blocks();
                let mut model = DocModel {
                    blocks: body_blocks,
                    regions: d.model.regions.clone(),
                    meta: d.model.meta.clone(),
                    custom_properties: d.model.custom_properties.clone(),
                    custom_xml_items: d.model.custom_xml_items.clone(),
                    setup: d.model.setup.clone(),
                };
                let body_block_count = model.blocks.len();
                model.blocks.extend(note_blocks);
                let mut pagination_boundaries = d
                    .note_entry_starts
                    .iter()
                    .filter_map(|start| body_block_count.checked_add(*start))
                    .filter(|start| *start < model.blocks.len())
                    .collect::<Vec<_>>();
                pagination_boundaries.sort_unstable();
                pagination_boundaries.dedup();
                let mut pagination = note_body
                    .map_or(&d.pagination_hints, |body| &body.hints.pagination)
                    .clone();
                pagination.extend_from_slice(&d.note_pagination_hints);
                let mut line_spacing = note_body
                    .map_or(&d.line_spacing_hints, |body| &body.hints.line_spacing)
                    .clone();
                line_spacing.extend_from_slice(&d.note_line_spacing_hints);
                let mut table_row_pagination = note_body
                    .map_or(&d.table_row_pagination, |body| &body.hints.table_rows)
                    .clone();
                table_row_pagination.extend_from_slice(&d.note_table_row_pagination);
                let mut table_cell_pagination = note_body
                    .map_or(&d.table_cell_pagination, |body| &body.hints.table_cells)
                    .clone();
                table_cell_pagination.extend_from_slice(&d.note_table_cell_pagination);
                let mut table_cell_line_spacing = note_body
                    .map_or(&d.table_cell_line_spacing, |body| {
                        &body.hints.table_cell_line_spacing
                    })
                    .clone();
                table_cell_line_spacing.extend_from_slice(&d.note_table_cell_line_spacing);
                let mut table_nested_pagination = note_body
                    .map_or(&d.table_nested_pagination, |body| &body.hints.table_nested)
                    .clone();
                table_nested_pagination.extend_from_slice(&d.note_table_nested_pagination);
                let mut tab_stops = note_body
                    .map_or(&d.tab_stops, |body| &body.hints.tab_stops)
                    .clone();
                tab_stops.extend_from_slice(&d.note_tab_stops);
                let mut table_cell_tab_stops = note_body
                    .map_or(&d.table_cell_tab_stops, |body| &body.hints.table_cell_tabs)
                    .clone();
                table_cell_tab_stops.extend_from_slice(&d.note_table_cell_tab_stops);
                render_document(
                    &model,
                    render::SourceRenderHints {
                        pagination: &pagination,
                        pagination_boundaries: &pagination_boundaries,
                        line_spacing: &line_spacing,
                        tab_stops: &tab_stops,
                        column_break_offsets: note_body.map_or(&d.column_break_offsets, |body| {
                            &body.hints.column_break_offsets
                        }),
                        section_column_gap_pt: note_body
                            .map_or(&d.section_column_gap_pt, |body| &body.columns.gaps),
                        section_column_layouts: note_body
                            .map_or(&d.section_column_layouts, |body| &body.columns.layouts),
                        section_column_separators: note_body
                            .map_or(&d.section_column_separators, |body| {
                                &body.columns.separators
                            }),
                        section_column_rtl: note_body
                            .map_or(&d.section_column_rtl, |body| &body.columns.rtl),
                        final_section_column_gap_pt: d.final_section_column_gap_pt,
                        final_section_column_layout: d.final_section_column_layout.as_ref(),
                        final_section_column_separator: d.final_section_column_separator,
                        final_section_column_rtl: d.final_section_column_rtl,
                        table_row_pagination: &table_row_pagination,
                        table_cell_pagination: &table_cell_pagination,
                        table_cell_line_spacing: &table_cell_line_spacing,
                        table_nested_pagination: &table_nested_pagination,
                        table_cell_tab_stops: &table_cell_tab_stops,
                        running_line_spacing: &d.running_line_spacing_hints,
                        running_pagination: &d.running_pagination_hints,
                        running_tab_stops: &d.running_tab_stops,
                        running_table_cell_tab_stops: &d.running_table_cell_tab_stops,
                        running_surface_distances: &d.running_surface_distances,
                        default_tab_stop_pt: d.default_tab_stop_pt,
                        table_headers_break_alone: d.compatibility_mode < 15,
                    },
                )
            }
            Backend::Word6(w) => render_document(
                w.model(),
                render::SourceRenderHints {
                    table_headers_break_alone: true,
                    ..render::SourceRenderHints::default()
                },
            ),
            Backend::Rtf(r) => render_document(&r.model, render::SourceRenderHints::default()),
        }
    }

    /// Normalized plain text of the entire document (all sub-documents), with
    /// reconstructed list autonumbers (`.doc`) or model-derived text plus
    /// referenced chart text (`.docx`/`.rtf`).
    ///
    /// For `.docx`, review comments live in the comment side table rather than
    /// the body model (so `Document::to_docx` preserves `text()` round-trip
    /// equality); read comment text via [`Document::annotation_text`] or
    /// [`Document::comments`].
    pub fn text(&self) -> String {
        match &self.backend {
            Backend::Doc(d) => text::finalize(&d.labeled),
            Backend::Word6(w) => w.text.clone(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.text.clone(),
            Backend::Rtf(r) => r.text.clone(),
        }
    }

    /// Normalized text of just the main document body, one line per paragraph or
    /// table row with tabs between cells. For `.doc` this is
    /// derived from the model's `Main` source region; for `.docx` it is the body
    /// part, excluding the running headers/footers that [`Document::text`] also
    /// includes.
    pub fn main_text(&self) -> String {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => {
                self.model().source_region_kind_text(SourceRegionKind::Main)
            }
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.main_text.clone(),
            Backend::Rtf(r) => r.text.clone(),
        }
    }

    /// Normalized footnote + endnote text. For `.doc`, this combines the exact
    /// `ccpFtn` and `ccpEdn` regions even though other subdocuments sit between
    /// them in the FIB CP stream; for `.docx`, this combines parsed footnote
    /// side-table records.
    pub fn footnote_text(&self) -> String {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => {
                let model = self.model();
                let mut text = model.source_region_kind_text(SourceRegionKind::Footnote);
                let endnotes = model.source_region_kind_text(SourceRegionKind::Endnote);
                if !text.is_empty() && !endnotes.is_empty() {
                    text.push('\n');
                }
                text.push_str(&endnotes);
                text
            }
            #[cfg(feature = "docx")]
            Backend::Docx(d) => note_kind_text(&d.note_records, NoteKind::Footnote),
            Backend::Rtf(_) => String::new(),
        }
    }

    /// Normalized endnote text. `.doc` uses the model's `Endnote` source region;
    /// `.docx` uses parsed endnote side-table records.
    pub fn endnote_text(&self) -> String {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => self
                .model()
                .source_region_kind_text(SourceRegionKind::Endnote),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => note_kind_text(&d.note_records, NoteKind::Endnote),
            Backend::Rtf(_) => String::new(),
        }
    }

    /// Normalized header/footer text. `.doc` uses the model's `HeaderFooter`
    /// source region; `.docx` flattens the running header/footer parts resolved
    /// from the section refs.
    pub fn header_text(&self) -> String {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => self
                .model()
                .source_region_kind_text(SourceRegionKind::HeaderFooter),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.header_footer_text.clone(),
            Backend::Rtf(_) => String::new(),
        }
    }

    /// Normalized annotation/comment subdocument text. `.doc` uses the model's
    /// `Annotation` source region; `.docx` uses parsed comment side-table records
    /// (also available with metadata and anchors through [`Document::comments`]).
    pub fn annotation_text(&self) -> String {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => self
                .model()
                .source_region_kind_text(SourceRegionKind::Annotation),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => comment_records_text(&d.comments),
            Backend::Rtf(_) => String::new(),
        }
    }

    /// Normalized text-box text. `.doc` uses the model's `TextBox` source region;
    /// `.docx` uses parsed body/note/header/footer text-box side-table records.
    pub fn text_box_text(&self) -> String {
        match &self.backend {
            Backend::Doc(_) | Backend::Word6(_) => self
                .model()
                .source_region_kind_text(SourceRegionKind::TextBox),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => text_box_records_text(&d.text_boxes),
            Backend::Rtf(_) => String::new(),
        }
    }

    /// Total character count: the FIB CP space across all sub-documents (`.doc`)
    /// or the model's visible character count (`.docx`/`.rtf`).
    pub fn char_count(&self) -> usize {
        match &self.backend {
            Backend::Doc(d) => d.fib.total_cp(),
            Backend::Word6(w) => w.fib.total_cp(),
            #[cfg(feature = "docx")]
            Backend::Docx(d) => d.model.meta.stats.text_chars,
            Backend::Rtf(r) => r.model.meta.stats.text_chars,
        }
    }

    /// `true` if a `.doc` is "complex" (fast-saved). Always `false` for `.docx` and `.rtf`.
    pub fn is_complex(&self) -> bool {
        match &self.backend {
            Backend::Doc(d) => d.fib.complex,
            Backend::Word6(w) => w.fib.complex,
            #[cfg(feature = "docx")]
            Backend::Docx(_) => false,
            Backend::Rtf(_) => false,
        }
    }
}

#[cfg(feature = "docx")]
#[derive(Clone, Copy)]
enum AtomicBodyBlockEdit<'a> {
    InsertParagraph { block_index: usize, text: &'a str },
    Remove { block_index: usize },
    Move { from_index: usize, to_index: usize },
}

#[cfg(feature = "docx")]
fn ensure_docx_tree_editable(d: &docx::DocxState) -> Result<()> {
    // An incomplete package (an unreadable entry was dropped on open, or a
    // deferred entry fails CRC/decompression/budget verification) cannot be
    // package-preserving-saved, so editable must remain equivalent to saveable.
    if !d.package.verify_deferred_parts_complete() {
        if d.package.skipped_image_bytes() {
            return Err(Error::Docx(
                "cannot edit: this document was opened with DocumentLimits::skip_image_bytes = \
                 true, so image parts were not retained for package-preserving save — reopen \
                 with skip_image_bytes = false"
                    .into(),
            ));
        }
        return Err(Error::Docx(
            "cannot edit: this document was opened with unreadable/dropped parts, so a \
             package-preserving save is impossible — re-acquire the source file"
                .into(),
        ));
    }
    if d.package.is_meta_lossy() {
        return Err(Error::Docx(
            "cannot edit: this document's OPC metadata ([Content_Types].xml or a \
             .rels part) is malformed, so an edit would regenerate it lossily — \
             re-acquire the source file"
                .into(),
        ));
    }
    Ok(())
}

#[cfg(feature = "docx")]
fn apply_atomic_body_block_edit(
    tree: &mut xmltree::XmlTree,
    edit: AtomicBodyBlockEdit<'_>,
) -> Result<()> {
    let body = tree.wml_body_strict()?;
    match edit {
        AtomicBodyBlockEdit::InsertParagraph { block_index, text } => {
            tree.insert_wml_plain_body_paragraph_under(body, block_index, text)
        }
        AtomicBodyBlockEdit::Remove { block_index } => {
            tree.remove_wml_atomic_body_block_under(body, block_index)
        }
        AtomicBodyBlockEdit::Move {
            from_index,
            to_index,
        } => tree.move_wml_atomic_body_block_under(body, from_index, to_index),
    }
}

#[cfg(feature = "docx")]
fn edit_docx_atomic_body_block(
    d: &mut docx::DocxState,
    edit: AtomicBodyBlockEdit<'_>,
) -> Result<()> {
    let main_part = d.package.main_document_path();
    let raw = d
        .package
        .part(&main_part)
        .ok_or_else(|| Error::Docx(format!("missing {main_part}")))?;
    let mut probe = xmltree::XmlTree::parse(&raw)?;
    apply_atomic_body_block_edit(&mut probe, edit)?;
    if matches!(
        edit,
        AtomicBodyBlockEdit::Move {
            from_index,
            to_index
        } if from_index == to_index
    ) {
        return Ok(());
    }

    let mut pkg = d.package.clone();
    {
        let tree = pkg.part_tree_mut(&main_part)?;
        apply_atomic_body_block_edit(tree, edit)?;
    }
    if matches!(edit, AtomicBodyBlockEdit::Remove { .. }) {
        pkg.prune_unreferenced_media_relationships(&main_part)?;
    }
    pkg.ensure_content_type(&main_part, CT_DOCUMENT_MAIN);
    commit_docx_package(d, pkg)
}

#[cfg(feature = "docx")]
fn commit_docx_package(d: &mut docx::DocxState, pkg: opc::Package) -> Result<()> {
    pkg.validate_for_save()?;
    d.package = pkg;
    Ok(())
}

#[cfg(feature = "docx")]
fn refresh_docx_read_view(d: &mut docx::DocxState) -> Result<()> {
    let bytes = d.package.to_zip()?;
    let mut refreshed = docx::open_with_limits(&bytes, &d.limits)?;
    std::mem::swap(&mut refreshed.package, &mut d.package);
    *d = refreshed;
    Ok(())
}

#[cfg(feature = "docx")]
impl Default for Document {
    /// Equivalent to [`Document::new`] — a blank `.docx`-backed document.
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Document")
            .field("char_count", &self.char_count())
            .field("is_complex", &self.is_complex())
            .finish_non_exhaustive()
    }
}
