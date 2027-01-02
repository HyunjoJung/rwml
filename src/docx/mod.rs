//! Modern `.docx` (OOXML WordprocessingML) reading — the second Word backend.
//!
//! A `.docx` is a ZIP of XML parts: `word/document.xml` (the body — paragraphs,
//! runs, tables), `word/styles.xml` (style → heading level / name),
//! `word/numbering.xml` (list levels → ordered/bullet),
//! `word/_rels/document.xml.rels` (relationship id → hyperlink target / media
//! path), and `word/media/*` (image bytes).
//!
//! Everything is parsed into the **same** [`crate::model::DocModel`] the legacy
//! `.doc` path produces, so [`crate::Document::to_markdown`] /
//! [`crate::Document::to_html`] / [`crate::Document::images`] are shared and
//! `.doc` and `.docx` render identically. This is a *unification* play (one Word
//! crate, no JVM, no external `.docx` dependency) — see the README on how it
//! relates to the mature `docx-rs` crate.

use std::cell::{Cell, OnceCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::rc::Rc;

use quick_xml::errors::IllFormedError;
use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use crate::annotation::{
    document_property_key, Comment, Field, FieldKind, FloatingShape, HeaderFooter,
    HeaderFooterKind, Note, NoteKind, Revision, ShapeDistance, ShapeEffectExtent, ShapeExtent,
    ShapePoint, ShapePosition, ShapeWrapping, TextAnchor, TextBox,
};
use crate::assemble;
use crate::error::{Error, Result};
use crate::limits::{check_xml_general_refs, DecompressionBudget, DocumentLimits};
use crate::model::{
    AuthoredNote, Block, Color, CustomXmlItem, DocMeta, DocModel, NoteWritePayload, TakenContent,
};
use crate::report::ContentWarning;
use crate::text;
use crate::CoreProperties;

use self::fields::TableFormulaResult;
pub(crate) use self::xml_text::skip_subtree as skip_xml_subtree;
use self::xml_text::{
    check_xml_depth, inline_marker_text, preflight_wml, read_i64_text, read_text, skip_subtree,
    WmlPreflight,
};

mod altchunk;
mod body;
pub(crate) mod chart;
mod comments;
mod fast_text;
pub(crate) mod fields;
mod floating;
mod numbering;
mod pictures;
mod revisions;
mod styles;
mod xml_text;

use floating::*;

/// The fields of `xml` on its own. Formulas over table cells get no computed result.
#[cfg(test)]
pub(crate) fn test_max_total_media() -> u64 {
    pictures::test_max_total_media()
}

pub(crate) fn parse_fields(xml: &str) -> Vec<Field> {
    let core_properties = CoreProperties::default();
    let custom_properties = HashMap::new();
    let document_variables = HashMap::new();
    let extended_properties = HashMap::new();
    fields::parse(
        xml,
        &styles::Styles::default(),
        fields::ResolvedStory {
            toc_entries: &[],
            table_formulas: &fields::TableFormulaContext::default(),
        },
        &numbering::Numbering::default(),
        fields::FieldDocumentProperties {
            core: &core_properties,
            custom: &custom_properties,
            variables: &document_variables,
            extended: &extended_properties,
            file_size_bytes: None,
        },
        false,
    )
}

pub(crate) fn header_footer_ref_ids(xml: &str) -> HashSet<String> {
    header_footer_ref_ids_from_sections(body::scan_hf_ref_sections(xml))
}

pub(crate) fn header_footer_ref_ids_for_revision_reject(xml: &str) -> HashSet<String> {
    header_footer_ref_ids_from_sections(body::scan_hf_ref_sections_for_revision_reject(xml))
}

fn header_footer_ref_ids_from_sections(sections: Vec<body::HeaderFooterRefs>) -> HashSet<String> {
    let mut ids = HashSet::new();
    for refs in sections {
        ids.extend(refs.headers.into_iter().map(|r| r.rel_id));
        ids.extend(refs.footers.into_iter().map(|r| r.rel_id));
    }
    ids
}

pub(crate) fn supports_display_field_syntax(instruction: &str) -> bool {
    fields::supports_display_field_syntax(instruction)
}

pub(crate) fn supports_computed_symbol_field_syntax(instruction: &str) -> bool {
    fields::supports_computed_symbol_field_syntax(instruction)
}

pub(crate) fn supports_action_field_syntax(instruction: &str) -> bool {
    fields::supports_action_field_syntax(instruction)
}

pub(crate) fn supports_reference_index_marker_syntax(instruction: &str) -> bool {
    fields::supports_reference_index_marker_syntax(instruction)
}

pub(crate) fn supports_toc_entry_field_syntax(instruction: &str) -> bool {
    fields::supports_toc_entry_field_syntax(instruction)
}

pub(crate) fn supports_hyperlink_field_syntax(instruction: &str) -> bool {
    body::hyperlink_instr_url(instruction).is_some()
}

pub(crate) fn supports_filename_field_syntax(instruction: &str) -> bool {
    fields::supports_filename_field_syntax(instruction)
}

pub(crate) fn supports_page_field_syntax(instruction: &str) -> bool {
    fields::supports_page_field_syntax(instruction)
}

pub(crate) fn page_field_unsupported_display_formats(xml: &str) -> Vec<bool> {
    let ref_targets = fields::ref_targets(xml);
    fields::page_ref_context(xml, &ref_targets).page_field_unsupported_display_formats()
}

pub(crate) fn supports_section_field_syntax(instruction: &str) -> bool {
    fields::is_section_field_instruction(instruction)
}

pub(crate) fn supports_numbering_field_syntax(instruction: &str) -> bool {
    fields::supports_numbering_field_syntax(instruction)
}

pub(crate) fn supports_compare_field_syntax(instruction: &str) -> bool {
    fields::supports_compare_field_syntax(instruction)
}

pub(crate) fn supports_if_field_syntax(instruction: &str) -> bool {
    fields::supports_if_field_syntax(instruction)
}

pub(crate) fn supports_context_free_if_compare_field_syntax(instruction: &str) -> bool {
    fields::supports_context_free_if_compare_field_syntax(instruction)
}

pub(crate) fn supports_context_free_formula_field_syntax(instruction: &str) -> bool {
    fields::supports_context_free_formula_field_syntax(instruction)
}

pub(crate) fn supports_context_free_fill_in_field_syntax(instruction: &str) -> bool {
    fields::supports_context_free_fill_in_field_syntax(instruction)
}

pub(crate) fn supports_context_free_display_field_syntax(instruction: &str) -> bool {
    fields::supports_context_free_display_field_syntax(instruction)
}

pub(crate) fn supports_quote_field_syntax(instruction: &str) -> bool {
    fields::supports_quote_field_syntax(instruction)
}

pub(crate) fn supports_prompt_field_syntax(instruction: &str) -> bool {
    fields::supports_prompt_field_syntax(instruction)
}

pub(crate) fn supports_set_field_syntax(instruction: &str) -> bool {
    fields::supports_set_field_syntax(instruction)
}

pub(crate) fn update_field_bookmarks_from_instruction(
    instruction: &str,
    field_bookmarks: &mut HashMap<String, String>,
) -> bool {
    fields::computed_set_result(instruction, field_bookmarks)
        .or_else(|| fields::computed_ask_result(instruction, field_bookmarks))
        .is_some()
}

pub(crate) fn supports_merge_control_field_syntax(instruction: &str) -> bool {
    fields::supports_merge_control_field_syntax(instruction)
}

pub(crate) fn supports_document_info_field_syntax(instruction: &str) -> bool {
    fields::supports_document_info_field_syntax(instruction)
}

pub(crate) fn supports_preserved_document_info_field_syntax(instruction: &str) -> bool {
    fields::supports_preserved_document_info_field_syntax(instruction)
}

pub(crate) fn supports_revision_number_field_syntax(instruction: &str) -> bool {
    fields::supports_revision_number_field_syntax(instruction)
}

pub(crate) fn preserved_note_local_ref_target(instruction: &str) -> Option<String> {
    fields::preserved_note_local_ref_target(instruction)
}

pub(crate) fn computed_preserved_note_local_ref_result(
    instruction: &str,
    bookmarks: &HashMap<String, String>,
) -> Option<String> {
    fields::computed_preserved_note_local_ref_result(instruction, bookmarks)
}

pub(crate) fn supports_formula_field_syntax(instruction: &str) -> bool {
    fields::supports_formula_field_syntax(instruction)
}

pub(crate) fn computed_span_free_table_formula_result(
    instruction: &str,
    rows: &[Vec<String>],
    row: usize,
    col: usize,
) -> Option<String> {
    fields::computed_span_free_table_formula_result(instruction, rows, row, col)
}

pub(crate) fn supports_sequence_field_syntax(instruction: &str) -> bool {
    fields::supports_sequence_field_syntax(instruction)
}

pub(crate) fn computed_preserved_sequence_reset_result(instruction: &str) -> Option<String> {
    fields::computed_preserved_sequence_reset_result(instruction)
}

pub(crate) fn computed_preserved_listnum_start_result(instruction: &str) -> Option<String> {
    fields::computed_preserved_listnum_start_result(instruction)
}

pub(crate) fn preserved_note_local_style_ref_target(instruction: &str) -> Option<String> {
    fields::preserved_note_local_style_ref_target(instruction)
}

pub(crate) fn computed_preserved_note_local_style_ref_result(
    instruction: &str,
    source_text: &str,
    source_before_field: bool,
) -> Option<String> {
    fields::computed_preserved_note_local_style_ref_result(
        instruction,
        source_text,
        source_before_field,
    )
}

pub(crate) fn supports_style_ref_field_syntax(instruction: &str) -> bool {
    fields::supports_style_ref_field_syntax(instruction)
}

pub(crate) fn note_ref_target_names(xml: &str) -> HashSet<String> {
    fields::note_ref_target_names(xml)
}

/// Relationship table: `Id` → `(Target, is_external)`.
type Rels = HashMap<String, (String, bool)>;

/// Detect the ZIP / OOXML magic (`PK\x03\x04`).
pub(crate) fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// A parsed `.docx`: the rich model (built eagerly — XML parsing is cheap, so
/// there is no lazy split like the `.doc` path) plus the derived flat text.
pub(crate) struct FreshConversionNotes {
    /// Without their images, charts and section setups, which are those of the body.
    body_blocks: Vec<Block>,
    payloads: Vec<Vec<Option<NotePayload>>>,
}

impl FreshConversionNotes {
    /// The body blocks with the images, charts and section setups of `body`.
    pub(crate) fn body_blocks(&self, mut body: Vec<Block>) -> Vec<Block> {
        let content = TakenContent::take(&mut body);
        let mut blocks = self.body_blocks.clone();
        content.put(&mut blocks);
        blocks
    }

    /// The payloads with their blocks, taken from all `notes` of the document.
    pub(crate) fn payloads(&self, notes: &[Block]) -> Vec<Vec<Option<NoteWritePayload>>> {
        let with_blocks = |payload: &NotePayload| {
            Some(NoteWritePayload {
                blocks: notes.get(payload.notes.clone())?.to_vec(),
                ..payload.content.clone()
            })
        };
        let with_blocks = |payload: &Option<NotePayload>| payload.as_ref().and_then(with_blocks);
        self.payloads
            .iter()
            .map(|run_payloads| run_payloads.iter().map(with_blocks).collect())
            .collect()
    }
}

/// What the writer needs for one note, without the blocks: the document has them already.
#[derive(Clone)]
struct NotePayload {
    /// Where the blocks are among the notes of the document.
    notes: std::ops::Range<usize>,
    content: NoteWritePayload,
}

#[cfg(feature = "render")]
pub(crate) struct NoteRenderBody {
    /// Body blocks reparsed with deterministic structural note labels, without their
    /// images, charts and section setups, which are those of the body.
    blocks: Vec<Block>,
    /// Layout sidecars aligned to `blocks` after labels affect text offsets.
    pub(crate) hints: body::BodyLayoutHints,
    pub(crate) columns: body::BodySectionColumnHints,
    pub(crate) floating_shapes: Vec<FloatingShape>,
}

#[cfg(feature = "render")]
impl DocxState {
    /// The body and note blocks to render, with resolved note labels where there are any.
    pub(crate) fn render_blocks(&self) -> (Vec<Block>, Vec<Block>) {
        let version = |labeled: Option<&Vec<Block>>, plain: &[Block]| {
            let mut blocks = plain.to_vec();
            if let Some(labeled) = labeled {
                let content = TakenContent::take(&mut blocks);
                blocks.clone_from(labeled);
                content.put(&mut blocks);
            }
            blocks
        };
        let body = self.render_body.as_ref().map(|body| &body.blocks);
        (
            version(body, &self.model.blocks),
            version(self.render_notes.as_ref(), &self.notes),
        )
    }
}

pub(crate) struct DocxState {
    /// The **body-only** model (no footnote/endnote blocks). `Document::model()`
    /// re-appends `notes` for the read view; the lossy model is read/render only.
    pub model: DocModel,
    /// Footnote/endnote blocks, kept separate from `model.blocks` (their `.docx`
    /// parts are preserved on save, never inlined into the body).
    pub notes: Vec<Block>,
    /// Render-only body view containing resolved note-reference labels.
    #[cfg(feature = "render")]
    pub render_body: Option<NoteRenderBody>,
    /// Render-only note view containing resolved note-entry labels, without images and
    /// charts, which are those of `notes`.
    #[cfg(feature = "render")]
    pub render_notes: Option<Vec<Block>>,
    /// Conversion-only body blocks and exact note-paragraph payloads.
    /// `None` keeps the historical flattened-note fallback.
    pub fresh_conversion_notes: Option<FreshConversionNotes>,
    /// Footnote/endnote side-table records parsed from `word/footnotes.xml` and
    /// `word/endnotes.xml`.
    pub note_records: Vec<Note>,
    /// Text-box side-table records parsed from body/note/header/footer
    /// `w:txbxContent` shapes.
    pub text_boxes: Vec<TextBox>,
    /// Floating shape geometry parsed from body/note/header/footer `wp:anchor` drawing markup.
    pub floating_shapes: Vec<FloatingShape>,
    /// Source-only paragraph pagination controls aligned to body model blocks.
    pub pagination_hints: Vec<crate::model::PaginationHint>,
    /// Source-only exact/minimum line spacing aligned to body model blocks.
    pub line_spacing_hints: Vec<Option<crate::model::LineSpacingHint>>,
    /// Renderer-only keep-lines and widow controls aligned to `notes` blocks.
    #[cfg(feature = "render")]
    pub note_pagination_hints: Vec<crate::model::PaginationHint>,
    /// Renderer-only block starts for each nonempty exact footnote/endnote entry.
    #[cfg(feature = "render")]
    pub note_entry_starts: Vec<usize>,
    /// Renderer-only exact/minimum line spacing aligned to `notes` blocks.
    #[cfg(feature = "render")]
    pub note_line_spacing_hints: Vec<Option<crate::model::LineSpacingHint>>,
    /// Renderer-only table-row pagination controls aligned to `notes` blocks.
    #[cfg(feature = "render")]
    pub note_table_row_pagination: Vec<Vec<crate::model::TableRowPaginationHint>>,
    /// Renderer-only table-cell paragraph controls aligned to `notes` blocks.
    #[cfg(feature = "render")]
    pub note_table_cell_pagination: Vec<crate::model::TableCellPaginationHints>,
    /// Renderer-only table-cell line spacing aligned to `notes` blocks.
    #[cfg(feature = "render")]
    pub note_table_cell_line_spacing: Vec<crate::model::TableCellLineSpacingHints>,
    /// Renderer-only recursive table controls aligned to `notes` blocks.
    #[cfg(feature = "render")]
    pub note_table_nested_pagination: Vec<crate::model::TableCellNestedPaginationHints>,
    /// Renderer-only explicit paragraph tab stops aligned to `notes` blocks.
    #[cfg(feature = "render")]
    pub note_tab_stops: Vec<Vec<crate::model::TabStop>>,
    /// Renderer-only table-cell tab stops aligned to `notes` blocks.
    #[cfg(feature = "render")]
    pub note_table_cell_tab_stops: Vec<crate::model::TableCellTabStopHints>,
    /// Source-only exact/minimum line spacing for section running surfaces.
    pub running_line_spacing_hints: Vec<crate::model::RunningSurfaceLineSpacingHints>,
    /// Source-only pagination controls for section running surfaces.
    pub running_pagination_hints: Vec<crate::model::RunningSurfacePaginationHints>,
    /// Source-only explicit paragraph tab stops for section running surfaces.
    pub running_tab_stops: Vec<crate::model::RunningSurfaceTabStopHints>,
    /// Source-only table-cell tab stops for section running surfaces.
    pub running_table_cell_tab_stops: Vec<crate::model::RunningSurfaceTableCellTabStopHints>,
    /// Source-only table-cell breaks and recursive table layout for section running surfaces.
    pub running_table_layout_hints: Vec<crate::model::RunningSurfaceTableLayoutHints>,
    /// Source-only manual column breaks in ordinary section running-surface paragraphs.
    pub running_column_break_offsets: Vec<crate::model::RunningSurfaceColumnBreakHints>,
    /// Package parts behind each running surface by section.
    pub running_surface_parts: Vec<crate::model::RunningSurfaceParts>,
    /// Source-only header/footer edge distances by section.
    pub running_surface_distances: Vec<crate::model::RunningSurfaceDistanceHints>,
    /// Source-only resolved explicit tab stops aligned to body model blocks.
    pub tab_stops: Vec<Vec<crate::model::TabStop>>,
    /// Source-only manual column-break character offsets within body paragraphs.
    pub column_break_offsets: Vec<Vec<usize>>,
    /// Source-only manual column-break offsets in direct paragraphs of top-level body tables.
    pub table_cell_column_break_offsets: Vec<crate::model::TableCellColumnBreakHints>,
    /// Source-only explicit equal-column gaps aligned to body model blocks.
    pub section_column_gap_pt: Vec<Option<f32>>,
    /// Source-only explicit unequal-column geometry aligned to body model blocks.
    pub section_column_layouts: Vec<Option<crate::model::SectionColumnLayoutHints>>,
    /// Source-only column-separator flags aligned to body model blocks.
    pub section_column_separators: Vec<bool>,
    /// Source-only right-to-left column population aligned to body model blocks.
    pub section_column_rtl: Vec<bool>,
    /// Source-only explicit equal-column gap for the final body section.
    pub final_section_column_gap_pt: Option<f32>,
    /// Source-only explicit unequal-column geometry for the final body section.
    pub final_section_column_layout: Option<crate::model::SectionColumnLayoutHints>,
    /// Source-only column-separator flag for the final body section.
    pub final_section_column_separator: bool,
    /// Source-only right-to-left population for the final body section.
    pub final_section_column_rtl: bool,
    /// Source-only effective table-row pagination controls aligned to body model blocks.
    pub table_row_pagination: Vec<Vec<crate::model::TableRowPaginationHint>>,
    /// Source-only direct table-cell paragraph controls aligned to body model blocks.
    pub table_cell_pagination: Vec<crate::model::TableCellPaginationHints>,
    /// Source-only table-cell exact/minimum line spacing aligned to body model blocks.
    pub table_cell_line_spacing: Vec<crate::model::TableCellLineSpacingHints>,
    /// Source-only recursive nested-table controls aligned to body model blocks.
    pub table_nested_pagination: Vec<crate::model::TableCellNestedPaginationHints>,
    /// Source-only resolved table-cell paragraph tab stops aligned to body model blocks.
    pub table_cell_tab_stops: Vec<crate::model::TableCellTabStopHints>,
    /// Renderer-only document default tab interval from `word/settings.xml`.
    #[cfg(feature = "render")]
    pub default_tab_stop_pt: Option<f32>,
    /// Renderer-only Word layout version from `word/settings.xml`.
    #[cfg(feature = "render")]
    pub compatibility_mode: u32,
    /// Exact running header/footer records parsed from referenced `.docx` parts.
    pub header_footers: Vec<HeaderFooter>,
    /// Core metadata parsed from `docProps/core.xml`.
    pub core_properties: CoreProperties,
    /// Full flat text: body, then footnotes/endnotes, then headers and footers.
    pub text: String,
    /// Just the main body (excludes notes and headers/footers).
    pub main_text: String,
    /// Normalized flat text of the running headers and footers.
    pub header_footer_text: String,
    /// The retained OPC package (every part verbatim) — the source of truth for
    /// package-preserving `save()`. Element-tree edits mutate its main document
    /// part in place; the lossy `model` above is the read/render view.
    pub package: crate::opc::Package,
    /// Canonical OPC package path of the main WordprocessingML document part
    /// (resolved from `_rels/.rels`, falling back to `word/document.xml`).
    pub main_document_path: String,
    /// Resource limits this document was opened with, reused on read-view refresh.
    pub limits: DocumentLimits,
    source_size_bytes: usize,
    /// Damage found in the parts that hold document content.
    pub part_warnings: Vec<ContentWarning>,
    /// Comments parsed from `word/comments.xml` and optional commentsExtended links.
    pub comments: Vec<Comment>,
    /// Fields parsed from body/note/header/footer content.
    pub fields: Vec<Field>,
    /// Tracked revisions parsed from body/note/header/footer content.
    pub revisions: Vec<Revision>,
}

impl std::fmt::Debug for DocxState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DocxState")
            .field("blocks", &self.model.blocks.len())
            .finish_non_exhaustive()
    }
}

/// Open and decode a `.docx` from its raw bytes using crate defaults.
pub(crate) fn open(bytes: &[u8]) -> Result<DocxState> {
    open_with_limits(bytes, &DocumentLimits::for_default_open())
}

/// Extract normalized `.docx` plain text under `limits` via the lightweight
/// streaming fast path (with conservative fallback to [`open_with_limits`]).
pub(crate) fn extract_text_with_limits(bytes: &[u8], limits: &DocumentLimits) -> Result<String> {
    fast_text::extract_text_with_limits(bytes, limits)
}

/// Main document XML already decompressed and general-reference checked by
/// [`fast_text`], handed off to [`open_with_limits_with_preloaded`] on fallback
/// to avoid decompressing `word/document.xml` a second time.
pub(super) struct PreloadedMainPart {
    pub(super) path: String,
    pub(super) xml: String,
}

/// Open and decode a `.docx` from its raw bytes under caller-specified resource limits.
pub(crate) fn open_with_limits(bytes: &[u8], limits: &DocumentLimits) -> Result<DocxState> {
    open_with_limits_with_preloaded(bytes, limits, None)
}

/// Open and decode a `.docx`, optionally reusing an already-decompressed main
/// document XML part handed off from [`fast_text`].
pub(super) fn open_with_limits_with_preloaded(
    bytes: &[u8],
    limits: &DocumentLimits,
    preloaded_main: Option<PreloadedMainPart>,
) -> Result<DocxState> {
    let mut decomp = DecompressionBudget::new(limits.max_part_bytes, limits.max_decompressed_bytes);
    let text_budget = crate::limits::TextBudget::new(limits.max_text_bytes);
    open_with_limits_inner_with_preloaded(
        bytes,
        limits,
        0,
        &mut decomp,
        &text_budget,
        preloaded_main,
    )
}

