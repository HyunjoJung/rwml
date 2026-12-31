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
mod numbering;
mod pictures;
mod revisions;
mod styles;
mod xml_text;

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

/// Open and decode a `.docx` from its raw bytes under caller-specified resource limits.
pub(crate) fn open_with_limits(bytes: &[u8], limits: &DocumentLimits) -> Result<DocxState> {
    let mut decomp = DecompressionBudget::new(limits.max_part_bytes, limits.max_decompressed_bytes);
    let text_budget = crate::limits::TextBudget::new(limits.max_text_bytes);
    open_with_limits_inner(bytes, limits, 0, &mut decomp, &text_budget)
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
    if altchunk_depth == 0 {
        // Top-level open: decompress the ZIP exactly once into the retained OPC
        // `Package` and borrow parts zero-copy during model extraction, avoiding a
        // redundant second ZIP open and full re-decompression.
        let package = crate::opc::Package::from_zip_with_limits(bytes, limits)?;
        decomp.charge(package.decompressed_bytes());
        let mut source = DocxSource::Package(&package);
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
    let main_document_path =
        resolve_main_document_path(source, content_parts.decomp, limits.max_xml_general_refs)?;

    // Supplementary parts are best-effort when absent or malformed, while explicit
    // caller resource limits (`max_decompressed_bytes`, `max_xml_general_refs`)
    // always propagate as errors rather than silently dropping content.
    let main_rels_path = part_rels_path(&main_document_path);
    let main_rels_xml = source.part_str_ci(
        &main_rels_path,
        content_parts.decomp,
        limits.max_xml_general_refs,
    )?;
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
    let styles = match source.part_str_ci(
        &styles_path,
        content_parts.decomp,
        limits.max_xml_general_refs,
    )? {
        Some(s) => styles::parse_with_depth_limit(&s)
            .map_err(|reason| Error::Docx(format!("{styles_path}: {reason}")))?,
        None => styles::Styles::default(),
    };
    let numbering = source
        .wml_part_str(
            &numbering_path,
            content_parts.decomp,
            limits.max_xml_general_refs,
        )?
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
        max_xml_general_refs: limits.max_xml_general_refs,
    };
    let charts = store.read_charts(source, main_chart_source, content_parts.decomp, text_budget)?;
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
    let mut chart_text_raw = store.read_story_chart_text(
        source,
        main_chart_source,
        content_parts.decomp,
        text_budget,
        &mut content_parts.warnings,
    )?;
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
    let mut blocks =
        body::parse_document_with_well_formed(&doc_xml, &ctx, doc_preflight.well_formed); // body only
    text_budget.ensure_within_limit()?;
    let body_non_ws_bytes = blocks_non_ws_text_bytes(&blocks);
    if body_non_ws_bytes > limits.max_text_bytes {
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
    if body_non_ws_bytes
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
        let scans = body::scan_all_note_ref_positions_with_preflight(
            &doc_xml,
            &doc_preflight,
            doc_preflight.features.has_footnote_ref,
            doc_preflight.features.has_endnote_ref,
            &field_resolution_context,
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
        boxes
    } else {
        Vec::new()
    };
    content_parts.record_depth(&main_document_path, &ctx);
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
            comments::parse_anchors(&doc_xml, &field_resolution_context)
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
            Some(fields::page_ref_context_with_preflight(
                xml,
                &ref_targets,
                properties,
                &legacy_form_context,
                Some(&*preflight),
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
            fields::toc_entries_with_properties_and_well_formed(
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
                preflight.well_formed,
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
    } = env;
    let Some((xml, mut part_preflight)) = content_parts.referenced(source, path)? else {
        return Ok(None);
    };
    #[cfg(test)]
    crate::util::work::add(crate::util::work::Work::HeaderFooterParts, 1);
    let part_rels = source
        .part_str_ci(
            &part_rels_path(path),
            content_parts.decomp,
            max_xml_general_refs,
        )?
        .map(|s| parse_rels(&s))
        .unwrap_or_default();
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
        max_xml_general_refs,
    };
    let part_charts =
        store.read_charts(source, part_chart_source, content_parts.decomp, text_budget)?;
    let part_chart_text = store.read_story_chart_text(
        source,
        part_chart_source,
        content_parts.decomp,
        text_budget,
        &mut content_parts.warnings,
    )?;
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
        boxes
    } else {
        Vec::new()
    };
    let floating_shapes = if part_preflight.features.has_wp_anchor {
        read_floating_shapes(
            &xml,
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
        fields::parse_with_contexts(
            &xml,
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
    let blocks = body::parse_hdrftr(&xml, &hf_ctx);
    text_budget.ensure_within_limit()?;
    content_parts.record_depth(path, &hf_ctx);
    let comment_anchors = if part_preflight.features.has_comment_range {
        comments::parse_anchors(&xml, &field_resolution_context)
    } else {
        HashMap::new()
    };
    let revisions = if part_preflight.features.has_revision {
        revisions::parse(&xml, &field_resolution_context)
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
    } = env;
    let (name, tag): (&str, &[u8]) = match kind {
        NoteKind::Footnote => (footnotes_path, b"footnote"),
        NoteKind::Endnote => (endnotes_path, b"endnote"),
    };
    let Some((xml, mut part_preflight)) = content_parts.optional(source, name)? else {
        return Ok(NotePartRead::default());
    };
    let part_rels = source
        .part_str_ci(
            &part_rels_path(name),
            content_parts.decomp,
            max_xml_general_refs,
        )?
        .map(|s| parse_rels(&s))
        .unwrap_or_default();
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
        max_xml_general_refs,
    };
    let part_charts =
        store.read_charts(source, part_chart_source, content_parts.decomp, text_budget)?;
    let part_chart_text = store.read_story_chart_text(
        source,
        part_chart_source,
        content_parts.decomp,
        text_budget,
        &mut content_parts.warnings,
    )?;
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
        #[cfg(feature = "render")]
        render_notes: None,
        #[cfg(feature = "render")]
        render_note_entry: Default::default(),
    };
    let mut blocks = Vec::new();
    let mut records = Vec::new();
    let comment_anchors = if part_preflight.features.has_comment_range {
        comments::parse_anchors(&xml, &field_resolution_context)
    } else {
        HashMap::new()
    };
    let revisions = if part_preflight.features.has_revision {
        revisions::parse(&xml, &field_resolution_context)
    } else {
        Vec::new()
    };
    let floating_shapes = if part_preflight.features.has_wp_anchor {
        read_floating_shapes(
            &xml,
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
        boxes
    } else {
        Vec::new()
    };
    let fields = if part_preflight.features.has_fields() {
        let fields_page_refs = fields_page_ref_context
            .as_ref()
            .unwrap_or(&page_ref_context);
        fields::parse_with_contexts(
            &xml,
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
    let note_entries = body::parse_note_entries(&xml, &ctx, tag);
    text_budget.ensure_within_limit()?;
    content_parts.record_depth(name, &ctx);
    let layout_hints = ctx.take_layout_hints();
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
        for (_, mut entry) in body::parse_note_entries(&xml, &ctx, tag) {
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
            Block::Paragraph(_) | Block::PageBreak => table_pagination.push(None),
            Block::Chart(chart) if note_write_chart_supported(chart) => table_pagination.push(None),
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
            if cell.blocks.is_empty() {
                return false;
            }
            for block in &cell.blocks {
                match block {
                    Block::Paragraph(_) | Block::PageBreak => {}
                    Block::Chart(chart) if note_write_chart_supported(chart) => {}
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

fn read_text_boxes_with_preflight(
    doc_xml: &str,
    preflight: &WmlPreflight,
    ctx: &body::Ctx<'_>,
    floating_shapes: &[FloatingShape],
) -> Vec<TextBox> {
    let text_boxes: Vec<_> = body::parse_text_boxes_with_preflight(doc_xml, preflight, ctx)
        .into_iter()
        .enumerate()
        .filter(|(_, text)| !text.is_empty())
        .collect();
    let ordered_anchors = ordered_text_box_anchors(&text_boxes, floating_shapes);
    text_boxes
        .into_iter()
        .enumerate()
        .map(|(text_box_index, (index, text))| TextBox {
            id: format!("docx-text-box-{index}"),
            anchor: ordered_anchors
                .get(text_box_index)
                .and_then(|anchor| anchor.clone())
                .or_else(|| text_box_anchor(&text, floating_shapes)),
            text,
        })
        .collect()
}

fn read_text_boxes_with_prefix(
    doc_xml: &str,
    ctx: &body::Ctx<'_>,
    floating_shapes: &[FloatingShape],
    id_prefix: &str,
) -> Vec<TextBox> {
    let text_boxes: Vec<_> = body::parse_text_boxes(doc_xml, ctx)
        .into_iter()
        .enumerate()
        .filter(|(_, text)| !text.is_empty())
        .collect();
    let ordered_anchors = ordered_text_box_anchors(&text_boxes, floating_shapes);
    text_boxes
        .into_iter()
        .enumerate()
        .map(|(text_box_index, (index, text))| TextBox {
            id: format!("{id_prefix}-{index}"),
            anchor: ordered_anchors
                .get(text_box_index)
                .and_then(|anchor| anchor.clone())
                .or_else(|| text_box_anchor(&text, floating_shapes)),
            text,
        })
        .collect()
}

fn ordered_text_box_anchors(
    text_boxes: &[(usize, String)],
    floating_shapes: &[FloatingShape],
) -> Vec<Option<TextAnchor>> {
    let text_box_shapes: Vec<_> = floating_shapes
        .iter()
        .filter(|shape| shape.text.is_some() && shape.anchor_text.is_some())
        .collect();
    if text_boxes.len() != text_box_shapes.len()
        || !text_boxes
            .iter()
            .map(|(_, text)| text.as_str())
            .zip(&text_box_shapes)
            .all(|(text, shape)| shape.text.as_deref() == Some(text))
    {
        return vec![None; text_boxes.len()];
    }
    text_box_shapes
        .into_iter()
        .map(text_anchor_from_shape)
        .collect()
}

fn text_box_anchor(text: &str, floating_shapes: &[FloatingShape]) -> Option<TextAnchor> {
    let mut matches = floating_shapes.iter().filter(|shape| {
        shape.text.as_deref() == Some(text) && shape.anchor_text.as_deref().is_some()
    });
    let shape = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    text_anchor_from_shape(shape)
}

fn text_anchor_from_shape(shape: &FloatingShape) -> Option<TextAnchor> {
    Some(TextAnchor {
        id: shape.id.clone(),
        text: shape.anchor_text.clone()?,
    })
}

/// Read-only field-resolution context threaded through the floating-shape
/// readers and their `ShapeFieldCursor` helpers. Bundles the document property
/// refs and every field-family context into one borrow so the shape scanners do
/// not pass a dozen individual parameters.
#[derive(Clone, Copy)]
struct ShapeFieldContext<'a> {
    properties: fields::FieldDocumentProperties<'a>,
    document_bookmarks: &'a HashMap<String, String>,
    ref_positions: &'a fields::RefPositionContext,
    ref_numbers: &'a fields::RefNumberContext,
    page_refs: &'a fields::PageRefContext,
    note_refs: &'a fields::NoteRefContext,
    sections: &'a fields::SectionContext,
    legacy_forms: &'a fields::LegacyFormContext,
    table_formulas: &'a fields::TableFormulaContext,
    toc_entries: &'a [fields::TocEntry],
    bookmark_names: &'a HashSet<String>,
    style_refs: &'a fields::StyleRefContext,
    sequence_headings: &'a fields::SequenceHeadingContext,
}

/// The per-field positions a `ShapeFieldCursor` resolves for one instruction,
/// bundled so `computed_shape_context_field_result` takes one value instead of
/// eight parallel `Option`s.
#[derive(Default)]
struct ShapeFieldPositions {
    ref_position: Option<fields::RefFieldPosition>,
    page_position: Option<fields::PageRefPosition>,
    page_ref_position: Option<fields::PageRefPosition>,
    page_ref_order: Option<usize>,
    note_ref_position: Option<fields::NoteRefFieldPosition>,
    ref_note_position: Option<fields::NoteRefFieldPosition>,
    section_position: Option<fields::SectionFieldPosition>,
    style_ref_position: Option<fields::StyleRefFieldPosition>,
}

/// Fast preflight-assisted variant of [`read_floating_shapes`]: when the preflight
/// captured clean top-level body-block spans, every `<wp:anchor>` lies inside a
/// body block, and no fields are present, scans only the body blocks containing `<wp:anchor>`.
fn read_floating_shapes_with_preflight(
    doc_xml: &str,
    preflight: &WmlPreflight,
    cx: ShapeFieldContext<'_>,
    source_block_anchors: Option<&[Option<usize>]>,
    #[cfg(feature = "render")] render_notes: Option<body::RenderNotes<'_>>,
) -> Vec<FloatingShape> {
    if !preflight.well_formed
        || !preflight.body_block_spans_valid
        || preflight.has_anchor_outside_body_block
        || preflight.features.has_fields()
    {
        return read_floating_shapes(
            doc_xml,
            cx,
            source_block_anchors,
            #[cfg(feature = "render")]
            render_notes,
        );
    }
    let mut shapes = Vec::new();
    let mut shape_field_cursor = ShapeFieldCursor::default();
    let mut current_body_block_text = String::new();
    let mut current_body_block_shapes = Vec::new();
    let mut anchor_field_state = fields::ContextlessFieldState::with_document_and_note_context(
        cx.properties,
        cx.document_bookmarks,
        cx.note_refs,
    )
    .with_toc_context(cx.toc_entries, cx.bookmark_names)
    .with_section_context(cx.sections)
    .with_legacy_form_context_from(cx.legacy_forms, 0);
    let mut alternate_content_stack = Vec::new();

    for captured in &preflight.anchor_blocks {
        let Some(slice) = doc_xml.get(captured.range.clone()) else {
            return read_floating_shapes(
                doc_xml,
                cx,
                source_block_anchors,
                #[cfg(feature = "render")]
                render_notes,
            );
        };
        current_body_block_text.clear();
        current_body_block_shapes.clear();
        alternate_content_stack.clear();
        anchor_field_state.clear();
        let source_index = captured.block_index;
        let anchor_block_index = source_block_anchors.map_or(Some(source_index), |anchors| {
            anchors.get(source_index).copied().flatten()
        });
        let mut r = Reader::from_str(slice);
        let mut scan_depth = 0usize;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if should_skip_redundant_alternate_branch(
                        &mut alternate_content_stack,
                        scan_depth,
                        name,
                    ) {
                        skip_subtree(&mut r);
                        continue;
                    }
                    if is_old_revision_content(name) {
                        skip_subtree(&mut r);
                        continue;
                    }
                    if name == b"AlternateContent" {
                        alternate_content_stack.push(AlternateContentState {
                            branch_depth: scan_depth + 1,
                            took_branch: false,
                        });
                    }
                    if name == b"anchor" {
                        let index = shapes.len();
                        let shape = read_floating_shape(
                            &mut r,
                            &e,
                            index,
                            anchor_block_index,
                            cx,
                            &mut shape_field_cursor,
                        );
                        shapes.push(shape);
                        current_body_block_shapes.push(FloatingShapeAnchorCandidate {
                            shape_index: index,
                            raw_prefix: current_body_block_text.clone(),
                        });
                        continue;
                    }
                    if name == b"t" {
                        xml_text::read_text_into(&mut r, &mut current_body_block_text);
                        continue;
                    }
                    #[cfg(feature = "render")]
                    if let Some(label) = render_notes.and_then(|notes| notes.reference_label(&e)) {
                        append_floating_anchor_text(&mut current_body_block_text, label);
                        skip_subtree(&mut r);
                        continue;
                    }
                    if let Some(marker) = inline_marker_text(&e) {
                        append_floating_anchor_text(&mut current_body_block_text, marker);
                        skip_subtree(&mut r);
                        continue;
                    }
                    if name == b"sym" {
                        append_floating_anchor_symbol(&mut current_body_block_text, &e);
                        skip_subtree(&mut r);
                        continue;
                    }
                    scan_depth += 1;
                }
                Ok(Event::Empty(e)) => {
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if should_skip_redundant_alternate_branch(
                        &mut alternate_content_stack,
                        scan_depth,
                        name,
                    ) {
                        continue;
                    }
                    if name == b"anchor" {
                        let index = shapes.len();
                        shapes.push(floating_shape_shell(index, &e, anchor_block_index));
                        current_body_block_shapes.push(FloatingShapeAnchorCandidate {
                            shape_index: index,
                            raw_prefix: current_body_block_text.clone(),
                        });
                    } else {
                        #[cfg(feature = "render")]
                        if let Some(label) =
                            render_notes.and_then(|notes| notes.reference_label(&e))
                        {
                            append_floating_anchor_text(&mut current_body_block_text, label);
                        }
                        append_floating_anchor_empty(
                            &mut current_body_block_text,
                            &e,
                            name,
                            &mut anchor_field_state,
                        );
                    }
                }
                Ok(Event::End(e)) => {
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if name == b"AlternateContent"
                        && alternate_content_stack
                            .last()
                            .is_some_and(|state| state.branch_depth == scan_depth)
                    {
                        alternate_content_stack.pop();
                    }
                    scan_depth = scan_depth.saturating_sub(1);
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        apply_floating_anchor_text_with_offsets(
            &mut shapes,
            &current_body_block_shapes,
            &current_body_block_text,
        );
    }
    shapes
}

fn read_floating_shapes(
    doc_xml: &str,
    cx: ShapeFieldContext<'_>,
    source_block_anchors: Option<&[Option<usize>]>,
    #[cfg(feature = "render")] render_notes: Option<body::RenderNotes<'_>>,
) -> Vec<FloatingShape> {
    let mut r = Reader::from_str(doc_xml);
    let mut shapes = Vec::new();
    let mut shape_field_cursor = ShapeFieldCursor::default();
    let mut scan_depth = 0usize;
    let mut in_body = false;
    let mut body_depth = 0usize;
    let mut body_block_candidate_depths = vec![0usize];
    let mut next_body_block_index = 0usize;
    let mut current_body_block_index = None;
    let mut current_body_block_depth = None;
    let mut current_body_block_text = String::new();
    let mut current_body_block_shapes = Vec::new();
    let mut anchor_complex_field = FloatingAnchorComplexField::default();
    let mut anchor_field_state = fields::ContextlessFieldState::with_document_and_note_context(
        cx.properties,
        cx.document_bookmarks,
        cx.note_refs,
    )
    .with_toc_context(cx.toc_entries, cx.bookmark_names)
    .with_section_context(cx.sections)
    .with_legacy_form_context_from(cx.legacy_forms, 0);
    let mut alternate_content_stack = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_redundant_alternate_branch(
                    &mut alternate_content_stack,
                    scan_depth,
                    name,
                ) {
                    skip_subtree(&mut r);
                    continue;
                }
                if is_old_revision_content(name) {
                    skip_subtree(&mut r);
                    continue;
                }
                if name == b"AlternateContent" {
                    alternate_content_stack.push(AlternateContentState {
                        branch_depth: scan_depth + 1,
                        took_branch: false,
                    });
                }
                if name == b"fldSimple" {
                    shape_field_cursor.start_simple_field(&e, scan_depth + 1, cx);
                } else if name == b"fldChar" {
                    shape_field_cursor.apply_field_char(&e, cx);
                }
                if name == b"body" {
                    in_body = true;
                    body_depth = 0;
                    body_block_candidate_depths.clear();
                    body_block_candidate_depths.push(0);
                    current_body_block_index = None;
                    current_body_block_depth = None;
                    current_body_block_text.clear();
                    current_body_block_shapes.clear();
                    anchor_complex_field = FloatingAnchorComplexField::default();
                    anchor_field_state.clear();
                    alternate_content_stack.clear();
                    scan_depth += 1;
                    continue;
                }
                if in_body {
                    if current_body_block_index.is_none()
                        && body_block_candidate_depths.last() == Some(&body_depth)
                        && is_transparent_body_block_container(name)
                    {
                        body_block_candidate_depths.push(body_depth + 1);
                    }
                    if current_body_block_index.is_none()
                        && body_block_candidate_depths.last() == Some(&body_depth)
                        && is_body_block(name)
                    {
                        current_body_block_index = Some(next_body_block_index);
                        current_body_block_depth = Some(body_depth + 1);
                        current_body_block_text.clear();
                        current_body_block_shapes.clear();
                        anchor_complex_field = FloatingAnchorComplexField::default();
                        anchor_field_state.clear();
                        next_body_block_index += 1;
                    }
                    body_depth += 1;
                }
                if in_body && current_body_block_index.is_some() && name == b"fldSimple" {
                    let simple_field_depth = scan_depth + 1;
                    if anchor_complex_field.suppresses_result() {
                        skip_subtree(&mut r);
                        shape_field_cursor.end_element(b"fldSimple", simple_field_depth);
                        body_depth = body_depth.saturating_sub(1);
                        continue;
                    } else if let Some(instruction) = attr_local_trimmed(&e, b"instr") {
                        if is_text_form_field_instruction(&instruction) {
                            let text = computed_floating_anchor_simple_text_form_field_text(
                                &mut r,
                                &instruction,
                                &mut anchor_field_state,
                            );
                            if let Some(text) = text {
                                append_floating_anchor_text(&mut current_body_block_text, &text);
                            }
                            shape_field_cursor.end_element(b"fldSimple", simple_field_depth);
                            body_depth = body_depth.saturating_sub(1);
                            continue;
                        } else if let Some(text) = computed_floating_anchor_field_text(
                            &instruction,
                            &mut anchor_field_state,
                        ) {
                            append_floating_anchor_text(&mut current_body_block_text, &text);
                            skip_subtree(&mut r);
                            shape_field_cursor.end_element(b"fldSimple", simple_field_depth);
                            body_depth = body_depth.saturating_sub(1);
                            continue;
                        }
                    }
                }
                if in_body && current_body_block_index.is_some() && name == b"fldChar" {
                    if let Some(text) =
                        anchor_complex_field.apply_field_char(&e, &mut anchor_field_state)
                    {
                        append_floating_anchor_text(&mut current_body_block_text, &text);
                    }
                    skip_subtree(&mut r);
                    body_depth = body_depth.saturating_sub(1);
                    continue;
                }
                if name == b"instrText" {
                    let instruction = read_text(&mut r);
                    shape_field_cursor.append_instruction_text(&instruction);
                    if in_body && current_body_block_index.is_some() {
                        anchor_complex_field.append_instruction_text(&instruction);
                    }
                    if in_body {
                        body_depth = body_depth.saturating_sub(1);
                    }
                    continue;
                }
                if name == b"anchor" {
                    let index = shapes.len();
                    let anchor_block_index = current_body_block_index.and_then(|source_index| {
                        source_block_anchors.map_or(Some(source_index), |anchors| {
                            anchors.get(source_index).copied().flatten()
                        })
                    });
                    let shape = read_floating_shape(
                        &mut r,
                        &e,
                        index,
                        anchor_block_index,
                        cx,
                        &mut shape_field_cursor,
                    );
                    anchor_field_state = anchor_field_state.with_legacy_form_context_from(
                        cx.legacy_forms,
                        shape_field_cursor.next_legacy_form_position(),
                    );
                    shapes.push(shape);
                    if current_body_block_index.is_some() {
                        current_body_block_shapes.push(FloatingShapeAnchorCandidate {
                            shape_index: index,
                            raw_prefix: current_body_block_text.clone(),
                        });
                    }
                    if in_body {
                        body_depth = body_depth.saturating_sub(1);
                    }
                    continue;
                }
                if in_body && current_body_block_index.is_some() && name == b"t" {
                    let text = read_text(&mut r);
                    anchor_complex_field.append_result_text(&text);
                    if !anchor_complex_field.suppresses_result() {
                        append_floating_anchor_text(&mut current_body_block_text, &text);
                    }
                    body_depth = body_depth.saturating_sub(1);
                    continue;
                }
                if in_body && current_body_block_index.is_some() {
                    #[cfg(feature = "render")]
                    if let Some(label) = render_notes.and_then(|notes| notes.reference_label(&e)) {
                        anchor_complex_field.append_result_text(label);
                        if !anchor_complex_field.suppresses_result() {
                            append_floating_anchor_text(&mut current_body_block_text, label);
                        }
                        skip_subtree(&mut r);
                        body_depth = body_depth.saturating_sub(1);
                        continue;
                    }
                    if let Some(marker) = inline_marker_text(&e) {
                        anchor_complex_field.append_result_text(marker);
                        if !anchor_complex_field.suppresses_result() {
                            append_floating_anchor_text(&mut current_body_block_text, marker);
                        }
                        skip_subtree(&mut r);
                        body_depth = body_depth.saturating_sub(1);
                        continue;
                    }
                }
                if in_body && current_body_block_index.is_some() && name == b"sym" {
                    if let Some(ch) = floating_run_symbol_char(&e) {
                        anchor_complex_field.append_result_char(ch);
                    }
                    if !anchor_complex_field.suppresses_result() {
                        append_floating_anchor_symbol(&mut current_body_block_text, &e);
                    }
                    skip_subtree(&mut r);
                    body_depth = body_depth.saturating_sub(1);
                    continue;
                }
                scan_depth += 1;
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if in_body
                    && current_body_block_index.is_none()
                    && body_block_candidate_depths.last() == Some(&body_depth)
                    && is_body_block(name)
                {
                    next_body_block_index += 1;
                }
                if name == b"anchor" {
                    let index = shapes.len();
                    let anchor_block_index = current_body_block_index.and_then(|source_index| {
                        source_block_anchors.map_or(Some(source_index), |anchors| {
                            anchors.get(source_index).copied().flatten()
                        })
                    });
                    shapes.push(floating_shape_shell(index, &e, anchor_block_index));
                    if current_body_block_index.is_some() {
                        current_body_block_shapes.push(FloatingShapeAnchorCandidate {
                            shape_index: index,
                            raw_prefix: current_body_block_text.clone(),
                        });
                    }
                } else if in_body && current_body_block_index.is_some() {
                    if name == b"fldChar" {
                        if let Some(text) =
                            anchor_complex_field.apply_field_char(&e, &mut anchor_field_state)
                        {
                            append_floating_anchor_text(&mut current_body_block_text, &text);
                        }
                    } else {
                        #[cfg(feature = "render")]
                        if let Some(label) =
                            render_notes.and_then(|notes| notes.reference_label(&e))
                        {
                            anchor_complex_field.append_result_text(label);
                            if !anchor_complex_field.suppresses_result() {
                                append_floating_anchor_text(&mut current_body_block_text, label);
                            }
                        }
                        if let Some(marker) = inline_marker_text(&e) {
                            anchor_complex_field.append_result_text(marker);
                        } else if name == b"sym" {
                            if let Some(ch) = floating_run_symbol_char(&e) {
                                anchor_complex_field.append_result_char(ch);
                            }
                        }
                        if !anchor_complex_field.suppresses_result() {
                            append_floating_anchor_empty(
                                &mut current_body_block_text,
                                &e,
                                name,
                                &mut anchor_field_state,
                            );
                        }
                    }
                }
                if name == b"fldSimple" {
                    shape_field_cursor.empty_simple_field(&e, cx);
                } else if name == b"fldChar" {
                    shape_field_cursor.apply_field_char(&e, cx);
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                shape_field_cursor.end_element(name, scan_depth);
                if name == b"body" {
                    in_body = false;
                    body_depth = 0;
                    body_block_candidate_depths.clear();
                    body_block_candidate_depths.push(0);
                    current_body_block_index = None;
                    current_body_block_depth = None;
                    current_body_block_text.clear();
                    current_body_block_shapes.clear();
                    anchor_complex_field = FloatingAnchorComplexField::default();
                    anchor_field_state.clear();
                    alternate_content_stack.clear();
                    scan_depth = scan_depth.saturating_sub(1);
                    continue;
                }
                if name == b"AlternateContent"
                    && alternate_content_stack
                        .last()
                        .is_some_and(|state| state.branch_depth == scan_depth)
                {
                    alternate_content_stack.pop();
                }
                if in_body {
                    let ending_current_body_block = current_body_block_depth == Some(body_depth);
                    if ending_current_body_block {
                        apply_floating_anchor_text_with_offsets(
                            &mut shapes,
                            &current_body_block_shapes,
                            &current_body_block_text,
                        );
                    }
                    if body_block_candidate_depths.last().copied() == Some(body_depth) {
                        body_block_candidate_depths.pop();
                    }
                    body_depth = body_depth.saturating_sub(1);
                    if ending_current_body_block || body_depth == 0 {
                        current_body_block_index = None;
                        current_body_block_depth = None;
                        current_body_block_text.clear();
                        current_body_block_shapes.clear();
                        anchor_complex_field = FloatingAnchorComplexField::default();
                        anchor_field_state.clear();
                    }
                }
                scan_depth = scan_depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    shapes
}

fn append_floating_anchor_text(out: &mut String, text: &str) {
    out.push_str(text);
}

fn append_floating_anchor_symbol(out: &mut String, e: &BytesStart<'_>) {
    if let Some(ch) = floating_run_symbol_char(e) {
        out.push(ch);
    }
}

fn append_floating_anchor_empty(
    out: &mut String,
    e: &BytesStart<'_>,
    name: &[u8],
    field_state: &mut fields::ContextlessFieldState<'_>,
) {
    if name == b"fldSimple" {
        if let Some(text) = computed_floating_anchor_simple_field_text(e, field_state) {
            append_floating_anchor_text(out, &text);
        }
    } else if name == b"sym" {
        append_floating_anchor_symbol(out, e);
    } else if let Some(marker) = inline_marker_text(e) {
        append_floating_anchor_text(out, marker);
    }
}

fn append_floating_anchor_empty_marker(out: &mut String, e: &BytesStart<'_>, name: &[u8]) {
    if name == b"sym" {
        append_floating_anchor_symbol(out, e);
    } else if let Some(marker) = inline_marker_text(e) {
        append_floating_anchor_text(out, marker);
    }
}

fn computed_floating_anchor_simple_field_text(
    e: &BytesStart<'_>,
    field_state: &mut fields::ContextlessFieldState<'_>,
) -> Option<String> {
    let instruction = attr_local_trimmed(e, b"instr")?;
    computed_floating_anchor_field_text(&instruction, field_state)
}

fn computed_floating_anchor_simple_text_form_field_text(
    r: &mut Reader<&[u8]>,
    instruction: &str,
    field_state: &mut fields::ContextlessFieldState<'_>,
) -> Option<String> {
    let current_result = read_floating_anchor_simple_field_current_result(r);
    field_state
        .computed_legacy_text_form_current_result(instruction, &current_result)
        .or_else(|| (!current_result.is_empty()).then_some(current_result))
}

fn read_floating_anchor_simple_field_current_result(r: &mut Reader<&[u8]>) -> String {
    let mut result = String::new();
    let mut depth = 1usize;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if name == b"t" {
                    result.push_str(&read_text(r));
                } else if name == b"sym" {
                    append_floating_anchor_symbol(&mut result, &e);
                    skip_subtree(r);
                } else if let Some(marker) = inline_marker_text(&e) {
                    result.push_str(marker);
                    skip_subtree(r);
                } else {
                    depth += 1;
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                append_floating_anchor_empty_marker(&mut result, &e, name);
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    result
}

fn computed_floating_anchor_field_text(
    instruction: &str,
    field_state: &mut fields::ContextlessFieldState<'_>,
) -> Option<String> {
    fields::computed_contextless_result(instruction, field_state)
}

#[derive(Default)]
struct FloatingAnchorComplexField {
    depth: usize,
    instruction: String,
    phase: Option<FloatingAnchorComplexFieldPhase>,
    computed_result: Option<String>,
    result_text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FloatingAnchorComplexFieldPhase {
    Instruction,
    Result,
}

impl FloatingAnchorComplexField {
    fn apply_field_char(
        &mut self,
        e: &BytesStart<'_>,
        field_state: &mut fields::ContextlessFieldState<'_>,
    ) -> Option<String> {
        match field_char_type(e).as_deref() {
            Some("begin") => {
                if self.depth == 0 {
                    self.instruction.clear();
                    self.result_text.clear();
                    self.phase = Some(FloatingAnchorComplexFieldPhase::Instruction);
                    self.computed_result = None;
                }
                self.depth += 1;
                None
            }
            Some("separate")
                if self.depth == 1
                    && self.phase == Some(FloatingAnchorComplexFieldPhase::Instruction) =>
            {
                self.phase = Some(FloatingAnchorComplexFieldPhase::Result);
                if !is_text_form_field_instruction(&self.instruction) {
                    self.computed_result =
                        computed_floating_anchor_field_text(&self.instruction, field_state);
                }
                self.computed_result.clone()
            }
            Some("end") => {
                let computed_text_form = if self.depth == 1
                    && self.phase == Some(FloatingAnchorComplexFieldPhase::Result)
                    && self.computed_result.is_none()
                    && is_text_form_field_instruction(&self.instruction)
                {
                    field_state
                        .computed_legacy_text_form_current_result(
                            &self.instruction,
                            &self.result_text,
                        )
                        .or_else(|| {
                            (!self.result_text.is_empty()).then_some(self.result_text.clone())
                        })
                } else {
                    None
                };
                if self.depth > 0 {
                    self.depth -= 1;
                    if self.depth == 0 {
                        self.instruction.clear();
                        self.result_text.clear();
                        self.phase = None;
                        self.computed_result = None;
                    }
                }
                computed_text_form
            }
            _ => None,
        }
    }

    fn append_instruction_text(&mut self, text: &str) {
        if self.depth == 1 && self.phase == Some(FloatingAnchorComplexFieldPhase::Instruction) {
            self.instruction.push_str(text);
        }
    }

    fn suppresses_result(&self) -> bool {
        self.depth > 0
            && self.phase == Some(FloatingAnchorComplexFieldPhase::Result)
            && (self.computed_result.is_some() || is_text_form_field_instruction(&self.instruction))
    }

    fn append_result_text(&mut self, text: &str) {
        if self.collects_result_text() {
            self.result_text.push_str(text);
        }
    }

    fn append_result_char(&mut self, ch: char) {
        if self.collects_result_text() {
            self.result_text.push(ch);
        }
    }

    fn collects_result_text(&self) -> bool {
        self.depth > 0
            && self.phase == Some(FloatingAnchorComplexFieldPhase::Result)
            && self.computed_result.is_none()
            && is_text_form_field_instruction(&self.instruction)
    }
}

#[derive(Debug, Clone)]
struct FloatingShapeAnchorCandidate {
    shape_index: usize,
    raw_prefix: String,
}

#[derive(Debug, Clone, Copy)]
struct AlternateContentState {
    branch_depth: usize,
    took_branch: bool,
}

#[derive(Debug, Default)]
struct ShapeFieldCursor {
    next_index: usize,
    ref_index: usize,
    sequence_index: usize,
    sequence_counters: HashMap<String, i64>,
    sequence_heading_scopes: HashMap<(String, u8), u32>,
    autonum_counter: i64,
    listnum_counter: i64,
    style_ref_index: usize,
    page_index: usize,
    page_ref_index: usize,
    note_ref_index: usize,
    section_index: usize,
    formula_index: usize,
    simple_field_depth: Option<usize>,
    simple_text_form: Option<ShapeSimpleTextFormField>,
    complex_field: Option<ShapeFieldCursorField>,
}

#[derive(Debug)]
struct ShapeSimpleTextFormField {
    instruction: String,
    result_text: String,
    legacy_form_index: usize,
    depth: usize,
}

#[derive(Debug)]
struct ShapeFieldCursorField {
    instruction: String,
    phase: ShapeFieldCursorPhase,
    computed_result: Option<String>,
    ref_indexed: bool,
    legacy_form_indexed: bool,
    style_ref_indexed: bool,
    page_indexed: bool,
    page_ref_indexed: bool,
    note_ref_indexed: bool,
    section_indexed: bool,
    formula_indexed: bool,
    formula_refused: bool,
    result_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShapeFieldCursorPhase {
    Instruction,
    Result,
}

impl ShapeFieldCursor {
    fn start_simple_field(&mut self, e: &BytesStart<'_>, depth: usize, cx: ShapeFieldContext<'_>) {
        if self.simple_field_depth.is_some() {
            return;
        }
        self.simple_field_depth = Some(depth);
        if let Some(instruction) = attr_local(e, b"instr") {
            self.index_simple_field_instruction(&instruction, cx);
        }
    }

    fn empty_simple_field(&mut self, e: &BytesStart<'_>, cx: ShapeFieldContext<'_>) {
        if self.simple_field_depth.is_some() {
            return;
        }
        if let Some(instruction) = attr_local(e, b"instr") {
            self.index_simple_field_instruction(&instruction, cx);
        }
    }

    /// Advance every field-family cursor past one simple-field instruction so
    /// later fields resolve to their correct source-ordered position.
    fn index_simple_field_instruction(&mut self, instruction: &str, cx: ShapeFieldContext<'_>) {
        self.computed_sequence_result(instruction, cx.sequence_headings);
        self.computed_autonum_result(instruction);
        self.computed_listnum_result(instruction);
        self.next_ref_field_context(instruction, cx.ref_positions, cx.note_refs);
        self.next_style_ref_field_position(instruction, cx.style_refs);
        self.next_page_field_position(instruction, cx.page_refs);
        self.next_page_ref_field_context(instruction, cx.page_refs);
        self.next_note_ref_field_position(instruction, cx.note_refs);
        self.next_section_field_position(instruction, cx.sections);
        self.next_table_formula_result(instruction, cx.table_formulas);
        self.next_legacy_form_index(instruction);
    }

    fn end_element(&mut self, name: &[u8], depth: usize) {
        if name == b"fldSimple" && self.simple_field_depth == Some(depth) {
            self.simple_field_depth = None;
        }
    }

    fn start_simple_text_form_field(&mut self, instruction: &str, depth: usize) -> bool {
        if self.simple_text_form.is_some() || !is_text_form_field_instruction(instruction) {
            return false;
        }
        let Some(index) = self.next_legacy_form_index(instruction) else {
            return false;
        };
        self.simple_text_form = Some(ShapeSimpleTextFormField {
            instruction: instruction.to_string(),
            result_text: String::new(),
            legacy_form_index: index,
            depth,
        });
        true
    }

    fn append_simple_text_form_result_text(&mut self, text: &str) -> bool {
        let Some(field) = self.simple_text_form.as_mut() else {
            return false;
        };
        field.result_text.push_str(text);
        true
    }

    fn end_simple_text_form_field(
        &mut self,
        name: &[u8],
        depth: usize,
        legacy_forms: &fields::LegacyFormContext,
    ) -> Option<String> {
        if name != b"fldSimple"
            || self
                .simple_text_form
                .as_ref()
                .is_none_or(|field| field.depth != depth)
        {
            return None;
        }
        let field = self.simple_text_form.take()?;
        fields::computed_legacy_form_result(
            &field.instruction,
            &field.result_text,
            legacy_forms,
            field.legacy_form_index,
        )
        .or_else(|| (!field.result_text.is_empty()).then_some(field.result_text))
    }

    fn in_simple_text_form_field(&self) -> bool {
        self.simple_text_form.is_some()
    }

    fn apply_field_char(
        &mut self,
        e: &BytesStart<'_>,
        cx: ShapeFieldContext<'_>,
    ) -> Option<String> {
        if self.simple_field_depth.is_some() {
            return None;
        }
        match field_char_type(e).as_deref() {
            Some("begin") => {
                self.complex_field = Some(ShapeFieldCursorField {
                    instruction: String::new(),
                    phase: ShapeFieldCursorPhase::Instruction,
                    computed_result: None,
                    ref_indexed: false,
                    legacy_form_indexed: false,
                    style_ref_indexed: false,
                    page_indexed: false,
                    page_ref_indexed: false,
                    note_ref_indexed: false,
                    section_indexed: false,
                    formula_indexed: false,
                    formula_refused: false,
                    result_text: String::new(),
                });
            }
            Some("separate") => {
                if let Some(field) = self.complex_field.as_mut() {
                    field.phase = ShapeFieldCursorPhase::Result;
                }
            }
            Some("end") => {
                if let Some(field) = self.complex_field.take() {
                    if field.computed_result.is_none() {
                        self.computed_sequence_result(&field.instruction, cx.sequence_headings);
                        self.computed_autonum_result(&field.instruction);
                        self.computed_listnum_result(&field.instruction);
                        if !field.ref_indexed {
                            self.next_ref_field_context(
                                &field.instruction,
                                cx.ref_positions,
                                cx.note_refs,
                            );
                        }
                        if !field.style_ref_indexed {
                            self.next_style_ref_field_position(&field.instruction, cx.style_refs);
                        }
                        if !field.page_indexed {
                            self.next_page_field_position(&field.instruction, cx.page_refs);
                        }
                        if !field.page_ref_indexed {
                            self.next_page_ref_field_context(&field.instruction, cx.page_refs);
                        }
                        if !field.note_ref_indexed {
                            self.next_note_ref_field_position(&field.instruction, cx.note_refs);
                        }
                        if !field.section_indexed {
                            self.next_section_field_position(&field.instruction, cx.sections);
                        }
                        if !field.formula_indexed {
                            self.next_table_formula_result(&field.instruction, cx.table_formulas);
                        }
                        if !field.legacy_form_indexed {
                            self.next_legacy_form_index(&field.instruction);
                        }
                    }
                    return field.computed_result;
                }
            }
            _ => {}
        }
        None
    }

    fn append_instruction_text(&mut self, text: &str) {
        if self.simple_field_depth.is_some() {
            return;
        }
        if let Some(field) = self.complex_field.as_mut() {
            if field.phase == ShapeFieldCursorPhase::Instruction {
                field.instruction.push_str(text);
            }
        }
    }

    fn current_complex_instruction(&self) -> Option<&str> {
        let field = self.complex_field.as_ref()?;
        (field.phase == ShapeFieldCursorPhase::Result).then_some(field.instruction.as_str())
    }

    fn current_complex_style_ref_position(
        &mut self,
        style_refs: &fields::StyleRefContext,
    ) -> Option<fields::StyleRefFieldPosition> {
        let field = self.complex_field.as_mut()?;
        if field.phase != ShapeFieldCursorPhase::Result || field.style_ref_indexed {
            return None;
        }
        let instruction = field.instruction.clone();
        if !fields::is_style_ref_field_instruction(&instruction) {
            return None;
        }
        field.style_ref_indexed = true;
        self.next_style_ref_field_position(&instruction, style_refs)
    }

    fn current_complex_page_field_position(
        &mut self,
        page_refs: &fields::PageRefContext,
    ) -> Option<fields::PageRefPosition> {
        let instruction = {
            let field = self.complex_field.as_ref()?;
            if field.phase != ShapeFieldCursorPhase::Result
                || field.computed_result.is_some()
                || field.page_indexed
            {
                return None;
            }
            field.instruction.clone()
        };
        let position = self.next_page_field_position(&instruction, page_refs);
        if let Some(field) = self.complex_field.as_mut() {
            if FieldKind::from_instruction(&instruction) == FieldKind::Page {
                field.page_indexed = true;
            }
        }
        position
    }

    fn current_complex_ref_field_context(
        &mut self,
        ref_positions: &fields::RefPositionContext,
        note_refs: &fields::NoteRefContext,
    ) -> (
        Option<fields::RefFieldPosition>,
        Option<fields::NoteRefFieldPosition>,
    ) {
        let instruction = {
            let Some(field) = self.complex_field.as_ref() else {
                return (None, None);
            };
            if field.phase != ShapeFieldCursorPhase::Result
                || field.computed_result.is_some()
                || field.ref_indexed
            {
                return (None, None);
            }
            field.instruction.clone()
        };
        let context = self.next_ref_field_context(&instruction, ref_positions, note_refs);
        if let Some(field) = self.complex_field.as_mut() {
            if fields::is_ref_position_field_instruction(&instruction) {
                field.ref_indexed = true;
            }
        }
        context
    }

    fn current_complex_page_ref_field_context(
        &mut self,
        page_refs: &fields::PageRefContext,
    ) -> (Option<fields::PageRefPosition>, Option<usize>) {
        let instruction = {
            let Some(field) = self.complex_field.as_ref() else {
                return (None, None);
            };
            if field.phase != ShapeFieldCursorPhase::Result
                || field.computed_result.is_some()
                || field.page_ref_indexed
            {
                return (None, None);
            }
            field.instruction.clone()
        };
        let context = self.next_page_ref_field_context(&instruction, page_refs);
        if let Some(field) = self.complex_field.as_mut() {
            if FieldKind::from_instruction(&instruction) == FieldKind::PageRef {
                field.page_ref_indexed = true;
            }
        }
        context
    }

    fn current_complex_note_ref_field_position(
        &mut self,
        note_refs: &fields::NoteRefContext,
    ) -> Option<fields::NoteRefFieldPosition> {
        let instruction = {
            let field = self.complex_field.as_ref()?;
            if field.phase != ShapeFieldCursorPhase::Result
                || field.computed_result.is_some()
                || field.note_ref_indexed
            {
                return None;
            }
            field.instruction.clone()
        };
        let position = self.next_note_ref_field_position(&instruction, note_refs);
        if let Some(field) = self.complex_field.as_mut() {
            if FieldKind::from_instruction(&instruction) == FieldKind::NoteRef {
                field.note_ref_indexed = true;
            }
        }
        position
    }

    fn current_complex_section_field_position(
        &mut self,
        sections: &fields::SectionContext,
    ) -> Option<fields::SectionFieldPosition> {
        let instruction = {
            let field = self.complex_field.as_ref()?;
            if field.phase != ShapeFieldCursorPhase::Result
                || field.computed_result.is_some()
                || field.section_indexed
            {
                return None;
            }
            field.instruction.clone()
        };
        let position = self.next_section_field_position(&instruction, sections);
        if let Some(field) = self.complex_field.as_mut() {
            if fields::is_section_field_instruction(&instruction) {
                field.section_indexed = true;
            }
        }
        position
    }

    fn current_complex_table_formula_result(
        &mut self,
        table_formulas: &fields::TableFormulaContext,
    ) -> TableFormulaResult {
        let Some(field) = self
            .complex_field
            .as_ref()
            .filter(|field| field.phase == ShapeFieldCursorPhase::Result)
        else {
            return TableFormulaResult::NotTable;
        };
        if field.formula_refused {
            return TableFormulaResult::Refused;
        }
        if field.computed_result.is_some() || field.formula_indexed {
            return TableFormulaResult::NotTable;
        }
        let instruction = field.instruction.clone();
        let result = self.next_table_formula_result(&instruction, table_formulas);
        if let Some(field) = self.complex_field.as_mut() {
            if is_table_formula_field_instruction(&instruction) {
                field.formula_indexed = true;
                field.formula_refused = result == TableFormulaResult::Refused;
            }
        }
        result
    }

    fn set_complex_result(&mut self, text: String) {
        if let Some(field) = self.complex_field.as_mut() {
            if field.phase == ShapeFieldCursorPhase::Result {
                field.computed_result = Some(text);
            }
        }
    }

    fn append_complex_result_text(&mut self, text: &str) {
        if let Some(field) = self.complex_field.as_mut() {
            if field.phase == ShapeFieldCursorPhase::Result && field.computed_result.is_none() {
                field.result_text.push_str(text);
            }
        }
    }

    fn computed_complex_source_order_result(
        &mut self,
        sequence_headings: &fields::SequenceHeadingContext,
    ) -> Option<String> {
        let field = self.complex_field.as_ref()?;
        if field.phase != ShapeFieldCursorPhase::Result || field.computed_result.is_some() {
            return None;
        }
        let instruction = field.instruction.clone();
        self.computed_sequence_result(&instruction, sequence_headings)
            .or_else(|| self.computed_autonum_result(&instruction))
            .or_else(|| self.computed_listnum_result(&instruction))
    }

    fn computed_complex_legacy_form_result(
        &mut self,
        legacy_forms: &fields::LegacyFormContext,
        include_empty_text_form: bool,
    ) -> Option<String> {
        let (instruction, current_result) = {
            let field = self.complex_field.as_ref()?;
            if field.phase != ShapeFieldCursorPhase::Result
                || field.computed_result.is_some()
                || field.legacy_form_indexed
            {
                return None;
            }
            (field.instruction.clone(), field.result_text.clone())
        };
        let is_text_form = matches!(
            FieldKind::from_instruction(&instruction),
            FieldKind::FormField(kind) if kind == "FORMTEXT"
        );
        if is_text_form && (!include_empty_text_form || !current_result.is_empty()) {
            return None;
        }
        let index = self.next_legacy_form_index(&instruction)?;
        if let Some(field) = self.complex_field.as_mut() {
            field.legacy_form_indexed = true;
        }
        fields::computed_legacy_form_result(&instruction, &current_result, legacy_forms, index)
    }

    fn suppresses_complex_result(&self) -> bool {
        self.complex_field.as_ref().is_some_and(|field| {
            field.phase == ShapeFieldCursorPhase::Result && field.computed_result.is_some()
        })
    }

    fn next_legacy_form_index(&mut self, instruction: &str) -> Option<usize> {
        if !is_legacy_form_field_instruction(instruction) {
            return None;
        }
        let index = self.next_index;
        self.next_index += 1;
        Some(index)
    }

    fn next_legacy_form_position(&self) -> usize {
        self.next_index
    }

    fn next_style_ref_field_position(
        &mut self,
        instruction: &str,
        style_refs: &fields::StyleRefContext,
    ) -> Option<fields::StyleRefFieldPosition> {
        if !fields::is_style_ref_field_instruction(instruction) {
            return None;
        }
        let index = self.style_ref_index;
        self.style_ref_index += 1;
        style_refs.field_position(index)
    }

    fn next_ref_field_context(
        &mut self,
        instruction: &str,
        ref_positions: &fields::RefPositionContext,
        note_refs: &fields::NoteRefContext,
    ) -> (
        Option<fields::RefFieldPosition>,
        Option<fields::NoteRefFieldPosition>,
    ) {
        if !fields::is_ref_position_field_instruction(instruction) {
            return (None, None);
        }
        let index = self.ref_index;
        self.ref_index += 1;
        (
            ref_positions.field_position(index),
            note_refs.ref_field_position(index),
        )
    }

    fn next_page_field_position(
        &mut self,
        instruction: &str,
        page_refs: &fields::PageRefContext,
    ) -> Option<fields::PageRefPosition> {
        if FieldKind::from_instruction(instruction) != FieldKind::Page {
            return None;
        }
        let index = self.page_index;
        self.page_index += 1;
        page_refs.page_field_position(index)
    }

    fn next_page_ref_field_context(
        &mut self,
        instruction: &str,
        page_refs: &fields::PageRefContext,
    ) -> (Option<fields::PageRefPosition>, Option<usize>) {
        if FieldKind::from_instruction(instruction) != FieldKind::PageRef {
            return (None, None);
        }
        let index = self.page_ref_index;
        self.page_ref_index += 1;
        (
            page_refs.field_position(index),
            page_refs.field_order(index),
        )
    }

    fn next_note_ref_field_position(
        &mut self,
        instruction: &str,
        note_refs: &fields::NoteRefContext,
    ) -> Option<fields::NoteRefFieldPosition> {
        if FieldKind::from_instruction(instruction) != FieldKind::NoteRef {
            return None;
        }
        let index = self.note_ref_index;
        self.note_ref_index += 1;
        note_refs.field_position(index)
    }

    fn next_section_field_position(
        &mut self,
        instruction: &str,
        sections: &fields::SectionContext,
    ) -> Option<fields::SectionFieldPosition> {
        if !fields::is_section_field_instruction(instruction) {
            return None;
        }
        let index = self.section_index;
        self.section_index += 1;
        sections.field_position(index)
    }

    fn next_table_formula_result(
        &mut self,
        instruction: &str,
        table_formulas: &fields::TableFormulaContext,
    ) -> TableFormulaResult {
        if !is_table_formula_field_instruction(instruction) {
            return TableFormulaResult::NotTable;
        }
        let index = self.formula_index;
        self.formula_index += 1;
        table_formulas.result(index)
    }

    fn computed_sequence_result(
        &mut self,
        instruction: &str,
        sequence_headings: &fields::SequenceHeadingContext,
    ) -> Option<String> {
        if FieldKind::from_instruction(instruction) != FieldKind::Sequence {
            return None;
        }
        let index = self.sequence_index;
        self.sequence_index += 1;
        let heading_scope = sequence_headings.field_scope(index);
        fields::computed_sequence_result_with_heading_scope(
            instruction,
            &mut self.sequence_counters,
            heading_scope,
            &mut self.sequence_heading_scopes,
        )
    }

    fn computed_autonum_result(&mut self, instruction: &str) -> Option<String> {
        if !matches!(
            FieldKind::from_instruction(instruction),
            FieldKind::Numbering(kind)
                if kind == "AUTONUM"
                    || kind == "AUTONUMLGL"
                    || kind == "AUTONUMOUT"
                    || kind == "BIDIOUTLINE"
        ) {
            return None;
        }
        fields::computed_numbering_result(instruction, &mut self.autonum_counter)
    }

    fn computed_listnum_result(&mut self, instruction: &str) -> Option<String> {
        if !matches!(
            FieldKind::from_instruction(instruction),
            FieldKind::Numbering(kind) if kind == "LISTNUM"
        ) {
            return None;
        }
        fields::computed_listnum_result(instruction, &mut self.listnum_counter)
    }
}

fn is_legacy_form_field_instruction(instruction: &str) -> bool {
    matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::FormField(_)
    )
}

fn is_text_form_field_instruction(instruction: &str) -> bool {
    matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::FormField(kind) if kind == "FORMTEXT"
    )
}

fn is_table_formula_field_instruction(instruction: &str) -> bool {
    matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Dynamic(kind) if kind == "="
    )
}

fn should_skip_redundant_alternate_branch(
    stack: &mut [AlternateContentState],
    body_depth: usize,
    name: &[u8],
) -> bool {
    if !matches!(name, b"Choice" | b"Fallback") {
        return false;
    }
    let Some(state) = stack.last_mut() else {
        return false;
    };
    if state.branch_depth != body_depth {
        return false;
    }
    if state.took_branch {
        true
    } else {
        state.took_branch = true;
        false
    }
}

fn apply_floating_anchor_text_with_offsets(
    shapes: &mut [FloatingShape],
    shape_indices: &[FloatingShapeAnchorCandidate],
    raw: &str,
) {
    if shape_indices.is_empty() {
        return;
    }
    let text = text::finalize(raw);
    if text.is_empty() {
        return;
    }
    for index in shape_indices {
        if let Some(shape) = shapes.get_mut(index.shape_index) {
            shape.anchor_text = Some(text.clone());
            shape.anchor_char_offset = normalized_anchor_char_offset(raw, &index.raw_prefix);
        }
    }
}

fn normalized_anchor_char_offset(raw: &str, raw_prefix: &str) -> Option<usize> {
    let suffix = raw.get(raw_prefix.len()..)?;
    const MARKER: char = '\u{E000}';
    if raw.contains(MARKER) {
        return None;
    }
    let mut marked = String::with_capacity(raw.len() + MARKER.len_utf8());
    marked.push_str(raw_prefix);
    marked.push(MARKER);
    marked.push_str(suffix);
    let normalized = text::finalize(&marked);
    let marker_byte = normalized.find(MARKER)?;
    Some(normalized[..marker_byte].chars().count())
}

fn read_floating_shape(
    r: &mut Reader<&[u8]>,
    start: &BytesStart<'_>,
    index: usize,
    anchor_block_index: Option<usize>,
    cx: ShapeFieldContext<'_>,
    shape_field_cursor: &mut ShapeFieldCursor,
) -> FloatingShape {
    let mut shape = floating_shape_shell(index, start, anchor_block_index);
    let mut text_box_depth = 0usize;
    let mut shape_text = String::new();
    let mut field_bookmarks = HashMap::new();
    let mut outline_depth = 0usize;
    let mut solid_fill = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if text_box_depth > 0 {
                    match name {
                        b"t" => {
                            let text = read_text(r);
                            if !shape_field_cursor.append_simple_text_form_result_text(&text)
                                && !shape_field_cursor.suppresses_complex_result()
                            {
                                shape_field_cursor.append_complex_result_text(&text);
                                append_shape_text(&mut shape_text, &text);
                            }
                        }
                        b"fldSimple" => {
                            if shape_field_cursor.suppresses_complex_result() {
                                skip_subtree(r);
                            } else if shape_field_cursor.in_simple_text_form_field() {
                                text_box_depth += 1;
                            } else if append_shape_simple_field(
                                &mut shape_text,
                                &e,
                                cx,
                                &mut field_bookmarks,
                                shape_field_cursor,
                                Some(text_box_depth + 1),
                            ) {
                                skip_subtree(r);
                            } else {
                                text_box_depth += 1;
                            }
                        }
                        b"fldChar" => {
                            apply_shape_field_char(
                                &mut shape_text,
                                &e,
                                cx,
                                &mut field_bookmarks,
                                shape_field_cursor,
                            );
                            text_box_depth += 1;
                        }
                        b"instrText" => {
                            shape_field_cursor.append_instruction_text(&read_text(r));
                        }
                        b"sym" => {
                            if let Some(text) = shape_symbol_text(&e) {
                                if !shape_field_cursor.append_simple_text_form_result_text(&text)
                                    && !shape_field_cursor.suppresses_complex_result()
                                {
                                    shape_field_cursor.append_complex_result_text(&text);
                                    append_shape_text(&mut shape_text, &text);
                                }
                            }
                            skip_subtree(r);
                        }
                        b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" => {
                            if let Some(text) = shape_empty_text(&e, name) {
                                if shape_field_cursor.append_simple_text_form_result_text(&text) {
                                    skip_subtree(r);
                                    continue;
                                }
                            }
                            if !shape_field_cursor.suppresses_complex_result() {
                                append_shape_empty(&mut shape_text, &e, name);
                            }
                            skip_subtree(r);
                        }
                        _ => text_box_depth += 1,
                    }
                    continue;
                }
                enter_shape_color_context(name, &mut outline_depth, &mut solid_fill);
                match name {
                    b"positionH" => shape.horizontal_position = Some(read_shape_position(r, &e)),
                    b"positionV" => shape.vertical_position = Some(read_shape_position(r, &e)),
                    b"simplePos" => shape.simple_position = shape_point(&e),
                    b"extent" => shape.extent = shape_extent(&e),
                    b"effectExtent" => shape.effect_extent = shape_effect_extent(&e),
                    b"docPr" => apply_shape_doc_pr(&mut shape, &e),
                    b"prstGeom" => apply_shape_preset_geometry(&mut shape, &e),
                    b"srgbClr" => apply_shape_srgb_color(&mut shape, &e, solid_fill),
                    b"txbxContent" => text_box_depth = 1,
                    name if is_shape_wrapping_name(name) => {
                        shape.wrapping = Some(read_shape_wrapping(r, &e));
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if text_box_depth > 0 {
                    if name == b"fldChar" {
                        apply_shape_field_char(
                            &mut shape_text,
                            &e,
                            cx,
                            &mut field_bookmarks,
                            shape_field_cursor,
                        );
                    }
                    if let Some(text) = shape_empty_text(&e, name) {
                        if shape_field_cursor.append_simple_text_form_result_text(&text) {
                            continue;
                        }
                    }
                    if !shape_field_cursor.suppresses_complex_result()
                        && (name != b"fldSimple"
                            || !append_shape_simple_field(
                                &mut shape_text,
                                &e,
                                cx,
                                &mut field_bookmarks,
                                shape_field_cursor,
                                None,
                            ))
                    {
                        append_shape_empty(&mut shape_text, &e, name);
                    }
                    continue;
                }
                if name == b"srgbClr" {
                    apply_shape_srgb_color(&mut shape, &e, solid_fill);
                }
                match name {
                    b"positionH" => shape.horizontal_position = Some(empty_shape_position(&e)),
                    b"positionV" => shape.vertical_position = Some(empty_shape_position(&e)),
                    b"simplePos" => shape.simple_position = shape_point(&e),
                    b"extent" => shape.extent = shape_extent(&e),
                    b"effectExtent" => shape.effect_extent = shape_effect_extent(&e),
                    b"docPr" => apply_shape_doc_pr(&mut shape, &e),
                    b"prstGeom" => apply_shape_preset_geometry(&mut shape, &e),
                    name if is_shape_wrapping_name(name) => {
                        shape.wrapping = Some(shape_wrapping(&e));
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"anchor" => break,
            Ok(Event::End(e)) if text_box_depth > 0 => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if let Some(text) = shape_field_cursor.end_simple_text_form_field(
                    name,
                    text_box_depth,
                    cx.legacy_forms,
                ) {
                    if !text.is_empty() {
                        append_shape_text(&mut shape_text, &text);
                    }
                }
                if name == b"p" {
                    append_shape_paragraph_break(&mut shape_text);
                }
                text_box_depth = text_box_depth.saturating_sub(1);
            }
            Ok(Event::End(_)) => {
                leave_shape_color_context(&mut outline_depth, &mut solid_fill);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    shape.text = finalized_shape_text(shape_text);
    shape
}

fn floating_shape_shell(
    index: usize,
    start: &BytesStart<'_>,
    anchor_block_index: Option<usize>,
) -> FloatingShape {
    FloatingShape {
        id: format!("docx-floating-shape-{index}"),
        name: None,
        description: None,
        text: None,
        preset_geometry: None,
        fill_color: None,
        outline_color: None,
        simple_position_enabled: attr_bool(start, b"simplePos"),
        simple_position: None,
        effect_extent: None,
        anchor_block_index,
        anchor_text: None,
        anchor_char_offset: None,
        extent: None,
        horizontal_position: None,
        vertical_position: None,
        relative_height: attr_i64(start, b"relativeHeight"),
        behind_doc: attr_bool(start, b"behindDoc"),
        layout_in_cell: attr_bool(start, b"layoutInCell"),
        locked: attr_bool(start, b"locked"),
        allow_overlap: attr_bool(start, b"allowOverlap"),
        distance: ShapeDistance {
            top_emu: attr_i64(start, b"distT"),
            bottom_emu: attr_i64(start, b"distB"),
            left_emu: attr_i64(start, b"distL"),
            right_emu: attr_i64(start, b"distR"),
        },
        wrapping: None,
    }
}

fn is_body_block(name: &[u8]) -> bool {
    matches!(name, b"p" | b"tbl")
}

fn is_transparent_body_block_container(name: &[u8]) -> bool {
    matches!(
        name,
        b"sdt"
            | b"sdtContent"
            | b"customXml"
            | b"smartTag"
            | b"ins"
            | b"moveTo"
            | b"AlternateContent"
            | b"Choice"
            | b"Fallback"
    )
}

fn is_old_revision_content(name: &[u8]) -> bool {
    matches!(name, b"del" | b"moveFrom")
}

fn append_shape_text(out: &mut String, text: &str) {
    let previous_is_space = matches!(out.chars().last(), Some(' ' | '\n' | '\t'));
    let previous_is_joiner = out.ends_with('-') || out.ends_with('\u{00ad}');
    let next_is_space = matches!(text.chars().next(), Some(' ' | '\n' | '\t'));
    if !out.is_empty() && !previous_is_space && !previous_is_joiner && !next_is_space {
        out.push(' ');
    }
    out.push_str(text);
}

fn append_shape_symbol(out: &mut String, e: &BytesStart<'_>) {
    if let Some(text) = shape_symbol_text(e) {
        append_shape_text(out, &text);
    }
}

fn shape_symbol_text(e: &BytesStart<'_>) -> Option<String> {
    let ch = floating_run_symbol_char(e)?;
    let mut buf = [0; 4];
    Some(ch.encode_utf8(&mut buf).to_string())
}

fn shape_empty_text(e: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    match name {
        b"sym" => shape_symbol_text(e),
        b"tab" => Some("\t".to_string()),
        b"br" | b"cr" => Some("\n".to_string()),
        b"noBreakHyphen" => Some("-".to_string()),
        b"softHyphen" => Some("\u{00ad}".to_string()),
        _ => None,
    }
}

fn computed_shape_ref_result(
    instruction: &str,
    cx: ShapeFieldContext<'_>,
    field_bookmarks: &HashMap<String, String>,
    ref_position: Option<fields::RefFieldPosition>,
    note_ref_position: Option<fields::NoteRefFieldPosition>,
) -> Option<String> {
    let ctx = fields::RefResultContext {
        bookmarks: cx.document_bookmarks,
        ref_positions: cx.ref_positions,
        ref_numbers: cx.ref_numbers,
        note_refs: cx.note_refs,
        field_bookmarks,
    };
    fields::computed_ref_result(instruction, &ctx, ref_position.clone(), note_ref_position).or_else(
        || {
            fields::computed_direct_bookmark_ref_result(
                instruction,
                &ctx,
                ref_position,
                note_ref_position,
            )
        },
    )
}

fn computed_shape_context_field_result(
    instruction: &str,
    cx: ShapeFieldContext<'_>,
    field_bookmarks: &mut HashMap<String, String>,
    positions: ShapeFieldPositions,
) -> Option<String> {
    let properties = cx.properties;
    let document_bookmarks = cx.document_bookmarks;
    if update_field_bookmarks_from_instruction(instruction, field_bookmarks) {
        return Some(String::new());
    }
    fields::computed_formula_result_with_bookmark_context(
        instruction,
        document_bookmarks,
        field_bookmarks,
    )
    .or_else(|| fields::computed_page_result(instruction, positions.page_position))
    .or_else(|| {
        fields::computed_page_ref_result(
            instruction,
            cx.page_refs,
            positions.page_ref_position,
            positions.page_ref_order,
        )
    })
    .or_else(|| {
        fields::computed_note_ref_result(instruction, cx.note_refs, positions.note_ref_position)
    })
    .or_else(|| fields::computed_section_result(instruction, positions.section_position))
    .or_else(|| {
        fields::computed_if_compare_result_with_bookmark_context(
            instruction,
            document_bookmarks,
            field_bookmarks,
        )
    })
    .or_else(|| {
        fields::computed_merge_control_result_with_bookmark_context(
            instruction,
            document_bookmarks,
            field_bookmarks,
        )
    })
    .or_else(|| {
        computed_shape_ref_result(
            instruction,
            cx,
            field_bookmarks,
            positions.ref_position,
            positions.ref_note_position,
        )
    })
    .or_else(|| fields::computed_dynamic_result_with_bookmarks(instruction, field_bookmarks))
    .or_else(|| fields::computed_toc_entry_result(instruction))
    .or_else(|| {
        fields::computed_document_info_result(
            instruction,
            properties.core,
            properties.custom,
            properties.variables,
            properties.extended,
            properties.file_size_bytes,
        )
    })
    .or_else(|| fields::computed_revision_number_result(instruction, properties.core))
    .or_else(|| {
        fields::computed_style_ref_result(instruction, cx.style_refs, positions.style_ref_position)
    })
    .or_else(|| fields::computed_display_result(instruction))
    .or_else(|| fields::computed_action_result(instruction))
    .or_else(|| fields::computed_reference_index_result(instruction))
    .or_else(|| fields::computed_toc_result(instruction, cx.toc_entries, cx.bookmark_names))
}

fn apply_shape_field_char(
    out: &mut String,
    e: &BytesStart<'_>,
    cx: ShapeFieldContext<'_>,
    field_bookmarks: &mut HashMap<String, String>,
    shape_field_cursor: &mut ShapeFieldCursor,
) {
    if field_char_type(e).as_deref() == Some("end") {
        let computed =
            shape_field_cursor.computed_complex_legacy_form_result(cx.legacy_forms, true);
        if let Some(text) = computed {
            shape_field_cursor.set_complex_result(text);
        }
    }
    let completed = shape_field_cursor.apply_field_char(e, cx);
    let computed = shape_field_cursor
        .current_complex_instruction()
        .map(str::to_string)
        .and_then(|instruction| {
            let page_position =
                shape_field_cursor.current_complex_page_field_position(cx.page_refs);
            let (ref_position, ref_note_position) = shape_field_cursor
                .current_complex_ref_field_context(cx.ref_positions, cx.note_refs);
            let (page_ref_position, page_ref_order) =
                shape_field_cursor.current_complex_page_ref_field_context(cx.page_refs);
            let note_ref_position =
                shape_field_cursor.current_complex_note_ref_field_position(cx.note_refs);
            let section_position =
                shape_field_cursor.current_complex_section_field_position(cx.sections);
            let style_ref_position =
                shape_field_cursor.current_complex_style_ref_position(cx.style_refs);
            shape_field_cursor
                .current_complex_table_formula_result(cx.table_formulas)
                .or_else(|| {
                    computed_shape_context_field_result(
                        &instruction,
                        cx,
                        field_bookmarks,
                        ShapeFieldPositions {
                            ref_position,
                            page_position,
                            page_ref_position,
                            page_ref_order,
                            note_ref_position,
                            ref_note_position,
                            section_position,
                            style_ref_position,
                        },
                    )
                })
        })
        .or_else(|| shape_field_cursor.computed_complex_source_order_result(cx.sequence_headings))
        .or_else(|| shape_field_cursor.computed_complex_legacy_form_result(cx.legacy_forms, false));
    if let Some(text) = computed {
        shape_field_cursor.set_complex_result(text);
    }
    if let Some(text) = completed {
        if !text.is_empty() {
            append_shape_text(out, &text);
        }
    }
}

fn append_shape_simple_field(
    out: &mut String,
    e: &BytesStart<'_>,
    cx: ShapeFieldContext<'_>,
    field_bookmarks: &mut HashMap<String, String>,
    shape_field_cursor: &mut ShapeFieldCursor,
    simple_text_form_depth: Option<usize>,
) -> bool {
    let Some(instruction) = attr_local(e, b"instr") else {
        return false;
    };
    if update_field_bookmarks_from_instruction(&instruction, field_bookmarks) {
        return true;
    }
    if let Some(depth) = simple_text_form_depth {
        if shape_field_cursor.start_simple_text_form_field(&instruction, depth) {
            return false;
        }
    }
    let page_position = shape_field_cursor.next_page_field_position(&instruction, cx.page_refs);
    let (ref_position, ref_note_position) =
        shape_field_cursor.next_ref_field_context(&instruction, cx.ref_positions, cx.note_refs);
    let (page_ref_position, page_ref_order) =
        shape_field_cursor.next_page_ref_field_context(&instruction, cx.page_refs);
    let note_ref_position =
        shape_field_cursor.next_note_ref_field_position(&instruction, cx.note_refs);
    let section_position =
        shape_field_cursor.next_section_field_position(&instruction, cx.sections);
    let style_ref_position =
        shape_field_cursor.next_style_ref_field_position(&instruction, cx.style_refs);
    let text = shape_field_cursor
        .next_table_formula_result(&instruction, cx.table_formulas)
        .or_else(|| {
            computed_shape_context_field_result(
                &instruction,
                cx,
                field_bookmarks,
                ShapeFieldPositions {
                    ref_position,
                    page_position,
                    page_ref_position,
                    page_ref_order,
                    note_ref_position,
                    ref_note_position,
                    section_position,
                    style_ref_position,
                },
            )
        })
        .or_else(|| shape_field_cursor.computed_sequence_result(&instruction, cx.sequence_headings))
        .or_else(|| shape_field_cursor.computed_autonum_result(&instruction))
        .or_else(|| shape_field_cursor.computed_listnum_result(&instruction))
        .or_else(|| {
            let index = shape_field_cursor.next_legacy_form_index(&instruction)?;
            fields::computed_legacy_form_result(&instruction, "", cx.legacy_forms, index)
        });
    let Some(text) = text else {
        return false;
    };
    if !text.is_empty() {
        append_shape_text(out, &text);
    }
    true
}

fn append_shape_empty(out: &mut String, e: &BytesStart<'_>, name: &[u8]) {
    match name {
        b"sym" => append_shape_symbol(out, e),
        b"tab" => out.push('\t'),
        b"br" | b"cr" => out.push('\n'),
        b"noBreakHyphen" => out.push('-'),
        b"softHyphen" => out.push('\u{00ad}'),
        _ => {}
    }
}

fn append_shape_paragraph_break(out: &mut String) {
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

fn finalized_shape_text(text: String) -> Option<String> {
    let text = text.trim_matches('\n').to_string();
    (!text.trim().is_empty()).then_some(text)
}

fn floating_run_symbol_char(e: &BytesStart<'_>) -> Option<char> {
    let value = attr_local_trimmed(e, b"char")?;
    let font = attr_local_trimmed(e, b"font");
    fields::computed_run_symbol_char(font.as_deref(), &value)
}

fn empty_shape_position(start: &BytesStart<'_>) -> ShapePosition {
    ShapePosition {
        relative_from: attr_local_trimmed(start, b"relativeFrom"),
        offset_emu: None,
        align: None,
    }
}

fn read_shape_position(r: &mut Reader<&[u8]>, start: &BytesStart<'_>) -> ShapePosition {
    let mut position = empty_shape_position(start);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"posOffset" => {
                position.offset_emu = read_i64_text(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"align" => {
                position.align = Some(read_text(r));
            }
            Ok(Event::End(e))
                if matches!(local(e.name().as_ref()), b"positionH" | b"positionV") =>
            {
                break;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    position
}

fn shape_extent(e: &BytesStart<'_>) -> Option<ShapeExtent> {
    Some(ShapeExtent {
        cx_emu: attr_i64(e, b"cx")?,
        cy_emu: attr_i64(e, b"cy")?,
    })
}

fn shape_point(e: &BytesStart<'_>) -> Option<ShapePoint> {
    Some(ShapePoint {
        x_emu: attr_i64(e, b"x")?,
        y_emu: attr_i64(e, b"y")?,
    })
}

fn shape_effect_extent(e: &BytesStart<'_>) -> Option<ShapeEffectExtent> {
    Some(ShapeEffectExtent {
        left_emu: attr_i64(e, b"l")?,
        top_emu: attr_i64(e, b"t")?,
        right_emu: attr_i64(e, b"r")?,
        bottom_emu: attr_i64(e, b"b")?,
    })
}

fn is_shape_wrapping_name(name: &[u8]) -> bool {
    matches!(
        name,
        b"wrapNone" | b"wrapSquare" | b"wrapTight" | b"wrapThrough" | b"wrapTopAndBottom"
    )
}

fn shape_wrapping(e: &BytesStart<'_>) -> ShapeWrapping {
    let kind = match local(e.name().as_ref()) {
        b"wrapNone" => "none",
        b"wrapSquare" => "square",
        b"wrapTight" => "tight",
        b"wrapThrough" => "through",
        b"wrapTopAndBottom" => "topAndBottom",
        _ => "unknown",
    };
    ShapeWrapping {
        kind: kind.to_string(),
        text: attr_local_trimmed(e, b"wrapText"),
        distance: ShapeDistance {
            top_emu: attr_i64(e, b"distT"),
            bottom_emu: attr_i64(e, b"distB"),
            left_emu: attr_i64(e, b"distL"),
            right_emu: attr_i64(e, b"distR"),
        },
        polygon: Vec::new(),
    }
}

fn read_shape_wrapping(r: &mut Reader<&[u8]>, start: &BytesStart<'_>) -> ShapeWrapping {
    let mut wrapping = shape_wrapping(start);
    let qname = start.name();
    let wrap_name = local(qname.as_ref()).to_vec();
    loop {
        match r.read_event() {
            Ok(Event::Empty(e)) if is_wrap_polygon_point(local(e.name().as_ref())) => {
                if let Some(point) = shape_point(&e) {
                    wrapping.polygon.push(point);
                }
            }
            Ok(Event::Start(e)) if is_wrap_polygon_point(local(e.name().as_ref())) => {
                if let Some(point) = shape_point(&e) {
                    wrapping.polygon.push(point);
                }
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"wrapPolygon" => {}
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == wrap_name.as_slice() => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    wrapping
}

fn is_wrap_polygon_point(name: &[u8]) -> bool {
    matches!(name, b"start" | b"lineTo")
}

fn apply_shape_doc_pr(shape: &mut FloatingShape, e: &BytesStart<'_>) {
    if let Some(id) = attr_local_trimmed(e, b"id") {
        shape.id = id;
    }
    shape.name = attr_local_trimmed(e, b"name");
    shape.description = attr_local_trimmed(e, b"descr");
}

fn apply_shape_preset_geometry(shape: &mut FloatingShape, e: &BytesStart<'_>) {
    if shape.preset_geometry.is_none() {
        shape.preset_geometry = attr_local_trimmed(e, b"prst");
    }
}

#[derive(Debug, Clone, Copy)]
enum ShapeColorTarget {
    Fill,
    Outline,
}

fn enter_shape_color_context(
    name: &[u8],
    outline_depth: &mut usize,
    solid_fill: &mut Option<(usize, ShapeColorTarget)>,
) {
    if *outline_depth > 0 || name == b"ln" {
        *outline_depth += 1;
    }
    if name == b"solidFill" {
        let target = if *outline_depth > 0 {
            ShapeColorTarget::Outline
        } else {
            ShapeColorTarget::Fill
        };
        *solid_fill = Some((1, target));
    } else if let Some((depth, _)) = solid_fill.as_mut() {
        *depth += 1;
    }
}

fn leave_shape_color_context(
    outline_depth: &mut usize,
    solid_fill: &mut Option<(usize, ShapeColorTarget)>,
) {
    if let Some((depth, _)) = solid_fill.as_mut() {
        *depth = depth.saturating_sub(1);
        if *depth == 0 {
            *solid_fill = None;
        }
    }
    *outline_depth = outline_depth.saturating_sub(1);
}

fn apply_shape_srgb_color(
    shape: &mut FloatingShape,
    e: &BytesStart<'_>,
    solid_fill: Option<(usize, ShapeColorTarget)>,
) {
    let Some((_, target)) = solid_fill else {
        return;
    };
    let Some(color) = attr_local(e, b"val").and_then(|value| parse_rgb_hex_color(&value)) else {
        return;
    };
    match target {
        ShapeColorTarget::Fill if shape.fill_color.is_none() => shape.fill_color = Some(color),
        ShapeColorTarget::Outline if shape.outline_color.is_none() => {
            shape.outline_color = Some(color);
        }
        _ => {}
    }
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

/// Part data source for `.docx` reading: zero-copy borrows from the already-loaded
/// OPC [`crate::opc::Package`] on top-level opens, or streaming reads from a raw
/// [`zip::ZipArchive`] on nested `<w:altChunk>` `.docx` opens.
pub(super) enum DocxSource<'a> {
    Package(&'a crate::opc::Package),
    Zip(zip::ZipArchive<std::io::Cursor<&'a [u8]>>),
}

impl<'a> DocxSource<'a> {
    pub(super) fn has_entry_ci(&self, name: &str) -> bool {
        match self {
            Self::Package(pkg) => pkg.has_entry_ci(name),
            Self::Zip(zip) => entry_index_ci(zip, name).is_some(),
        }
    }

    fn has_entry_or_error_ci(&self, name: &str) -> bool {
        match self {
            Self::Package(pkg) => pkg.has_entry_or_error_ci(name),
            Self::Zip(zip) => entry_index_ci(zip, name).is_some(),
        }
    }

    fn canonical_name_ci(&self, name: &str) -> Option<String> {
        match self {
            Self::Package(pkg) => pkg.canonical_part_name(name),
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
            Self::Package(pkg) => {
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
            Self::Package(pkg) => {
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
            Self::Package(pkg) => {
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

    pub(super) fn part_bytes_ci(
        &mut self,
        name: &str,
        budget: &mut DecompressionBudget,
    ) -> Option<std::borrow::Cow<'a, [u8]>> {
        match self {
            Self::Package(pkg) => {
                let before = pkg.decompressed_bytes();
                let loaded = pkg.load_part_ci(name);
                charge_pkg_delta(pkg, before, budget);
                match loaded {
                    crate::opc::PartLoad::Bytes(b) => Some(std::borrow::Cow::Borrowed(b)),
                    crate::opc::PartLoad::LimitError(_) => {
                        budget.charge(u64::MAX);
                        None
                    }
                    crate::opc::PartLoad::Missing | crate::opc::PartLoad::ReadError(_) => None,
                }
            }
            Self::Zip(zip) => {
                part_bytes_with_budget(zip, name, budget).map(std::borrow::Cow::Owned)
            }
        }
    }

    pub(super) fn part_header_bytes_ci(
        &mut self,
        name: &str,
        max_len: u64,
        budget: &mut DecompressionBudget,
    ) -> Option<std::borrow::Cow<'a, [u8]>> {
        match self {
            Self::Package(pkg) => {
                let before = pkg.decompressed_bytes();
                let loaded = pkg.load_part_ci(name);
                charge_pkg_delta(pkg, before, budget);
                let bytes = match loaded {
                    crate::opc::PartLoad::Bytes(b) => b,
                    crate::opc::PartLoad::LimitError(_) => {
                        budget.charge(u64::MAX);
                        return None;
                    }
                    crate::opc::PartLoad::Missing | crate::opc::PartLoad::ReadError(_) => {
                        return None;
                    }
                };
                let cap = usize::try_from(max_len).unwrap_or(bytes.len());
                Some(std::borrow::Cow::Borrowed(&bytes[..bytes.len().min(cap)]))
            }
            Self::Zip(zip) => {
                let file = zip.by_index(entry_index_ci(zip, name)?).ok()?;
                let cap = max_len.min(budget.remaining().saturating_add(1));
                let mut start = Vec::with_capacity(crate::opc::safe_zip_capacity_hint(
                    file.size(),
                    file.compressed_size(),
                    cap,
                ));
                let read_res = file.take(cap).read_to_end(&mut start);
                if !budget.charge(start.len() as u64) {
                    return None;
                }
                read_res.ok()?;
                Some(std::borrow::Cow::Owned(start))
            }
        }
    }

    pub(super) fn part_bytes_exact_ci(
        &mut self,
        name: &str,
        budget: &mut DecompressionBudget,
    ) -> Result<Option<std::borrow::Cow<'a, [u8]>>> {
        match self {
            Self::Package(pkg) => {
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
            Self::Package(pkg) => {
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
    budget: &mut DecompressionBudget,
    max_xml_general_refs: usize,
) -> Result<String> {
    if let Some(root_rels_xml) = source.part_str_ci("_rels/.rels", budget, max_xml_general_refs)? {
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
struct ContentParts<'a> {
    checked: HashSet<String>,
    warnings: Vec<ContentWarning>,
    decomp: &'a mut DecompressionBudget,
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

    /// The one required part: without it there is no document to return.
    fn main<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
    ) -> Result<(std::borrow::Cow<'s, str>, WmlPreflight)> {
        if !source.has_entry_or_error_ci(name) {
            return Err(Error::Docx(format!("missing {name}")));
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
        if self.checked.insert(name.to_string()) {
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
                if depth == 0 || (depth == 1 && local(end.name().as_ref()) == b"body") {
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
                let closed = local(name) == b"body" || root.as_deref() == Some(name);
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

fn error_offset(reader: &Reader<&[u8]>) -> usize {
    usize::try_from(reader.error_position()).unwrap_or(usize::MAX)
}

/// Read a ZIP entry to raw bytes (for media), bounded by `budget`.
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
    let mut raw = String::new();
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
        if note.text.is_empty()
            || note_by_key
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
/// inherits or re-references the part printed immediately before it shows the
/// same stored content again, so that part is not repeated. Distinct parts are
/// kept even when their text is equal.
fn running_surfaces_text(running: &ModelRunningSurfaces) -> String {
    let mut out = String::new();
    let mut previous: &[String] = &[];
    let blocks = running.blocks.iter().flatten();
    for (blocks, parts) in blocks.zip(running.parts.iter().flatten()) {
        if !parts.is_empty() && parts.as_slice() == previous {
            continue;
        }
        let start = out.len();
        flatten(blocks, &mut out);
        if !out[start..].trim().is_empty() {
            previous = parts;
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
mod tests {
    use super::{
        custom_xml_item_id, normalize_part, open, open_with_limits, parse_compatibility_mode,
        parse_default_tab_stop_pt, parse_document_id, parse_rels, toggle_on,
        COMPATIBILITY_MODE_URI, MAX_REL_RECORDS,
    };
    use super::{running_surface_distances_by_model_section, SectionHeaderFooter};
    use crate::model::{Block, RunningSurfaceDistanceHints, SectionSetup};
    use crate::DocumentLimits;

    #[test]
    fn part_lookup_matches_decoded_cp437_entry_names() {
        use std::io::Write;

        // zip 9 matches `by_name` on raw name bytes. A non-UTF-8 name decodes as
        // CP437, which is how `opc::Package::from_zip` keys the part, so the reader
        // must find the entry by that decoded name too.
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zw.start_file(
            "word/media/cafX.png",
            zip::write::SimpleFileOptions::default(),
        )
        .unwrap();
        zw.write_all(b"png").unwrap();
        let mut bytes = zw.finish().unwrap().into_inner();
        // Swap the placeholder for raw CP437 0x82 (U+00E9) in both headers; the name
        // stays without the UTF-8 flag because the original was ASCII.
        let needle = b"cafX.png";
        let positions: Vec<usize> = bytes
            .windows(needle.len())
            .enumerate()
            .filter(|(_, window)| *window == needle)
            .map(|(at, _)| at)
            .collect();
        assert_eq!(positions.len(), 2, "local and central header names");
        for at in positions {
            bytes[at + 3] = 0x82;
        }

        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
        assert_eq!(
            zip.name_for_index(0).unwrap().unwrap(),
            "word/media/caf\u{e9}.png"
        );
        assert_eq!(
            super::part_bytes(&mut zip, "word/media/caf\u{e9}.png").as_deref(),
            Some(&b"png"[..])
        );
        assert_eq!(super::part_bytes(&mut zip, "word/media/cafe.png"), None);
        assert_eq!(
            super::part_bytes(&mut zip, "word/media/caf\u{e8}.png"),
            None
        );
    }

    #[cfg(feature = "render")]
    #[test]
    fn render_note_views_require_resolvable_part_ids() {
        use std::io::Write;

        let note = r#"<w:footnote w:id="9"><w:p><w:r><w:footnoteRef/><w:t>Note</w:t></w:r></w:p></w:footnote>"#;
        for (reference, notes, needed) in [
            ("", note.to_string(), false),
            (r#"<w:footnoteReference w:id="9"/>"#, String::new(), false),
            (r#"<w:footnoteReference w:id="9"/>"#, note.repeat(2), false),
            (r#"<w:footnoteReference w:id="9"/>"#, note.to_string(), true),
        ] {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            for (name, xml) in [
                ("word/document.xml", format!("<w:document><w:body><w:p><w:r><w:t>Body</w:t>{reference}</w:r></w:p></w:body></w:document>")),
                ("word/footnotes.xml", format!("<w:footnotes>{notes}</w:footnotes>")),
            ] {
                zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(xml.as_bytes()).unwrap();
            }
            let bytes = zip.finish().unwrap().into_inner();
            let document = super::open(&bytes).unwrap();
            assert_eq!(document.render_body.is_some(), needed);
            assert_eq!(document.render_notes.is_some(), needed);
        }
    }

    #[test]
    fn toggle_on_accepts_case_insensitive_off_values() {
        assert!(!toggle_on(Some("FALSE".to_string())));
        assert!(!toggle_on(Some(" Off ".to_string())));
        assert!(!toggle_on(Some("0".to_string())));
        assert!(toggle_on(None));
        assert!(toggle_on(Some("true".to_string())));
    }

    /// The lenient reader path bounds how many relationships it collects
    /// from one part, so a size-capped but record-stuffed `.rels` can't amplify memory.
    #[test]
    fn reader_rels_parse_is_bounded() {
        let mut s = String::from(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        );
        for i in 0..(MAX_REL_RECORDS + 1000) {
            s.push_str(&format!(r#"<Relationship Id="r{i}" Target="t{i}"/>"#));
        }
        s.push_str("</Relationships>");
        assert!(
            parse_rels(&s).len() <= MAX_REL_RECORDS,
            "reader rels not bounded"
        );
    }

    #[test]
    fn reader_rels_trims_ooxml_values() {
        let rels = parse_rels(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
                <Relationship Id=" rLink " Target=" https://example.com/ " TargetMode=" External "/>
            </Relationships>"#,
        );
        assert_eq!(
            rels.get("rLink")
                .map(|(target, external)| (target.as_str(), *external)),
            Some(("https://example.com/", true))
        );
    }

    #[test]
    fn parse_document_id_trims_ooxml_value() {
        let xml = r#"<w:settings xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml">
            <w14:docId w14:val=" 6ECD4467 "/>
        </w:settings>"#;
        assert_eq!(parse_document_id(xml).as_deref(), Some("6ECD4467"));

        let alternate_prefix =
            r#"<settings><m:docId xmlns:m="urn:any" m:val=" 6ECD4467 "/></settings>"#;
        assert_eq!(
            parse_document_id(alternate_prefix).as_deref(),
            Some("6ECD4467")
        );
    }

    #[test]
    fn parse_compatibility_mode_defaults_to_word_2007() {
        let settings =
            |inner: &str| format!("<w:settings><w:compat>{inner}</w:compat></w:settings>");
        let with_uri = |uri: &str, value: &str| {
            format!(r#"<w:compatSetting w:name="compatibilityMode"{uri} w:val="{value}"/>"#)
        };
        let word = format!(r#" w:uri="{COMPATIBILITY_MODE_URI}""#);
        let mode = |value: &str| with_uri(&word, value);
        let other = r#"<w:compatSetting w:name="enableOpenTypeFeatures" w:val="1"/>"#;
        assert_eq!(
            parse_compatibility_mode(&settings(&format!("{other}{}", mode("15")))),
            15
        );
        assert_eq!(parse_compatibility_mode(&settings(&mode("14"))), 14);
        for missing in [
            settings(""),
            settings(other),
            settings(&mode("x")),
            settings(&mode(" 15 ")),
        ] {
            assert_eq!(parse_compatibility_mode(&missing), 12);
        }
        // Word ignores the setting without its own URI.
        for uri in ["", r#" w:uri="urn:other""#] {
            let foreign = with_uri(uri, "15");
            assert_eq!(parse_compatibility_mode(&settings(&foreign)), 12, "{uri}");
            let both = foreign + &mode("14");
            assert_eq!(parse_compatibility_mode(&settings(&both)), 14, "{uri}");
        }
    }

    #[test]
    fn parse_default_tab_stop_pt_reads_positive_twips() {
        let xml = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:defaultTabStop w:val=" 1440 "/></w:settings>"#;
        assert_eq!(parse_default_tab_stop_pt(xml), Some(72.0));
        assert_eq!(
            parse_default_tab_stop_pt(
                r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:defaultTabStop w:val="0"/></w:settings>"#
            ),
            None
        );
    }

    #[test]
    fn running_surface_distances_align_break_sections_and_final_section() {
        let blocks = vec![
            Block::SectionBreak(SectionSetup::default()),
            Block::SectionBreak(SectionSetup::default()),
        ];
        let distances = |header_pt, footer_pt| SectionHeaderFooter {
            distances: RunningSurfaceDistanceHints {
                header_pt: Some(header_pt),
                footer_pt: Some(footer_pt),
            },
            ..SectionHeaderFooter::default()
        };
        let sections = vec![
            distances(10.0, 11.0),
            distances(20.0, 21.0),
            distances(30.0, 31.0),
        ];

        assert_eq!(
            running_surface_distances_by_model_section(&blocks, &sections),
            vec![
                RunningSurfaceDistanceHints {
                    header_pt: Some(10.0),
                    footer_pt: Some(11.0),
                },
                RunningSurfaceDistanceHints {
                    header_pt: Some(20.0),
                    footer_pt: Some(21.0),
                },
                RunningSurfaceDistanceHints {
                    header_pt: Some(30.0),
                    footer_pt: Some(31.0),
                },
            ]
        );
    }

    #[test]
    fn custom_xml_item_id_trims_ooxml_value() {
        let xml = r#"<ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID=" {11111111-2222-3333-4444-555555555555} ">
            <ds:schemaRefs/>
        </ds:datastoreItem>"#;
        assert_eq!(
            custom_xml_item_id(xml).as_deref(),
            Some("{11111111-2222-3333-4444-555555555555}")
        );

        let blank = r#"<ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID=" "/>"#;
        assert_eq!(custom_xml_item_id(blank), None);
    }

    /// Relationship targets resolve relative to `word/` with `.`/`..`/
    /// leading-`/` normalized per OPC URI rules (the reader was missing dot-segment ones).
    #[test]
    fn normalize_part_resolves_dot_segments() {
        assert_eq!(normalize_part("media/image1.png"), "word/media/image1.png");
        assert_eq!(
            normalize_part("/word/media/image1.png"),
            "word/media/image1.png"
        );
        assert_eq!(
            normalize_part("./media/image1.png"),
            "word/media/image1.png"
        );
        assert_eq!(
            normalize_part("../customXml/item1.xml"),
            "customXml/item1.xml"
        );
        assert_eq!(normalize_part("header1.xml"), "word/header1.xml");
    }

    fn minimal_docx_with_document_xml(document_xml: &str) -> Vec<u8> {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored);
            zw.start_file("[Content_Types].xml", options).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#,
            )
            .unwrap();
            zw.start_file("_rels/.rels", options).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
            )
            .unwrap();
            zw.start_file("word/document.xml", options).unwrap();
            zw.write_all(document_xml.as_bytes()).unwrap();
            zw.start_file("word/styles.xml", options).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
  </w:style>
</w:styles>"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn open_resolves_fields_with_deleted_and_fallback_markup_and_enforces_text_budget() {
        // Case 1: Deleted instrText inside active REF and STYLEREF fields.
        let del_instr_doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>SecretHeading</w:t></w:r></w:p>
    <w:p>
      <w:bookmarkStart w:id="1" w:name="BmSecret"/>
      <w:r><w:t>SecretBookmarkValue</w:t></w:r>
      <w:bookmarkEnd w:id="1"/>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:del w:id="2"><w:r><w:instrText>TITLE </w:instrText></w:r></w:del>
      <w:r><w:instrText>REF BmSecret</w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>stale_ref</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:del w:id="3"><w:r><w:instrText>HYPERLINK </w:instrText></w:r></w:del>
      <w:r><w:instrText>STYLEREF "Heading 1"</w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>stale_styleref</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
  </w:body>
</w:document>"#;
        let state = open(&minimal_docx_with_document_xml(del_instr_doc)).unwrap();
        assert_eq!(
            state.text,
            "SecretHeading\nSecretBookmarkValue\nSecretBookmarkValue\nSecretHeading"
        );
        assert_eq!(
            state.fields[0].computed_result.as_deref(),
            Some("SecretBookmarkValue")
        );
        assert_eq!(
            state.fields[1].computed_result.as_deref(),
            Some("SecretHeading")
        );

        // Case 2: Unselected mc:Fallback instrText inside an active REF field.
        let fallback_instr_doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
  <w:body>
    <w:p>
      <w:bookmarkStart w:id="1" w:name="BmAlt"/>
      <w:r><w:t>AltBookmarkValue</w:t></w:r>
      <w:bookmarkEnd w:id="1"/>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <mc:AlternateContent>
        <mc:Choice Requires="w14"/>
        <mc:Fallback><w:r><w:instrText>TITLE </w:instrText></w:r></mc:Fallback>
      </mc:AlternateContent>
      <w:r><w:instrText>REF BmAlt</w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>stale_alt</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
  </w:body>
</w:document>"#;
        let state = open(&minimal_docx_with_document_xml(fallback_instr_doc)).unwrap();
        assert_eq!(
            state.fields[0].computed_result.as_deref(),
            Some("AltBookmarkValue")
        );

        // Case 3: Deleted fldChar separate inside an active REF field.
        let del_sep_doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:bookmarkStart w:id="1" w:name="BmSep"/>
      <w:r><w:t>SepBookmarkValue</w:t></w:r>
      <w:bookmarkEnd w:id="1"/>
    </w:p>
    <w:p>
      <w:r><w:fldChar w:fldCharType="begin"/></w:r>
      <w:del w:id="2"><w:r><w:instrText>TITLE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r></w:del>
      <w:r><w:instrText>REF BmSep</w:instrText></w:r>
      <w:r><w:fldChar w:fldCharType="separate"/></w:r>
      <w:r><w:t>stale_sep</w:t></w:r>
      <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p>
  </w:body>
</w:document>"#;
        let state = open(&minimal_docx_with_document_xml(del_sep_doc)).unwrap();
        assert_eq!(state.text, "SepBookmarkValue\nSepBookmarkValue");
        assert_eq!(
            state.fields[0].computed_result.as_deref(),
            Some("SepBookmarkValue")
        );

        // Case 4: Standalone REF field inside `<w:del>` still resolves in revisions.
        let del_standalone_doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:bookmarkStart w:id="1" w:name="BmRev"/>
      <w:r><w:t>RevBookmarkValue</w:t></w:r>
      <w:bookmarkEnd w:id="1"/>
    </w:p>
    <w:p>
      <w:del w:id="2">
        <w:r><w:fldChar w:fldCharType="begin"/></w:r>
        <w:r><w:instrText>REF BmRev</w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="separate"/></w:r>
        <w:r><w:t>stale_rev</w:t></w:r>
        <w:r><w:fldChar w:fldCharType="end"/></w:r>
      </w:del>
    </w:p>
  </w:body>
</w:document>"#;
        let state = open(&minimal_docx_with_document_xml(del_standalone_doc)).unwrap();
        assert_eq!(state.revisions.len(), 1);
        assert_eq!(state.revisions[0].text, "RevBookmarkValue");

        // Case 5: max_text_bytes REF expansion budget remains enforced when `<w:del>`
        // contains an earlier instrText inside the field.
        let payload = "X".repeat(80);
        let mut budget_doc = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
  <w:p><w:bookmarkStart w:id="1" w:name="HugeBm"/><w:r><w:t>{payload}</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#
        );
        for _ in 0..10 {
            budget_doc.push_str(
                r#"<w:p>
  <w:r><w:fldChar w:fldCharType="begin"/></w:r>
  <w:del w:id="2"><w:r><w:instrText>TITLE </w:instrText></w:r></w:del>
  <w:r><w:instrText>REF HugeBm</w:instrText></w:r>
  <w:r><w:fldChar w:fldCharType="separate"/></w:r>
  <w:r><w:t>a</w:t></w:r>
  <w:r><w:fldChar w:fldCharType="end"/></w:r>
</w:p>"#,
            );
        }
        budget_doc.push_str("</w:body></w:document>");
        let limits = DocumentLimits::for_default_open().with_max_text_bytes(200);
        let err = open_with_limits(&minimal_docx_with_document_xml(&budget_doc), &limits)
            .expect_err("REF expansion budget must reject oversized expansion");
        assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    }

    #[test]
    fn open_ignores_deleted_alternate_content_sect_pr_page_size() {
        let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
  <w:body>
    <w:del w:id="1">
      <mc:AlternateContent>
        <mc:Choice Requires="w14"><w:p><w:pPr><w:sectPr><w:pgSz w:w="10000" w:h="10000"/></w:sectPr></w:pPr></w:p></mc:Choice>
        <mc:Fallback><w:p><w:pPr><w:sectPr><w:pgSz w:w="20000" w:h="20000"/></w:sectPr></w:pPr></w:p></mc:Fallback>
      </mc:AlternateContent>
    </w:del>
    <w:p><w:r><w:t>Body</w:t></w:r></w:p>
  </w:body>
</w:document>"#;
        let state = open(&minimal_docx_with_document_xml(doc_xml)).unwrap();
        assert_eq!(state.model.setup.page, crate::model::PageSetup::default());
    }

    #[test]
    fn duplicate_xml_attributes_follow_first_wins_consistently() {
        use super::local;
        use quick_xml::events::Event;
        use quick_xml::Reader;
        let xml = r#"<w:root xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:elem w:val="first" w:val="second" w:num="12" w:num="99" w:flag="0" w:flag="1"/>
            <w:rFonts w:eastAsia="" w:eastAsia="SecondFont" w:ascii="FirstAscii" w:ascii="SecondAscii"/>
            <w:ind w:left="bad" w:left="720" w:right="240" w:right="960"/>
        </w:root>"#;
        let mut r = Reader::from_str(xml);
        let mut checked = 0usize;
        loop {
            match r.read_event() {
                Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                    b"elem" => {
                        assert_eq!(super::attr_local_cow(&e, b"val").as_deref(), Some("first"));
                        assert_eq!(super::attr_local(&e, b"val").as_deref(), Some("first"));
                        assert_eq!(super::attr_u16(&e, b"num"), Some(12));
                        assert!(!super::attr_toggle(&e, b"flag"));
                        checked += 1;
                    }
                    b"rFonts" => {
                        let mut props = super::styles::RunProps::default();
                        super::styles::apply_run_props_child(&mut props, &e);
                        let mut cp = crate::model::CharProps::default();
                        props.apply_to(&mut cp);
                        // First `eastAsia=""` is empty -> falls back to first `ascii="FirstAscii"`.
                        assert_eq!(cp.font.as_deref(), Some("FirstAscii"));
                        checked += 1;
                    }
                    b"ind" => {
                        let mut layout = super::styles::ParagraphLayoutProps::default();
                        super::styles::apply_paragraph_layout_child(&mut layout, &e);
                        assert_eq!(super::attr_local_cow(&e, b"left").as_deref(), Some("bad"));
                        assert_eq!(super::attr_local_cow(&e, b"right").as_deref(), Some("240"));
                        checked += 1;
                    }
                    _ => {}
                },
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        assert_eq!(checked, 3);
    }

    #[test]
    fn single_pass_package_preserves_noop_save_and_honors_skip_image_bytes() {
        use std::io::Write;
        // Minimal 1x1 PNG + padded media payload.
        let mut png = vec![
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H',
            b'D', b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00,
            0x00, 0x90, 0x77, 0x53, 0xDE,
        ];
        png.resize(32 * 1024, 0u8);
        let extra_part = b"<custom>preserve-exact-bytes</custom>";

        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opt = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("[Content_Types].xml", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#,
            )
            .unwrap();
            zw.start_file("_rels/.rels", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
            )
            .unwrap();
            zw.start_file("word/_rels/document.xml.rels", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
</Relationships>"#,
            )
            .unwrap();
            zw.start_file("word/document.xml", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
    xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
    xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
    xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
  <w:body>
    <w:p>
      <w:r><w:t>WithImage</w:t></w:r>
      <w:r><w:drawing><pic:blipFill><a:blip r:embed="rIdImg"/></pic:blipFill></w:drawing></w:r>
    </w:p>
  </w:body>
</w:document>"#,
            )
            .unwrap();
            zw.start_file("word/media/image1.png", opt).unwrap();
            zw.write_all(&png).unwrap();
            zw.start_file("word/extra/custom.xml", opt).unwrap();
            zw.write_all(extra_part).unwrap();
            zw.finish().unwrap();
        }
        let docx_bytes = cursor.into_inner();

        // 1. Default open retains every part byte-exact on no-op save().
        let doc = crate::Document::open(&docx_bytes).unwrap();
        assert_eq!(doc.text(), "WithImage");
        let saved = doc.save().unwrap();
        let pkg_before = crate::opc::Package::from_zip(&docx_bytes).unwrap();
        let pkg_after = crate::opc::Package::from_zip(&saved).unwrap();
        for part in [
            "[Content_Types].xml",
            "_rels/.rels",
            "word/_rels/document.xml.rels",
            "word/document.xml",
            "word/media/image1.png",
            "word/extra/custom.xml",
        ] {
            assert_eq!(pkg_before.part(part), pkg_after.part(part), "part {part}");
        }

        // 2. skip_image_bytes(true) under tight max_decompressed_bytes skips media
        // decompression, preserves the image placeholder, and refuses save().
        let tight = crate::OpenOptions::new()
            .with_max_decompressed_bytes(8 * 1024)
            .with_skip_image_bytes(true)
            .open(&docx_bytes)
            .expect("skip_image_bytes must succeed under tight decompression budget");
        assert_eq!(tight.text(), "WithImage");
        let save_err = tight
            .save()
            .expect_err("save must fail when image bytes were skipped");
        assert!(save_err.to_string().contains("skip_image_bytes"));
    }

    #[test]
    fn case_collision_zip_entries_deterministically_select_first_entry() {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opt = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("[Content_Types].xml", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
</Types>"#,
            )
            .unwrap();
            zw.start_file("_rels/.rels", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
            )
            .unwrap();
            zw.start_file("WORD/DOCUMENT.XML", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>FIRST_ENTRY</w:t></w:r></w:p></w:body>
</w:document>"#,
            )
            .unwrap();
            zw.start_file("Word/Document.xml", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>SECOND_ENTRY</w:t></w:r></w:p></w:body>
</w:document>"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let docx_bytes = cursor.into_inner();
        for _ in 0..20 {
            let pkg = crate::opc::Package::from_zip(&docx_bytes).unwrap();
            assert_eq!(
                pkg.canonical_part_name_ref("word/document.xml"),
                Some("WORD/DOCUMENT.XML")
            );
            let doc = crate::Document::open(&docx_bytes).unwrap();
            assert_eq!(doc.text(), "FIRST_ENTRY");
        }
    }

    #[test]
    fn skip_image_bytes_never_skips_main_document_or_xml_targeted_by_rel_image() {
        use std::io::Write;
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opt = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            zw.start_file("[Content_Types].xml", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#,
            )
            .unwrap();
            zw.start_file("_rels/.rels", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
            )
            .unwrap();
            zw.start_file("word/_rels/document.xml.rels", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rIdBad1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="document.xml"/>
  <Relationship Id="rIdBad2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="styles.xml"/>
</Relationships>"#,
            )
            .unwrap();
            zw.start_file("word/styles.xml", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style>
</w:styles>"#,
            )
            .unwrap();
            zw.start_file("word/document.xml", opt).unwrap();
            zw.write_all(
                br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    <w:p>
      <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
      <w:r><w:t>Hello</w:t></w:r>
    </w:p>
  </w:body>
</w:document>"#,
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let docx_bytes = cursor.into_inner();
        let doc = crate::OpenOptions::new()
            .with_skip_image_bytes(true)
            .open(&docx_bytes)
            .expect("skip_image_bytes must never skip document.xml or styles.xml");
        assert_eq!(doc.text(), "Hello");
        assert!(doc.to_markdown().contains("# Hello"));
    }
}