/// Internal `.docx` open supporting bounded recursive `<w:altChunk>` `.docx` nesting
/// while sharing the parent's decompression and text budgets.
pub(super) fn open_with_limits_inner(
    bytes: &[u8],
    limits: &DocumentLimits,
    altchunk_depth: u8,
    decomp: &mut DecompressionBudget,
    text_budget: &crate::limits::TextBudget,
) -> Result<DocxState> {
    open_with_limits_inner_with_preloaded(bytes, limits, altchunk_depth, decomp, text_budget, None)
}

fn open_with_limits_inner_with_preloaded(
    bytes: &[u8],
    limits: &DocumentLimits,
    altchunk_depth: u8,
    decomp: &mut DecompressionBudget,
    text_budget: &crate::limits::TextBudget,
    preloaded_main: Option<PreloadedMainPart>,
) -> Result<DocxState> {
    if altchunk_depth == 0 {
        // Top-level open: decompress the ZIP exactly once into the retained OPC
        // `Package` and borrow parts zero-copy during model extraction, avoiding a
        // redundant second ZIP open and full re-decompression.
        let package = crate::opc::Package::from_zip_with_limits(bytes, limits)?;
        let pkg_decompressed = package.decompressed_bytes();
        decomp.charge(pkg_decompressed);
        // Only hand off `preloaded_main` when `Package` kept non-metadata entries
        // deferred (if `pkg_decompressed >= preloaded.xml.len()`, `Package` may
        // already hold the decompressed main part in `Part::Raw`).
        let preloaded_main = preloaded_main.filter(|pre| pkg_decompressed < pre.xml.len() as u64);
        let mut source = DocxSource::Package(&package, preloaded_main);
        let mut state = open_from_source(
            &mut source,
            bytes.len(),
            limits,
            altchunk_depth,
            decomp,
            text_budget,
        )?;
        drop(source);
        state.package = package;
        Ok(state)
    } else {
        // Nested `<w:altChunk>` `.docx` opens discard their `Package` after extracting
        // blocks/warnings, so stream only referenced parts directly from the ZIP under
        // the parent's shared `DecompressionBudget` and `TextBudget`.
        crate::opc::check_zip_entry_budget_with_limit(bytes, limits.max_archive_entries)?;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| Error::Docx(format!("not a valid .docx (zip) container: {e}")))?;
        if zip.len() > limits.max_archive_entries {
            return Err(Error::Docx(format!(
                "package has too many entries ({} > {})",
                zip.len(),
                limits.max_archive_entries
            )));
        }
        crate::opc::validate_zip_compression(&mut zip)?;
        let mut source = DocxSource::Zip(zip);
        open_from_source(
            &mut source,
            bytes.len(),
            limits,
            altchunk_depth,
            decomp,
            text_budget,
        )
    }
}

fn open_from_source(
    source: &mut DocxSource<'_>,
    source_size_bytes: usize,
    limits: &DocumentLimits,
    altchunk_depth: u8,
    decomp: &mut DecompressionBudget,
    text_budget: &crate::limits::TextBudget,
) -> Result<DocxState> {
    let mut content_parts = ContentParts::new(decomp, limits.max_xml_general_refs);

    // Resolve the main document part per ECMA-376 OPC: prefer `_rels/.rels`
    // `officeDocument` (Transitional or Strict) and fall back to `word/document.xml`.
    let main_document_path = resolve_main_document_path(source, &mut content_parts)?;

    // Supplementary parts are best-effort when absent or malformed, while explicit
    // caller resource limits (`max_decompressed_bytes`, `max_xml_general_refs`)
    // always propagate as errors rather than silently dropping content.
    let main_rels_path = part_rels_path(&main_document_path);
    let warnings_before_main_rels = content_parts.warnings.len();
    let main_rels_xml = content_parts.optional_xml_part(source, &main_rels_path, false)?;
    let main_rels_damaged = content_parts.warnings.len() > warnings_before_main_rels;
    let rels = main_rels_xml.as_deref().map(parse_rels).unwrap_or_default();
    let typed_main_rels = main_rels_xml
        .as_deref()
        .map(parse_typed_rels)
        .unwrap_or_default();
    let styles_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/styles",
        ],
        "word/styles.xml",
    );
    let numbering_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/numbering",
        ],
        "word/numbering.xml",
    );
    let settings_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/settings",
        ],
        "word/settings.xml",
    );
    let comments_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/comments",
        ],
        "word/comments.xml",
    );
    let comments_ext_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &["http://schemas.microsoft.com/office/2011/relationships/commentsExtended"],
        "word/commentsExtended.xml",
    );
    let footnotes_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/footnotes",
        ],
        "word/footnotes.xml",
    );
    let endnotes_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/endnotes",
        ],
        "word/endnotes.xml",
    );
    let styles = if source.has_entry_or_error_ci(&styles_path) {
        let raw = source.content_part_str(&styles_path, content_parts.decomp);
        content_parts.decomp.ensure_within_limit()?;
        match raw {
            Ok(xml) => {
                check_xml_general_refs(xml.as_bytes(), limits.max_xml_general_refs)
                    .map_err(|reason| Error::Docx(format!("{styles_path}: {reason}")))?;
                let (parsed, malformed_offset) = styles::parse_with_depth_limit_and_status(&xml)
                    .map_err(|reason| Error::Docx(format!("{styles_path}: {reason}")))?;
                if let Some(offset) = malformed_offset {
                    let mut warnings = markup_warnings_inner(&styles_path, &xml, false);
                    if warnings.is_empty() {
                        warnings.push(ContentWarning::MalformedPart {
                            part: styles_path.clone(),
                            byte_offset: offset,
                        });
                    }
                    content_parts.record_warnings_for_part(&styles_path, warnings);
                }
                parsed
            }
            Err(reason) => {
                content_parts.record_unreadable(&styles_path, reason);
                styles::Styles::default()
            }
        }
    } else {
        styles::Styles::default()
    };
    let numbering = content_parts
        .optional_xml_part(source, &numbering_path, true)?
        .map(|s| numbering::parse(&s))
        .unwrap_or_default();
    let mut store =
        pictures::PictureStore::new(limits.max_total_media_bytes, limits.skip_image_bytes);
    let media = store.read(source, &main_document_path, &rels, content_parts.decomp);
    content_parts.decomp.ensure_within_limit()?;

    // The body is the one required part.
    let (doc_xml, mut doc_preflight) = content_parts.main(source, &main_document_path)?;
    let sect_pr_bundle = body::parse_sect_pr_bundle(&doc_xml, &doc_preflight);
    let main_chart_rids = if doc_preflight.features.has_chart {
        chart::scan_chart_rids(&doc_xml)
    } else {
        Vec::new()
    };
    let main_chart_source = pictures::StoryChartSource {
        source_part: &main_document_path,
        chart_rids: &main_chart_rids,
        rels: &rels,
        rels_damaged: main_rels_damaged,
        max_xml_general_refs: limits.max_xml_general_refs,
    };
    let charts = store.read_charts(source, main_chart_source, &mut content_parts, text_budget)?;
    let alt_chunks = if doc_preflight.features.has_alt_chunk
        && !altchunk::scan_altchunk_rids(&doc_xml).is_empty()
    {
        let ctypes = source
            .part_str_ci(
                "[Content_Types].xml",
                content_parts.decomp,
                limits.max_xml_general_refs,
            )?
            .map(|s| altchunk::PackageContentTypes::parse(&s))
            .unwrap_or_default();
        altchunk::read_alt_chunks(
            source,
            &doc_xml,
            &altchunk::AltChunkReadContext {
                source_part: &main_document_path,
                rels: &rels,
                ctypes: &ctypes,
                text_budget,
                limits,
                nesting_depth: altchunk_depth,
            },
            content_parts.decomp,
            &mut store,
            &mut content_parts.warnings,
        )?
    } else {
        HashMap::new()
    };
    let mut chart_text_raw =
        store.read_story_chart_text(source, main_chart_source, &mut content_parts, text_budget)?;
    let core_properties = source
        .part_str(
            "docProps/core.xml",
            content_parts.decomp,
            limits.max_xml_general_refs,
        )?
        .map(|s| parse_core_properties(&s))
        .unwrap_or_default();
    let custom_properties = source
        .part_str(
            "docProps/custom.xml",
            content_parts.decomp,
            limits.max_xml_general_refs,
        )?
        .map(|s| parse_custom_properties(&s))
        .unwrap_or_default();
    let custom_property_fields = custom_properties
        .iter()
        .map(|(key, value)| (document_property_key(key), value.clone()))
        .collect::<HashMap<_, _>>();
    let custom_xml_items =
        read_custom_xml_items(source, content_parts.decomp, limits.max_xml_general_refs)?;
    let extended_properties = source
        .part_str(
            "docProps/app.xml",
            content_parts.decomp,
            limits.max_xml_general_refs,
        )?
        .map(|s| parse_extended_properties(&s))
        .unwrap_or_default();
    let settings_xml = source.wml_part_str(
        &settings_path,
        content_parts.decomp,
        limits.max_xml_general_refs,
    )?;
    let document_variables = settings_xml
        .as_deref()
        .map(parse_document_variables)
        .unwrap_or_default();
    let document_id = settings_xml.as_deref().and_then(parse_document_id);
    let preserve_legacy_form_cache = settings_xml
        .as_deref()
        .is_some_and(settings_preserves_legacy_form_cache);
    // Document-level footnote/endnote numbering (numStart/numFmt) applies to the
    // main body only; header/footer/note parts keep their own per-part local
    // numbering restarting at 1.
    let note_numbering = settings_xml
        .as_deref()
        .map(fields::note_numbering_from_settings)
        .unwrap_or_default();
    #[cfg(feature = "render")]
    let default_tab_stop_pt = settings_xml.as_deref().and_then(parse_default_tab_stop_pt);
    #[cfg(feature = "render")]
    let compatibility_mode = settings_xml
        .as_deref()
        .map_or(DEFAULT_COMPATIBILITY_MODE, parse_compatibility_mode);
    let document_properties = DocumentPropertyRefs {
        core: &core_properties,
        custom: &custom_property_fields,
        variables: &document_variables,
        extended: &extended_properties,
        file_size_bytes: Some(source_size_bytes),
    };
    let field_properties = fields::FieldDocumentProperties {
        core: document_properties.core,
        custom: document_properties.custom,
        variables: document_properties.variables,
        extended: document_properties.extended,
        file_size_bytes: document_properties.file_size_bytes,
    };
    let formula_cells = fields::FormulaCellBudget::default();
    let story_fields = StoryFieldContexts::build(
        &doc_xml,
        &mut doc_preflight,
        StoryFieldBuildEnv {
            styles: &styles,
            numbering: &numbering,
            properties: field_properties,
            preserve_legacy_form_cache,
            formula_cells: &formula_cells,
            max_text_bytes: limits.max_text_bytes,
            note_numbering,
            is_main: true,
        },
    )?;
    let ref_targets = story_fields.ref_targets;
    let ref_position_context = story_fields.ref_position_context;
    let ref_number_context = story_fields.ref_number_context;
    let note_ref_context = story_fields.note_ref_context;
    let page_ref_context = story_fields.page_ref_context;
    let section_context = story_fields.section_context;
    let style_ref_context = story_fields.style_ref_context;
    let legacy_form_context = story_fields.legacy_form_context;
    let table_formula_context = story_fields.table_formula_context;
    let sequence_heading_context = story_fields.sequence_heading_context;
    let toc_entries = story_fields.toc_entries;
    let bookmark_names = story_fields.bookmark_names;
    let body_computed_ref_targets = story_fields.computed_ref_targets;
    let body_computed_note_refs = story_fields.computed_note_refs;
    let body_computed_toc = story_fields.computed_toc;

    let ctx = body::Ctx {
        styles: &styles,
        numbering: &numbering,
        rels: &rels,
        media: &media,
        charts: &charts,
        alt_chunks: &alt_chunks,
        seen_altchunk_rids: Default::default(),
        seen_image_rids: Default::default(),
        ref_targets: &ref_targets,
        ref_position_context: &ref_position_context,
        ref_number_context: &ref_number_context,
        page_ref_context: &page_ref_context,
        note_ref_context: &note_ref_context,
        section_context: &section_context,
        style_ref_context: &style_ref_context,
        legacy_form_context: &legacy_form_context,
        table_formula_context: &table_formula_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
        core_properties: &core_properties,
        custom_properties: &custom_property_fields,
        document_variables: &document_variables,
        extended_properties: &extended_properties,
        file_size_bytes: Some(source_size_bytes),
        preserve_note_local_fields: false,
        ref_field_cursor: Default::default(),
        page_field_cursor: Default::default(),
        last_page_field_unsupported_display_format: Default::default(),
        page_ref_field_cursor: Default::default(),
        note_ref_field_cursor: Default::default(),
        section_field_cursor: Default::default(),
        style_ref_field_cursor: Default::default(),
        form_field_cursor: Default::default(),
        formula_field_cursor: Default::default(),
        last_formula_field_used_table_context: Default::default(),
        sequence_counters: Default::default(),
        sequence_heading_counts: Default::default(),
        sequence_heading_scopes: Default::default(),
        autonum_counter: Default::default(),
        listnum_counter: Default::default(),
        field_bookmarks: Default::default(),
        counters: Default::default(),
        paragraph_charts: Default::default(),
        content_too_deep: Default::default(),
        text_budget: Some(text_budget),
        section_column_capture: Default::default(),
        pagination_capture: Default::default(),
        well_formed_xml: Default::default(),
        rpr_cache: Default::default(),
        paragraph_runs_scratch: Default::default(),
        note_ref_capture: Default::default(),
        #[cfg(feature = "render")]
        render_notes: None,
        #[cfg(feature = "render")]
        render_note_entry: Default::default(),
    };
    #[cfg(feature = "render")]
    let render_ctx = note_ref_context.has_render_targets().then(|| {
        let mut render_ctx = ctx.clone();
        render_ctx.text_budget = None;
        render_ctx
    });
    ctx.begin_section_column_capture();
    ctx.begin_pagination_capture();
    if doc_preflight.features.has_footnote_ref || doc_preflight.features.has_endnote_ref {
        ctx.begin_inline_note_ref_capture(
            doc_preflight.features.has_footnote_ref,
            doc_preflight.features.has_endnote_ref,
        );
    }
    let mut blocks =
        body::parse_document_with_well_formed(&doc_xml, &ctx, doc_preflight.well_formed); // body only
    let inline_note_refs = ctx.take_inline_note_ref_capture();
    text_budget.ensure_within_limit()?;
    let body_raw_bytes = blocks_raw_text_bytes(&blocks);
    if body_raw_bytes > limits.max_text_bytes
        && blocks_non_ws_text_bytes(&blocks) > limits.max_text_bytes
    {
        return Err(Error::Docx(format!(
            "extracted text exceeds limit ({} bytes)",
            limits.max_text_bytes
        )));
    }
    let mut placer = pictures::PicturePlacer::new(
        limits.max_repeated_picture_bytes,
        limits.max_repeated_chart_bytes,
        limits.skip_image_bytes,
    );
    placer.place(&store, &mut blocks);
    let body::BodySectionColumnHints {
        gaps: section_column_gap_pt,
        layouts: section_column_layouts,
        separators: section_column_separators,
        rtl: section_column_rtl,
    } = ctx.take_section_column_hints();
    let body_hints = ctx.take_layout_hints();
    let pagination_hints = body_hints.pagination;
    let line_spacing_hints = body_hints.line_spacing;
    let tab_stops = body_hints.tab_stops;
    let table_row_pagination = body_hints.table_rows;
    let table_cell_pagination = body_hints.table_cells;
    let table_cell_line_spacing = body_hints.table_cell_line_spacing;
    let table_cell_column_break_offsets = body_hints.table_cell_column_breaks;
    let table_cell_tab_stops = body_hints.table_cell_tabs;
    let column_break_offsets = body_hints.column_break_offsets;
    let table_nested_pagination = body_hints.table_nested;
    let source_block_anchors = body_hints.source_block_anchors;
    // Footnotes/endnotes live in their own parts. Keep them SEPARATE from the body
    // (not appended into `model.blocks`); their parts are preserved verbatim on save.
    // They are re-joined for the read/text views below and in `Document::model()`.
    let footnotes_required = doc_preflight.features.has_non_separator_footnote_ref
        || (!doc_preflight.well_formed
            && xml_text::has_non_separator_note_ref(&doc_xml, b"footnoteReference"));
    let endnotes_required = doc_preflight.features.has_non_separator_endnote_ref
        || (!doc_preflight.well_formed
            && xml_text::has_non_separator_note_ref(&doc_xml, b"endnoteReference"));
    let part_env = PartParseEnv {
        styles: &styles,
        numbering: &numbering,
        properties: document_properties,
        preserve_legacy_form_cache,
        formula_cells: &formula_cells,
        max_xml_general_refs: limits.max_xml_general_refs,
        text_budget,
        main_document_path: &main_document_path,
        footnotes_path: &footnotes_path,
        endnotes_path: &endnotes_path,
        footnotes_required,
        endnotes_required,
    };
    let mut note_part = read_notes(
        source,
        &mut content_parts,
        NoteKind::Footnote,
        &mut store,
        &mut placer,
        part_env,
        #[cfg(feature = "render")]
        &note_ref_context,
    )?;
    content_parts.decomp.ensure_within_limit()?;
    text_budget.ensure_within_limit()?;
    let mut endnote_part = read_notes(
        source,
        &mut content_parts,
        NoteKind::Endnote,
        &mut store,
        &mut placer,
        part_env,
        #[cfg(feature = "render")]
        &note_ref_context,
    )?;
    content_parts.decomp.ensure_within_limit()?;
    text_budget.ensure_within_limit()?;
    let notes_raw_bytes = blocks_raw_text_bytes(&note_part.blocks)
        .saturating_add(blocks_raw_text_bytes(&endnote_part.blocks));
    if body_raw_bytes.saturating_add(notes_raw_bytes) > limits.max_text_bytes
        && blocks_non_ws_text_bytes(&blocks)
            .saturating_add(blocks_non_ws_text_bytes(&note_part.blocks))
            .saturating_add(blocks_non_ws_text_bytes(&endnote_part.blocks))
            > limits.max_text_bytes
    {
        return Err(Error::Docx(format!(
            "extracted text exceeds limit ({} bytes)",
            limits.max_text_bytes
        )));
    }
    #[cfg(feature = "render")]
    let endnote_block_offset = note_part
        .render_blocks
        .as_ref()
        .unwrap_or(&note_part.blocks)
        .len();
    #[cfg(feature = "render")]
    let render_notes = (note_part.render_blocks.is_some() || endnote_part.render_blocks.is_some())
        .then(|| {
            let render_blocks = |part: &mut NotePartRead| {
                let labeled = part.render_blocks.take();
                labeled.unwrap_or_else(|| copy_without_large_content(&mut part.blocks))
            };
            let mut blocks = render_blocks(&mut note_part);
            blocks.extend(render_blocks(&mut endnote_part));
            blocks
        });
    let endnote_payload_offset = note_part.blocks.len();
    for payload in endnote_part
        .source_entries
        .iter_mut()
        .filter_map(|e| e.payload.as_mut())
    {
        payload.notes.start += endnote_payload_offset;
        payload.notes.end += endnote_payload_offset;
    }
    note_part.blocks.extend(endnote_part.blocks);
    note_part
        .source_entries
        .append(&mut endnote_part.source_entries);
    #[cfg(feature = "render")]
    note_part.pagination.extend(endnote_part.pagination);
    #[cfg(feature = "render")]
    note_part.entry_starts.extend(
        endnote_part
            .entry_starts
            .into_iter()
            .filter_map(|start| endnote_block_offset.checked_add(start)),
    );
    #[cfg(feature = "render")]
    note_part.line_spacing.extend(endnote_part.line_spacing);
    #[cfg(feature = "render")]
    note_part.table_rows.extend(endnote_part.table_rows);
    #[cfg(feature = "render")]
    note_part.table_cells.extend(endnote_part.table_cells);
    #[cfg(feature = "render")]
    note_part
        .table_cell_line_spacing
        .extend(endnote_part.table_cell_line_spacing);
    #[cfg(feature = "render")]
    note_part.table_nested.extend(endnote_part.table_nested);
    #[cfg(feature = "render")]
    note_part.tab_stops.extend(endnote_part.tab_stops);
    #[cfg(feature = "render")]
    note_part
        .table_cell_tab_stops
        .extend(endnote_part.table_cell_tab_stops);
    note_part.records.append(&mut endnote_part.records);
    note_part.revisions.extend(endnote_part.revisions);
    note_part
        .floating_shapes
        .extend(endnote_part.floating_shapes);
    note_part.text_boxes.extend(endnote_part.text_boxes);
    note_part.fields.extend(endnote_part.fields);
    if !endnote_part.chart_text.is_empty() {
        if !note_part.chart_text.is_empty() {
            note_part.chart_text.push('\n');
        }
        note_part.chart_text.push_str(&endnote_part.chart_text);
    }
    extend_missing_comment_anchors(&mut note_part.comment_anchors, endnote_part.comment_anchors);
    let field_resolution_context = fields::FieldResolutionContext {
        properties: field_properties,
        document_bookmarks: &ref_targets,
        note_refs: &note_ref_context,
        sections: &section_context,
        style_refs: &style_ref_context,
        legacy_forms: &legacy_form_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
    };
    let note_ref_scans = if !note_part.records.is_empty()
        && (doc_preflight.features.has_footnote_ref || doc_preflight.features.has_endnote_ref)
    {
        let scans = body::scan_note_ref_positions_with_inline(
            &doc_xml,
            &doc_preflight,
            doc_preflight.features.has_footnote_ref,
            doc_preflight.features.has_endnote_ref,
            &field_resolution_context,
            inline_note_refs,
        );
        attach_note_reference_anchors_from_scans(&mut note_part.records, &scans.0, &scans.1);
        Some(scans)
    } else {
        None
    };
    let shape_field_context = ShapeFieldContext {
        properties: field_properties,
        document_bookmarks: &ref_targets,
        ref_positions: &ref_position_context,
        ref_numbers: &ref_number_context,
        page_refs: &page_ref_context,
        note_refs: &note_ref_context,
        sections: &section_context,
        legacy_forms: &legacy_form_context,
        table_formulas: &table_formula_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
        style_refs: &style_ref_context,
        sequence_headings: &sequence_heading_context,
    };
    let mut floating_shapes = if doc_preflight.features.has_wp_anchor {
        read_floating_shapes_with_preflight(
            &doc_xml,
            &doc_preflight,
            shape_field_context,
            Some(&source_block_anchors),
            #[cfg(feature = "render")]
            None,
        )
    } else {
        Vec::new()
    };
    #[cfg(feature = "render")]
    let body_shape_count = floating_shapes.len();
    floating_shapes.extend(note_part.floating_shapes);
    let mut text_boxes = if doc_preflight.features.has_txbx_content
        || doc_preflight.max_depth >= body::MAX_BODY_DEPTH
    {
        let mut text_box_ctx = ctx.clone();
        text_box_ctx.text_budget = None;
        let boxes = read_text_boxes_with_preflight(
            &doc_xml,
            &doc_preflight,
            &text_box_ctx,
            &floating_shapes,
        );
        if text_box_ctx.content_too_deep.get() {
            ctx.content_too_deep.set(true);
        }
        ctx.seen_image_rids
            .borrow_mut()
            .extend(text_box_ctx.seen_image_rids.into_inner());
        boxes
    } else {
        Vec::new()
    };
    content_parts.record_depth(&main_document_path, &ctx);
    content_parts.record_media_warnings(
        source,
        &main_document_path,
        &rels,
        main_rels_damaged,
        &store,
        &ctx.seen_image_rids.borrow(),
    );
    text_boxes.extend(note_part.text_boxes);
    // Running headers/footers referenced by the body's sectPr(s). `ctx` only holds
    // shared (&) borrows of rels/styles/numbering, so the &mut zip pass is fine.
    let mut copies = HeaderFooterCopies::with_limit(limits.max_repeated_header_footer_bytes);
    let HeaderFooterRead {
        sections: section_header_footers,
        records: header_footers,
        comment_anchors: header_footer_comment_anchors,
        text_boxes: header_footer_text_boxes,
        revisions: header_footer_revisions,
        floating_shapes: header_footer_floating_shapes,
        fields: header_footer_fields,
        chart_text: header_footer_chart_text,
    } = read_headers_footers(
        source,
        &mut content_parts,
        &mut store,
        &mut copies,
        &sect_pr_bundle.hf_ref_sections,
        &rels,
        part_env,
    )?;
    if !note_part.chart_text.is_empty() {
        if !chart_text_raw.is_empty() {
            chart_text_raw.push('\n');
        }
        chart_text_raw.push_str(&note_part.chart_text);
    }
    if !header_footer_chart_text.is_empty() {
        if !chart_text_raw.is_empty() {
            chart_text_raw.push('\n');
        }
        chart_text_raw.push_str(&header_footer_chart_text);
    }
    content_parts.decomp.ensure_within_limit()?;
    text_budget.ensure_within_limit()?;
    floating_shapes.extend(header_footer_floating_shapes);
    text_boxes.extend(header_footer_text_boxes);
    let running = ModelRunningSurfaces::new(
        &blocks,
        &section_header_footers,
        &mut copies,
        &store,
        &mut placer,
    );
    drop(section_header_footers);
    let running_raw = running_surfaces_text(&running);
    let final_header_footer = apply_section_header_footers(&mut blocks, running.blocks);
    content_parts.record_copies(&copies, &placer);
    let comments_part = content_parts.optional(source, &comments_path)?;
    content_parts.decomp.ensure_within_limit()?;
    let comments_ext_xml = source.wml_part_str(
        &comments_ext_path,
        content_parts.decomp,
        limits.max_xml_general_refs,
    )?;
    let mut comments = if let Some((xml, comments_preflight)) = comments_part.as_ref() {
        let comments_has_fields = comments_preflight.features.has_fields();
        let comments_fk = comments_preflight.features.field_kinds;
        // If `comments.xml` contains fields referencing body bookmarks/notes/TOC,
        // lazily populate any body contexts skipped because the body had no fields.
        let lazy_body_bookmarks = if comments_has_fields
            && comments_fk.may_need_ref_targets
            && !body_computed_ref_targets
            && doc_preflight.features.has_bookmark
        {
            Some(fields::ref_targets_with_properties(
                &doc_xml,
                field_properties,
                &legacy_form_context,
            ))
        } else {
            None
        };
        let doc_bookmarks_for_comments = lazy_body_bookmarks.as_ref().unwrap_or(&ref_targets);
        let lazy_body_note_refs = if comments_has_fields
            && !body_computed_note_refs
            && comments_fk.may_need_note_ref
            && (doc_preflight.features.has_footnote_ref
                || doc_preflight.features.has_endnote_ref
                || doc_preflight.features.has_comment_range)
        {
            Some(fields::note_ref_context_with_numbering(
                &doc_xml,
                doc_bookmarks_for_comments,
                field_properties,
                &legacy_form_context,
                note_numbering,
            ))
        } else {
            None
        };
        let doc_note_refs_for_comments = lazy_body_note_refs.as_ref().unwrap_or(&note_ref_context);
        let lazy_body_bookmarks_with_notes = if let Some(nr) = lazy_body_note_refs.as_ref() {
            if nr.has_targets() && doc_preflight.features.has_bookmark {
                Some(fields::ref_targets_with_note_context(
                    &doc_xml,
                    field_properties,
                    &legacy_form_context,
                    nr,
                ))
            } else {
                None
            }
        } else {
            None
        };
        let doc_bookmarks_for_comments = lazy_body_bookmarks_with_notes
            .as_ref()
            .unwrap_or(doc_bookmarks_for_comments);
        let lazy_body_toc = if comments_has_fields && !body_computed_toc && comments_fk.may_need_toc
        {
            Some(fields::toc_entries_with_properties(
                &doc_xml,
                &styles,
                &fields::TocResolutionSources {
                    ref_targets: doc_bookmarks_for_comments,
                    note_refs: doc_note_refs_for_comments,
                    sections: &section_context,
                    legacy_forms: &legacy_form_context,
                    sequence_headings: &sequence_heading_context,
                },
                field_properties,
            ))
        } else {
            None
        };
        let doc_toc_for_comments = lazy_body_toc.as_deref().unwrap_or(&toc_entries);

        if comments_has_fields
            && comments_fk.may_need_ref_pos_num
            && !doc_bookmarks_for_comments.is_empty()
        {
            fields::check_ref_expansion_budget(
                xml,
                doc_bookmarks_for_comments,
                limits.max_text_bytes,
            )?;
        }
        let comments_legacy_form_context =
            if comments_has_fields && comments_fk.may_need_legacy_form {
                fields::legacy_form_context(xml, preserve_legacy_form_cache)
            } else {
                fields::LegacyFormContext::empty(preserve_legacy_form_cache)
            };
        let comments_section_context = if comments_has_fields && comments_fk.may_need_section {
            fields::section_context_with_properties(
                xml,
                doc_bookmarks_for_comments,
                field_properties,
                &comments_legacy_form_context,
            )
        } else {
            fields::SectionContext::default()
        };
        let comments_style_ref_context = if comments_has_fields && comments_fk.may_need_style_ref {
            fields::style_ref_context_with_properties(
                xml,
                &styles,
                &numbering,
                &fields::StyleRefResolutionSources {
                    document_bookmarks: doc_bookmarks_for_comments,
                    note_refs: doc_note_refs_for_comments,
                    sections: &comments_section_context,
                },
                field_properties,
                &comments_legacy_form_context,
            )
        } else {
            fields::StyleRefContext::default()
        };
        comments::parse(
            xml,
            &fields::FieldResolutionContext {
                properties: field_properties,
                document_bookmarks: doc_bookmarks_for_comments,
                note_refs: doc_note_refs_for_comments,
                sections: &comments_section_context,
                style_refs: &comments_style_ref_context,
                legacy_forms: &comments_legacy_form_context,
                toc_entries: doc_toc_for_comments,
                bookmark_names: &bookmark_names,
            },
        )
    } else {
        Vec::new()
    };
    if let (Some((comments_xml, _)), Some(comments_ext_xml)) =
        (comments_part.as_ref(), comments_ext_xml.as_deref())
    {
        comments::apply_extended_parent_ids(&mut comments, comments_xml, comments_ext_xml);
    }
    let comments_text_bytes: usize = comments
        .iter()
        .fold(0usize, |acc, c| acc.saturating_add(c.text.len()));
    if comments_text_bytes > limits.max_text_bytes {
        return Err(Error::Docx(format!(
            "extracted text exceeds limit ({} bytes)",
            limits.max_text_bytes
        )));
    }
    for comment in &comments {
        text_budget.charge_str(&comment.text);
    }
    text_budget.ensure_within_limit()?;
    let fresh_conversion_notes = note_ref_scans.and_then(|(footnotes, endnotes)| {
        exact_fresh_conversion_notes_from_scans(
            &mut blocks,
            &note_part.records,
            &note_part.source_entries,
            footnotes,
            endnotes,
        )
    });
    if !comments.is_empty() {
        let mut comment_anchors = if doc_preflight.features.has_comment_range {
            comments::parse_anchors_with_preflight(
                &doc_xml,
                &doc_preflight,
                &field_resolution_context,
            )
        } else {
            HashMap::new()
        };
        extend_missing_comment_anchors(&mut comment_anchors, note_part.comment_anchors);
        extend_missing_comment_anchors(&mut comment_anchors, header_footer_comment_anchors);
        for comment in &mut comments {
            comment.anchor = comment_anchors.get(&comment.id).cloned();
        }
    }
    let mut fields = if doc_preflight.features.has_fields() {
        fields::parse_with_contexts_and_preflight(
            &doc_xml,
            Some(&doc_preflight),
            fields::ComputedResultContexts {
                bookmarks: &ref_targets,
                ref_positions: &ref_position_context,
                ref_numbers: &ref_number_context,
                page_refs: &page_ref_context,
                note_refs: &note_ref_context,
                sections: &section_context,
                style_refs: &style_ref_context,
                legacy_forms: &legacy_form_context,
                table_formulas: &table_formula_context,
                sequence_headings: &sequence_heading_context,
                toc_entries: &toc_entries,
                bookmark_names: &bookmark_names,
                core_properties: &core_properties,
                custom_properties: &custom_property_fields,
                document_variables: &document_variables,
                extended_properties: &extended_properties,
                file_size_bytes: Some(source_size_bytes),
            },
        )
    } else {
        Vec::new()
    };
    let mut revisions = if doc_preflight.features.has_revision {
        revisions::parse_with_well_formed(
            &doc_xml,
            &field_resolution_context,
            doc_preflight.well_formed,
        )
    } else {
        Vec::new()
    };
    revisions.extend(note_part.revisions);
    revisions.extend(header_footer_revisions);
    let deleted_revision_bytes: usize = revisions
        .iter()
        .filter(|r| {
            matches!(
                r.kind,
                crate::RevisionKind::Deletion | crate::RevisionKind::MoveFrom
            )
        })
        .fold(0usize, |acc, r| acc.saturating_add(r.text.len()));
    if deleted_revision_bytes > limits.max_text_bytes {
        return Err(Error::Docx(format!(
            "extracted text exceeds limit ({} bytes)",
            limits.max_text_bytes
        )));
    }
    for rev in revisions.iter().filter(|r| {
        matches!(
            r.kind,
            crate::RevisionKind::Deletion | crate::RevisionKind::MoveFrom
        )
    }) {
        text_budget.charge_str(&rev.text);
    }
    text_budget.ensure_within_limit()?;
    // Stats reflect the full visible content (body + notes).
    let stats = assemble::compute_stats(blocks.iter().chain(&note_part.blocks));
    #[cfg(feature = "render")]
    let render_body = render_ctx.and_then(|mut ctx| {
        ctx.render_notes = Some(body::RenderNotes::new(
            &note_ref_context,
            &note_part.render_ids,
            &endnote_part.render_ids,
        )?);
        ctx.begin_section_column_capture();
        ctx.begin_pagination_capture();
        let mut rendered =
            body::parse_document_with_well_formed(&doc_xml, &ctx, doc_preflight.well_formed);
        let body_content = TakenContent::take(&mut blocks);
        let same_content = body_content.matches(&TakenContent::take(&mut rendered));
        body_content.put(&mut blocks);
        if !same_content {
            debug_assert!(false, "the labels changed more than text");
            return None;
        }
        let hints = ctx.take_layout_hints();
        let mut rendered_shapes = if body_shape_count > 0 {
            read_floating_shapes_with_preflight(
                &doc_xml,
                &doc_preflight,
                shape_field_context,
                Some(&hints.source_block_anchors),
                ctx.render_notes,
            )
        } else {
            Vec::new()
        };
        rendered_shapes.extend_from_slice(&floating_shapes[body_shape_count..]);
        Some(NoteRenderBody {
            blocks: rendered,
            hints,
            columns: ctx.take_section_column_hints(),
            floating_shapes: rendered_shapes,
        })
    });
    let [header, first_header, even_header, footer, first_footer, even_footer] =
        final_header_footer;
    let model = DocModel {
        blocks, // body only
        regions: Vec::new(),
        // `.docx` text is Unicode (no ANSI codepage); these fields are not
        // meaningful here, unlike the `.doc` path's `lid`/codepage.
        meta: DocMeta {
            codepage: 0,
            lid: 0,
            stats,
        },
        custom_properties,
        custom_xml_items,
        setup: crate::model::DocSetup {
            page: sect_pr_bundle.page,
            header,
            first_header,
            even_header,
            footer,
            first_footer,
            even_footer,
            page_number_start: sect_pr_bundle.page_number_start,
            page_number_format: sect_pr_bundle.page_number_format,
            columns: sect_pr_bundle.columns,
            text_direction: sect_pr_bundle.text_direction,
            doc_grid: sect_pr_bundle.doc_grid,
            document_id,
            title_page: sect_pr_bundle.title_page,
            title: core_properties.title.clone(),
            subject: core_properties.subject.clone(),
            creator: core_properties.creator.clone(),
            description: core_properties.description.clone(),
            keywords: core_properties.keywords.clone(),
            category: core_properties.category.clone(),
            content_status: core_properties.content_status.clone(),
            last_modified_by: core_properties.last_modified_by.clone(),
            created: core_properties.created.clone(),
            modified: core_properties.modified.clone(),
            last_printed: core_properties.last_printed.clone(),
            revision: core_properties.revision.clone(),
            version: core_properties.version.clone(),
            ..crate::model::DocSetup::default()
        },
    };
    fields.extend(note_part.fields);
    fields.extend(header_footer_fields);
    let main_text = body_text(&model); // body only
                                       // Full text: body, notes, running headers/footers, and referenced chart text.
                                       // Comments remain separate (`Document::annotation_text` / `Document::comments`)
                                       // so `Document::open(&doc.to_docx()).text() == doc.text()` stays invariant.
                                       // Because `flatten(&model.blocks)` always terminates on a line boundary,
                                       // `finalize(body + rest)` equals joining `main_text` with `finalize(rest)`.
    let text = {
        let mut rest_raw = String::new();
        flatten(&note_part.blocks, &mut rest_raw);
        rest_raw.push_str(&running_raw);
        if !chart_text_raw.is_empty() {
            rest_raw.push_str(&chart_text_raw);
            rest_raw.push('\n');
        }
        if rest_raw.is_empty() {
            main_text.clone()
        } else {
            let rest = text::finalize(&rest_raw);
            if rest.is_empty() {
                main_text.clone()
            } else if main_text.is_empty() {
                rest
            } else {
                let mut combined = String::with_capacity(main_text.len() + 1 + rest.len());
                combined.push_str(&main_text);
                combined.push('\n');
                combined.push_str(&rest);
                combined
            }
        }
    };
    let total_extracted_bytes = text
        .len()
        .saturating_add(comments_text_bytes)
        .saturating_add(deleted_revision_bytes);
    if total_extracted_bytes > limits.max_text_bytes {
        return Err(Error::Docx(format!(
            "extracted text exceeds limit ({} bytes)",
            limits.max_text_bytes
        )));
    }
    let final_section_columns = sect_pr_bundle.final_section_columns;
    Ok(DocxState {
        model,
        notes: note_part.blocks,
        #[cfg(feature = "render")]
        render_body,
        #[cfg(feature = "render")]
        render_notes,
        fresh_conversion_notes,
        text,
        main_text,
        header_footer_text: text::finalize(&running_raw),
        package: crate::opc::Package::empty(),
        main_document_path,
        limits: limits.clone(),
        source_size_bytes,
        part_warnings: content_parts.warnings,
        comments,
        note_records: note_part.records,
        text_boxes,
        floating_shapes,
        pagination_hints,
        line_spacing_hints,
        #[cfg(feature = "render")]
        note_pagination_hints: note_part.pagination,
        #[cfg(feature = "render")]
        note_entry_starts: note_part.entry_starts,
        #[cfg(feature = "render")]
        note_line_spacing_hints: note_part.line_spacing,
        #[cfg(feature = "render")]
        note_table_row_pagination: note_part.table_rows,
        #[cfg(feature = "render")]
        note_table_cell_pagination: note_part.table_cells,
        #[cfg(feature = "render")]
        note_table_cell_line_spacing: note_part.table_cell_line_spacing,
        #[cfg(feature = "render")]
        note_table_nested_pagination: note_part.table_nested,
        #[cfg(feature = "render")]
        note_tab_stops: note_part.tab_stops,
        #[cfg(feature = "render")]
        note_table_cell_tab_stops: note_part.table_cell_tab_stops,
        running_line_spacing_hints: running.line_spacing,
        running_pagination_hints: running.pagination,
        running_tab_stops: running.tab_stops,
        running_table_cell_tab_stops: running.table_cell_tab_stops,
        running_table_layout_hints: running.table_layout,
        running_column_break_offsets: running.column_breaks,
        running_surface_parts: running.parts,
        running_surface_distances: running.distances,
        tab_stops,
        column_break_offsets,
        table_cell_column_break_offsets,
        section_column_gap_pt,
        section_column_layouts,
        section_column_separators,
        section_column_rtl,
        final_section_column_gap_pt: final_section_columns.gap_pt,
        final_section_column_layout: final_section_columns.layout,
        final_section_column_separator: final_section_columns.separator,
        final_section_column_rtl: final_section_columns.rtl,
        table_row_pagination,
        table_cell_pagination,
        table_cell_line_spacing,
        table_nested_pagination,
        table_cell_tab_stops,
        #[cfg(feature = "render")]
        default_tab_stop_pt,
        #[cfg(feature = "render")]
        compatibility_mode,
        header_footers,
        core_properties,
        fields,
        revisions,
    })
}

/// The bundled blank template bytes — a valid package this crate ships and tests.
const BLANK_DOCX: &[u8] = include_bytes!("../../assets/blank.docx");

impl DocxState {
    fn empty_fallback() -> Self {
        Self {
            model: DocModel::default(),
            notes: Vec::new(),
            #[cfg(feature = "render")]
            render_body: None,
            #[cfg(feature = "render")]
            render_notes: None,
            fresh_conversion_notes: None,
            note_records: Vec::new(),
            text_boxes: Vec::new(),
            floating_shapes: Vec::new(),
            pagination_hints: Vec::new(),
            line_spacing_hints: Vec::new(),
            #[cfg(feature = "render")]
            note_pagination_hints: Vec::new(),
            #[cfg(feature = "render")]
            note_entry_starts: Vec::new(),
            #[cfg(feature = "render")]
            note_line_spacing_hints: Vec::new(),
            #[cfg(feature = "render")]
            note_table_row_pagination: Vec::new(),
            #[cfg(feature = "render")]
            note_table_cell_pagination: Vec::new(),
            #[cfg(feature = "render")]
            note_table_cell_line_spacing: Vec::new(),
            #[cfg(feature = "render")]
            note_table_nested_pagination: Vec::new(),
            #[cfg(feature = "render")]
            note_tab_stops: Vec::new(),
            #[cfg(feature = "render")]
            note_table_cell_tab_stops: Vec::new(),
            running_line_spacing_hints: Vec::new(),
            running_pagination_hints: Vec::new(),
            running_tab_stops: Vec::new(),
            running_table_cell_tab_stops: Vec::new(),
            running_table_layout_hints: Vec::new(),
            running_column_break_offsets: Vec::new(),
            running_surface_parts: Vec::new(),
            running_surface_distances: Vec::new(),
            tab_stops: Vec::new(),
            column_break_offsets: Vec::new(),
            table_cell_column_break_offsets: Vec::new(),
            section_column_gap_pt: Vec::new(),
            section_column_layouts: Vec::new(),
            section_column_separators: Vec::new(),
            section_column_rtl: Vec::new(),
            final_section_column_gap_pt: None,
            final_section_column_layout: None,
            final_section_column_separator: false,
            final_section_column_rtl: false,
            table_row_pagination: Vec::new(),
            table_cell_pagination: Vec::new(),
            table_cell_line_spacing: Vec::new(),
            table_nested_pagination: Vec::new(),
            table_cell_tab_stops: Vec::new(),
            #[cfg(feature = "render")]
            default_tab_stop_pt: None,
            #[cfg(feature = "render")]
            compatibility_mode: DEFAULT_COMPATIBILITY_MODE,
            header_footers: Vec::new(),
            core_properties: CoreProperties::default(),
            text: String::new(),
            main_text: String::new(),
            header_footer_text: String::new(),
            package: crate::opc::Package::empty(),
            main_document_path: crate::opc::DEFAULT_MAIN_DOCUMENT_PATH.to_string(),
            limits: DocumentLimits::default(),
            source_size_bytes: 0,
            part_warnings: Vec::new(),
            comments: Vec::new(),
            fields: Vec::new(),
            revisions: Vec::new(),
        }
    }
}

/// A blank `.docx` state from the bundled template — backs [`crate::Document::new`].
/// Falls back to an empty non-editable state if the bundled asset cannot be opened;
/// see [`try_blank`] for the fallible variant.
pub(crate) fn blank() -> DocxState {
    open(BLANK_DOCX).unwrap_or_else(|_| DocxState::empty_fallback())
}

/// Fallible blank-template open — backs [`crate::Document::try_new`].
pub(crate) fn try_blank() -> Result<DocxState> {
    open(BLANK_DOCX)
}

/// What one section shows: default/first/even header, then default/first/even footer.
/// Sections share the parts instead of holding copies.
#[derive(Clone, Default)]
struct SectionHeaderFooter {
    surfaces: [Rc<RunningSurface>; 6],
    distances: crate::model::RunningSurfaceDistanceHints,
}

/// The header or footer parts shown in one place, normally one.
#[derive(Default)]
struct RunningSurface {
    parts: Vec<Rc<HeaderFooterPart>>,
}

impl RunningSurface {
    fn has_blocks(&self) -> bool {
        self.parts.iter().any(|part| !part.blocks.is_empty())
    }
}

/// A header or footer part, read once however many sections refer to it.
struct HeaderFooterPart {
    path: String,
    blocks: Vec<Block>,
    hints: body::BodyLayoutHints,
    text: String,
    comment_anchors: HashMap<String, TextAnchor>,
    text_boxes: Vec<TextBox>,
    revisions: Vec<Revision>,
    floating_shapes: Vec<FloatingShape>,
    fields: Vec<Field>,
    chart_text: String,
    copied: Cell<bool>,
    /// Size of what each section showing the part copies, worked out for the second one.
    copy_size: OnceCell<usize>,
    fields_size: OnceCell<usize>,
}

/// Accounts for the copies that sections make of shared headers and footers.
struct HeaderFooterCopies {
    left: usize,
    /// Sections that lack a header, a footer or its fields because the limit was reached.
    omitted_sections: HashSet<usize>,
}

impl HeaderFooterCopies {
    fn with_limit(limit: usize) -> Self {
        Self {
            left: limit,
            omitted_sections: HashSet::new(),
        }
    }

    fn allow(&mut self, section: usize, size: usize) -> bool {
        let left = self.left.checked_sub(size);
        match left {
            Some(left) => self.left = left,
            None => {
                self.omitted_sections.insert(section);
            }
        }
        left.is_some()
    }
}

/// One section's own copy of a running surface, for the public model and the writer.
#[derive(Default)]
struct RunningSurfaceCopy {
    blocks: Vec<Block>,
    /// Package parts the blocks came from.
    parts: Vec<String>,
    hints: body::BodyLayoutHints,
}

impl RunningSurface {
    fn copy(
        &self,
        section: usize,
        copies: &mut HeaderFooterCopies,
        store: &pictures::PictureStore,
        placer: &mut pictures::PicturePlacer,
    ) -> RunningSurfaceCopy {
        let mut copy = RunningSurfaceCopy::default();
        for part in &self.parts {
            if part.copied.replace(true) {
                let size = *part.copy_size.get_or_init(|| {
                    let content = (&part.path, &part.blocks, &part.hints);
                    crate::util::debug_size(&content)
                });
                if !copies.allow(section, size) {
                    continue;
                }
            }
            let start = copy.blocks.len();
            copy.blocks.extend_from_slice(&part.blocks);
            placer.place(store, &mut copy.blocks[start..]);
            copy.parts.push(part.path.clone());
            copy.hints.extend_from(&part.hints);
        }
        copy
    }
}

/// The running surfaces of each model section, in the shapes the model and the writer
/// use. There is one entry per section break and a last one for the document setup.
#[derive(Default)]
struct ModelRunningSurfaces {
    blocks: Vec<[Vec<Block>; 6]>,
    parts: Vec<crate::model::RunningSurfaceParts>,
    line_spacing: Vec<crate::model::RunningSurfaceLineSpacingHints>,
    pagination: Vec<crate::model::RunningSurfacePaginationHints>,
    tab_stops: Vec<crate::model::RunningSurfaceTabStopHints>,
    table_cell_tab_stops: Vec<crate::model::RunningSurfaceTableCellTabStopHints>,
    table_layout: Vec<crate::model::RunningSurfaceTableLayoutHints>,
    column_breaks: Vec<crate::model::RunningSurfaceColumnBreakHints>,
    distances: Vec<crate::model::RunningSurfaceDistanceHints>,
}

impl ModelRunningSurfaces {
    /// Align `sections` with the section breaks of `blocks`; the last section describes
    /// the document setup.
    fn new(
        blocks: &[Block],
        sections: &[SectionHeaderFooter],
        copies: &mut HeaderFooterCopies,
        store: &pictures::PictureStore,
        placer: &mut pictures::PicturePlacer,
    ) -> Self {
        let mut model = Self {
            distances: running_surface_distances_by_model_section(blocks, sections),
            ..Self::default()
        };
        let break_count = model.distances.len() - 1;
        for model_section in 0..=break_count {
            let index = if model_section == break_count {
                sections.len().saturating_sub(1)
            } else {
                model_section
            };
            model.push(match sections.get(index) {
                Some(section) => section
                    .surfaces
                    .each_ref()
                    .map(|surface| surface.copy(model_section, copies, store, placer)),
                None => Default::default(),
            });
        }
        model
    }

    fn push(&mut self, mut surfaces: [RunningSurfaceCopy; 6]) {
        fn each<T: Default>(
            surfaces: &mut [RunningSurfaceCopy; 6],
            take: impl Fn(&mut RunningSurfaceCopy) -> T,
        ) -> [T; 6] {
            surfaces.each_mut().map(take)
        }
        use std::mem::take;

        self.blocks
            .push(each(&mut surfaces, |s| take(&mut s.blocks)));
        self.parts.push(each(&mut surfaces, |s| take(&mut s.parts)));
        let [header, first_header, even_header, footer, first_footer, even_footer] =
            each(&mut surfaces, |s| take(&mut s.hints.line_spacing));
        let [header_table_cells, first_header_table_cells, even_header_table_cells, footer_table_cells, first_footer_table_cells, even_footer_table_cells] =
            each(&mut surfaces, |s| {
                take(&mut s.hints.table_cell_line_spacing)
            });
        self.line_spacing
            .push(crate::model::RunningSurfaceLineSpacingHints {
                header,
                header_table_cells,
                first_header,
                first_header_table_cells,
                even_header,
                even_header_table_cells,
                footer,
                footer_table_cells,
                first_footer,
                first_footer_table_cells,
                even_footer,
                even_footer_table_cells,
            });
        let [header, first_header, even_header, footer, first_footer, even_footer] =
            each(&mut surfaces, |s| {
                crate::model::RunningBlockPaginationHints {
                    paragraphs: take(&mut s.hints.pagination),
                    table_rows: take(&mut s.hints.table_rows),
                    table_cells: take(&mut s.hints.table_cells),
                }
            });
        self.pagination
            .push(crate::model::RunningSurfacePaginationHints {
                header,
                first_header,
                even_header,
                footer,
                first_footer,
                even_footer,
            });
        let [header, first_header, even_header, footer, first_footer, even_footer] =
            each(&mut surfaces, |s| take(&mut s.hints.tab_stops));
        self.tab_stops
            .push(crate::model::RunningSurfaceTabStopHints {
                header,
                first_header,
                even_header,
                footer,
                first_footer,
                even_footer,
            });
        let [header, first_header, even_header, footer, first_footer, even_footer] =
            each(&mut surfaces, |s| take(&mut s.hints.table_cell_tabs));
        self.table_cell_tab_stops
            .push(crate::model::RunningSurfaceTableCellTabStopHints {
                header,
                first_header,
                even_header,
                footer,
                first_footer,
                even_footer,
            });
        let [header, first_header, even_header, footer, first_footer, even_footer] =
            each(&mut surfaces, |s| crate::model::RunningTableLayoutHints {
                cell_column_breaks: take(&mut s.hints.table_cell_column_breaks),
                nested_tables: take(&mut s.hints.table_nested),
            });
        self.table_layout
            .push(crate::model::RunningSurfaceTableLayoutHints {
                header,
                first_header,
                even_header,
                footer,
                first_footer,
                even_footer,
            });
        let [header, first_header, even_header, footer, first_footer, even_footer] =
            each(&mut surfaces, |s| take(&mut s.hints.column_break_offsets));
        self.column_breaks
            .push(crate::model::RunningSurfaceColumnBreakHints {
                header,
                first_header,
                even_header,
                footer,
                first_footer,
                even_footer,
            });
    }
}

#[derive(Default)]
struct HeaderFooterRead {
    sections: Vec<SectionHeaderFooter>,
    records: Vec<HeaderFooter>,
    comment_anchors: HashMap<String, TextAnchor>,
    text_boxes: Vec<TextBox>,
    revisions: Vec<Revision>,
    floating_shapes: Vec<FloatingShape>,
    fields: Vec<Field>,
    chart_text: String,
}

#[derive(Clone, Copy)]
struct DocumentPropertyRefs<'a> {
    core: &'a CoreProperties,
    custom: &'a HashMap<String, String>,
    variables: &'a HashMap<String, String>,
    extended: &'a HashMap<String, String>,
    file_size_bytes: Option<usize>,
}

/// Shared environment for parsing a supplementary `.docx` part (header/footer or
/// notes): the stylesheet and numbering tables, the document property refs, and
/// whether cached legacy-form results should be preserved. Bundled so the part
/// readers take one value instead of four parallel parameters.
#[derive(Clone, Copy)]
struct PartParseEnv<'a> {
    styles: &'a styles::Styles,
    numbering: &'a numbering::Numbering,
    properties: DocumentPropertyRefs<'a>,
    preserve_legacy_form_cache: bool,
    /// Shared by all parts, because the limit is one per document.
    formula_cells: &'a fields::FormulaCellBudget,
    max_xml_general_refs: usize,
    text_budget: &'a crate::limits::TextBudget,
    main_document_path: &'a str,
    footnotes_path: &'a str,
    endnotes_path: &'a str,
    footnotes_required: bool,
    endnotes_required: bool,
}

struct StoryFieldBuildEnv<'a> {
    styles: &'a styles::Styles,
    numbering: &'a numbering::Numbering,
    properties: fields::FieldDocumentProperties<'a>,
    preserve_legacy_form_cache: bool,
    formula_cells: &'a fields::FormulaCellBudget,
    max_text_bytes: usize,
    note_numbering: fields::NoteNumbering,
    is_main: bool,
}

struct StoryFieldContexts {
    ref_targets: HashMap<String, String>,
    ref_position_context: fields::RefPositionContext,
    ref_number_context: fields::RefNumberContext,
    page_ref_context: fields::PageRefContext,
    fields_page_ref_context: Option<fields::PageRefContext>,
    note_ref_context: fields::NoteRefContext,
    section_context: fields::SectionContext,
    style_ref_context: fields::StyleRefContext,
    legacy_form_context: fields::LegacyFormContext,
    table_formula_context: fields::TableFormulaContext,
    sequence_heading_context: fields::SequenceHeadingContext,
    toc_entries: Vec<fields::TocEntry>,
    bookmark_names: HashSet<String>,
    computed_ref_targets: bool,
    computed_note_refs: bool,
    computed_toc: bool,
}

impl StoryFieldContexts {
    fn build(xml: &str, preflight: &mut WmlPreflight, env: StoryFieldBuildEnv<'_>) -> Result<Self> {
        let StoryFieldBuildEnv {
            styles,
            numbering,
            properties,
            preserve_legacy_form_cache,
            formula_cells,
            max_text_bytes,
            note_numbering,
            is_main,
        } = env;
        let features = preflight.features;
        let has_fields = features.has_fields();
        let fk = features.field_kinds;

        let legacy_form_context = if has_fields && fk.may_need_legacy_form {
            fields::legacy_form_context(xml, preserve_legacy_form_cache)
        } else {
            fields::LegacyFormContext::empty(preserve_legacy_form_cache)
        };

        let compute_ref_targets = has_fields && features.has_bookmark && fk.may_need_ref_targets;
        let raw_ref_targets = if compute_ref_targets {
            fields::ref_targets_with_properties(xml, properties, &legacy_form_context)
        } else {
            HashMap::new()
        };
        if has_fields && fk.may_need_ref_pos_num && !raw_ref_targets.is_empty() {
            fields::check_ref_expansion_budget(xml, &raw_ref_targets, max_text_bytes)?;
        }

        let ref_position_context = if has_fields && fk.may_need_ref_pos_num {
            fields::ref_position_context(xml, numbering)
        } else {
            fields::RefPositionContext::default()
        };
        let ref_number_context = if has_fields && fk.may_need_ref_pos_num {
            fields::ref_number_context(xml, numbering)
        } else {
            fields::RefNumberContext::empty()
        };

        let need_render_notes = is_main
            && cfg!(feature = "render")
            && (features.has_footnote_ref || features.has_endnote_ref);
        let has_note_or_comment_markers =
            features.has_footnote_ref || features.has_endnote_ref || features.has_comment_range;
        let compute_note_refs = (has_fields && fk.may_need_note_ref && has_note_or_comment_markers)
            || need_render_notes;
        let note_ref_context = if compute_note_refs {
            fields::note_ref_context_with_numbering(
                xml,
                &raw_ref_targets,
                properties,
                &legacy_form_context,
                note_numbering,
            )
        } else {
            fields::NoteRefContext::empty()
        };

        let ref_targets = if compute_ref_targets && note_ref_context.has_targets() {
            fields::ref_targets_with_note_context(
                xml,
                properties,
                &legacy_form_context,
                &note_ref_context,
            )
        } else {
            raw_ref_targets
        };

        let computed_page_ref = if has_fields && fk.may_need_page {
            Some(fields::page_ref_context_for_part(
                xml,
                &ref_targets,
                properties,
                &legacy_form_context,
                Some(&*preflight),
                is_main,
            ))
        } else {
            None
        };
        let (page_ref_context, fields_page_ref_context) = if is_main {
            (
                computed_page_ref.unwrap_or_else(fields::PageRefContext::empty),
                None,
            )
        } else {
            (fields::PageRefContext::empty(), computed_page_ref)
        };

        let section_context = if has_fields && fk.may_need_section {
            fields::section_context_with_properties(
                xml,
                &ref_targets,
                properties,
                &legacy_form_context,
            )
        } else {
            fields::SectionContext::default()
        };

        let style_ref_context = if has_fields && fk.may_need_style_ref {
            fields::style_ref_context_with_properties(
                xml,
                styles,
                numbering,
                &fields::StyleRefResolutionSources {
                    document_bookmarks: &ref_targets,
                    note_refs: &note_ref_context,
                    sections: &section_context,
                },
                properties,
                &legacy_form_context,
            )
        } else {
            fields::StyleRefContext::default()
        };

        let table_formula_context = if has_fields && fk.may_need_formula && features.has_tbl {
            fields::table_formula_context_with_properties(
                xml,
                &ref_targets,
                &note_ref_context,
                &section_context,
                properties,
                &legacy_form_context,
                formula_cells,
            )
        } else {
            fields::TableFormulaContext::default()
        };

        let sequence_heading_context = if has_fields && fk.may_need_seq {
            fields::sequence_heading_context(xml, styles)
        } else {
            fields::SequenceHeadingContext::default()
        };

        let compute_toc = has_fields && fk.may_need_toc;
        let toc_entries = if compute_toc {
            fields::toc_entries_with_properties_and_preflight(
                xml,
                styles,
                &fields::TocResolutionSources {
                    ref_targets: &ref_targets,
                    note_refs: &note_ref_context,
                    sections: &section_context,
                    legacy_forms: &legacy_form_context,
                    sequence_headings: &sequence_heading_context,
                },
                properties,
                Some(&*preflight),
            )
        } else {
            Vec::new()
        };

        Ok(Self {
            ref_targets,
            ref_position_context,
            ref_number_context,
            page_ref_context,
            fields_page_ref_context,
            note_ref_context,
            section_context,
            style_ref_context,
            legacy_form_context,
            table_formula_context,
            sequence_heading_context,
            toc_entries,
            bookmark_names: std::mem::take(&mut preflight.bookmark_names),
            computed_ref_targets: compute_ref_targets || !features.has_bookmark,
            computed_note_refs: compute_note_refs,
            computed_toc: compute_toc,
        })
    }
}

/// Read the header and footer parts referenced by the body's sectPr(s), each one once.
fn read_headers_footers(
    source: &mut DocxSource<'_>,
    content_parts: &mut ContentParts<'_>,
    store: &mut pictures::PictureStore,
    copies: &mut HeaderFooterCopies,
    hf_ref_sections: &[body::HeaderFooterRefs],
    rels: &Rels,
    part_env: PartParseEnv<'_>,
) -> Result<HeaderFooterRead> {
    let source_part = part_env.main_document_path;
    let mut read = HeaderFooterRead::default();
    let mut parts: HashMap<String, Option<Rc<HeaderFooterPart>>> = HashMap::new();
    let mut seen_records = HashSet::new();
    let mut inherited_surfaces: [Rc<RunningSurface>; 2] = Default::default();

    for (section, refs) in hf_ref_sections.iter().enumerate() {
        let mut surfaces: [RunningSurface; 6] = Default::default();
        for (is_footer, refs) in [(false, &refs.headers), (true, &refs.footers)] {
            let mut seen = HashSet::new();
            for reference in refs {
                let Some((target, false)) = rels.get(&reference.rel_id) else {
                    continue;
                };
                let path = normalize_part_from(source_part, target);
                let type_name = normalized_header_footer_type(&reference.type_name);
                if !seen.insert((path.clone(), type_name)) {
                    continue;
                }
                let part = match parts.get(&path) {
                    Some(part) => part.clone(),
                    None => {
                        let part =
                            read_header_footer_part(source, content_parts, store, &path, part_env)?
                                .map(Rc::new);
                        if let Some(part) = &part {
                            extend_missing_comment_anchors(
                                &mut read.comment_anchors,
                                part.comment_anchors.clone(),
                            );
                            extend_unique_revision_records(
                                &mut read.revisions,
                                part.revisions.clone(),
                            );
                            extend_unique_floating_shape_records(
                                &mut read.floating_shapes,
                                part.floating_shapes.clone(),
                            );
                            if !part.chart_text.is_empty() {
                                if !read.chart_text.is_empty() {
                                    read.chart_text.push('\n');
                                }
                                read.chart_text.push_str(&part.chart_text);
                            }
                        }
                        parts.insert(path.clone(), part.clone());
                        part
                    }
                };
                let Some(part) = part else {
                    continue;
                };
                let id = format!("{path}#{type_name}");
                if seen_records.insert(id.clone()) {
                    read.text_boxes
                        .extend(part.text_boxes.iter().map(|text_box| TextBox {
                            id: format!("{id}-text-box{}", text_box.id),
                            ..text_box.clone()
                        }));
                    if !part.text.is_empty() {
                        read.records.push(HeaderFooter {
                            id,
                            kind: header_footer_kind(is_footer, type_name),
                            section: None,
                            text: part.text.clone(),
                        });
                    }
                }
                // Every section lists the fields of the parts it refers to.
                if !part.fields.is_empty() {
                    let repeated = part.fields_size.get().is_some();
                    let size = *part
                        .fields_size
                        .get_or_init(|| crate::util::debug_size(&part.fields));
                    if !repeated || copies.allow(section, size) {
                        read.fields.extend_from_slice(&part.fields);
                    }
                }
                let position = match type_name {
                    "first" => 1,
                    "even" => 2,
                    _ => 0,
                };
                surfaces[position + 3 * usize::from(is_footer)]
                    .parts
                    .push(part);
            }
        }
        let mut surfaces = surfaces.map(Rc::new);
        // Omitted odd/default refs inherit the previous section; an explicit
        // default ref, even when blank/unresolved, resets the inherited surface.
        for (position, inherited, refs) in [(0, 0, &refs.headers), (3, 1, &refs.footers)] {
            let surface = &mut surfaces[position];
            let inherited = &mut inherited_surfaces[inherited];
            if has_default_header_footer_ref(refs) {
                *inherited = surface.clone();
            } else if inherited.has_blocks() {
                *surface = inherited.clone();
            }
        }
        read.sections.push(SectionHeaderFooter {
            surfaces,
            distances: crate::model::RunningSurfaceDistanceHints {
                header_pt: refs
                    .header_distance_twips
                    .map(|distance| distance as f32 / 20.0),
                footer_pt: refs
                    .footer_distance_twips
                    .map(|distance| distance as f32 / 20.0),
            },
        });
    }
    Ok(read)
}

fn extend_unique_revision_records(records: &mut Vec<Revision>, next: Vec<Revision>) {
    for record in next {
        if !records.contains(&record) {
            records.push(record);
        }
    }
}

fn extend_unique_floating_shape_records(
    records: &mut Vec<FloatingShape>,
    next: Vec<FloatingShape>,
) {
    for record in next {
        if !records.contains(&record) {
            records.push(record);
        }
    }
}

/// Move the section surfaces of `running` into the section breaks and return those of
/// the document setup.
fn apply_section_header_footers(
    blocks: &mut [Block],
    running: Vec<[Vec<Block>; 6]>,
) -> [Vec<Block>; 6] {
    let mut running = running.into_iter();
    let setup = running.next_back().unwrap_or_default();
    let breaks = blocks.iter_mut().filter_map(|block| match block {
        Block::SectionBreak(setup) => Some(setup),
        _ => None,
    });
    for (setup, surfaces) in breaks.zip(running) {
        [
            setup.header,
            setup.first_header,
            setup.even_header,
            setup.footer,
            setup.first_footer,
            setup.even_footer,
        ] = surfaces;
    }
    setup
}

fn running_surface_distances_by_model_section(
    blocks: &[Block],
    sections: &[SectionHeaderFooter],
) -> Vec<crate::model::RunningSurfaceDistanceHints> {
    let section_break_count = blocks
        .iter()
        .filter(|block| matches!(block, Block::SectionBreak(_)))
        .count();
    let mut aligned =
        vec![crate::model::RunningSurfaceDistanceHints::default(); section_break_count + 1];
    for (target, source) in aligned
        .iter_mut()
        .take(section_break_count)
        .zip(sections.iter())
    {
        *target = source.distances;
    }
    if let (Some(target), Some(source)) = (aligned.last_mut(), sections.last()) {
        *target = source.distances;
    }
    aligned
}

fn has_default_header_footer_ref(refs: &[body::HeaderFooterRef]) -> bool {
    refs.iter()
        .any(|reference| normalized_header_footer_type(&reference.type_name) == "default")
}

/// Read one header/footer part with its own `_rels`/media, so links and images inside
/// the part resolve correctly.
fn read_header_footer_part(
    source: &mut DocxSource<'_>,
    content_parts: &mut ContentParts<'_>,
    store: &mut pictures::PictureStore,
    path: &str,
    env: PartParseEnv<'_>,
) -> Result<Option<HeaderFooterPart>> {
    let PartParseEnv {
        styles,
        numbering,
        properties,
        preserve_legacy_form_cache,
        formula_cells,
        max_xml_general_refs,
        text_budget,
        main_document_path: _,
        footnotes_path: _,
        endnotes_path: _,
        footnotes_required: _,
        endnotes_required: _,
    } = env;
    let Some((xml, mut part_preflight)) = content_parts.referenced(source, path)? else {
        return Ok(None);
    };
    #[cfg(test)]
    crate::util::work::add(crate::util::work::Work::HeaderFooterParts, 1);
    let hf_rels_path = part_rels_path(path);
    let warnings_before_hf_rels = content_parts.warnings.len();
    let part_rels = content_parts
        .optional_xml_part(source, &hf_rels_path, false)?
        .map(|s| parse_rels(&s))
        .unwrap_or_default();
    let hf_rels_damaged = content_parts.warnings.len() > warnings_before_hf_rels;
    let part_media = store.read(source, path, &part_rels, content_parts.decomp);
    content_parts.decomp.ensure_within_limit()?;
    let part_chart_rids = if part_preflight.features.has_chart {
        chart::scan_chart_rids(&xml)
    } else {
        Vec::new()
    };
    let part_chart_source = pictures::StoryChartSource {
        source_part: path,
        chart_rids: &part_chart_rids,
        rels: &part_rels,
        rels_damaged: hf_rels_damaged,
        max_xml_general_refs,
    };
    let part_charts = store.read_charts(source, part_chart_source, content_parts, text_budget)?;
    let part_chart_text =
        store.read_story_chart_text(source, part_chart_source, content_parts, text_budget)?;
    let empty_alt_chunks = HashMap::new();
    let field_properties = fields::FieldDocumentProperties {
        core: properties.core,
        custom: properties.custom,
        variables: properties.variables,
        extended: properties.extended,
        file_size_bytes: properties.file_size_bytes,
    };
    let story_fields = StoryFieldContexts::build(
        &xml,
        &mut part_preflight,
        StoryFieldBuildEnv {
            styles,
            numbering,
            properties: field_properties,
            preserve_legacy_form_cache,
            formula_cells,
            max_text_bytes: text_budget.max_bytes(),
            note_numbering: fields::NoteNumbering::default(),
            is_main: false,
        },
    )?;
    let ref_targets = story_fields.ref_targets;
    let ref_position_context = story_fields.ref_position_context;
    let ref_number_context = story_fields.ref_number_context;
    let page_ref_context = story_fields.page_ref_context;
    let fields_page_ref_context = story_fields.fields_page_ref_context;
    let note_ref_context = story_fields.note_ref_context;
    let section_context = story_fields.section_context;
    let style_ref_context = story_fields.style_ref_context;
    let legacy_form_context = story_fields.legacy_form_context;
    let table_formula_context = story_fields.table_formula_context;
    let sequence_heading_context = story_fields.sequence_heading_context;
    let toc_entries = story_fields.toc_entries;
    let bookmark_names = story_fields.bookmark_names;
    let field_resolution_context = fields::FieldResolutionContext {
        properties: field_properties,
        document_bookmarks: &ref_targets,
        note_refs: &note_ref_context,
        sections: &section_context,
        style_refs: &style_ref_context,
        legacy_forms: &legacy_form_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
    };
    let hf_ctx = body::Ctx {
        styles,
        numbering,
        rels: &part_rels,
        media: &part_media,
        charts: &part_charts,
        alt_chunks: &empty_alt_chunks,
        seen_altchunk_rids: Default::default(),
        seen_image_rids: Default::default(),
        ref_targets: &ref_targets,
        ref_position_context: &ref_position_context,
        ref_number_context: &ref_number_context,
        page_ref_context: &page_ref_context,
        note_ref_context: &note_ref_context,
        section_context: &section_context,
        style_ref_context: &style_ref_context,
        legacy_form_context: &legacy_form_context,
        table_formula_context: &table_formula_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
        core_properties: properties.core,
        custom_properties: properties.custom,
        document_variables: properties.variables,
        extended_properties: properties.extended,
        file_size_bytes: properties.file_size_bytes,
        preserve_note_local_fields: false,
        ref_field_cursor: Default::default(),
        page_field_cursor: Default::default(),
        last_page_field_unsupported_display_format: Default::default(),
        page_ref_field_cursor: Default::default(),
        note_ref_field_cursor: Default::default(),
        section_field_cursor: Default::default(),
        style_ref_field_cursor: Default::default(),
        form_field_cursor: Default::default(),
        formula_field_cursor: Default::default(),
        last_formula_field_used_table_context: Default::default(),
        sequence_counters: Default::default(),
        sequence_heading_counts: Default::default(),
        sequence_heading_scopes: Default::default(),
        autonum_counter: Default::default(),
        listnum_counter: Default::default(),
        field_bookmarks: Default::default(),
        counters: Default::default(),
        paragraph_charts: Default::default(),
        content_too_deep: Default::default(),
        text_budget: Some(text_budget),
        section_column_capture: Default::default(),
        pagination_capture: Default::default(),
        well_formed_xml: Default::default(),
        rpr_cache: Default::default(),
        paragraph_runs_scratch: Default::default(),
        note_ref_capture: Default::default(),
        #[cfg(feature = "render")]
        render_notes: None,
        #[cfg(feature = "render")]
        render_note_entry: Default::default(),
    };
    // Ids are completed with the part name and reference type where they are used.
    let text_boxes = if part_preflight.features.has_txbx_content
        || part_preflight.max_depth >= body::MAX_BODY_DEPTH
    {
        let mut hf_text_box_ctx = hf_ctx.clone();
        hf_text_box_ctx.text_budget = None;
        let boxes = read_text_boxes_with_prefix(&xml, &hf_text_box_ctx, &[], "");
        if hf_text_box_ctx.content_too_deep.get() {
            hf_ctx.content_too_deep.set(true);
        }
        hf_ctx
            .seen_image_rids
            .borrow_mut()
            .extend(hf_text_box_ctx.seen_image_rids.into_inner());
        boxes
    } else {
        Vec::new()
    };
    let floating_shapes = if part_preflight.features.has_wp_anchor {
        read_floating_shapes_with_preflight(
            &xml,
            &part_preflight,
            ShapeFieldContext {
                properties: field_properties,
                document_bookmarks: &ref_targets,
                ref_positions: &ref_position_context,
                ref_numbers: &ref_number_context,
                page_refs: &page_ref_context,
                note_refs: &note_ref_context,
                sections: &section_context,
                legacy_forms: &legacy_form_context,
                table_formulas: &table_formula_context,
                toc_entries: &toc_entries,
                bookmark_names: &bookmark_names,
                style_refs: &style_ref_context,
                sequence_headings: &sequence_heading_context,
            },
            None,
            #[cfg(feature = "render")]
            None,
        )
    } else {
        Vec::new()
    };
    let fields = if part_preflight.features.has_fields() {
        let fields_page_refs = fields_page_ref_context
            .as_ref()
            .unwrap_or(&page_ref_context);
        fields::parse_with_contexts_and_preflight(
            &xml,
            Some(&part_preflight),
            fields::ComputedResultContexts {
                bookmarks: &ref_targets,
                ref_positions: &ref_position_context,
                ref_numbers: &ref_number_context,
                page_refs: fields_page_refs,
                note_refs: &note_ref_context,
                sections: &section_context,
                style_refs: &style_ref_context,
                legacy_forms: &legacy_form_context,
                table_formulas: &table_formula_context,
                sequence_headings: &sequence_heading_context,
                toc_entries: &toc_entries,
                bookmark_names: &bookmark_names,
                core_properties: field_properties.core,
                custom_properties: field_properties.custom,
                document_variables: field_properties.variables,
                extended_properties: field_properties.extended,
                file_size_bytes: field_properties.file_size_bytes,
            },
        )
    } else {
        Vec::new()
    };
    hf_ctx.begin_pagination_capture();
    let blocks = body::parse_hdrftr_with_well_formed(&xml, &hf_ctx, part_preflight.well_formed);
    text_budget.ensure_within_limit()?;
    content_parts.record_depth(path, &hf_ctx);
    content_parts.record_media_warnings(
        source,
        path,
        &part_rels,
        hf_rels_damaged,
        store,
        &hf_ctx.seen_image_rids.borrow(),
    );
    let comment_anchors = if part_preflight.features.has_comment_range {
        comments::parse_anchors_with_preflight(&xml, &part_preflight, &field_resolution_context)
    } else {
        HashMap::new()
    };
    let revisions = if part_preflight.features.has_revision {
        revisions::parse_with_well_formed(
            &xml,
            &field_resolution_context,
            part_preflight.well_formed,
        )
    } else {
        Vec::new()
    };
    Ok(Some(HeaderFooterPart {
        path: path.to_string(),
        text: blocks_text(&blocks),
        blocks,
        hints: hf_ctx.take_layout_hints(),
        comment_anchors,
        text_boxes,
        revisions,
        floating_shapes,
        fields,
        chart_text: part_chart_text,
        copied: Cell::new(false),
        copy_size: OnceCell::new(),
        fields_size: OnceCell::new(),
    }))
}

fn extend_missing_comment_anchors(
    anchors: &mut HashMap<String, TextAnchor>,
    next: HashMap<String, TextAnchor>,
) {
    for (id, anchor) in next {
        anchors.entry(id).or_insert(anchor);
    }
}

fn normalized_header_footer_type(value: &str) -> &'static str {
    let value = value.trim();
    match value {
        "first" => "first",
        "even" => "even",
        _ => "default",
    }
}

fn header_footer_kind(is_footer: bool, type_name: &str) -> HeaderFooterKind {
    match (is_footer, type_name) {
        (false, "first") => HeaderFooterKind::FirstPageHeader,
        (false, "even") => HeaderFooterKind::EvenPageHeader,
        (false, _) => HeaderFooterKind::Header,
        (true, "first") => HeaderFooterKind::FirstPageFooter,
        (true, "even") => HeaderFooterKind::EvenPageFooter,
        (true, _) => HeaderFooterKind::Footer,
    }
}

#[derive(Default)]
struct NotePartRead {
    blocks: Vec<Block>,
    #[cfg(feature = "render")]
    render_blocks: Option<Vec<Block>>,
    #[cfg(feature = "render")]
    render_ids: HashSet<String>,
    source_entries: Vec<NoteSourceEntry>,
    #[cfg(feature = "render")]
    pagination: Vec<crate::model::PaginationHint>,
    #[cfg(feature = "render")]
    entry_starts: Vec<usize>,
    #[cfg(feature = "render")]
    line_spacing: Vec<Option<crate::model::LineSpacingHint>>,
    #[cfg(feature = "render")]
    table_rows: Vec<Vec<crate::model::TableRowPaginationHint>>,
    #[cfg(feature = "render")]
    table_cells: Vec<crate::model::TableCellPaginationHints>,
    #[cfg(feature = "render")]
    table_cell_line_spacing: Vec<crate::model::TableCellLineSpacingHints>,
    #[cfg(feature = "render")]
    table_nested: Vec<crate::model::TableCellNestedPaginationHints>,
    #[cfg(feature = "render")]
    tab_stops: Vec<Vec<crate::model::TabStop>>,
    #[cfg(feature = "render")]
    table_cell_tab_stops: Vec<crate::model::TableCellTabStopHints>,
    records: Vec<Note>,
    comment_anchors: HashMap<String, TextAnchor>,
    revisions: Vec<Revision>,
    floating_shapes: Vec<FloatingShape>,
    text_boxes: Vec<TextBox>,
    fields: Vec<Field>,
    chart_text: String,
}

struct NoteSourceEntry {
    id: String,
    kind: NoteKind,
    payload: Option<NotePayload>,
}

/// Read a footnotes/endnotes part (if present) into its real notes' blocks, with
/// the part's own rels/media so links and images inside notes resolve.
fn read_notes(
    source: &mut DocxSource<'_>,
    content_parts: &mut ContentParts<'_>,
    kind: NoteKind,
    store: &mut pictures::PictureStore,
    placer: &mut pictures::PicturePlacer,
    env: PartParseEnv<'_>,
    #[cfg(feature = "render")] render_note_context: &fields::NoteRefContext,
) -> Result<NotePartRead> {
    let PartParseEnv {
        styles,
        numbering,
        properties,
        preserve_legacy_form_cache,
        formula_cells,
        max_xml_general_refs,
        text_budget,
        main_document_path: _,
        footnotes_path,
        endnotes_path,
        footnotes_required,
        endnotes_required,
    } = env;
    let (name, tag, required): (&str, &[u8], bool) = match kind {
        NoteKind::Footnote => (footnotes_path, b"footnote", footnotes_required),
        NoteKind::Endnote => (endnotes_path, b"endnote", endnotes_required),
    };
    let part = if required {
        content_parts.referenced(source, name)?
    } else {
        content_parts.optional(source, name)?
    };
    let Some((xml, mut part_preflight)) = part else {
        return Ok(NotePartRead::default());
    };
    let note_rels_path = part_rels_path(name);
    let warnings_before_note_rels = content_parts.warnings.len();
    let part_rels = content_parts
        .optional_xml_part(source, &note_rels_path, false)?
        .map(|s| parse_rels(&s))
        .unwrap_or_default();
    let note_rels_damaged = content_parts.warnings.len() > warnings_before_note_rels;
    let part_media = store.read(source, name, &part_rels, content_parts.decomp);
    content_parts.decomp.ensure_within_limit()?;
    let part_chart_rids = if part_preflight.features.has_chart {
        chart::scan_chart_rids(&xml)
    } else {
        Vec::new()
    };
    let part_chart_source = pictures::StoryChartSource {
        source_part: name,
        chart_rids: &part_chart_rids,
        rels: &part_rels,
        rels_damaged: note_rels_damaged,
        max_xml_general_refs,
    };
    let part_charts = store.read_charts(source, part_chart_source, content_parts, text_budget)?;
    let part_chart_text =
        store.read_story_chart_text(source, part_chart_source, content_parts, text_budget)?;
    let empty_alt_chunks = HashMap::new();
    let field_properties = fields::FieldDocumentProperties {
        core: properties.core,
        custom: properties.custom,
        variables: properties.variables,
        extended: properties.extended,
        file_size_bytes: properties.file_size_bytes,
    };
    let story_fields = StoryFieldContexts::build(
        &xml,
        &mut part_preflight,
        StoryFieldBuildEnv {
            styles,
            numbering,
            properties: field_properties,
            preserve_legacy_form_cache,
            formula_cells,
            max_text_bytes: text_budget.max_bytes(),
            note_numbering: fields::NoteNumbering::default(),
            is_main: false,
        },
    )?;
    let ref_targets = story_fields.ref_targets;
    let ref_position_context = story_fields.ref_position_context;
    let ref_number_context = story_fields.ref_number_context;
    let page_ref_context = story_fields.page_ref_context;
    let fields_page_ref_context = story_fields.fields_page_ref_context;
    let note_ref_context = story_fields.note_ref_context;
    let section_context = story_fields.section_context;
    let style_ref_context = story_fields.style_ref_context;
    let legacy_form_context = story_fields.legacy_form_context;
    let table_formula_context = story_fields.table_formula_context;
    let sequence_heading_context = story_fields.sequence_heading_context;
    let toc_entries = story_fields.toc_entries;
    let bookmark_names = story_fields.bookmark_names;
    let field_resolution_context = fields::FieldResolutionContext {
        properties: field_properties,
        document_bookmarks: &ref_targets,
        note_refs: &note_ref_context,
        sections: &section_context,
        style_refs: &style_ref_context,
        legacy_forms: &legacy_form_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
    };
    let ctx = body::Ctx {
        styles,
        numbering,
        rels: &part_rels,
        media: &part_media,
        charts: &part_charts,
        alt_chunks: &empty_alt_chunks,
        seen_altchunk_rids: Default::default(),
        seen_image_rids: Default::default(),
        ref_targets: &ref_targets,
        ref_position_context: &ref_position_context,
        ref_number_context: &ref_number_context,
        page_ref_context: &page_ref_context,
        note_ref_context: &note_ref_context,
        section_context: &section_context,
        style_ref_context: &style_ref_context,
        legacy_form_context: &legacy_form_context,
        table_formula_context: &table_formula_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
        core_properties: properties.core,
        custom_properties: properties.custom,
        document_variables: properties.variables,
        extended_properties: properties.extended,
        file_size_bytes: properties.file_size_bytes,
        preserve_note_local_fields: true,
        ref_field_cursor: Default::default(),
        page_field_cursor: Default::default(),
        last_page_field_unsupported_display_format: Default::default(),
        page_ref_field_cursor: Default::default(),
        note_ref_field_cursor: Default::default(),
        section_field_cursor: Default::default(),
        style_ref_field_cursor: Default::default(),
        form_field_cursor: Default::default(),
        formula_field_cursor: Default::default(),
        last_formula_field_used_table_context: Default::default(),
        sequence_counters: Default::default(),
        sequence_heading_counts: Default::default(),
        sequence_heading_scopes: Default::default(),
        autonum_counter: Default::default(),
        listnum_counter: Default::default(),
        field_bookmarks: Default::default(),
        counters: Default::default(),
        paragraph_charts: Default::default(),
        content_too_deep: Default::default(),
        text_budget: Some(text_budget),
        section_column_capture: Default::default(),
        pagination_capture: Default::default(),
        well_formed_xml: Default::default(),
        rpr_cache: Default::default(),
        paragraph_runs_scratch: Default::default(),
        note_ref_capture: Default::default(),
        #[cfg(feature = "render")]
        render_notes: None,
        #[cfg(feature = "render")]
        render_note_entry: Default::default(),
    };
    let mut blocks = Vec::new();
    let mut records = Vec::new();
    let comment_anchors = if part_preflight.features.has_comment_range {
        comments::parse_anchors_with_preflight(&xml, &part_preflight, &field_resolution_context)
    } else {
        HashMap::new()
    };
    let revisions = if part_preflight.features.has_revision {
        revisions::parse_with_well_formed(
            &xml,
            &field_resolution_context,
            part_preflight.well_formed,
        )
    } else {
        Vec::new()
    };
    let floating_shapes = if part_preflight.features.has_wp_anchor {
        read_floating_shapes_with_preflight(
            &xml,
            &part_preflight,
            ShapeFieldContext {
                properties: field_properties,
                document_bookmarks: &ref_targets,
                ref_positions: &ref_position_context,
                ref_numbers: &ref_number_context,
                page_refs: &page_ref_context,
                note_refs: &note_ref_context,
                sections: &section_context,
                legacy_forms: &legacy_form_context,
                table_formulas: &table_formula_context,
                toc_entries: &toc_entries,
                bookmark_names: &bookmark_names,
                style_refs: &style_ref_context,
                sequence_headings: &sequence_heading_context,
            },
            None,
            #[cfg(feature = "render")]
            None,
        )
    } else {
        Vec::new()
    };
    let text_boxes = if part_preflight.features.has_txbx_content
        || part_preflight.max_depth >= body::MAX_BODY_DEPTH
    {
        let text_box_id_prefix = format!("{name}-text-box");
        let mut note_text_box_ctx = ctx.clone();
        note_text_box_ctx.text_budget = None;
        let boxes = read_text_boxes_with_prefix(
            &xml,
            &note_text_box_ctx,
            &floating_shapes,
            &text_box_id_prefix,
        );
        if note_text_box_ctx.content_too_deep.get() {
            ctx.content_too_deep.set(true);
        }
        ctx.seen_image_rids
            .borrow_mut()
            .extend(note_text_box_ctx.seen_image_rids.into_inner());
        boxes
    } else {
        Vec::new()
    };
    let fields = if part_preflight.features.has_fields() {
        let fields_page_refs = fields_page_ref_context
            .as_ref()
            .unwrap_or(&page_ref_context);
        fields::parse_with_contexts_and_preflight(
            &xml,
            Some(&part_preflight),
            fields::ComputedResultContexts {
                bookmarks: &ref_targets,
                ref_positions: &ref_position_context,
                ref_numbers: &ref_number_context,
                page_refs: fields_page_refs,
                note_refs: &note_ref_context,
                sections: &section_context,
                style_refs: &style_ref_context,
                legacy_forms: &legacy_form_context,
                table_formulas: &table_formula_context,
                sequence_headings: &sequence_heading_context,
                toc_entries: &toc_entries,
                bookmark_names: &bookmark_names,
                core_properties: field_properties.core,
                custom_properties: field_properties.custom,
                document_variables: field_properties.variables,
                extended_properties: field_properties.extended,
                file_size_bytes: field_properties.file_size_bytes,
            },
        )
    } else {
        Vec::new()
    };
    #[cfg(feature = "render")]
    let render_ctx = render_note_context
        .has_render_targets_for(kind == NoteKind::Endnote)
        .then(|| {
            let mut render_ctx = ctx.clone();
            render_ctx.text_budget = None;
            render_ctx
        });
    ctx.begin_pagination_capture();
    let note_entries =
        body::parse_note_entries_with_well_formed(&xml, &ctx, tag, part_preflight.well_formed);
    text_budget.ensure_within_limit()?;
    content_parts.record_depth(name, &ctx);
    content_parts.record_media_warnings(
        source,
        name,
        &part_rels,
        note_rels_damaged,
        store,
        &ctx.seen_image_rids.borrow(),
    );
    let layout_hints = ctx.take_layout_hints();
    blocks.reserve(note_entries.len());
    records.reserve(note_entries.len());
    let mut source_entries = Vec::with_capacity(note_entries.len());
    let mut block_offset = 0usize;
    #[cfg(feature = "render")]
    let mut entry_starts = Vec::with_capacity(note_entries.len());
    for (id, mut note_blocks) in note_entries {
        placer.place(store, &mut note_blocks);
        #[cfg(feature = "render")]
        if !note_blocks.is_empty() {
            entry_starts.push(block_offset);
        }
        let text = blocks_text(&note_blocks);
        let payload = note_write_payload(kind, &text, &note_blocks, &layout_hints, block_offset);
        block_offset = block_offset.saturating_add(note_blocks.len());
        source_entries.push(NoteSourceEntry {
            id: id.clone(),
            kind,
            payload,
        });
        records.push(Note {
            id,
            kind,
            text,
            anchor: None,
        });
        blocks.extend(note_blocks);
    }
    #[cfg(feature = "render")]
    let render_ids = {
        let mut counts = HashMap::new();
        for note in &records {
            *counts.entry(note.id.as_str()).or_insert(0usize) += 1;
        }
        counts
            .into_iter()
            .filter(|(_, count)| *count == 1)
            .map(|(id, _)| id.to_owned())
            .collect::<HashSet<_>>()
    };
    #[cfg(feature = "render")]
    let empty_ids = HashSet::new();
    #[cfg(feature = "render")]
    let render_ctx = render_ctx.and_then(|mut ctx| {
        let (footnotes, endnotes) = if kind == NoteKind::Footnote {
            (&render_ids, &empty_ids)
        } else {
            (&empty_ids, &render_ids)
        };
        ctx.render_notes = Some(body::RenderNotes::new(
            render_note_context,
            footnotes,
            endnotes,
        )?);
        Some(ctx)
    });
    #[cfg(feature = "render")]
    let (render_blocks, layout_hints, entry_starts) = if let Some(ctx) = render_ctx {
        ctx.begin_pagination_capture();
        let mut rendered = Vec::new();
        let mut starts = Vec::new();
        for (_, mut entry) in
            body::parse_note_entries_with_well_formed(&xml, &ctx, tag, part_preflight.well_formed)
        {
            TakenContent::take(&mut entry);
            if !entry.is_empty() {
                starts.push(rendered.len());
            }
            rendered.extend(entry);
        }
        (Some(rendered), ctx.take_layout_hints(), starts)
    } else {
        (None, layout_hints, entry_starts)
    };
    Ok(NotePartRead {
        blocks,
        #[cfg(feature = "render")]
        render_blocks,
        #[cfg(feature = "render")]
        render_ids,
        source_entries,
        #[cfg(feature = "render")]
        pagination: layout_hints.pagination,
        #[cfg(feature = "render")]
        entry_starts,
        #[cfg(feature = "render")]
        line_spacing: layout_hints.line_spacing,
        #[cfg(feature = "render")]
        table_rows: layout_hints.table_rows,
        #[cfg(feature = "render")]
        table_cells: layout_hints.table_cells,
        #[cfg(feature = "render")]
        table_cell_line_spacing: layout_hints.table_cell_line_spacing,
        #[cfg(feature = "render")]
        table_nested: layout_hints.table_nested,
        #[cfg(feature = "render")]
        tab_stops: layout_hints.tab_stops,
        #[cfg(feature = "render")]
        table_cell_tab_stops: layout_hints.table_cell_tabs,
        records,
        comment_anchors,
        revisions,
        floating_shapes,
        text_boxes,
        fields,
        chart_text: part_chart_text,
    })
}

fn note_write_payload(
    kind: NoteKind,
    text: &str,
    blocks: &[Block],
    hints: &body::BodyLayoutHints,
    block_offset: usize,
) -> Option<NotePayload> {
    if blocks.is_empty() {
        return None;
    }
    let block_end = block_offset.checked_add(blocks.len())?;
    let mut table_pagination = Vec::with_capacity(blocks.len());
    for (local_index, block) in blocks.iter().enumerate() {
        match block {
            Block::Paragraph(_) | Block::PageBreak | Block::Image(_) | Block::Chart(_) => {
                table_pagination.push(None);
            }
            Block::Table(table) if note_write_table_shape_supported(table) => {
                let index = block_offset.checked_add(local_index)?;
                table_pagination.push(Some(crate::model::TablePaginationHints {
                    rows: hints.table_rows.get(index)?.clone(),
                    cells: hints.table_cells.get(index)?.clone(),
                    cell_line_spacing: hints.table_cell_line_spacing.get(index)?.clone(),
                    cell_column_breaks: hints.table_cell_column_breaks.get(index)?.clone(),
                    nested: hints.table_nested.get(index)?.clone(),
                    cell_tabs: hints.table_cell_tabs.get(index)?.clone(),
                    after_blank: false,
                }));
            }
            _ => return None,
        }
    }
    let content = NoteWritePayload {
        kind,
        text: text.to_string(),
        blocks: Vec::new(),
        pagination: hints.pagination.get(block_offset..block_end)?.to_vec(),
        line_spacing: hints.line_spacing.get(block_offset..block_end)?.to_vec(),
        tab_stops: hints.tab_stops.get(block_offset..block_end)?.to_vec(),
        column_break_offsets: hints
            .column_break_offsets
            .get(block_offset..block_end)?
            .to_vec(),
        table_pagination,
    };
    Some(NotePayload {
        notes: block_offset..block_end,
        content,
    })
}

fn note_write_table_shape_supported(table: &crate::model::Table) -> bool {
    let mut pending = vec![table];
    while let Some(table) = pending.pop() {
        let mut has_cell = false;
        for cell in table.rows.iter().flat_map(|row| &row.cells) {
            has_cell = true;
            for block in &cell.blocks {
                match block {
                    Block::Paragraph(_) | Block::PageBreak | Block::Image(_) | Block::Chart(_) => {}
                    Block::Table(table) => pending.push(table),
                    _ => return false,
                }
            }
        }
        if !has_cell {
            return false;
        }
    }
    true
}

pub(crate) fn note_write_chart_supported(chart: &crate::model::Chart) -> bool {
    !chart.series.is_empty()
        && chart.series.iter().all(|series| {
            !series.values.is_empty()
                && series.values.iter().all(|value| value.is_finite())
                && series.bubble_sizes.iter().all(|value| value.is_finite())
        })
}

pub(crate) fn parse_rgb_hex_color(value: &str) -> Option<Color> {
    let value = value.trim();
    if value.len() != 6 {
        return None;
    }
    let rgb = u32::from_str_radix(value, 16).ok()?;
    Some(Color {
        r: (rgb >> 16) as u8,
        g: (rgb >> 8) as u8,
        b: rgb as u8,
    })
}

pub(crate) fn attr_i64(e: &BytesStart<'_>, key: &[u8]) -> Option<i64> {
    attr_local_cow(e, key)?.trim().parse().ok()
}

pub(crate) fn attr_i32(e: &BytesStart<'_>, key: &[u8]) -> Option<i32> {
    attr_local_cow(e, key)?.trim().parse().ok()
}

pub(crate) fn attr_u8(e: &BytesStart<'_>, key: &[u8]) -> Option<u8> {
    attr_local_cow(e, key)?.trim().parse().ok()
}

pub(crate) fn attr_u16(e: &BytesStart<'_>, key: &[u8]) -> Option<u16> {
    attr_local_cow(e, key)?.trim().parse().ok()
}

pub(crate) fn attr_f32(e: &BytesStart<'_>, key: &[u8]) -> Option<f32> {
    attr_local_cow(e, key)?.trim().parse().ok()
}

pub(crate) fn attr_u32(e: &BytesStart<'_>, key: &[u8]) -> Option<u32> {
    attr_local_cow(e, key)?.trim().parse().ok()
}

pub(crate) fn attr_usize(e: &BytesStart<'_>, key: &[u8]) -> Option<usize> {
    attr_local_cow(e, key)?.trim().parse().ok()
}

fn attr_bool(e: &BytesStart<'_>, key: &[u8]) -> Option<bool> {
    attr_local_cow(e, key).map(|value| toggle_on_str(Some(&value)))
}

fn parse_core_properties(xml: &str) -> CoreProperties {
    let mut r = Reader::from_str(xml);
    let mut props = CoreProperties::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let key = local(e.name().as_ref()).to_vec();
                if is_core_property_key(&key) {
                    set_core_property_value(&mut props, &key, read_text(&mut r));
                }
            }
            Ok(Event::Empty(e)) => {
                let key = local(e.name().as_ref()).to_vec();
                if is_core_property_key(&key) {
                    set_core_property_value(&mut props, &key, String::new());
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

fn is_core_property_key(key: &[u8]) -> bool {
    matches!(
        key,
        b"title"
            | b"subject"
            | b"creator"
            | b"description"
            | b"keywords"
            | b"category"
            | b"contentStatus"
            | b"lastModifiedBy"
            | b"created"
            | b"modified"
            | b"lastPrinted"
            | b"revision"
            | b"version"
    )
}

fn set_core_property_value(props: &mut CoreProperties, key: &[u8], value: String) {
    match key {
        b"title" => props.title = Some(value),
        b"subject" => props.subject = Some(value),
        b"creator" => props.creator = Some(value),
        b"description" => props.description = Some(value),
        b"keywords" => props.keywords = Some(value),
        b"category" => props.category = Some(value),
        b"contentStatus" => props.content_status = Some(value),
        b"lastModifiedBy" => props.last_modified_by = Some(value),
        b"created" => props.created = Some(value),
        b"modified" => props.modified = Some(value),
        b"lastPrinted" => props.last_printed = Some(value),
        b"revision" => props.revision = Some(value),
        b"version" => props.version = Some(value),
        _ => {}
    }
}

fn parse_custom_properties(xml: &str) -> BTreeMap<String, String> {
    let mut r = Reader::from_str(xml);
    let mut props = BTreeMap::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"property" => {
                if let Some(name) = attr_local_trimmed(&e, b"name") {
                    if let Some(value) = read_custom_property_value(&mut r) {
                        props.insert(name, value);
                    }
                } else {
                    skip_subtree(&mut r);
                }
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"property" => {
                if let Some(name) = attr_local_trimmed(&e, b"name") {
                    props.insert(name, String::new());
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

fn read_custom_xml_items(
    source: &mut DocxSource<'_>,
    decomp: &mut DecompressionBudget,
    max_xml_general_refs: usize,
) -> Result<Vec<CustomXmlItem>> {
    let mut names = source.custom_xml_item_names();
    names.sort_by_key(|(number, _)| *number);
    let mut items = Vec::new();
    for (number, name) in names {
        decomp.ensure_within_limit()?;
        let Some(xml) = source.part_str(&name, decomp, max_xml_general_refs)? else {
            continue;
        };
        let store_item_id = source
            .part_str(
                &format!("customXml/itemProps{number}.xml"),
                decomp,
                max_xml_general_refs,
            )?
            .and_then(|props| custom_xml_item_id(&props))
            .unwrap_or_default();
        items.push(CustomXmlItem {
            store_item_id,
            xml: xml.into_owned(),
        });
    }
    Ok(items)
}

fn custom_xml_item_number(name: &str) -> Option<usize> {
    name.strip_prefix("customXml/item")?
        .strip_suffix(".xml")?
        .parse()
        .ok()
}

fn custom_xml_item_id(xml: &str) -> Option<String> {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"datastoreItem" =>
            {
                return attr_local_trimmed(&e, b"itemID");
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    None
}

fn parse_extended_properties(xml: &str) -> HashMap<String, String> {
    let mut r = Reader::from_str(xml);
    let mut props = HashMap::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let key = local(e.name().as_ref()).to_vec();
                if is_extended_property_key(&key) {
                    if let Ok(name) = std::str::from_utf8(&key) {
                        props.insert(document_property_key(name), read_text(&mut r));
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let key = local(e.name().as_ref()).to_vec();
                if is_extended_property_key(&key) {
                    if let Ok(name) = std::str::from_utf8(&key) {
                        props.insert(document_property_key(name), String::new());
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

fn is_extended_property_key(key: &[u8]) -> bool {
    matches!(
        key,
        b"Application"
            | b"AppVersion"
            | b"Characters"
            | b"CharactersWithSpaces"
            | b"Company"
            | b"DocSecurity"
            | b"HiddenSlides"
            | b"HyperlinkBase"
            | b"HyperlinksChanged"
            | b"Lines"
            | b"LinksUpToDate"
            | b"Manager"
            | b"MMClips"
            | b"Notes"
            | b"Pages"
            | b"Paragraphs"
            | b"PresentationFormat"
            | b"ScaleCrop"
            | b"SharedDoc"
            | b"Slides"
            | b"Template"
            | b"TotalTime"
            | b"Words"
    )
}

fn parse_document_variables(xml: &str) -> HashMap<String, String> {
    let mut r = Reader::from_str(xml);
    let mut vars = HashMap::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"docVar" => {
                if let Some(name) = attr_local_trimmed(&e, b"name") {
                    vars.insert(
                        document_property_key(&name),
                        attr_local(&e, b"val").unwrap_or_default(),
                    );
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    vars
}

fn settings_preserves_legacy_form_cache(xml: &str) -> bool {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"documentProtection" =>
            {
                let edit_forms = attr_local(&e, b"edit")
                    .as_deref()
                    .is_some_and(|edit| edit.trim().eq_ignore_ascii_case("forms"));
                if edit_forms
                    && attr_local(&e, b"enforcement").is_some_and(|value| toggle_on(Some(value)))
                {
                    return true;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    false
}

fn parse_document_id(xml: &str) -> Option<String> {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"docId" => {
                return attr_local(&e, b"val")
                    .map(|id| id.trim().to_owned())
                    .filter(|id| !id.is_empty());
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    None
}

#[cfg(any(feature = "render", test))]
const COMPATIBILITY_MODE_URI: &str = "http://schemas.microsoft.com/office/word";

/// The `compatibilityMode` setting ([MS-DOCX] 2.2.1): 15 is the layout of Word
/// 2013 and later. Word reads a document without it as Word 2007, mode 12.
#[cfg(any(feature = "render", test))]
fn parse_compatibility_mode(xml: &str) -> u32 {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"compatSetting"
                    && attr_local(&e, b"name").as_deref() == Some("compatibilityMode")
                    && attr_local(&e, b"uri").as_deref() == Some(COMPATIBILITY_MODE_URI) =>
            {
                if let Some(mode) = attr_local(&e, b"val").and_then(|v| v.parse().ok()) {
                    return mode;
                }
            }
            Ok(Event::Eof) | Err(_) => return DEFAULT_COMPATIBILITY_MODE,
            _ => {}
        }
    }
}

#[cfg(any(feature = "render", test))]
const DEFAULT_COMPATIBILITY_MODE: u32 = 12;

#[cfg(any(feature = "render", test))]
fn parse_default_tab_stop_pt(xml: &str) -> Option<f32> {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"defaultTabStop" =>
            {
                return attr_local(&e, b"val")
                    .and_then(|value| value.trim().parse::<f32>().ok())
                    .filter(|twips| twips.is_finite() && *twips > 0.0)
                    .map(|twips| twips / 20.0)
                    .filter(|points| points.is_finite() && *points > 0.0);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    None
}

fn read_custom_property_value(r: &mut Reader<&[u8]>) -> Option<String> {
    let mut value = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(_)) if value.is_none() => {
                value = Some(read_text(r));
            }
            Ok(Event::Empty(_)) if value.is_none() => {
                value = Some(String::new());
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"property" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    value
}

/// `word/header1.xml` → `word/_rels/header1.xml.rels`.
fn part_rels_path(part_path: &str) -> String {
    match part_path.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part_path}.rels"),
    }
}

/// Index of the entry whose decoded name is `name`. zip 9 matches names on their
/// raw bytes, while `opc::Package::from_zip` keys parts by the decoded name (UTF-8,
/// else CP437), so a non-ASCII miss falls back to comparing decoded names. That
/// keeps the read model and the retained package in agreement.
fn entry_index(zip: &zip::ZipArchive<std::io::Cursor<&[u8]>>, name: &str) -> Option<usize> {
    zip.index_for_name(name).or_else(|| {
        if name.is_ascii() {
            return None;
        }
        (0..zip.len()).find(
            |&index| matches!(zip.name_for_index(index), Some(Ok(decoded)) if decoded == name),
        )
    })
}

/// Case-insensitive fallback lookup matching OPC part-name rules: exact match
/// first, then ASCII case-insensitive match over decoded ZIP names.
pub(super) fn entry_index_ci(
    zip: &zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
) -> Option<usize> {
    entry_index(zip, name).or_else(|| {
        (0..zip.len()).find(|&index| {
            matches!(zip.name_for_index(index), Some(Ok(decoded)) if decoded.eq_ignore_ascii_case(name))
        })
    })
}

fn canonical_zip_name_ci(
    zip: &zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
) -> Option<String> {
    let index = entry_index_ci(zip, name)?;
    match zip.name_for_index(index) {
        Some(Ok(decoded)) => Some(decoded.into_owned()),
        _ => Some(name.to_string()),
    }
}

/// Outcome of loading raw bytes of a binary part (such as an image) from a
/// [`DocxSource`], distinguishing missing entries from read/CRC errors and
/// resource-limit rejections.
pub(super) enum PartBytesLoad<'a> {
    Bytes(std::borrow::Cow<'a, [u8]>),
    Missing,
    ReadError(String),
    LimitExceeded,
}

/// Part data source for `.docx` reading: zero-copy borrows from the already-loaded
/// OPC [`crate::opc::Package`] on top-level opens, or streaming reads from a raw
/// [`zip::ZipArchive`] on nested `<w:altChunk>` `.docx` opens.
pub(super) enum DocxSource<'a> {
    Package(&'a crate::opc::Package, Option<PreloadedMainPart>),
    Zip(zip::ZipArchive<std::io::Cursor<&'a [u8]>>),
}

impl<'a> DocxSource<'a> {
    fn take_preloaded_main(&mut self, name: &str) -> Option<String> {
        let Self::Package(_, preloaded) = self else {
            return None;
        };
        if preloaded
            .as_ref()
            .is_some_and(|pre| pre.path.eq_ignore_ascii_case(name))
        {
            preloaded.take().map(|pre| pre.xml)
        } else {
            None
        }
    }

    pub(super) fn has_entry_ci(&self, name: &str) -> bool {
        match self {
            Self::Package(pkg, _) => pkg.has_entry_ci(name),
            Self::Zip(zip) => entry_index_ci(zip, name).is_some(),
        }
    }

    fn has_entry_or_error_ci(&self, name: &str) -> bool {
        match self {
            Self::Package(pkg, _) => pkg.has_entry_or_error_ci(name),
            Self::Zip(zip) => entry_index_ci(zip, name).is_some(),
        }
    }

    pub(super) fn read_error_ci(&self, name: &str) -> Option<&str> {
        match self {
            Self::Package(pkg, _) => pkg.read_error_ci(name),
            Self::Zip(_) => None,
        }
    }

    fn canonical_name_ci(&self, name: &str) -> Option<String> {
        match self {
            Self::Package(pkg, _) => pkg.canonical_part_name(name),
            Self::Zip(zip) => canonical_zip_name_ci(zip, name),
        }
    }

    pub(super) fn part_str_ci(
        &mut self,
        name: &str,
        budget: &mut DecompressionBudget,
        max_xml_general_refs: usize,
    ) -> Result<Option<std::borrow::Cow<'a, str>>> {
        match self {
            Self::Package(pkg, _) => {
                let before = pkg.decompressed_bytes();
                let loaded = pkg.load_part_ci(name);
                charge_pkg_delta(pkg, before, budget);
                let bytes = match loaded {
                    crate::opc::PartLoad::Bytes(b) => b,
                    crate::opc::PartLoad::LimitError(msg) => {
                        return Err(Error::Docx(msg.to_owned()));
                    }
                    crate::opc::PartLoad::Missing | crate::opc::PartLoad::ReadError(_) => {
                        budget.ensure_within_limit()?;
                        return Ok(None);
                    }
                };
                budget.ensure_within_limit()?;
                let Ok(s) = std::str::from_utf8(bytes) else {
                    return Ok(None);
                };
                check_xml_general_refs(s.as_bytes(), max_xml_general_refs)
                    .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
                Ok(Some(std::borrow::Cow::Borrowed(s)))
            }
            Self::Zip(zip) => part_with_budget_ci(zip, name, budget, max_xml_general_refs)
                .map(|opt| opt.map(std::borrow::Cow::Owned)),
        }
    }

    fn part_str(
        &mut self,
        name: &str,
        budget: &mut DecompressionBudget,
        max_xml_general_refs: usize,
    ) -> Result<Option<std::borrow::Cow<'a, str>>> {
        match self {
            Self::Package(pkg, _) => {
                let before = pkg.decompressed_bytes();
                let loaded = pkg.load_part(name);
                charge_pkg_delta(pkg, before, budget);
                let bytes = match loaded {
                    crate::opc::PartLoad::Bytes(b) => b,
                    crate::opc::PartLoad::LimitError(msg) => {
                        return Err(Error::Docx(msg.to_owned()));
                    }
                    crate::opc::PartLoad::Missing | crate::opc::PartLoad::ReadError(_) => {
                        budget.ensure_within_limit()?;
                        return Ok(None);
                    }
                };
                budget.ensure_within_limit()?;
                let Ok(s) = std::str::from_utf8(bytes) else {
                    return Ok(None);
                };
                check_xml_general_refs(s.as_bytes(), max_xml_general_refs)
                    .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
                Ok(Some(std::borrow::Cow::Borrowed(s)))
            }
            Self::Zip(zip) => part_with_budget(zip, name, budget, max_xml_general_refs)
                .map(|opt| opt.map(std::borrow::Cow::Owned)),
        }
    }

    fn wml_part_str(
        &mut self,
        name: &str,
        budget: &mut DecompressionBudget,
        max_xml_general_refs: usize,
    ) -> Result<Option<std::borrow::Cow<'a, str>>> {
        let xml = self.part_str_ci(name, budget, max_xml_general_refs)?;
        if let Some(xml) = &xml {
            check_xml_depth(xml).map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
        }
        Ok(xml)
    }

    fn content_part_str(
        &mut self,
        name: &str,
        budget: &mut DecompressionBudget,
    ) -> std::result::Result<std::borrow::Cow<'a, str>, String> {
        match self {
            Self::Package(pkg, _) => {
                let before = pkg.decompressed_bytes();
                let loaded = pkg.load_part_ci(name);
                charge_pkg_delta(pkg, before, budget);
                match loaded {
                    crate::opc::PartLoad::Bytes(bytes) => match std::str::from_utf8(bytes) {
                        Ok(s) => Ok(std::borrow::Cow::Borrowed(s)),
                        Err(utf8) => {
                            let valid = utf8.valid_up_to();
                            if utf8.error_len().is_some() {
                                return Err(format!("invalid UTF-8 at byte {valid}"));
                            }
                            std::str::from_utf8(&bytes[..valid])
                                .map(std::borrow::Cow::Borrowed)
                                .map_err(|error| error.to_string())
                        }
                    },
                    crate::opc::PartLoad::LimitError(reason) => {
                        budget.charge(u64::MAX);
                        Err(reason.to_owned())
                    }
                    crate::opc::PartLoad::ReadError(reason) => Err(reason.to_owned()),
                    crate::opc::PartLoad::Missing => {
                        Err("the part is missing from the file".to_string())
                    }
                }
            }
            Self::Zip(zip) => {
                let index = entry_index_ci(zip, name)
                    .ok_or_else(|| "the part is missing from the file".to_string())?;
                content_part_with_budget(zip, index, budget).map(std::borrow::Cow::Owned)
            }
        }
    }

    pub(super) fn load_part_bytes_checked(
        &mut self,
        name: &str,
        budget: &mut DecompressionBudget,
    ) -> PartBytesLoad<'a> {
        match self {
            Self::Package(pkg, _) => {
                let before = pkg.decompressed_bytes();
                let loaded = pkg.load_part_ci(name);
                charge_pkg_delta(pkg, before, budget);
                match loaded {
                    crate::opc::PartLoad::Bytes(b) => {
                        PartBytesLoad::Bytes(std::borrow::Cow::Borrowed(b))
                    }
                    crate::opc::PartLoad::LimitError(_) => {
                        budget.charge(u64::MAX);
                        PartBytesLoad::LimitExceeded
                    }
                    crate::opc::PartLoad::ReadError(reason) => {
                        PartBytesLoad::ReadError(reason.to_owned())
                    }
                    crate::opc::PartLoad::Missing => PartBytesLoad::Missing,
                }
            }
            Self::Zip(zip) => {
                let Some(index) = entry_index_ci(zip, name) else {
                    return PartBytesLoad::Missing;
                };
                let f = match zip.by_index(index) {
                    Ok(f) => f,
                    Err(err) => return PartBytesLoad::ReadError(err.to_string()),
                };
                if f.size() > budget.max_part() || !budget.check_declared_total(f.size()) {
                    budget.charge(u64::MAX);
                    return PartBytesLoad::LimitExceeded;
                }
                let take_limit = budget.take_limit();
                let mut v = Vec::with_capacity(crate::opc::safe_zip_capacity_hint(
                    f.size(),
                    f.compressed_size(),
                    take_limit,
                ));
                let read_res = f.take(take_limit).read_to_end(&mut v);
                if !budget.charge(v.len() as u64) || v.len() as u64 > budget.max_part() {
                    return PartBytesLoad::LimitExceeded;
                }
                match read_res {
                    Ok(_) => PartBytesLoad::Bytes(std::borrow::Cow::Owned(v)),
                    Err(err) => PartBytesLoad::ReadError(err.to_string()),
                }
            }
        }
    }

    pub(super) fn load_part_header_bytes_checked(
        &mut self,
        name: &str,
        max_len: u64,
        budget: &mut DecompressionBudget,
    ) -> PartBytesLoad<'a> {
        match self {
            Self::Package(pkg, _) => {
                let before = pkg.decompressed_bytes();
                let loaded = pkg.load_part_ci(name);
                charge_pkg_delta(pkg, before, budget);
                match loaded {
                    crate::opc::PartLoad::Bytes(bytes) => {
                        let cap = usize::try_from(max_len).unwrap_or(bytes.len());
                        PartBytesLoad::Bytes(std::borrow::Cow::Borrowed(
                            &bytes[..bytes.len().min(cap)],
                        ))
                    }
                    crate::opc::PartLoad::LimitError(_) => {
                        budget.charge(u64::MAX);
                        PartBytesLoad::LimitExceeded
                    }
                    crate::opc::PartLoad::ReadError(reason) => {
                        PartBytesLoad::ReadError(reason.to_owned())
                    }
                    crate::opc::PartLoad::Missing => PartBytesLoad::Missing,
                }
            }
            Self::Zip(zip) => {
                let Some(index) = entry_index_ci(zip, name) else {
                    return PartBytesLoad::Missing;
                };
                let file = match zip.by_index(index) {
                    Ok(f) => f,
                    Err(err) => return PartBytesLoad::ReadError(err.to_string()),
                };
                let cap = max_len.min(budget.remaining().saturating_add(1));
                let mut start = Vec::with_capacity(crate::opc::safe_zip_capacity_hint(
                    file.size(),
                    file.compressed_size(),
                    cap,
                ));
                let read_res = file.take(cap).read_to_end(&mut start);
                if !budget.charge(start.len() as u64) {
                    return PartBytesLoad::LimitExceeded;
                }
                match read_res {
                    Ok(_) => PartBytesLoad::Bytes(std::borrow::Cow::Owned(start)),
                    Err(err) => PartBytesLoad::ReadError(err.to_string()),
                }
            }
        }
    }

    pub(super) fn part_bytes_exact_ci(
        &mut self,
        name: &str,
        budget: &mut DecompressionBudget,
    ) -> Result<Option<std::borrow::Cow<'a, [u8]>>> {
        match self {
            Self::Package(pkg, _) => {
                let before = pkg.decompressed_bytes();
                let loaded = pkg.load_part_ci(name);
                charge_pkg_delta(pkg, before, budget);
                match loaded {
                    crate::opc::PartLoad::Bytes(bytes) => {
                        budget.ensure_within_limit()?;
                        Ok(Some(std::borrow::Cow::Borrowed(bytes)))
                    }
                    crate::opc::PartLoad::LimitError(msg) => Err(Error::Docx(msg.to_owned())),
                    crate::opc::PartLoad::ReadError(reason) => {
                        budget.ensure_within_limit()?;
                        Err(Error::Docx(format!("cannot read {name}: {reason}")))
                    }
                    crate::opc::PartLoad::Missing => {
                        budget.ensure_within_limit()?;
                        Ok(None)
                    }
                }
            }
            Self::Zip(zip) => {
                let Some(index) = entry_index_ci(zip, name) else {
                    return Ok(None);
                };
                part_bytes_bounded_exact(zip, index, name, budget)
                    .map(|bytes| Some(std::borrow::Cow::Owned(bytes)))
            }
        }
    }

    fn custom_xml_item_names(&self) -> Vec<(usize, String)> {
        let mut names = Vec::new();
        match self {
            Self::Package(pkg, _) => {
                for name in pkg.part_names() {
                    if let Some(number) = custom_xml_item_number(name) {
                        names.push((number, name.to_owned()));
                    }
                }
            }
            Self::Zip(zip) => {
                for index in 0..zip.len() {
                    if let Some(Ok(name)) = zip.name_for_index(index) {
                        if let Some(number) = custom_xml_item_number(&name) {
                            names.push((number, name.into_owned()));
                        }
                    }
                }
            }
        }
        names
    }
}

fn charge_pkg_delta(pkg: &crate::opc::Package, before: u64, budget: &mut DecompressionBudget) {
    let delta = pkg.decompressed_bytes().saturating_sub(before);
    if delta > 0 {
        budget.charge(delta);
    }
}

/// Read raw bytes of a ZIP entry strictly enforcing `budget` and propagating
/// per-part or cumulative decompression limit errors explicitly.
fn part_bytes_bounded_exact(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: usize,
    name: &str,
    budget: &mut DecompressionBudget,
) -> Result<Vec<u8>> {
    let f = zip
        .by_index(index)
        .map_err(|e| Error::Docx(format!("cannot read {name}: {e}")))?;
    let max_part = budget.max_part();
    if f.size() > max_part {
        return Err(Error::Docx(format!(
            "part {name} exceeds the size budget ({} > {max_part} bytes)",
            f.size()
        )));
    }
    if !budget.check_declared_total(f.size()) {
        budget.ensure_within_limit()?;
    }
    let take_limit = budget.take_limit();
    let mut v = Vec::with_capacity(crate::opc::safe_zip_capacity_hint(
        f.size(),
        f.compressed_size(),
        take_limit,
    ));
    let read_res = f.take(take_limit).read_to_end(&mut v);
    if !budget.charge(v.len() as u64) {
        budget.ensure_within_limit()?;
    }
    read_res.map_err(|e| Error::Docx(format!("cannot read {name}: {e}")))?;
    if v.len() as u64 > max_part {
        return Err(Error::Docx(format!(
            "part {name} exceeds the size budget ({} > {max_part} bytes)",
            v.len()
        )));
    }
    Ok(v)
}

/// Read a ZIP entry to a UTF-8 string under `budget` using case-insensitive lookup.
fn part_raw_with_budget_ci(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
    budget: &mut DecompressionBudget,
) -> Option<String> {
    let f = zip.by_index(entry_index_ci(zip, name)?).ok()?;
    if f.size() > budget.max_part() {
        return None;
    }
    if !budget.check_declared_total(f.size()) {
        return None;
    }
    let take_limit = budget.take_limit();
    let mut bytes = Vec::with_capacity(crate::opc::safe_zip_capacity_hint(
        f.size(),
        f.compressed_size(),
        take_limit,
    ));
    let read_res = f.take(take_limit).read_to_end(&mut bytes);
    if !budget.charge(bytes.len() as u64) {
        return None;
    }
    read_res.ok()?;
    if bytes.len() as u64 > budget.max_part() {
        return None;
    }
    String::from_utf8(bytes).ok()
}

fn part_with_budget_ci(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
    budget: &mut DecompressionBudget,
    max_xml_general_refs: usize,
) -> Result<Option<String>> {
    let xml = part_raw_with_budget_ci(zip, name, budget);
    budget.ensure_within_limit()?;
    if let Some(s) = &xml {
        check_xml_general_refs(s.as_bytes(), max_xml_general_refs)
            .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
    }
    Ok(xml)
}

fn resolve_main_document_path(
    source: &mut DocxSource<'_>,
    content_parts: &mut ContentParts<'_>,
) -> Result<String> {
    if let Some(root_rels_xml) = content_parts.optional_xml_part(source, "_rels/.rels", false)? {
        for (_, rel_type, target, external) in parse_typed_rels(&root_rels_xml) {
            if external {
                continue;
            }
            if rel_type == crate::opc::REL_OFFICE_DOCUMENT
                || rel_type == crate::opc::REL_OFFICE_DOCUMENT_STRICT
            {
                if let Some(resolved) = crate::opc::resolve_rel_target_checked("", &target) {
                    return Ok(source.canonical_name_ci(&resolved).unwrap_or(resolved));
                }
            }
        }
    }
    Ok(source
        .canonical_name_ci(crate::opc::DEFAULT_MAIN_DOCUMENT_PATH)
        .unwrap_or_else(|| crate::opc::DEFAULT_MAIN_DOCUMENT_PATH.to_string()))
}

fn resolve_related_part(
    source_part: &str,
    typed_rels: &[(String, String, String, bool)],
    rel_types: &[&str],
    fallback: &str,
) -> String {
    for (_, rel_type, target, external) in typed_rels {
        if *external {
            continue;
        }
        if rel_types.contains(&rel_type.as_str()) {
            if let Some(resolved) = crate::opc::resolve_rel_target_checked(source_part, target) {
                return resolved;
            }
        }
    }
    fallback.to_string()
}

/// Read a ZIP entry to a UTF-8 string under `budget`, without XML ref checking.
fn part_raw_with_budget(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
    budget: &mut DecompressionBudget,
) -> Option<String> {
    let f = zip.by_index(entry_index(zip, name)?).ok()?;
    if f.size() > budget.max_part() {
        return None;
    }
    if !budget.check_declared_total(f.size()) {
        return None;
    }
    let take_limit = budget.take_limit();
    let mut bytes = Vec::with_capacity(crate::opc::safe_zip_capacity_hint(
        f.size(),
        f.compressed_size(),
        take_limit,
    ));
    let read_res = f.take(take_limit).read_to_end(&mut bytes);
    // Always charge actual decompressed bytes even if a later CRC/I/O check fails.
    if !budget.charge(bytes.len() as u64) {
        return None;
    }
    read_res.ok()?;
    if bytes.len() as u64 > budget.max_part() {
        return None;
    }
    String::from_utf8(bytes).ok()
}

/// Read a ZIP entry to a UTF-8 string under `budget` and `max_xml_general_refs`.
///
/// Missing or unreadable supplementary parts yield `Ok(None)`, while exceeding
/// `budget` or `max_xml_general_refs` returns an explicit [`Error::Docx`].
fn part_with_budget(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
    budget: &mut DecompressionBudget,
    max_xml_general_refs: usize,
) -> Result<Option<String>> {
    let xml = part_raw_with_budget(zip, name, budget);
    budget.ensure_within_limit()?;
    if let Some(s) = &xml {
        check_xml_general_refs(s.as_bytes(), max_xml_general_refs)
            .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
    }
    Ok(xml)
}

/// Read a part that holds document content. Unlike [`part_with_budget`], a failure
/// names its actual cause, and a part cut inside its last character is read up to there.
fn content_part_with_budget(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: usize,
    budget: &mut DecompressionBudget,
) -> std::result::Result<String, String> {
    let file = zip.by_index(index).map_err(|error| error.to_string())?;
    let max_part = budget.max_part();
    if file.size() > max_part {
        return Err(format!(
            "too large: {} bytes uncompressed, limit {max_part}",
            file.size()
        ));
    }
    if !budget.check_declared_total(file.size()) {
        return Err("decompressed package bytes exceed limit".to_string());
    }
    let take_limit = budget.take_limit();
    let mut bytes = Vec::with_capacity(crate::opc::safe_zip_capacity_hint(
        file.size(),
        file.compressed_size(),
        take_limit,
    ));
    let read_res = file.take(take_limit).read_to_end(&mut bytes);
    // Always charge actual decompressed bytes even if a later CRC/I/O check fails.
    if !budget.charge(bytes.len() as u64) {
        return Err("decompressed package bytes exceed limit".to_string());
    }
    read_res.map_err(|error| error.to_string())?;
    if bytes.len() as u64 > max_part {
        return Err(format!(
            "too large: {} bytes uncompressed, limit {max_part}",
            bytes.len()
        ));
    }
    String::from_utf8(bytes).or_else(|error| {
        let utf8 = error.utf8_error();
        let valid = utf8.valid_up_to();
        if utf8.error_len().is_some() {
            return Err(format!("invalid UTF-8 at byte {valid}"));
        }
        // Read what precedes the cut character, as for a cut between characters;
        // `markup_warnings` reports it.
        let mut bytes = error.into_bytes();
        bytes.truncate(valid);
        String::from_utf8(bytes).map_err(|error| error.to_string())
    })
}

/// Reads the parts that hold document content and collects one set of warnings
/// per damaged part, however many sections refer to it.
pub(super) struct ContentParts<'a> {
    checked: HashSet<String>,
    pub(super) warnings: Vec<ContentWarning>,
    pub(super) decomp: &'a mut DecompressionBudget,
    max_xml_general_refs: usize,
}

impl<'a> ContentParts<'a> {
    fn new(decomp: &'a mut DecompressionBudget, max_xml_general_refs: usize) -> Self {
        Self {
            checked: HashSet::new(),
            warnings: Vec::new(),
            decomp,
            max_xml_general_refs,
        }
    }

    fn mark_checked(&mut self, part: &str) -> bool {
        self.checked.insert(part.to_ascii_lowercase())
    }

    pub(super) fn record_unreadable(&mut self, part: &str, reason: impl Into<String>) {
        if self.mark_checked(part) {
            self.warnings.push(ContentWarning::UnreadablePart {
                part: part.to_string(),
                reason: reason.into(),
            });
        }
    }

    fn record_warnings_for_part(&mut self, part: &str, mut part_warnings: Vec<ContentWarning>) {
        if self.mark_checked(part) {
            self.warnings.append(&mut part_warnings);
        }
    }

    /// Read an optional auxiliary XML part (`.rels`, `numbering.xml`, etc.):
    /// absence is normal; if present, XML truncation/malformation or read/UTF-8
    /// failures are recorded on `self.warnings`.
    fn optional_xml_part<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
        fail_on_depth: bool,
    ) -> Result<Option<std::borrow::Cow<'s, str>>> {
        if !source.has_entry_or_error_ci(name) {
            return Ok(None);
        }
        self.referenced_xml_part(source, name, fail_on_depth)
    }

    /// Read a referenced auxiliary XML part (such as a chart part): absence,
    /// read/UTF-8 failure, truncation, and XML malformation are all recorded on
    /// `self.warnings`. Caller limits always propagate as `Err`.
    pub(super) fn referenced_xml_part<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
        fail_on_depth: bool,
    ) -> Result<Option<std::borrow::Cow<'s, str>>> {
        let raw = source.content_part_str(name, self.decomp);
        self.decomp.ensure_within_limit()?;
        match raw {
            Ok(xml) => {
                check_xml_general_refs(xml.as_bytes(), self.max_xml_general_refs)
                    .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
                match preflight_auxiliary_xml(name, &xml, fail_on_depth) {
                    Ok(part_warnings) => {
                        self.record_warnings_for_part(name, part_warnings);
                        Ok(Some(xml))
                    }
                    Err(depth_reason) if fail_on_depth => {
                        Err(Error::Docx(format!("{name}: {depth_reason}")))
                    }
                    Err(depth_reason) => {
                        self.record_unreadable(name, depth_reason);
                        Ok(None)
                    }
                }
            }
            Err(reason) => {
                self.record_unreadable(name, reason);
                Ok(None)
            }
        }
    }

    /// Record missing, unreadable, or undecodable warnings for image targets
    /// actually referenced by a story's `<a:blip>` / `<v:imagedata>` elements.
    fn record_media_warnings(
        &mut self,
        source: &DocxSource<'_>,
        source_part: &str,
        rels: &Rels,
        rels_damaged: bool,
        store: &pictures::PictureStore,
        seen_image_rids: &HashSet<String>,
    ) {
        if seen_image_rids.is_empty() {
            return;
        }
        let mut rids: Vec<&str> = seen_image_rids.iter().map(String::as_str).collect();
        rids.sort_unstable();
        for rid in rids {
            let Some((target, external)) = rels.get(rid) else {
                if !rels_damaged {
                    self.warnings.push(ContentWarning::UnreadablePart {
                        part: source_part.to_string(),
                        reason: format!("missing relationship {rid} for image"),
                    });
                }
                continue;
            };
            if *external {
                continue;
            }
            let path = normalize_part_from(source_part, target);
            if let Some(reason) = store.media_error(&path) {
                self.record_unreadable(&path, reason);
            } else if mime_for(&path).is_none()
                && crate::metafile::format_for_part(&path).is_none()
                && !source.has_entry_ci(&path)
            {
                let reason = source
                    .read_error_ci(&path)
                    .unwrap_or("the part is missing from the file");
                self.record_unreadable(&path, reason);
            }
        }
    }

    /// The one required part: without it there is no document to return.
    fn main<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
    ) -> Result<(std::borrow::Cow<'s, str>, WmlPreflight)> {
        if !source.has_entry_or_error_ci(name) {
            return Err(Error::Docx(format!("missing {name}")));
        }
        if let Some(xml) = source.take_preloaded_main(name) {
            self.decomp.charge(xml.len() as u64);
            self.decomp.ensure_within_limit()?;
            let mut preflight = preflight_wml(name, &xml, true)
                .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
            self.warnings.append(&mut preflight.warnings);
            return Ok((std::borrow::Cow::Owned(xml), preflight));
        }
        let xml = source
            .content_part_str(name, self.decomp)
            .map_err(|reason| Error::Docx(format!("cannot read {name}: {reason}")))?;
        self.decomp.ensure_within_limit()?;
        check_xml_general_refs(xml.as_bytes(), self.max_xml_general_refs)
            .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
        let mut preflight = preflight_wml(name, &xml, true)
            .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
        self.warnings.append(&mut preflight.warnings);
        Ok((xml, preflight))
    }

    /// A part found by its conventional name; its absence is normal.
    fn optional<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
    ) -> Result<Option<(std::borrow::Cow<'s, str>, WmlPreflight)>> {
        if !source.has_entry_or_error_ci(name) {
            return Ok(None);
        }
        self.referenced(source, name)
    }

    /// A part the document points to; its absence is reported. So is element nesting
    /// the recursive readers cannot follow: the part is left out, and the body, which
    /// does not depend on it, is still read. Caller-configured decompression and XML
    /// general-reference budgets always propagate as explicit errors.
    fn referenced<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
    ) -> Result<Option<(std::borrow::Cow<'s, str>, WmlPreflight)>> {
        let raw = source.content_part_str(name, self.decomp);
        self.decomp.ensure_within_limit()?;
        let mut read = match raw {
            Ok(xml) => {
                check_xml_general_refs(xml.as_bytes(), self.max_xml_general_refs)
                    .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
                preflight_wml(name, &xml, false).map(|preflight| (xml, preflight))
            }
            Err(reason) => Err(reason),
        };
        if self.mark_checked(name) {
            match &mut read {
                Ok((_, preflight)) => self.warnings.append(&mut preflight.warnings),
                Err(reason) => self.warnings.push(ContentWarning::UnreadablePart {
                    part: name.to_string(),
                    reason: reason.clone(),
                }),
            }
        }
        Ok(read.ok())
    }

    /// Warn when a limit on repeated content left some of it out.
    fn record_copies(&mut self, copies: &HeaderFooterCopies, placer: &pictures::PicturePlacer) {
        let sections = copies.omitted_sections.len();
        if sections > 0 {
            self.warnings
                .push(ContentWarning::OmittedRepeatedHeadersFooters { sections });
        }
        if placer.omitted > 0 {
            self.warnings.push(ContentWarning::OmittedPictures {
                count: placer.omitted,
            });
        }
        if placer.omitted_charts > 0 {
            self.warnings.push(ContentWarning::OmittedCharts {
                count: placer.omitted_charts,
            });
        }
    }

    /// Warn once about `part` when a reader using `ctx` skipped content in it that
    /// nests too deep.
    fn record_depth(&mut self, part: &str, ctx: &body::Ctx<'_>) {
        let warning = ContentWarning::TooDeepPart {
            part: part.to_string(),
        };
        if ctx.content_too_deep.get() && !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
    }
}

/// Damage in a content part's XML. The readers stop quietly at the end of input
/// and at syntax errors, so later text is absent from the model. They carry on
/// after ill-formed markup such as a mismatched end tag, where text can still be
/// lost depending on the nesting. Damage after `w:body` or the root element
/// closes affects no content.
fn markup_warnings(part: &str, xml: &str) -> Vec<ContentWarning> {
    markup_warnings_inner(part, xml, true)
}

fn markup_warnings_inner(part: &str, xml: &str, stop_at_body: bool) -> Vec<ContentWarning> {
    let mut reader = Reader::from_str(xml);
    let mut root: Option<Vec<u8>> = None;
    let mut depth = 0usize;
    let mut warnings = Vec::new();
    loop {
        let event = reader.read_event();
        let (byte_offset, closed) = match &event {
            Ok(Event::Start(start)) => {
                root.get_or_insert_with(|| start.name().as_ref().to_vec());
                depth += 1;
                continue;
            }
            Ok(Event::Empty(_)) if root.is_none() => break,
            Ok(Event::End(end)) => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    || (stop_at_body && depth == 1 && local(end.name().as_ref()) == b"body")
                {
                    break;
                }
                continue;
            }
            Ok(Event::Eof) => (xml.len(), None),
            Ok(_) => continue,
            Err(quick_xml::Error::IllFormed(error)) => {
                let name = match error {
                    IllFormedError::MismatchedEndTag { found, .. } => {
                        depth = depth.saturating_sub(1);
                        found.as_bytes()
                    }
                    IllFormedError::UnmatchedEndTag(found) => found.as_bytes(),
                    _ => b"",
                };
                let closed =
                    (stop_at_body && local(name) == b"body") || root.as_deref() == Some(name);
                (error_offset(&reader), Some(closed))
            }
            Err(_) => (error_offset(&reader), None),
        };
        let part = part.to_string();
        match closed {
            None => {
                warnings.push(ContentWarning::TruncatedPart { part, byte_offset });
                break;
            }
            Some(closed) => {
                if warnings.is_empty() {
                    warnings.push(ContentWarning::MalformedPart { part, byte_offset });
                }
                if closed {
                    break;
                }
            }
        }
    }
    warnings
}

/// Single-pass depth + XML well-formedness check for auxiliary XML parts
/// (`.rels`, `word/numbering.xml`, `word/charts/chart*.xml`).
fn preflight_auxiliary_xml(
    part: &str,
    xml: &str,
    fail_on_depth: bool,
) -> std::result::Result<Vec<ContentWarning>, String> {
    let mut reader = Reader::from_str(xml);
    let mut root: Option<Vec<u8>> = None;
    let mut depth = 0usize;
    let mut warnings = Vec::new();
    let mut stopped_early = false;
    loop {
        let event = reader.read_event();
        let (byte_offset, closed) = match &event {
            Ok(Event::Start(start)) => {
                root.get_or_insert_with(|| start.name().as_ref().to_vec());
                depth += 1;
                if depth > xml_text::MAX_WML_XML_DEPTH {
                    return Err(format!(
                        "XML nesting exceeds {} elements",
                        xml_text::MAX_WML_XML_DEPTH
                    ));
                }
                continue;
            }
            Ok(Event::Empty(_)) if root.is_none() => break,
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
                continue;
            }
            Ok(Event::Eof) => (xml.len(), None),
            Ok(_) => continue,
            Err(quick_xml::Error::IllFormed(error)) => {
                let name = match error {
                    IllFormedError::MismatchedEndTag { found, .. } => {
                        depth = depth.saturating_sub(1);
                        found.as_bytes()
                    }
                    IllFormedError::UnmatchedEndTag(found) => found.as_bytes(),
                    _ => b"",
                };
                let closed = root.as_deref() == Some(name);
                (error_offset(&reader), Some(closed))
            }
            Err(_) => {
                stopped_early = true;
                (error_offset(&reader), None)
            }
        };
        match closed {
            None => {
                warnings.push(ContentWarning::TruncatedPart {
                    part: part.to_string(),
                    byte_offset,
                });
                break;
            }
            Some(closed) => {
                if warnings.is_empty() {
                    warnings.push(ContentWarning::MalformedPart {
                        part: part.to_string(),
                        byte_offset,
                    });
                }
                if closed {
                    break;
                }
            }
        }
    }
    if fail_on_depth && stopped_early {
        check_xml_depth(xml)?;
    }
    Ok(warnings)
}

fn error_offset(reader: &Reader<&[u8]>) -> usize {
    usize::try_from(reader.error_position()).unwrap_or(usize::MAX)
}

/// Read a ZIP entry to raw bytes (for media), bounded by `budget`.
#[cfg(test)]
fn part_bytes_with_budget(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    name: &str,
    budget: &mut DecompressionBudget,
) -> Option<Vec<u8>> {
    let f = zip.by_index(entry_index_ci(zip, name)?).ok()?;
    if f.size() > budget.max_part() {
        return None;
    }
    if !budget.check_declared_total(f.size()) {
        return None;
    }
    let take_limit = budget.take_limit();
    let mut v = Vec::with_capacity(crate::opc::safe_zip_capacity_hint(
        f.size(),
        f.compressed_size(),
        take_limit,
    ));
    let read_res = f.take(take_limit).read_to_end(&mut v);
    // Always charge actual decompressed bytes even if a later CRC/I/O check fails.
    if !budget.charge(v.len() as u64) {
        return None;
    }
    read_res.ok()?;
    if v.len() as u64 > budget.max_part() {
        return None;
    }
    Some(v)
}

#[cfg(test)]
fn part_bytes(zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>, name: &str) -> Option<Vec<u8>> {
    let mut budget = DecompressionBudget::new(
        crate::limits::DEFAULT_MAX_PART_BYTES,
        crate::limits::DEFAULT_MAX_DECOMPRESSED_BYTES,
    );
    part_bytes_with_budget(zip, name, &mut budget)
}

/// Upper bound on [`blocks_non_ws_text_bytes`]: sums raw `run.text.len()` over
/// non-hidden runs without per-character UTF-8 decoding.
fn blocks_raw_text_bytes(blocks: &[Block]) -> usize {
    fn walk(blocks: &[Block], total: &mut usize) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    for run in &paragraph.runs {
                        if !run.props.hidden {
                            *total = total.saturating_add(run.text.len());
                        }
                    }
                }
                Block::Table(table) => {
                    for cell in table.rows.iter().flat_map(|row| &row.cells) {
                        walk(&cell.blocks, total);
                    }
                }
                Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
            }
        }
    }
    let mut total = 0usize;
    walk(blocks, &mut total);
    total
}

/// Lower bound on the UTF-8 byte length that `text::finalize` will emit for `blocks`.
fn blocks_non_ws_text_bytes(blocks: &[Block]) -> usize {
    fn walk(blocks: &[Block], total: &mut usize) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    for run in &paragraph.runs {
                        if run.props.hidden {
                            continue;
                        }
                        for ch in run.text.chars() {
                            if !ch.is_whitespace() && !ch.is_control() {
                                *total = total.saturating_add(ch.len_utf8());
                            }
                        }
                    }
                }
                Block::Table(table) => {
                    for cell in table.rows.iter().flat_map(|row| &row.cells) {
                        walk(&cell.blocks, total);
                    }
                }
                Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
            }
        }
    }
    let mut total = 0usize;
    walk(blocks, &mut total);
    total
}

/// Cap on relationships the lenient reader path collects from one `.rels` part — bounds
/// memory on a size-capped but record-stuffed part (the package layer caps separately).
const MAX_REL_RECORDS: usize = 1 << 16;

/// `word/_rels/document.xml.rels`: `<Relationship Id Target TargetMode?/>`.
fn parse_rels(xml: &str) -> Rels {
    let mut r = Reader::from_str(xml);
    let mut map = HashMap::new();
    loop {
        if map.len() >= MAX_REL_RECORDS {
            break; // bounded: stop collecting (lenient read path)
        }
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"Relationship" =>
            {
                if let (Some(id), Some(target)) = (
                    attr_local_trimmed(&e, b"Id"),
                    attr_local_trimmed(&e, b"Target"),
                ) {
                    let external = attr_local_trimmed(&e, b"TargetMode")
                        .is_some_and(|value| value.eq_ignore_ascii_case("External"));
                    map.insert(id, (target, external));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    map
}

fn parse_typed_rels(xml: &str) -> Vec<(String, String, String, bool)> {
    let mut r = Reader::from_str(xml);
    let mut out = Vec::new();
    loop {
        if out.len() >= MAX_REL_RECORDS {
            break;
        }
        match r.read_event() {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"Relationship" =>
            {
                if let (Some(id), Some(rel_type), Some(target)) = (
                    attr_local_trimmed(&e, b"Id"),
                    attr_local_trimmed(&e, b"Type"),
                    attr_local_trimmed(&e, b"Target"),
                ) {
                    let external = attr_local_trimmed(&e, b"TargetMode")
                        .is_some_and(|value| value.eq_ignore_ascii_case("External"));
                    out.push((id, rel_type, target, external));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

fn is_authored_chart_part(path: &str) -> bool {
    let Some(file) = path.strip_prefix("word/charts/") else {
        return false;
    };
    let Some(stem) = file.strip_suffix(".xml") else {
        return false;
    };
    ["chart", "chartEx"].iter().any(|prefix| {
        stem.strip_prefix(prefix).is_some_and(|suffix| {
            !suffix.is_empty() && suffix.bytes().all(|byte| byte.is_ascii_digit())
        })
    })
}

/// Resolve a relationship target relative to `source_part`'s directory per OPC URI rules.
fn normalize_part_from(source_part: &str, target: &str) -> String {
    crate::opc::resolve_rel_target(source_part, target)
}

/// A `word/document.xml.rels` relationship target → a ZIP entry name, resolving it
/// relative to the `word/` directory and normalizing `.`/`..`/leading-`/` per OPC URI
/// rules: `media/image1.png` → `word/media/image1.png`, `/word/header1.xml` →
/// `word/header1.xml`, `../customXml/item1.xml` → `customXml/item1.xml`, `./media/x.png`
/// → `word/media/x.png`. A target escaping the package root yields the joined remainder.
#[cfg(test)]
fn normalize_part(target: &str) -> String {
    normalize_part_from("word/document.xml", target)
}

/// MIME type for a media target by extension, restricted to the rasters the
/// `.doc` path also extracts. `None` ⇒ not a normal encoded raster.
fn mime_for(target: &str) -> Option<&'static str> {
    let ext = target.rsplit('.').next()?.to_ascii_lowercase();
    match ext.as_str() {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "gif" => Some("image/gif"),
        "bmp" => Some("image/bmp"),
        "tif" | "tiff" => Some("image/tiff"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/// Flat text of just the main body (excludes headers/footers).
fn body_text(model: &DocModel) -> String {
    blocks_text(&model.blocks)
}

pub(crate) fn blocks_text(blocks: &[Block]) -> String {
    if let [Block::Paragraph(p)] = blocks {
        if let [r] = p.runs.as_slice() {
            return text::finalize(&r.text);
        }
    }
    let mut raw = String::with_capacity(blocks_raw_text_bytes(blocks).saturating_add(blocks.len()));
    flatten(blocks, &mut raw);
    text::finalize(&raw)
}

/// A copy of `blocks` without their images, charts and section setups.
fn copy_without_large_content(blocks: &mut [Block]) -> Vec<Block> {
    let content = TakenContent::take(blocks);
    let copy = blocks.to_vec();
    content.put(blocks);
    copy
}

fn exact_fresh_conversion_notes_from_scans(
    blocks: &mut [Block],
    notes: &[Note],
    source_entries: &[NoteSourceEntry],
    footnotes: body::NoteRefPositionScan,
    endnotes: body::NoteRefPositionScan,
) -> Option<FreshConversionNotes> {
    if notes.is_empty() {
        return None;
    }
    if footnotes.block_count != blocks.len() || endnotes.block_count != blocks.len() {
        return None;
    }

    let mut note_by_key = HashMap::new();
    for note in notes {
        if note_by_key
            .insert((note_kind_key(note.kind), note.id.as_str()), note)
            .is_some()
        {
            return None;
        }
    }
    let mut source_by_key = HashMap::new();
    for entry in source_entries {
        if source_by_key
            .insert((note_kind_key(entry.kind), entry.id.as_str()), entry)
            .is_some()
        {
            return None;
        }
    }

    let mut references = footnotes
        .references
        .into_iter()
        .map(|reference| (NoteKind::Footnote, reference))
        .chain(
            endnotes
                .references
                .into_iter()
                .map(|reference| (NoteKind::Endnote, reference)),
        )
        .collect::<Vec<_>>();
    if references.len() != notes.len() {
        return None;
    }
    references.sort_by_key(|(_, reference)| (reference.block_index, reference.text_offset));

    let mut seen = HashSet::new();
    let mut notes_by_block = (0..blocks.len())
        .map(|_| Vec::<(usize, AuthoredNote, Option<NotePayload>)>::new())
        .collect::<Vec<_>>();
    for (kind, reference) in references {
        if reference.custom_mark
            || !reference.paragraph
            || !seen.insert((note_kind_key(kind), reference.id.clone()))
        {
            return None;
        }
        let note = note_by_key.get(&(note_kind_key(kind), reference.id.as_str()))?;
        let source = source_by_key.get(&(note_kind_key(kind), reference.id.as_str()))?;
        let Some(Block::Paragraph(paragraph)) = blocks.get(reference.block_index) else {
            return None;
        };
        if paragraph.text() != reference.block_text {
            return None;
        }
        notes_by_block[reference.block_index].push((
            reference.text_offset,
            AuthoredNote {
                kind,
                text: note.text.clone(),
            },
            source.payload.clone(),
        ));
    }

    let mut promoted = copy_without_large_content(blocks);
    let mut payloads = Vec::with_capacity(promoted.len());
    for (block_index, mut notes) in notes_by_block.into_iter().enumerate() {
        if notes.is_empty() {
            payloads.push(match &promoted[block_index] {
                Block::Paragraph(paragraph) => vec![None; paragraph.runs.len()],
                _ => Vec::new(),
            });
            continue;
        }
        notes.sort_by_key(|(offset, _, _)| *offset);
        let Block::Paragraph(paragraph) = &mut promoted[block_index] else {
            return None;
        };
        let authored = notes
            .iter()
            .map(|(offset, note, _)| (*offset, note.clone()))
            .collect::<Vec<_>>();
        if !crate::attach_authored_notes_to_paragraph(paragraph, authored) {
            return None;
        }
        let mut expected = notes.into_iter();
        let mut run_payloads = Vec::with_capacity(paragraph.runs.len());
        for run in &paragraph.runs {
            let Some(attached) = &run.note else {
                run_payloads.push(None);
                continue;
            };
            let (_, expected_note, payload) = expected.next()?;
            if attached != &expected_note {
                return None;
            }
            run_payloads.push(payload);
        }
        if expected.next().is_some() {
            return None;
        }
        payloads.push(run_payloads);
    }
    Some(FreshConversionNotes {
        body_blocks: promoted,
        payloads,
    })
}

fn note_kind_key(kind: NoteKind) -> u8 {
    match kind {
        NoteKind::Footnote => 0,
        NoteKind::Endnote => 1,
    }
}

fn attach_note_reference_anchors_from_scans(
    notes: &mut [Note],
    footnotes: &body::NoteRefPositionScan,
    endnotes: &body::NoteRefPositionScan,
) {
    let footnote_refs = body::anchors_from_note_ref_scan(footnotes);
    let endnote_refs = body::anchors_from_note_ref_scan(endnotes);
    for note in notes {
        let anchor_text = match note.kind {
            NoteKind::Footnote => footnote_refs.get(&note.id),
            NoteKind::Endnote => endnote_refs.get(&note.id),
        };
        if let Some(text) = anchor_text {
            note.anchor = Some(TextAnchor {
                id: note.id.clone(),
                text: text.clone(),
            });
        }
    }
}

/// Raw text of the running headers and footers in section order. A section that
/// inherits or re-references the same part in the same running slot (or repeats
/// a part already emitted in the same section) does not repeat that part's text.
/// Distinct parts are kept even when their text is equal.
fn running_surfaces_text(running: &ModelRunningSurfaces) -> String {
    let mut out = String::new();
    let mut previous_by_slot: [&[String]; 6] = [&[]; 6];
    for (section_blocks, section_parts) in running.blocks.iter().zip(&running.parts) {
        let mut section_emitted: [&[String]; 6] = [&[]; 6];
        let mut section_emitted_len = 0usize;
        for (slot, (blocks, parts)) in section_blocks.iter().zip(section_parts).enumerate() {
            if parts.is_empty() {
                previous_by_slot[slot] = &[];
                continue;
            }
            if parts.as_slice() == previous_by_slot[slot]
                || section_emitted[..section_emitted_len].contains(&parts.as_slice())
            {
                previous_by_slot[slot] = parts.as_slice();
                continue;
            }
            let start = out.len();
            flatten(blocks, &mut out);
            previous_by_slot[slot] = parts.as_slice();
            if !out[start..].trim().is_empty() && section_emitted_len < section_emitted.len() {
                section_emitted[section_emitted_len] = parts.as_slice();
                section_emitted_len += 1;
            }
        }
    }
    out
}

fn package_text_part(package: &crate::opc::Package, name: &str) -> Option<String> {
    String::from_utf8(package.part(name)?).ok()
}

fn resolve_package_related_part(
    package: &crate::opc::Package,
    source_part: &str,
    rel_types: &[&str],
    fallback: &str,
) -> String {
    for rel in package.rels_for(source_part) {
        if rel.external {
            continue;
        }
        if rel_types.iter().any(|ty| rel.rel_type == *ty) {
            if let Some(resolved) = crate::opc::resolve_rel_target_checked(source_part, &rel.target)
            {
                return resolved;
            }
        }
    }
    fallback.to_string()
}

pub(crate) fn main_text_with_revision_view(state: &DocxState, view: crate::RevisionView) -> String {
    let Some(doc_xml) = package_text_part(&state.package, &state.main_document_path) else {
        return state.main_text.clone();
    };
    let numbering_path = resolve_package_related_part(
        &state.package,
        &state.main_document_path,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/numbering",
        ],
        "word/numbering.xml",
    );
    let settings_path = resolve_package_related_part(
        &state.package,
        &state.main_document_path,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/settings",
        ],
        "word/settings.xml",
    );
    let styles_path = resolve_package_related_part(
        &state.package,
        &state.main_document_path,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/styles",
        ],
        "word/styles.xml",
    );
    let numbering = package_text_part(&state.package, &numbering_path)
        .map(|xml| numbering::parse(&xml))
        .unwrap_or_default();
    let core_properties = package_text_part(&state.package, "docProps/core.xml")
        .map(|xml| parse_core_properties(&xml))
        .unwrap_or_else(|| state.core_properties.clone());
    let custom_properties = package_text_part(&state.package, "docProps/custom.xml")
        .map(|xml| parse_custom_properties(&xml))
        .unwrap_or_default();
    let custom_property_fields = custom_properties
        .iter()
        .map(|(key, value)| (document_property_key(key), value.clone()))
        .collect::<HashMap<_, _>>();
    let settings_xml = package_text_part(&state.package, &settings_path);
    let document_variables = settings_xml
        .as_deref()
        .map(parse_document_variables)
        .unwrap_or_default();
    let preserve_legacy_form_cache = settings_xml
        .as_deref()
        .is_some_and(settings_preserves_legacy_form_cache);
    let note_numbering = settings_xml
        .as_deref()
        .map(fields::note_numbering_from_settings)
        .unwrap_or_default();
    let extended_properties = package_text_part(&state.package, "docProps/app.xml")
        .map(|xml| parse_extended_properties(&xml))
        .unwrap_or_default();
    let properties = fields::FieldDocumentProperties {
        core: &core_properties,
        custom: &custom_property_fields,
        variables: &document_variables,
        extended: &extended_properties,
        file_size_bytes: Some(state.source_size_bytes),
    };
    let styles = package_text_part(&state.package, &styles_path)
        .map(|xml| styles::parse(&xml))
        .unwrap_or_default();
    let legacy_form_context = fields::legacy_form_context(&doc_xml, preserve_legacy_form_cache);
    let raw_document_bookmarks =
        fields::ref_targets_with_properties(&doc_xml, properties, &legacy_form_context);
    let note_ref_context = fields::note_ref_context_with_numbering(
        &doc_xml,
        &raw_document_bookmarks,
        properties,
        &legacy_form_context,
        note_numbering,
    );
    let document_bookmarks = if note_ref_context.has_targets() {
        fields::ref_targets_with_note_context(
            &doc_xml,
            properties,
            &legacy_form_context,
            &note_ref_context,
        )
    } else {
        raw_document_bookmarks
    };
    let section_context = fields::section_context_with_properties(
        &doc_xml,
        &document_bookmarks,
        properties,
        &legacy_form_context,
    );
    let style_ref_context = fields::style_ref_context_with_properties(
        &doc_xml,
        &styles,
        &numbering,
        &fields::StyleRefResolutionSources {
            document_bookmarks: &document_bookmarks,
            note_refs: &note_ref_context,
            sections: &section_context,
        },
        properties,
        &legacy_form_context,
    );
    let sequence_heading_context = fields::sequence_heading_context(&doc_xml, &styles);
    let toc_entries = fields::toc_entries_with_properties(
        &doc_xml,
        &styles,
        &fields::TocResolutionSources {
            ref_targets: &document_bookmarks,
            note_refs: &note_ref_context,
            sections: &section_context,
            legacy_forms: &legacy_form_context,
            sequence_headings: &sequence_heading_context,
        },
        properties,
    );
    let bookmark_names = fields::bookmark_names(&doc_xml);
    revisions::main_text_with_view(
        &doc_xml,
        view,
        Some(&fields::FieldResolutionContext {
            properties,
            document_bookmarks: &document_bookmarks,
            note_refs: &note_ref_context,
            sections: &section_context,
            style_refs: &style_ref_context,
            legacy_forms: &legacy_form_context,
            toc_entries: &toc_entries,
            bookmark_names: &bookmark_names,
        }),
    )
}

fn flatten(blocks: &[Block], out: &mut String) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for r in &p.runs {
                    out.push_str(&r.text);
                }
                out.push('\n');
            }
            Block::PageBreak | Block::SectionBreak(_) => out.push('\n'),
            Block::Image(_) | Block::Chart(_) => {}
            Block::Table(t) => {
                for row in &t.rows {
                    for (i, cell) in row.cells.iter().enumerate() {
                        if i > 0 {
                            out.push('\t');
                        }
                        flatten_inline(&cell.blocks, out);
                    }
                    out.push('\n');
                }
            }
        }
    }
}

/// Flatten a cell's content to a single line (paragraphs and nested-table cells
/// space-joined) so a table row stays one tab-separated line.
fn flatten_inline(blocks: &[Block], out: &mut String) {
    let mut first = true;
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                if p.runs.iter().any(|r| !r.text.is_empty()) {
                    if !first {
                        out.push(' ');
                    }
                    for r in &p.runs {
                        out.push_str(&r.text);
                    }
                    first = false;
                }
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        if !first {
                            out.push(' ');
                        }
                        flatten_inline(&cell.blocks, out);
                        first = false;
                    }
                }
            }
            Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
        }
    }
}

// --- shared XML helpers (namespace-prefix-agnostic, like the rxls .xlsx path) ---

/// Strip a namespace prefix: `w:p` → `p`, `r:embed` → `embed`.
pub(crate) fn local(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&b| b == b':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

/// First attribute value whose local name equals `key` (unescaped, zero-alloc when
/// unescaped). Uses `with_checks(false)` to avoid allocating a duplicate-key check
/// `Vec` on every attribute lookup; first-match semantics match `find_map`.
pub(crate) fn attr_local_cow<'a>(
    e: &'a BytesStart<'_>,
    key: &[u8],
) -> Option<std::borrow::Cow<'a, str>> {
    if e.len() == e.name().as_ref().len() {
        return None;
    }
    e.attributes().with_checks(false).flatten().find_map(|a| {
        if local(a.key.as_ref()) == key {
            a.decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
                .ok()
        } else {
            None
        }
    })
}

/// First attribute value whose local name equals `key` (unescaped, owned).
pub(crate) fn attr_local(e: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    attr_local_cow(e, key).map(std::borrow::Cow::into_owned)
}

pub(crate) fn attr_local_trimmed_preserve_empty(e: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    attr_local_cow(e, key).map(|value| value.trim().to_owned())
}

pub(crate) fn attr_local_trimmed(e: &BytesStart<'_>, key: &[u8]) -> Option<String> {
    attr_local_cow(e, key).and_then(|value| {
        let trimmed = value.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_owned())
    })
}

pub(crate) fn attr_eq_ascii(e: &BytesStart<'_>, key: &[u8], expected: &str) -> bool {
    attr_local_cow(e, key).is_some_and(|value| value.trim() == expected)
}

pub(crate) fn attr_toggle(e: &BytesStart<'_>, key: &[u8]) -> bool {
    toggle_on_str(attr_local_cow(e, key).as_deref())
}

pub(crate) fn is_page_break_type(e: &BytesStart<'_>) -> bool {
    attr_eq_ascii(e, b"type", "page")
}

pub(crate) fn is_column_break_type(e: &BytesStart<'_>) -> bool {
    attr_eq_ascii(e, b"type", "column")
}

pub(crate) fn field_char_type(e: &BytesStart<'_>) -> Option<std::borrow::Cow<'static, str>> {
    match attr_local_cow(e, b"fldCharType")?.trim() {
        "begin" => Some(std::borrow::Cow::Borrowed("begin")),
        "separate" => Some(std::borrow::Cow::Borrowed("separate")),
        "end" => Some(std::borrow::Cow::Borrowed("end")),
        _ => None,
    }
}

/// Resolve an OOXML on/off toggle from a borrowed attribute value: an absent `w:val`
/// means *on*; `false`/`0`/`off` mean *off*; anything else is *on*.
pub(crate) fn toggle_on_str(val: Option<&str>) -> bool {
    match val.map(str::trim) {
        None => true,
        Some(v) => v != "0" && !v.eq_ignore_ascii_case("false") && !v.eq_ignore_ascii_case("off"),
    }
}

/// Resolve an OOXML on/off toggle: a present element with no `w:val` means *on*;
/// `false`/`0`/`off` mean *off*; anything else is *on*.
pub(crate) fn toggle_on(val: Option<String>) -> bool {
    toggle_on_str(val.as_deref())
}

#[cfg(test)]
mod repeat_tests;

#[cfg(test)]
mod tests;
