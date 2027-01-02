//! `.docx` body (`word/document.xml`) → [`Block`]s, by recursive descent over a
//! streaming [`quick_xml`] reader.
//!
//! Each `read_*` helper is entered just after its element's `Start` event and
//! consumes through the matching `End`. The invariant that keeps the loops simple
//! is: **every child `Start` is consumed by a sub-parser or [`skip_subtree`], and
//! `w:t` text is read by [`read_text`]** — so the only `End` that reaches a
//! parser's own loop is its own, and it can break on the first `End` it sees.
//! (`w:pPr`/`w:rPr`/`w:tcPr`/`w:trPr` flatten their simple children instead and
//! break on their *named* end.)

use std::collections::{HashMap, HashSet};

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::fields::{
    computed_contextless_result, computed_run_symbol_char, ContextlessFieldState,
    TableFormulaResult, TocEntry,
};
use super::numbering::Numbering;
use super::parse_rgb_hex_color;
use super::styles::{
    apply_direct_run_props_child, apply_paragraph_layout_child, DirectRunPropsValues, Jc,
    ParagraphLayoutProps, Styles, TableCellStyleRegions, TableRowStyleRegions, TableStyleCellProps,
};
use super::xml_text::{
    inline_marker_text, read_i64_text, read_text, read_text_into, skip_subtree,
    skip_well_formed_subtree, WmlPreflight,
};
use super::{
    attr_eq_ascii, attr_f32, attr_i32, attr_i64, attr_local, attr_local_cow, attr_local_trimmed,
    attr_toggle, attr_u16, attr_u32, attr_u8, field_char_type, is_column_break_type,
    is_page_break_type, local, toggle_on,
};
use crate::annotation::{
    barcode_field_syntax, direct_ref_field_syntax, legacy_form_field_syntax, merge_field_syntax,
    normalized_field_instruction, note_ref_field_syntax, opaque_field_syntax,
    page_ref_field_syntax, ref_field_syntax, toc_field_syntax, FieldKind,
};
use crate::model::{
    Align, AuthoredContentControl, BlankParagraphWriteHint, Block, Cell, CellBlankParagraphHint,
    CellMargins, CharProps, Chart, Color, DocGrid, DocGridType, FieldRole, FieldUnsupportedReason,
    Image, Indent, LineSpacingHint, ListInfo, PageNumberFormat, PageSetup, PaginationHint,
    ParaProps, Paragraph, Row, Run, SectionBreakKind, SectionColumnHint, SectionColumnLayoutHints,
    SectionSetup, TabAlignment, TabStop, Table, TableBorderColors, TableBorderSide,
    TableBorderSizes, TableBorderStyle, TableBorderStyles, TableCellBlankParagraphHints,
    TableCellColumnBreakHints, TableCellLineSpacingHints, TableCellNestedPaginationHints,
    TableCellPaginationHints, TableCellTabStopHints, TablePaginationHints, TableRowHeightHint,
    TableRowPaginationHint, TextDirection, VCell, MAX_TAB_STOPS,
};
use crate::text;
use crate::CoreProperties;

/// Twips (1/20 pt) string → points.
fn twips_to_pt(s: &str) -> Option<f32> {
    s.trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| value / 20.0)
}

fn type_defaults_to_dxa(e: &BytesStart<'_>) -> bool {
    attr_local_trimmed(e, b"type")
        .as_deref()
        .is_none_or(|value| value == "dxa")
}

/// The borrowing reader produced by `Reader::from_str`.
type Xml<'a> = Reader<&'a [u8]>;

/// Hard cap on structural nesting depth (nested tables / run wrappers). Real
/// documents nest a handful of levels; pathological/fuzzed files (e.g. POI's
/// `deep-table-cell.docx`) nest thousands deep and would overflow the recursive
/// descent's stack — a process abort that breaks the panic-free contract. Past
/// this depth the subtree is skipped rather than recursed into; when it held visible
/// content the reader records that on [`Ctx`] and the document carries a
/// `TooDeepPart` content warning, so text is never dropped silently.
const MAX_DEPTH: u32 = MAX_TABLE_START_DEPTH + 16;
pub(crate) const MAX_BODY_DEPTH: usize = MAX_DEPTH as usize;
/// Deepest level at which a table may start. A table costs two levels, so this admits
/// [`crate::model::MAX_MODEL_TABLE_DEPTH`] nested tables. The levels above it are kept
/// for the paragraphs, links and content controls inside the innermost one: whatever
/// the writer accepts can be read back whole.
const MAX_TABLE_START_DEPTH: u32 = 2 * crate::model::MAX_MODEL_TABLE_DEPTH as u32;
const MAX_TABLE_GRID_COLS: usize = 1024;
const MAX_UNEQUAL_SECTION_COLUMNS: usize = 64;
const MAX_SECTION_COLUMN_TWIPS: u32 = 31_680;
const PAGE_BREAK_MARKER: char = '\u{000C}';
const COLUMN_BREAK_MARKER: char = '\u{000B}';

#[derive(Clone, Default)]
pub(super) struct PaginationCapture {
    hints: Vec<PaginationHint>,
    line_spacing: Vec<Option<LineSpacingHint>>,
    tab_stops: Vec<Vec<TabStop>>,
    column_break_offsets: Vec<Vec<usize>>,
    table_row_pagination: Vec<Vec<TableRowPaginationHint>>,
    table_cell_pagination: Vec<TableCellPaginationHints>,
    table_cell_line_spacing: Vec<TableCellLineSpacingHints>,
    table_cell_column_breaks: Vec<TableCellColumnBreakHints>,
    table_cell_blank_paragraphs: Vec<TableCellBlankParagraphHints>,
    table_nested_pagination: Vec<TableCellNestedPaginationHints>,
    table_cell_tab_stops: Vec<TableCellTabStopHints>,
    source_block_anchors: Vec<Option<usize>>,
    note_ref_block_anchors: Vec<Option<usize>>,
    blank_paragraphs: Vec<BlankParagraphWriteHint>,
    /// An empty paragraph without `w:keepNext` was dropped after the last block.
    unkept_blank: bool,
    suspended: usize,
}

#[derive(Clone, Default)]
pub(super) struct SectionColumnCapture {
    gaps: Vec<Option<f32>>,
    layouts: Vec<Option<SectionColumnLayoutHints>>,
    separators: Vec<bool>,
    rtl: Vec<bool>,
    suspended: usize,
}

#[derive(Default)]
pub(crate) struct BodySectionColumnHints {
    pub(crate) gaps: Vec<Option<f32>>,
    pub(crate) layouts: Vec<Option<SectionColumnLayoutHints>>,
    pub(crate) separators: Vec<bool>,
    pub(crate) rtl: Vec<bool>,
}

#[derive(Debug, Default)]
pub(crate) struct BodyLayoutHints {
    pub(crate) pagination: Vec<PaginationHint>,
    pub(crate) line_spacing: Vec<Option<LineSpacingHint>>,
    pub(crate) tab_stops: Vec<Vec<TabStop>>,
    pub(crate) column_break_offsets: Vec<Vec<usize>>,
    pub(crate) table_rows: Vec<Vec<TableRowPaginationHint>>,
    pub(crate) table_cells: Vec<TableCellPaginationHints>,
    pub(crate) table_cell_line_spacing: Vec<TableCellLineSpacingHints>,
    pub(super) table_cell_column_breaks: Vec<TableCellColumnBreakHints>,
    pub(super) table_cell_blank_paragraphs: Vec<TableCellBlankParagraphHints>,
    pub(crate) table_nested: Vec<TableCellNestedPaginationHints>,
    pub(crate) table_cell_tabs: Vec<TableCellTabStopHints>,
    pub(super) source_block_anchors: Vec<Option<usize>>,
    pub(super) note_ref_block_anchors: Vec<Option<usize>>,
    pub(crate) blank_paragraphs: Vec<BlankParagraphWriteHint>,
}

impl BodyLayoutHints {
    /// Append a copy of `other`, for blocks that follow the ones described so far.
    pub(super) fn extend_from(&mut self, other: &Self) {
        let base_blocks = self.pagination.len();
        let Self {
            pagination,
            line_spacing,
            tab_stops,
            column_break_offsets,
            table_rows,
            table_cells,
            table_cell_line_spacing,
            table_cell_column_breaks,
            table_cell_blank_paragraphs,
            table_nested,
            table_cell_tabs,
            source_block_anchors,
            note_ref_block_anchors,
            blank_paragraphs,
        } = other;
        self.pagination.extend_from_slice(pagination);
        self.line_spacing.extend_from_slice(line_spacing);
        self.tab_stops.extend_from_slice(tab_stops);
        self.column_break_offsets
            .extend_from_slice(column_break_offsets);
        self.table_rows.extend_from_slice(table_rows);
        self.table_cells.extend_from_slice(table_cells);
        self.table_cell_line_spacing
            .extend_from_slice(table_cell_line_spacing);
        self.table_cell_column_breaks
            .extend_from_slice(table_cell_column_breaks);
        self.table_cell_blank_paragraphs
            .extend_from_slice(table_cell_blank_paragraphs);
        self.table_nested.extend_from_slice(table_nested);
        self.table_cell_tabs.extend_from_slice(table_cell_tabs);
        self.source_block_anchors
            .extend_from_slice(source_block_anchors);
        self.note_ref_block_anchors.extend(
            note_ref_block_anchors
                .iter()
                .copied()
                .map(|anchor| anchor.map(|idx| idx.saturating_add(base_blocks))),
        );
        self.blank_paragraphs
            .extend(blank_paragraphs.iter().cloned().map(|mut hint| {
                hint.before_block = hint.before_block.saturating_add(base_blocks);
                hint
            }));
    }
}

#[derive(Clone, Copy, Default)]
struct BlockSectionColumnHints<'a> {
    gap_pt: Option<f32>,
    layout: Option<&'a SectionColumnLayoutHints>,
    separator: bool,
    rtl: bool,
}

#[cfg(feature = "render")]
#[derive(Clone, Copy)]
pub(super) struct RenderNotes<'a> {
    context: &'a super::fields::NoteRefContext,
    ids: [&'a HashSet<String>; 2],
}

#[cfg(feature = "render")]
impl<'a> RenderNotes<'a> {
    pub(super) fn new(
        context: &'a super::fields::NoteRefContext,
        footnotes: &'a HashSet<String>,
        endnotes: &'a HashSet<String>,
    ) -> Option<Self> {
        let ids = [footnotes, endnotes];
        ids.iter()
            .enumerate()
            .any(|(kind, ids)| {
                ids.iter()
                    .any(|id| context.render_label(kind == 1, id).is_some())
            })
            .then_some(Self { context, ids })
    }

    fn render_label(&self, endnote: bool, id: &str) -> Option<&'a str> {
        self.ids[usize::from(endnote)]
            .contains(id)
            .then(|| self.context.render_label(endnote, id))
            .flatten()
    }

    pub(super) fn reference_label(&self, element: &BytesStart<'_>) -> Option<&'a str> {
        let name = element.name();
        let name = local(name.as_ref());
        if !matches!(name, b"footnoteReference" | b"endnoteReference")
            || attr_local(element, b"customMarkFollows").is_some_and(|value| toggle_on(Some(value)))
        {
            return None;
        }
        attr_local_trimmed(element, b"id")
            .and_then(|id| self.render_label(name == b"endnoteReference", &id))
    }
}

#[derive(Clone, Default)]
pub(super) struct CapturedParagraphNoteRefs {
    footnotes: Vec<PendingNoteRef>,
    endnotes: Vec<PendingNoteRef>,
    block_text: String,
}

#[derive(Clone, Default)]
pub(crate) struct InlineNoteRefResult {
    block_count: usize,
    valid: bool,
    blocks: HashMap<usize, CapturedParagraphNoteRefs>,
}

#[derive(Clone, Default)]
pub(super) struct InlineNoteRefCapture {
    scan_footnotes: bool,
    scan_endnotes: bool,
    valid: bool,
    suspended: usize,
    next_block_index: usize,
    in_paragraph: bool,
    current_block_index: usize,
    current_ineligible: bool,
    current_chars: usize,
    current_footnotes: Vec<PendingNoteRef>,
    current_endnotes: Vec<PendingNoteRef>,
    blocks: HashMap<usize, CapturedParagraphNoteRefs>,
}

/// Resolved supplementary tables, passed down the descent.
#[derive(Clone)]
pub(crate) struct Ctx<'a> {
    pub styles: &'a Styles,
    pub numbering: &'a Numbering,
    pub rels: &'a HashMap<String, (String, bool)>,
    pub media: &'a HashMap<String, Image>,
    pub charts: &'a HashMap<String, Chart>,
    pub alt_chunks: &'a HashMap<String, Vec<Block>>,
    pub seen_altchunk_rids: std::cell::RefCell<HashSet<String>>,
    pub seen_image_rids: std::cell::RefCell<HashSet<String>>,
    pub ref_targets: &'a HashMap<String, String>,
    pub ref_position_context: &'a super::fields::RefPositionContext,
    pub ref_number_context: &'a super::fields::RefNumberContext,
    pub page_ref_context: &'a super::fields::PageRefContext,
    pub note_ref_context: &'a super::fields::NoteRefContext,
    pub section_context: &'a super::fields::SectionContext,
    pub style_ref_context: &'a super::fields::StyleRefContext,
    pub legacy_form_context: &'a super::fields::LegacyFormContext,
    pub table_formula_context: &'a super::fields::TableFormulaContext,
    pub toc_entries: &'a [TocEntry],
    pub bookmark_names: &'a HashSet<String>,
    pub core_properties: &'a CoreProperties,
    pub custom_properties: &'a HashMap<String, String>,
    pub document_variables: &'a HashMap<String, String>,
    pub extended_properties: &'a HashMap<String, String>,
    pub file_size_bytes: Option<usize>,
    pub preserve_note_local_fields: bool,
    pub ref_field_cursor: std::cell::RefCell<usize>,
    pub page_field_cursor: std::cell::RefCell<usize>,
    pub last_page_field_unsupported_display_format: std::cell::RefCell<Option<bool>>,
    pub page_ref_field_cursor: std::cell::RefCell<usize>,
    pub note_ref_field_cursor: std::cell::RefCell<usize>,
    pub section_field_cursor: std::cell::RefCell<usize>,
    pub style_ref_field_cursor: std::cell::RefCell<usize>,
    pub form_field_cursor: std::cell::RefCell<usize>,
    pub formula_field_cursor: std::cell::RefCell<usize>,
    pub last_formula_field_used_table_context: std::cell::Cell<bool>,
    pub sequence_counters: std::cell::RefCell<HashMap<String, i64>>,
    pub sequence_heading_counts: std::cell::RefCell<[u32; 9]>,
    pub sequence_heading_scopes: std::cell::RefCell<HashMap<(String, u8), u32>>,
    pub autonum_counter: std::cell::RefCell<i64>,
    pub listnum_counter: std::cell::RefCell<i64>,
    pub field_bookmarks: std::cell::RefCell<HashMap<String, String>>,
    /// Live per-`numId` level counters for autonumber labels, advanced in document
    /// order as list paragraphs are finalized (interior-mutable: parsing is
    /// single-threaded and `finalize_paragraph` runs in reading order).
    pub counters: std::cell::RefCell<HashMap<String, [u32; 9]>>,
    pub paragraph_charts: std::cell::RefCell<Vec<Vec<Chart>>>,
    /// Set when content beyond [`MAX_DEPTH`] was skipped while reading this part.
    pub content_too_deep: std::cell::Cell<bool>,
    /// Shared incremental extracted-text budget across body, notes, and headers/footers.
    pub text_budget: Option<&'a crate::limits::TextBudget>,
    pub(super) section_column_capture: std::cell::RefCell<Option<SectionColumnCapture>>,
    pub(super) pagination_capture: std::cell::RefCell<Option<PaginationCapture>>,
    pub(super) well_formed_xml: std::cell::Cell<bool>,
    pub(super) rpr_cache: std::cell::RefCell<RprCache>,
    pub(super) paragraph_runs_scratch: std::cell::RefCell<Vec<Run>>,
    pub(super) note_ref_capture: std::cell::RefCell<Option<InlineNoteRefCapture>>,
    #[cfg(feature = "render")]
    pub(super) render_notes: Option<RenderNotes<'a>>,
    #[cfg(feature = "render")]
    pub render_note_entry: std::cell::RefCell<Option<(bool, String)>>,
}

impl Ctx<'_> {
    fn text_budget_exceeded(&self) -> bool {
        self.text_budget
            .is_some_and(crate::limits::TextBudget::is_exceeded)
    }

    fn charge_text(&self, text: &str) -> bool {
        self.text_budget
            .is_none_or(|budget| budget.charge_str(text))
    }

    fn begin_paragraph_charts(&self) {
        self.paragraph_charts.borrow_mut().push(Vec::new());
    }

    fn push_paragraph_chart(&self, chart: Chart) {
        if let Some(charts) = self.paragraph_charts.borrow_mut().last_mut() {
            charts.push(chart);
        }
    }

    fn end_paragraph_charts(&self) -> Vec<Chart> {
        self.paragraph_charts.borrow_mut().pop().unwrap_or_default()
    }

    pub(crate) fn begin_section_column_capture(&self) {
        *self.section_column_capture.borrow_mut() = Some(SectionColumnCapture::default());
    }

    pub(crate) fn take_section_column_hints(&self) -> BodySectionColumnHints {
        self.section_column_capture
            .borrow_mut()
            .take()
            .map(|capture| BodySectionColumnHints {
                gaps: capture.gaps,
                layouts: capture.layouts,
                separators: capture.separators,
                rtl: capture.rtl,
            })
            .unwrap_or_default()
    }

    pub(crate) fn begin_pagination_capture(&self) {
        *self.pagination_capture.borrow_mut() = Some(PaginationCapture::default());
    }

    pub(crate) fn take_layout_hints(&self) -> BodyLayoutHints {
        self.pagination_capture
            .borrow_mut()
            .take()
            .map(|capture| BodyLayoutHints {
                pagination: capture.hints,
                line_spacing: capture.line_spacing,
                tab_stops: capture.tab_stops,
                column_break_offsets: capture.column_break_offsets,
                table_rows: capture.table_row_pagination,
                table_cells: capture.table_cell_pagination,
                table_cell_line_spacing: capture.table_cell_line_spacing,
                table_cell_column_breaks: capture.table_cell_column_breaks,
                table_cell_blank_paragraphs: capture.table_cell_blank_paragraphs,
                table_nested: capture.table_nested_pagination,
                table_cell_tabs: capture.table_cell_tab_stops,
                source_block_anchors: capture.source_block_anchors,
                note_ref_block_anchors: capture.note_ref_block_anchors,
                blank_paragraphs: capture.blank_paragraphs,
            })
            .unwrap_or_default()
    }

    pub(crate) fn begin_inline_note_ref_capture(&self, scan_footnotes: bool, scan_endnotes: bool) {
        if scan_footnotes || scan_endnotes {
            *self.note_ref_capture.borrow_mut() = Some(InlineNoteRefCapture {
                scan_footnotes,
                scan_endnotes,
                valid: true,
                ..InlineNoteRefCapture::default()
            });
        }
    }

    pub(crate) fn take_inline_note_ref_capture(&self) -> Option<InlineNoteRefResult> {
        let capture = self.note_ref_capture.borrow_mut().take()?;
        capture.valid.then_some(InlineNoteRefResult {
            block_count: capture.next_block_index,
            valid: capture.valid,
            blocks: capture.blocks,
        })
    }

    fn advance_inline_note_ref_table_block(&self) {
        if let Some(capture) = self.note_ref_capture.borrow_mut().as_mut() {
            if capture.valid && capture.suspended == 0 && !capture.in_paragraph {
                capture.next_block_index = capture.next_block_index.saturating_add(1);
            }
        }
    }

    fn invalidate_inline_note_ref_capture(&self) {
        if let Some(capture) = self.note_ref_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                capture.valid = false;
            }
        }
    }

    fn begin_inline_note_ref_paragraph(&self) {
        if let Some(capture) = self.note_ref_capture.borrow_mut().as_mut() {
            if capture.valid && capture.suspended == 0 {
                if capture.in_paragraph {
                    capture.valid = false;
                    return;
                }
                capture.in_paragraph = true;
                capture.current_block_index = capture.next_block_index;
                capture.next_block_index = capture.next_block_index.saturating_add(1);
                capture.current_ineligible = false;
                capture.current_chars = 0;
                capture.current_footnotes.clear();
                capture.current_endnotes.clear();
            }
        }
    }

    pub(super) fn mark_inline_note_ref_ineligible(&self) {
        if let Some(capture) = self.note_ref_capture.borrow_mut().as_mut() {
            if capture.in_paragraph && capture.suspended == 0 {
                capture.current_ineligible = true;
            }
        }
    }

    pub(super) fn record_inline_note_ref(
        &self,
        is_endnote: bool,
        e: &BytesStart<'_>,
        run_char_offset: usize,
    ) {
        if let Some(capture) = self.note_ref_capture.borrow_mut().as_mut() {
            if !capture.valid
                || !capture.in_paragraph
                || capture.suspended != 0
                || capture.current_ineligible
            {
                return;
            }
            let want = if is_endnote {
                capture.scan_endnotes
            } else {
                capture.scan_footnotes
            };
            if !want {
                return;
            }
            if let Some(id) = attr_local_trimmed(e, b"id") {
                let pending = PendingNoteRef {
                    id,
                    text_offset: capture.current_chars.saturating_add(run_char_offset),
                    custom_mark: attr_local(e, b"customMarkFollows")
                        .is_some_and(|value| toggle_on(Some(value))),
                };
                if is_endnote {
                    capture.current_endnotes.push(pending);
                } else {
                    capture.current_footnotes.push(pending);
                }
            }
        }
    }

    pub(super) fn add_inline_note_ref_chars(&self, count: usize) {
        if let Some(capture) = self.note_ref_capture.borrow_mut().as_mut() {
            if capture.valid
                && capture.in_paragraph
                && capture.suspended == 0
                && !capture.current_ineligible
            {
                capture.current_chars = capture.current_chars.saturating_add(count);
            }
        }
    }

    fn finish_inline_note_ref_paragraph(&self, runs: &[Run], had_ineligible: bool) {
        if let Some(capture) = self.note_ref_capture.borrow_mut().as_mut() {
            if !capture.in_paragraph || capture.suspended != 0 {
                return;
            }
            capture.in_paragraph = false;
            if capture.valid
                && !capture.current_ineligible
                && !had_ineligible
                && (!capture.current_footnotes.is_empty() || !capture.current_endnotes.is_empty())
                && !runs.iter().any(|run| {
                    run.text.contains(PAGE_BREAK_MARKER) || run.text.contains(COLUMN_BREAK_MARKER)
                })
            {
                let total_len: usize = runs.iter().map(|run| run.text.len()).sum();
                let mut block_text = String::with_capacity(total_len);
                for run in runs {
                    block_text.push_str(&run.text);
                }
                let index = capture.current_block_index;
                let footnotes = std::mem::take(&mut capture.current_footnotes);
                let endnotes = std::mem::take(&mut capture.current_endnotes);
                capture.blocks.insert(
                    index,
                    CapturedParagraphNoteRefs {
                        footnotes,
                        endnotes,
                        block_text,
                    },
                );
            }
            capture.current_footnotes.clear();
            capture.current_endnotes.clear();
            capture.current_chars = 0;
            capture.current_ineligible = false;
        }
    }

    fn suspend_block_captures(&self) {
        if let Some(capture) = self.section_column_capture.borrow_mut().as_mut() {
            capture.suspended = capture.suspended.saturating_add(1);
        }
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            capture.suspended = capture.suspended.saturating_add(1);
        }
        if let Some(capture) = self.note_ref_capture.borrow_mut().as_mut() {
            capture.suspended = capture.suspended.saturating_add(1);
        }
    }

    fn resume_block_captures(&self) {
        if let Some(capture) = self.section_column_capture.borrow_mut().as_mut() {
            capture.suspended = capture.suspended.saturating_sub(1);
        }
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            capture.suspended = capture.suspended.saturating_sub(1);
        }
        if let Some(capture) = self.note_ref_capture.borrow_mut().as_mut() {
            capture.suspended = capture.suspended.saturating_sub(1);
        }
    }

    fn capture_block_hints(
        &self,
        hint: PaginationHint,
        line_spacing: Option<LineSpacingHint>,
        _tab_stops: &[TabStop],
        section_columns: BlockSectionColumnHints<'_>,
        _column_break_offsets: &[usize],
    ) {
        if let Some(capture) = self.section_column_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                capture.gaps.push(section_columns.gap_pt);
                capture.layouts.push(section_columns.layout.cloned());
                capture.separators.push(section_columns.separator);
                capture.rtl.push(section_columns.rtl);
            }
        }
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                capture.hints.push(PaginationHint {
                    after_blank: std::mem::take(&mut capture.unkept_blank),
                    ..hint
                });
                capture.line_spacing.push(line_spacing);
                capture.table_row_pagination.push(Vec::new());
                capture.table_cell_pagination.push(Vec::new());
                capture.table_cell_line_spacing.push(Vec::new());
                capture.table_cell_column_breaks.push(Vec::new());
                capture.table_cell_blank_paragraphs.push(Vec::new());
                capture.tab_stops.push(_tab_stops.to_vec());
                capture.table_cell_tab_stops.push(Vec::new());
                capture
                    .column_break_offsets
                    .push(_column_break_offsets.to_vec());
                capture.table_nested_pagination.push(Vec::new());
            }
        }
    }

    fn capture_table_block_hints(
        &self,
        table: TablePaginationHints,
    ) -> Option<TablePaginationHints> {
        if let Some(capture) = self.section_column_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                capture.gaps.push(None);
                capture.layouts.push(None);
                capture.separators.push(false);
                capture.rtl.push(false);
            }
        }
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                let index = capture.hints.len();
                capture.source_block_anchors.push(Some(index));
                capture.note_ref_block_anchors.push(Some(index));
                capture.hints.push(PaginationHint {
                    after_blank: std::mem::take(&mut capture.unkept_blank),
                    ..PaginationHint::default()
                });
                capture.line_spacing.push(None);
                capture.table_row_pagination.push(table.rows);
                capture.table_cell_pagination.push(table.cells);
                capture
                    .table_cell_line_spacing
                    .push(table.cell_line_spacing);
                capture
                    .table_cell_column_breaks
                    .push(table.cell_column_breaks);
                capture
                    .table_cell_blank_paragraphs
                    .push(table.cell_blank_paragraphs);
                capture.tab_stops.push(Vec::new());
                capture.table_cell_tab_stops.push(table.cell_tabs);
                capture.column_break_offsets.push(Vec::new());
                capture.table_nested_pagination.push(table.nested);
                return None;
            }
        }
        Some(table)
    }

    fn capture_single_paragraph_block(
        &self,
        has_paragraph: bool,
        props: &ParaProps,
        pagination: PaginationHint,
        line_spacing: Option<LineSpacingHint>,
        tab_stops: &[TabStop],
    ) {
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                if has_paragraph {
                    let index = capture.hints.len();
                    capture.source_block_anchors.push(Some(index));
                    capture.note_ref_block_anchors.push(Some(index));
                } else {
                    capture.source_block_anchors.push(None);
                    capture.note_ref_block_anchors.push(None);
                    capture.blank_paragraphs.push(BlankParagraphWriteHint {
                        before_block: capture.hints.len(),
                        props: props.clone(),
                        line_spacing,
                        pagination,
                        tab_stops: tab_stops.to_vec(),
                    });
                    if !pagination.keep_next {
                        capture.unkept_blank = true;
                    }
                    return;
                }
            } else {
                return;
            }
        } else {
            return;
        }
        self.capture_block_hints(
            pagination,
            line_spacing,
            tab_stops,
            BlockSectionColumnHints::default(),
            &[],
        );
    }

    fn capture_empty_source_block(&self) {
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                capture.source_block_anchors.push(None);
            }
        }
    }

    pub(super) fn capture_empty_table_block(&self) {
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                capture.source_block_anchors.push(None);
                capture.note_ref_block_anchors.push(None);
            }
        }
    }

    fn capture_unkept_blank(&self) {
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            capture.unkept_blank |= capture.suspended == 0;
        }
    }

    fn capture_empty_paragraph_element(&self) {
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                capture.unkept_blank = true;
                capture.blank_paragraphs.push(BlankParagraphWriteHint {
                    before_block: capture.hints.len(),
                    props: ParaProps::default(),
                    line_spacing: None,
                    pagination: PaginationHint {
                        widow_control: true,
                        ..PaginationHint::default()
                    },
                    tab_stops: Vec::new(),
                });
            }
        }
    }

    fn capture_dropped_blank_paragraph(
        &self,
        props: &ParaProps,
        pagination: PaginationHint,
        line_spacing: Option<LineSpacingHint>,
        tab_stops: &[TabStop],
    ) {
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            if capture.suspended == 0 {
                capture.blank_paragraphs.push(BlankParagraphWriteHint {
                    before_block: capture.hints.len(),
                    props: props.clone(),
                    line_spacing,
                    pagination,
                    tab_stops: tab_stops.to_vec(),
                });
            }
        }
    }

    fn capture_source_paragraph_anchor(&self, blocks: &[Block]) {
        if let Some(capture) = self.pagination_capture.borrow_mut().as_mut() {
            if capture.suspended != 0 {
                return;
            }
            let start = capture.hints.len();
            let anchor = if blocks.iter().any(|block| matches!(block, Block::PageBreak)) {
                None
            } else {
                let mut paragraphs = blocks
                    .iter()
                    .enumerate()
                    .filter(|(_, block)| matches!(block, Block::Paragraph(_)));
                let first = paragraphs.next().map(|(index, _)| start + index);
                first.filter(|_| paragraphs.next().is_none())
            };
            capture.source_block_anchors.push(anchor);
            capture.note_ref_block_anchors.push(anchor);
        }
    }

    fn capture_paragraph_blocks(&self, data: &ParagraphBlockData) {
        self.capture_source_paragraph_anchor(&data.blocks);
        if data.blocks.is_empty() && !data.pagination.keep_next {
            self.capture_unkept_blank();
        }
        for (index, block) in data.blocks.iter().enumerate() {
            let break_offsets = data
                .column_break_offsets
                .get(index)
                .map_or(&[][..], Vec::as_slice);
            if matches!(block, Block::Paragraph(_)) {
                self.capture_block_hints(
                    data.pagination,
                    data.line_spacing,
                    &data.tab_stops,
                    BlockSectionColumnHints::default(),
                    break_offsets,
                );
            } else {
                let column_gap = matches!(block, Block::SectionBreak(_))
                    .then_some(data.section_column_gap_pt)
                    .flatten();
                let column_layout = matches!(block, Block::SectionBreak(_))
                    .then_some(data.section_column_layout.as_ref())
                    .flatten();
                let column_separator =
                    matches!(block, Block::SectionBreak(_)) && data.section_column_separator;
                let column_rtl = matches!(block, Block::SectionBreak(_)) && data.section_column_rtl;
                self.capture_block_hints(
                    PaginationHint::default(),
                    None,
                    &[],
                    BlockSectionColumnHints {
                        gap_pt: column_gap,
                        layout: column_layout,
                        separator: column_separator,
                        rtl: column_rtl,
                    },
                    &[],
                );
            }
        }
    }
}

/// Parse `word/document.xml` into block-level nodes.
#[cfg(test)]
pub(crate) fn parse_document(xml: &str, ctx: &Ctx<'_>) -> Vec<Block> {
    parse_document_with_well_formed(xml, ctx, false)
}

/// Parse `word/document.xml` into block-level nodes, optionally skipping
/// redundant end-tag name verification when `preflight_wml` already verified
/// well-formedness.
pub(crate) fn parse_document_with_well_formed(
    xml: &str,
    ctx: &Ctx<'_>,
    well_formed: bool,
) -> Vec<Block> {
    let prev = ctx.well_formed_xml.replace(well_formed);
    let mut r = super::xml_text::xml_reader(xml, well_formed);
    let mut blocks = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"body" => {
                blocks = read_blocks(&mut r, ctx, 0);
                break;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    ctx.well_formed_xml.set(prev);
    blocks
}

mod note_anchor;
mod run;
mod section;
mod table;

use note_anchor::*;
use run::*;
use section::*;
pub(crate) use section::{
    parse_sect_pr_bundle, scan_hf_ref_sections, scan_hf_ref_sections_for_revision_reject,
    HeaderFooterRef, HeaderFooterRefs,
};
#[cfg(test)]
pub(crate) use section::{
    scan_final_section_column_hints, scan_hf_refs, scan_page_number_format, scan_page_number_start,
    scan_page_setup, scan_section_columns, scan_section_doc_grid, scan_section_text_direction,
    scan_section_title_page,
};
use table::*;
pub(crate) use table::{
    read_cell_margins, read_tbl_borders, TableBorderTuple, TableStyleCellDefaults,
    TableStyleGeometry,
};

/// Parse a `word/headerN.xml` / `footerN.xml` part (root `<w:hdr>` / `<w:ftr>`)
/// into block-level nodes, reusing the same grammar as the body.
#[cfg(test)]
pub(crate) fn parse_hdrftr(xml: &str, ctx: &Ctx<'_>) -> Vec<Block> {
    parse_hdrftr_with_well_formed(xml, ctx, false)
}

/// Parse a `word/headerN.xml` / `footerN.xml` part, optionally reusing
/// preflight-verified well-formedness to skip redundant end-tag checks and
/// enable `<w:rPr>` raw byte slice caching.
pub(crate) fn parse_hdrftr_with_well_formed(
    xml: &str,
    ctx: &Ctx<'_>,
    well_formed: bool,
) -> Vec<Block> {
    let prev = ctx.well_formed_xml.replace(well_formed);
    let mut r = super::xml_text::xml_reader(xml, well_formed);
    let mut blocks = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if matches!(local(e.name().as_ref()), b"hdr" | b"ftr") => {
                blocks = read_blocks(&mut r, ctx, 0);
                break;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    ctx.well_formed_xml.set(prev);
    blocks
}

/// Parse `word/footnotes.xml` / `endnotes.xml`: the real notes' block content,
/// skipping the `separator`/`continuationSeparator`/`continuationNotice`
/// boilerplate notes. `tag` is `b"footnote"` or `b"endnote"`.
#[cfg(test)]
pub(crate) fn parse_notes(xml: &str, ctx: &Ctx<'_>, tag: &[u8]) -> Vec<Block> {
    parse_note_entries(xml, ctx, tag)
        .into_iter()
        .flat_map(|(_, blocks)| blocks)
        .collect()
}

/// Parse `word/footnotes.xml` / `endnotes.xml` into individual real note
/// entries. Each entry keeps the OOXML note id plus the block content parsed
/// with the same grammar as the flattened note reader.
#[cfg(test)]
pub(crate) fn parse_note_entries(
    xml: &str,
    ctx: &Ctx<'_>,
    tag: &[u8],
) -> Vec<(String, Vec<Block>)> {
    parse_note_entries_with_well_formed(xml, ctx, tag, false)
        .into_iter()
        .map(|(id, blocks, _)| (id, blocks))
        .collect()
}

/// Parse `word/footnotes.xml` / `endnotes.xml` into individual real note
/// entries, optionally reusing preflight-verified well-formedness.
pub(crate) fn parse_note_entries_with_well_formed(
    xml: &str,
    ctx: &Ctx<'_>,
    tag: &[u8],
    well_formed: bool,
) -> Vec<(String, Vec<Block>, Vec<BlankParagraphWriteHint>)> {
    let prev = ctx.well_formed_xml.replace(well_formed);
    let mut r = super::xml_text::xml_reader(xml, well_formed);
    let mut entries = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_note_entries_alternate_content(&mut r, ctx, tag, &mut entries);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == tag => {
                if let Some(entry) = read_note_entry(&mut r, ctx, &e) {
                    entries.push(entry);
                }
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == tag => {
                if let Some(id) = note_entry_id(&e) {
                    entries.push((id, Vec::new(), Vec::new()));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    ctx.well_formed_xml.set(prev);
    entries
}

fn read_note_entries_alternate_content(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    tag: &[u8],
    entries: &mut Vec<(String, Vec<Block>, Vec<BlankParagraphWriteHint>)>,
) {
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        read_note_entries_alternate_content_branch(r, ctx, tag, entries, name);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_note_entries_alternate_content_branch(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    tag: &[u8],
    entries: &mut Vec<(String, Vec<Block>, Vec<BlankParagraphWriteHint>)>,
    branch: &[u8],
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_note_entries_alternate_content(r, ctx, tag, entries);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == tag => {
                if let Some(entry) = read_note_entry(r, ctx, &e) {
                    entries.push(entry);
                }
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == tag => {
                if let Some(id) = note_entry_id(&e) {
                    entries.push((id, Vec::new(), Vec::new()));
                }
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn note_entry_id(e: &BytesStart<'_>) -> Option<String> {
    let boilerplate = matches!(
        attr_local_trimmed(e, b"type").as_deref(),
        Some("separator") | Some("continuationSeparator") | Some("continuationNotice")
    );
    if boilerplate {
        return None;
    }
    attr_local_trimmed(e, b"id")
}

fn read_note_entry(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    e: &BytesStart<'_>,
) -> Option<(String, Vec<Block>, Vec<BlankParagraphWriteHint>)> {
    let Some(id) = note_entry_id(e) else {
        skip_subtree(r);
        return None;
    };
    let (block_start, blank_start) = ctx
        .pagination_capture
        .borrow()
        .as_ref()
        .map_or((0, 0), |c| (c.hints.len(), c.blank_paragraphs.len()));
    #[cfg(feature = "render")]
    let previous = ctx
        .render_note_entry
        .replace(Some((local(e.name().as_ref()) == b"endnote", id.clone())));
    let blocks = read_blocks(r, ctx, 0);
    #[cfg(feature = "render")]
    ctx.render_note_entry.replace(previous);
    let note_blanks = ctx
        .pagination_capture
        .borrow()
        .as_ref()
        .map(|c| {
            c.blank_paragraphs
                .get(blank_start..)
                .unwrap_or(&[])
                .iter()
                .cloned()
                .map(|mut hint| {
                    hint.before_block = hint.before_block.saturating_sub(block_start);
                    hint
                })
                .collect()
        })
        .unwrap_or_default();
    Some((id, blocks, note_blanks))
}

/// Build note-reference anchor map (`id -> finalized block text`) from a
/// pre-scanned [`NoteRefPositionScan`].
pub(crate) fn anchors_from_note_ref_scan(scan: &NoteRefPositionScan) -> HashMap<String, String> {
    let mut anchors = HashMap::new();
    for reference in &scan.references {
        anchors
            .entry(reference.id.clone())
            .or_insert_with(|| text::finalize(&reference.block_text));
    }
    anchors
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NoteRefPosition {
    pub(crate) id: String,
    pub(crate) block_index: usize,
    pub(crate) block_text: String,
    pub(crate) text_offset: usize,
    pub(crate) paragraph: bool,
    pub(crate) custom_mark: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct NoteRefPositionScan {
    pub(crate) block_count: usize,
    pub(crate) references: Vec<NoteRefPosition>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingNoteRef {
    id: String,
    text_offset: usize,
    custom_mark: bool,
}

struct PendingNoteRefPair {
    scan_footnotes: bool,
    scan_endnotes: bool,
    footnotes: Vec<PendingNoteRef>,
    endnotes: Vec<PendingNoteRef>,
}

impl PendingNoteRefPair {
    fn new(scan_footnotes: bool, scan_endnotes: bool) -> Self {
        Self {
            scan_footnotes,
            scan_endnotes,
            footnotes: Vec::new(),
            endnotes: Vec::new(),
        }
    }

    fn clear(&mut self) {
        self.footnotes.clear();
        self.endnotes.clear();
    }

    fn matches_and_record(&mut self, name: &[u8], e: &BytesStart<'_>, text: &str) -> bool {
        if self.scan_footnotes && name == b"footnoteReference" {
            if let Some(reference) = pending_note_ref(e, text) {
                self.footnotes.push(reference);
            }
            return true;
        }
        if self.scan_endnotes && name == b"endnoteReference" {
            if let Some(reference) = pending_note_ref(e, text) {
                self.endnotes.push(reference);
            }
            return true;
        }
        false
    }
}

/// Fast preflight-assisted variant of [`scan_all_note_ref_positions`]: when the
/// preflight captured clean top-level body-block byte spans and no cross-block
/// field cursor (`SECTION`, `STYLEREF`, or legacy form) can advance across blocks,
/// reuses clean paragraph captures recorded inline during `parse_document` and
/// scans only residual blocks (tables or paragraphs with fields/tabs/drawings).
pub(crate) fn scan_note_ref_positions_with_inline(
    xml: &str,
    preflight: &WmlPreflight,
    scan_footnotes: bool,
    scan_endnotes: bool,
    ctx: &super::fields::FieldResolutionContext<'_>,
    inline: Option<InlineNoteRefResult>,
) -> (NoteRefPositionScan, NoteRefPositionScan) {
    if !scan_footnotes && !scan_endnotes {
        return (
            NoteRefPositionScan::default(),
            NoteRefPositionScan::default(),
        );
    }
    let fk = preflight.features.field_kinds;
    let can_use_spans = preflight.well_formed
        && preflight.body_block_spans_valid
        && (!preflight.features.has_fields()
            || (!fk.may_need_section
                && !fk.may_need_style_ref
                && !fk.may_need_legacy_form
                && !fk.may_need_seq
                && !fk.may_need_toc_inline_source));
    if !can_use_spans {
        return scan_all_note_ref_positions(xml, scan_footnotes, scan_endnotes, ctx);
    }
    let mut inline_blocks = inline
        .filter(|res| res.valid && res.block_count == preflight.body_block_count)
        .map(|res| res.blocks)
        .unwrap_or_default();
    let mut footnote_refs = Vec::new();
    let mut endnote_refs = Vec::new();
    let mut current_block_text = String::new();
    let mut current_block_refs = PendingNoteRefPair::new(scan_footnotes, scan_endnotes);
    let mut field_state = ContextlessFieldState::with_document_and_note_context(
        ctx.properties,
        ctx.document_bookmarks,
        ctx.note_refs,
    )
    .with_toc_context(ctx.toc_entries, ctx.bookmark_names)
    .with_section_context(ctx.sections)
    .with_style_ref_context_from(ctx.style_refs, 0)
    .with_legacy_form_context_from(ctx.legacy_forms, 0);

    for captured in &preflight.note_ref_blocks {
        if let Some(inline_para) = inline_blocks.remove(&captured.block_index) {
            if !inline_para.footnotes.is_empty() {
                insert_note_anchor_block(
                    &mut footnote_refs,
                    &inline_para.footnotes,
                    &inline_para.block_text,
                    captured.block_index,
                    true,
                );
            }
            if !inline_para.endnotes.is_empty() {
                insert_note_anchor_block(
                    &mut endnote_refs,
                    &inline_para.endnotes,
                    &inline_para.block_text,
                    captured.block_index,
                    true,
                );
            }
            continue;
        }
        let Some(slice) = xml.get(captured.range.clone()) else {
            return scan_all_note_ref_positions(xml, scan_footnotes, scan_endnotes, ctx);
        };
        current_block_text.clear();
        current_block_refs.clear();
        field_state.clear();
        let mut r = super::xml_text::xml_reader(slice, true);
        let mut current_block_is_paragraph = false;
        let mut depth = 0usize;
        let mut complex_field = NoteAnchorComplexField::default();
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if depth == 0 {
                        current_block_is_paragraph = name == b"p";
                        depth = 1;
                        continue;
                    }
                    depth += 1;
                    if matches!(
                        name,
                        b"del" | b"moveFrom" | b"rPr" | b"tcPr" | b"tblPr" | b"trPr" | b"tblGrid"
                    ) {
                        skip_well_formed_subtree(&mut r, true, name);
                        depth = depth.saturating_sub(1);
                    } else if current_block_refs.matches_and_record(name, &e, &current_block_text) {
                        skip_subtree(&mut r);
                        depth = depth.saturating_sub(1);
                    } else if name == b"fldChar" {
                        if let Some(text) = complex_field.apply_field_char(&e, &mut field_state) {
                            current_block_text.push_str(&text);
                        }
                        skip_subtree(&mut r);
                        depth = depth.saturating_sub(1);
                    } else if name == b"instrText" {
                        let instruction = read_text(&mut r);
                        complex_field.append_instruction_text(&instruction);
                        depth = depth.saturating_sub(1);
                    } else if name == b"fldSimple" {
                        if complex_field.suppresses_result() {
                            skip_subtree(&mut r);
                            depth = depth.saturating_sub(1);
                        } else if let Some(instruction) = attr_local_trimmed(&e, b"instr") {
                            if is_note_anchor_text_form_field_instruction(&instruction) {
                                if let Some(text) = computed_note_anchor_simple_text_form_field_text(
                                    &mut r,
                                    &instruction,
                                    &mut field_state,
                                ) {
                                    current_block_text.push_str(&text);
                                }
                                depth = depth.saturating_sub(1);
                            } else if let Some(text) =
                                computed_note_anchor_field_text(&instruction, &mut field_state)
                            {
                                current_block_text.push_str(&text);
                                skip_subtree(&mut r);
                                depth = depth.saturating_sub(1);
                            }
                        }
                    } else if name == b"t" {
                        if !complex_field.collects_result_text()
                            && !complex_field.suppresses_result()
                        {
                            read_text_into(&mut r, &mut current_block_text);
                        } else {
                            let text = read_text(&mut r);
                            complex_field.append_result_text(&text);
                            if !complex_field.suppresses_result() {
                                current_block_text.push_str(&text);
                            }
                        }
                        depth = depth.saturating_sub(1);
                    } else if let Some(marker) = inline_marker_text(&e) {
                        complex_field.append_result_text(marker);
                        if !complex_field.suppresses_result() {
                            current_block_text.push_str(marker);
                        }
                        skip_subtree(&mut r);
                        depth = depth.saturating_sub(1);
                    } else if name == b"sym" {
                        complex_field.append_result_symbol(&e);
                        if !complex_field.suppresses_result() {
                            append_run_symbol(&mut current_block_text, &e);
                        }
                        skip_subtree(&mut r);
                        depth = depth.saturating_sub(1);
                    } else if name == b"AlternateContent" {
                        append_note_anchor_alternate_content(
                            &mut r,
                            &mut current_block_text,
                            &mut current_block_refs,
                            &mut complex_field,
                            &mut field_state,
                            0,
                        );
                        depth = depth.saturating_sub(1);
                    } else if is_note_anchor_embedded_body(name) {
                        skip_subtree(&mut r);
                        depth = depth.saturating_sub(1);
                    }
                }
                Ok(Event::Empty(e)) => {
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if depth > 0 {
                        if current_block_refs.matches_and_record(name, &e, &current_block_text) {
                        } else if name == b"fldChar" {
                            if let Some(text) = complex_field.apply_field_char(&e, &mut field_state)
                            {
                                current_block_text.push_str(&text);
                            }
                        } else if name == b"fldSimple" {
                            if !complex_field.suppresses_result() {
                                if let Some(text) =
                                    computed_note_anchor_simple_field_text(&e, &mut field_state)
                                {
                                    current_block_text.push_str(&text);
                                }
                            }
                        } else {
                            complex_field.append_result_empty(&e, name);
                            if !complex_field.suppresses_result() {
                                append_note_anchor_empty(&mut current_block_text, &e, name);
                            }
                        }
                    }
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
        if !current_block_refs.footnotes.is_empty() {
            insert_note_anchor_block(
                &mut footnote_refs,
                &current_block_refs.footnotes,
                &current_block_text,
                captured.block_index,
                current_block_is_paragraph,
            );
        }
        if !current_block_refs.endnotes.is_empty() {
            insert_note_anchor_block(
                &mut endnote_refs,
                &current_block_refs.endnotes,
                &current_block_text,
                captured.block_index,
                current_block_is_paragraph,
            );
        }
    }
    (
        NoteRefPositionScan {
            block_count: preflight.body_block_count,
            references: footnote_refs,
        },
        NoteRefPositionScan {
            block_count: preflight.body_block_count,
            references: endnote_refs,
        },
    )
}

/// Scan `word/document.xml` once for both `footnoteReference` and `endnoteReference`
/// positions (only recording whichever kinds are requested).
pub(crate) fn scan_all_note_ref_positions(
    xml: &str,
    scan_footnotes: bool,
    scan_endnotes: bool,
    ctx: &super::fields::FieldResolutionContext<'_>,
) -> (NoteRefPositionScan, NoteRefPositionScan) {
    if !scan_footnotes && !scan_endnotes {
        return (
            NoteRefPositionScan::default(),
            NoteRefPositionScan::default(),
        );
    }
    let mut r = Reader::from_str(xml);
    let mut block_count = 0usize;
    let mut footnote_refs = Vec::new();
    let mut endnote_refs = Vec::new();
    let mut in_body = false;
    let mut body_depth = 0usize;
    let mut body_block_candidate_depths = vec![0usize];
    let mut current_block_depth = None;
    let mut current_block_index = None;
    let mut current_block_is_paragraph = false;
    let mut current_block_text = String::new();
    let mut current_block_refs = PendingNoteRefPair::new(scan_footnotes, scan_endnotes);
    let mut complex_field = NoteAnchorComplexField::default();
    let mut field_state = ContextlessFieldState::with_document_and_note_context(
        ctx.properties,
        ctx.document_bookmarks,
        ctx.note_refs,
    )
    .with_toc_context(ctx.toc_entries, ctx.bookmark_names)
    .with_section_context(ctx.sections)
    .with_style_ref_context_from(ctx.style_refs, 0)
    .with_legacy_form_context_from(ctx.legacy_forms, 0);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if name == b"body" {
                    in_body = true;
                    body_depth = 0;
                    body_block_candidate_depths.clear();
                    body_block_candidate_depths.push(0);
                    current_block_depth = None;
                    current_block_index = None;
                    current_block_is_paragraph = false;
                    current_block_text.clear();
                    current_block_refs.clear();
                    block_count = 0;
                    field_state.clear();
                    continue;
                }
                if in_body {
                    if current_block_depth.is_none()
                        && body_block_candidate_depths.last() == Some(&body_depth)
                        && is_note_anchor_transparent_body_container(name)
                    {
                        body_block_candidate_depths.push(body_depth + 1);
                    }
                    if current_block_depth.is_none()
                        && body_block_candidate_depths.last() == Some(&body_depth)
                        && is_note_anchor_body_block(name)
                    {
                        current_block_depth = Some(body_depth + 1);
                        current_block_index = Some(block_count);
                        current_block_is_paragraph = name == b"p";
                        block_count = block_count.saturating_add(1);
                        current_block_text.clear();
                        current_block_refs.clear();
                        complex_field = NoteAnchorComplexField::default();
                        field_state.clear();
                    }
                    body_depth += 1;
                }
                if current_block_depth.is_some() {
                    if matches!(name, b"del" | b"moveFrom")
                        || current_block_refs.matches_and_record(name, &e, &current_block_text)
                    {
                        skip_subtree(&mut r);
                        body_depth = body_depth.saturating_sub(1);
                    } else if name == b"fldChar" {
                        if let Some(text) = complex_field.apply_field_char(&e, &mut field_state) {
                            current_block_text.push_str(&text);
                        }
                        skip_subtree(&mut r);
                        body_depth = body_depth.saturating_sub(1);
                    } else if name == b"instrText" {
                        let instruction = read_text(&mut r);
                        complex_field.append_instruction_text(&instruction);
                        body_depth = body_depth.saturating_sub(1);
                    } else if name == b"fldSimple" {
                        if complex_field.suppresses_result() {
                            skip_subtree(&mut r);
                            body_depth = body_depth.saturating_sub(1);
                        } else if let Some(instruction) = attr_local_trimmed(&e, b"instr") {
                            if is_note_anchor_text_form_field_instruction(&instruction) {
                                if let Some(text) = computed_note_anchor_simple_text_form_field_text(
                                    &mut r,
                                    &instruction,
                                    &mut field_state,
                                ) {
                                    current_block_text.push_str(&text);
                                }
                                body_depth = body_depth.saturating_sub(1);
                            } else if let Some(text) =
                                computed_note_anchor_field_text(&instruction, &mut field_state)
                            {
                                current_block_text.push_str(&text);
                                skip_subtree(&mut r);
                                body_depth = body_depth.saturating_sub(1);
                            }
                        }
                    } else if name == b"t" {
                        let text = read_text(&mut r);
                        complex_field.append_result_text(&text);
                        if !complex_field.suppresses_result() {
                            current_block_text.push_str(&text);
                        }
                        body_depth = body_depth.saturating_sub(1);
                    } else if let Some(marker) = inline_marker_text(&e) {
                        complex_field.append_result_text(marker);
                        if !complex_field.suppresses_result() {
                            current_block_text.push_str(marker);
                        }
                        skip_subtree(&mut r);
                        body_depth = body_depth.saturating_sub(1);
                    } else if name == b"sym" {
                        complex_field.append_result_symbol(&e);
                        if !complex_field.suppresses_result() {
                            append_run_symbol(&mut current_block_text, &e);
                        }
                        skip_subtree(&mut r);
                        body_depth = body_depth.saturating_sub(1);
                    } else if name == b"AlternateContent" {
                        append_note_anchor_alternate_content(
                            &mut r,
                            &mut current_block_text,
                            &mut current_block_refs,
                            &mut complex_field,
                            &mut field_state,
                            0,
                        );
                        body_depth = body_depth.saturating_sub(1);
                    } else if is_note_anchor_embedded_body(name) {
                        skip_subtree(&mut r);
                        body_depth = body_depth.saturating_sub(1);
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if current_block_depth.is_some() {
                    if current_block_refs.matches_and_record(name, &e, &current_block_text) {
                    } else if name == b"fldChar" {
                        if let Some(text) = complex_field.apply_field_char(&e, &mut field_state) {
                            current_block_text.push_str(&text);
                        }
                    } else if name == b"fldSimple" {
                        if !complex_field.suppresses_result() {
                            if let Some(text) =
                                computed_note_anchor_simple_field_text(&e, &mut field_state)
                            {
                                current_block_text.push_str(&text);
                            }
                        }
                    } else {
                        complex_field.append_result_empty(&e, name);
                        if !complex_field.suppresses_result() {
                            append_note_anchor_empty(&mut current_block_text, &e, name);
                        }
                    }
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if name == b"body" {
                    in_body = false;
                    body_depth = 0;
                    body_block_candidate_depths.clear();
                    body_block_candidate_depths.push(0);
                    current_block_depth = None;
                    current_block_index = None;
                    current_block_is_paragraph = false;
                    current_block_text.clear();
                    current_block_refs.clear();
                    complex_field = NoteAnchorComplexField::default();
                    field_state.clear();
                    continue;
                }
                if in_body {
                    let ending_current_block = current_block_depth == Some(body_depth);
                    if ending_current_block {
                        let block_index = current_block_index.unwrap_or_default();
                        if !current_block_refs.footnotes.is_empty() {
                            insert_note_anchor_block(
                                &mut footnote_refs,
                                &current_block_refs.footnotes,
                                &current_block_text,
                                block_index,
                                current_block_is_paragraph,
                            );
                        }
                        if !current_block_refs.endnotes.is_empty() {
                            insert_note_anchor_block(
                                &mut endnote_refs,
                                &current_block_refs.endnotes,
                                &current_block_text,
                                block_index,
                                current_block_is_paragraph,
                            );
                        }
                    }
                    if body_block_candidate_depths.last().copied() == Some(body_depth) {
                        body_block_candidate_depths.pop();
                    }
                    body_depth = body_depth.saturating_sub(1);
                    if ending_current_block {
                        current_block_depth = None;
                        current_block_index = None;
                        current_block_is_paragraph = false;
                        current_block_text.clear();
                        current_block_refs.clear();
                        complex_field = NoteAnchorComplexField::default();
                        field_state.clear();
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    (
        NoteRefPositionScan {
            block_count,
            references: footnote_refs,
        },
        NoteRefPositionScan {
            block_count,
            references: endnote_refs,
        },
    )
}

/// Skip a subtree that lies past [`MAX_DEPTH`], recording on `ctx` when it held
/// anything visible. Property-only subtrees stay a silent, bounded skip.
fn skip_over_depth_subtree(r: &mut Xml<'_>, ctx: &Ctx<'_>) {
    let mut depth = 1usize;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if is_property_element(local(e.name().as_ref())) => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) => {
                if is_visible_content_element(local(e.name().as_ref())) {
                    ctx.content_too_deep.set(true);
                }
                depth += 1;
            }
            Ok(Event::Empty(e)) if is_visible_content_element(local(e.name().as_ref())) => {
                ctx.content_too_deep.set(true);
            }
            Ok(Event::End(_)) => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn is_visible_content_element(name: &[u8]) -> bool {
    matches!(
        name,
        b"p" | b"tbl"
            | b"r"
            | b"t"
            | b"sym"
            | b"fldSimple"
            | b"blip"
            | b"imagedata"
            | b"chart"
            | b"txbxContent"
            | b"br"
            | b"cr"
            | b"tab"
            | b"ptab"
            | b"noBreakHyphen"
            | b"softHyphen"
            | b"footnoteReference"
            | b"endnoteReference"
            | b"commentReference"
            | b"fldChar"
            | b"instrText"
            | b"delText"
            | b"drawing"
            | b"pict"
            | b"object"
    )
}

/// Formatting containers, whose `w:tab` and similar children are not content.
fn is_property_element(name: &[u8]) -> bool {
    matches!(
        name,
        b"pPr" | b"rPr" | b"tblPr" | b"tblPrEx" | b"trPr" | b"tcPr" | b"sdtPr"
    )
}

/// Fast preflight-assisted variant of [`parse_text_boxes`]: when the preflight
/// captured clean outermost text-box container spans, no fields are present, and
/// nesting stays below `MAX_BODY_DEPTH`, parses only those spans.
pub(crate) fn parse_text_boxes_with_preflight(
    xml: &str,
    preflight: &WmlPreflight,
    ctx: &Ctx<'_>,
) -> Vec<String> {
    if preflight.well_formed
        && preflight.txbx_spans_valid
        && preflight.max_depth < MAX_BODY_DEPTH
        && !preflight.features.has_fields()
    {
        let mut out = Vec::new();
        for range in &preflight.txbx_spans {
            let Some(slice) = xml.get(range.clone()) else {
                return parse_text_boxes(xml, ctx);
            };
            out.extend(parse_text_boxes(slice, ctx));
        }
        return out;
    }
    parse_text_boxes(xml, ctx)
}

/// Parse visible `w:txbxContent` text boxes from `word/document.xml`, using the
/// same block parser and `mc:AlternateContent` first-branch policy as the flat
/// body reader.
pub(crate) fn parse_text_boxes(xml: &str, ctx: &Ctx<'_>) -> Vec<String> {
    let mut r = Reader::from_str(xml);
    let mut text_boxes = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"drawing" | b"pict" | b"object" => {
                    walk_text_box_drawing(&mut r, ctx, &mut text_boxes, 0)
                }
                b"AlternateContent" => {
                    walk_text_box_alternate_content(&mut r, ctx, &mut text_boxes, 0)
                }
                b"txbxContent" => {
                    let blocks = read_blocks(&mut r, ctx, 1);
                    let text = blocks_text(&blocks);
                    if !text.trim().is_empty() {
                        text_boxes.push(text);
                    }
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    text_boxes
}

fn walk_text_box_drawing(r: &mut Xml<'_>, ctx: &Ctx<'_>, text_boxes: &mut Vec<String>, depth: u32) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"txbxContent" => {
                    if depth < MAX_DEPTH {
                        let blocks = read_blocks(r, ctx, depth + 1);
                        let text = blocks_text(&blocks);
                        if !text.trim().is_empty() {
                            text_boxes.push(text);
                        }
                    } else {
                        skip_over_depth_subtree(r, ctx);
                    }
                }
                b"AlternateContent" => {
                    walk_text_box_alternate_content(r, ctx, text_boxes, depth + 1)
                }
                _ => {
                    if depth < MAX_DEPTH {
                        walk_text_box_drawing(r, ctx, text_boxes, depth + 1);
                    } else {
                        skip_over_depth_subtree(r, ctx);
                    }
                }
            },
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn walk_text_box_alternate_content(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    text_boxes: &mut Vec<String>,
    depth: u32,
) {
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"Choice" | b"Fallback" if !took => {
                    took = true;
                    if depth < MAX_DEPTH {
                        walk_text_box_drawing(r, ctx, text_boxes, depth + 1);
                    } else {
                        skip_over_depth_subtree(r, ctx);
                    }
                }
                _ => skip_subtree(r),
            },
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

/// Read block-level children (`w:p`, `w:tbl`) until the enclosing `End`. Block
/// content controls (`w:sdt`/`w:sdtContent`), `w:customXml`, `w:smartTag`, and
/// accepted-current revision wrappers (`w:ins`/`w:moveTo`) are transparent
/// containers — descended into so their paragraphs/tables aren't lost.
fn read_blocks(r: &mut Xml<'_>, ctx: &Ctx<'_>, depth: u32) -> Vec<Block> {
    read_blocks_with_mode(r, ctx, depth, false).blocks
}

#[derive(Default)]
struct BlockBatch {
    blocks: Vec<Block>,
    pagination: Vec<Option<PaginationHint>>,
    line_spacing: Vec<Option<LineSpacingHint>>,
    nested_tables: Vec<Option<TablePaginationHints>>,
    tab_stops: Vec<Vec<TabStop>>,
    column_break_offsets: Vec<Vec<usize>>,
    blank_paragraphs: Vec<BlankParagraphWriteHint>,
    /// `w:keepNext` of the first source paragraph, kept even when that paragraph
    /// is empty and leaves no block.
    leading_keep_next: Option<bool>,
    /// An empty paragraph without `w:keepNext` was dropped after the last block.
    unkept_blank: bool,
}

#[derive(Default)]
struct BatchBlockHints {
    pagination: Option<PaginationHint>,
    line_spacing: Option<LineSpacingHint>,
    nested_table: Option<TablePaginationHints>,
    tab_stops: Vec<TabStop>,
    column_breaks: Vec<usize>,
}

impl BlockBatch {
    /// Record a source paragraph that leaves no block.
    fn push_empty_paragraph(&mut self) {
        self.leading_keep_next.get_or_insert(false);
        self.unkept_blank = true;
        self.blank_paragraphs.push(BlankParagraphWriteHint {
            before_block: self.blocks.len(),
            props: ParaProps::default(),
            line_spacing: None,
            pagination: PaginationHint {
                widow_control: true,
                ..PaginationHint::default()
            },
            tab_stops: Vec::new(),
        });
    }

    fn push_dropped_blank_paragraph(
        &mut self,
        props: &ParaProps,
        pagination: PaginationHint,
        line_spacing: Option<LineSpacingHint>,
        tab_stops: &[TabStop],
    ) {
        self.blank_paragraphs.push(BlankParagraphWriteHint {
            before_block: self.blocks.len(),
            props: props.clone(),
            line_spacing,
            pagination,
            tab_stops: tab_stops.to_vec(),
        });
    }

    fn push_lazy_opt<T: Clone>(vec: &mut Vec<Option<T>>, prior_len: usize, val: Option<T>) {
        if let Some(v) = val {
            if vec.len() < prior_len {
                vec.resize(prior_len, None);
            }
            vec.push(Some(v));
        } else if !vec.is_empty() {
            vec.push(None);
        }
    }

    fn push_lazy_nested(
        vec: &mut Vec<Option<TablePaginationHints>>,
        prior_len: usize,
        val: Option<TablePaginationHints>,
    ) {
        if let Some(v) = val {
            while vec.len() < prior_len {
                vec.push(None);
            }
            vec.push(Some(v));
        } else if !vec.is_empty() {
            vec.push(None);
        }
    }

    fn push_lazy_vec<T>(vec: &mut Vec<Vec<T>>, prior_len: usize, val: Vec<T>) {
        if !val.is_empty() {
            if vec.len() < prior_len {
                vec.resize_with(prior_len, Vec::new);
            }
            vec.push(val);
        } else if !vec.is_empty() {
            vec.push(Vec::new());
        }
    }

    fn extend_lazy_opt<T: Clone>(
        dst: &mut Vec<Option<T>>,
        dst_len: usize,
        mut src: Vec<Option<T>>,
        src_len: usize,
    ) {
        if dst.is_empty() && src.is_empty() {
            return;
        }
        if dst.len() < dst_len {
            dst.resize(dst_len, None);
        }
        if src.len() < src_len {
            src.resize(src_len, None);
        }
        dst.extend(src);
    }

    fn extend_lazy_nested(
        dst: &mut Vec<Option<TablePaginationHints>>,
        dst_len: usize,
        mut src: Vec<Option<TablePaginationHints>>,
        src_len: usize,
    ) {
        if dst.is_empty() && src.is_empty() {
            return;
        }
        while dst.len() < dst_len {
            dst.push(None);
        }
        while src.len() < src_len {
            src.push(None);
        }
        dst.extend(src);
    }

    fn extend_lazy_vec<T>(
        dst: &mut Vec<Vec<T>>,
        dst_len: usize,
        mut src: Vec<Vec<T>>,
        src_len: usize,
    ) {
        if dst.is_empty() && src.is_empty() {
            return;
        }
        if dst.len() < dst_len {
            dst.resize_with(dst_len, Vec::new);
        }
        if src.len() < src_len {
            src.resize_with(src_len, Vec::new);
        }
        dst.extend(src);
    }

    fn push_block_with_hints(&mut self, block: Block, hints: BatchBlockHints, collect_hints: bool) {
        let prior_len = self.blocks.len();
        if prior_len == 0 {
            self.blocks.reserve_exact(1);
        }
        self.blocks.push(block);
        if collect_hints {
            if self.pagination.is_empty() {
                self.pagination.reserve_exact(1);
            }
            self.pagination.push(hints.pagination);
            Self::push_lazy_opt(&mut self.line_spacing, prior_len, hints.line_spacing);
            Self::push_lazy_nested(&mut self.nested_tables, prior_len, hints.nested_table);
            Self::push_lazy_vec(&mut self.tab_stops, prior_len, hints.tab_stops);
            Self::push_lazy_vec(
                &mut self.column_break_offsets,
                prior_len,
                hints.column_breaks,
            );
        }
    }

    fn push_table(
        &mut self,
        block: Block,
        pagination: Option<TablePaginationHints>,
        collect_hints: bool,
    ) {
        self.leading_keep_next.get_or_insert(false);
        let after_blank = std::mem::take(&mut self.unkept_blank);
        let nested_table = pagination.map(|mut p| {
            p.after_blank = after_blank;
            p
        });
        self.push_block_with_hints(
            block,
            BatchBlockHints {
                nested_table,
                ..BatchBlockHints::default()
            },
            collect_hints,
        );
    }

    fn push_altchunk_block(&mut self, block: Block, collect_hints: bool) {
        self.leading_keep_next.get_or_insert(false);
        self.unkept_blank = false;
        self.push_block_with_hints(block, BatchBlockHints::default(), collect_hints);
    }

    fn extend(&mut self, mut other: Self) {
        let base_blocks = self.blocks.len();
        self.blank_paragraphs
            .extend(other.blank_paragraphs.into_iter().map(|mut hint| {
                hint.before_block = hint.before_block.saturating_add(base_blocks);
                hint
            }));
        if other.blocks.is_empty() {
            self.unkept_blank |= other.unkept_blank;
        } else {
            if self.unkept_blank {
                if let Some(Some(table)) = other.nested_tables.first_mut() {
                    table.after_blank = true;
                }
            }
            self.unkept_blank = other.unkept_blank;
        }
        let self_len = self.blocks.len();
        let other_len = other.blocks.len();
        if self_len == 0 {
            self.blocks = other.blocks;
            self.pagination = other.pagination;
            self.line_spacing = other.line_spacing;
            self.nested_tables = other.nested_tables;
            self.tab_stops = other.tab_stops;
            self.column_break_offsets = other.column_break_offsets;
        } else {
            self.blocks.extend(other.blocks);
            self.pagination.extend(other.pagination);
            Self::extend_lazy_opt(
                &mut self.line_spacing,
                self_len,
                other.line_spacing,
                other_len,
            );
            Self::extend_lazy_nested(
                &mut self.nested_tables,
                self_len,
                other.nested_tables,
                other_len,
            );
            Self::extend_lazy_vec(&mut self.tab_stops, self_len, other.tab_stops, other_len);
            Self::extend_lazy_vec(
                &mut self.column_break_offsets,
                self_len,
                other.column_break_offsets,
                other_len,
            );
        }
        self.leading_keep_next = self.leading_keep_next.or(other.leading_keep_next);
    }
}

fn read_blocks_with_pagination(r: &mut Xml<'_>, ctx: &Ctx<'_>, depth: u32) -> BlockBatch {
    read_blocks_with_mode(r, ctx, depth, true)
}

fn read_blocks_with_mode(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    collect_hints: bool,
) -> BlockBatch {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return BlockBatch::default();
    }
    let mut batch = BlockBatch::default();
    loop {
        if ctx.text_budget_exceeded() {
            break;
        }
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"p" => read_paragraph_into_batch(&mut batch, r, ctx, depth + 1, collect_hints),
                b"tbl" => {
                    ctx.advance_inline_note_ref_table_block();
                    if let Some((table, pagination)) =
                        read_table_block(r, ctx, depth + 1, collect_hints)
                    {
                        batch.push_table(table, pagination, collect_hints);
                    }
                }
                b"sdt" => {
                    batch.extend(read_content_control_blocks_with_mode(
                        r,
                        ctx,
                        depth + 1,
                        collect_hints,
                    ));
                }
                b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo" => {
                    batch.extend(read_blocks_with_mode(r, ctx, depth + 1, collect_hints))
                }
                b"AlternateContent" => {
                    ctx.invalidate_inline_note_ref_capture();
                    batch.extend(read_alternate_content_blocks_with_mode(
                        r,
                        ctx,
                        depth + 1,
                        collect_hints,
                    ));
                }
                b"altChunk" => {
                    push_altchunk_from_element(&e, ctx, &mut batch, collect_hints);
                    skip_subtree(r);
                }
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"altChunk" => {
                push_altchunk_from_element(&e, ctx, &mut batch, collect_hints);
            }
            Ok(Event::Empty(e)) if matches!(local(e.name().as_ref()), b"p" | b"tbl") => {
                ctx.capture_empty_source_block();
                if local(e.name().as_ref()) == b"p" {
                    ctx.capture_empty_paragraph_element();
                    batch.push_empty_paragraph();
                }
            }
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    batch
}

fn read_alternate_content_blocks_with_mode(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    collect_hints: bool,
) -> BlockBatch {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return BlockBatch::default();
    }
    let mut batch = BlockBatch::default();
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"Choice" | b"Fallback" if !took => {
                    took = true;
                    batch.extend(read_blocks_with_mode(r, ctx, depth + 1, collect_hints));
                }
                _ => skip_subtree(r),
            },
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    batch
}

fn read_content_control_blocks_with_mode(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    collect_hints: bool,
) -> BlockBatch {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return BlockBatch::default();
    }
    let mut control = None;
    let mut batch = BlockBatch::default();
    loop {
        if ctx.text_budget_exceeded() {
            break;
        }
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"sdtPr" => control = read_content_control_pr(r),
                b"sdtContent" => {
                    batch.extend(read_blocks_with_mode(r, ctx, depth + 1, collect_hints))
                }
                b"p" => read_paragraph_into_batch(&mut batch, r, ctx, depth + 1, collect_hints),
                b"tbl" => {
                    ctx.advance_inline_note_ref_table_block();
                    if let Some((table, pagination)) =
                        read_table_block(r, ctx, depth + 1, collect_hints)
                    {
                        batch.push_table(table, pagination, collect_hints);
                    }
                }
                b"sdt" => {
                    batch.extend(read_content_control_blocks_with_mode(
                        r,
                        ctx,
                        depth + 1,
                        collect_hints,
                    ));
                }
                b"customXml" | b"smartTag" | b"ins" | b"moveTo" => {
                    batch.extend(read_blocks_with_mode(r, ctx, depth + 1, collect_hints))
                }
                b"AlternateContent" => {
                    ctx.invalidate_inline_note_ref_capture();
                    read_content_control_blocks_alternate_content(
                        r,
                        ctx,
                        depth + 1,
                        &mut control,
                        &mut batch,
                        collect_hints,
                    );
                }
                b"altChunk" => {
                    push_altchunk_from_element(&e, ctx, &mut batch, collect_hints);
                    skip_subtree(r);
                }
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"altChunk" => {
                push_altchunk_from_element(&e, ctx, &mut batch, collect_hints);
            }
            Ok(Event::Empty(e)) if matches!(local(e.name().as_ref()), b"p" | b"tbl") => {
                ctx.capture_empty_source_block();
                if local(e.name().as_ref()) == b"p" {
                    ctx.capture_empty_paragraph_element();
                    batch.push_empty_paragraph();
                }
            }
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    apply_content_control_to_blocks(&mut batch.blocks, control);
    batch
}

fn push_altchunk_from_element(
    e: &BytesStart<'_>,
    ctx: &Ctx<'_>,
    batch: &mut BlockBatch,
    collect_hints: bool,
) {
    let Some(rid) = attr_local_trimmed(e, b"id") else {
        return;
    };
    let Some(chunk_blocks) = ctx.alt_chunks.get(&rid) else {
        return;
    };
    let repeated = !ctx.seen_altchunk_rids.borrow_mut().insert(rid);
    if repeated && chunk_blocks.is_empty() {
        if let Some(budget) = ctx.text_budget {
            budget.charge_raw_bytes(32);
        }
        return;
    }
    for block in chunk_blocks {
        if repeated {
            charge_block_text_for_ctx(block, ctx);
        }
        if ctx.text_budget_exceeded() {
            break;
        }
        ctx.capture_block_hints(
            PaginationHint::default(),
            None,
            &[],
            BlockSectionColumnHints::default(),
            &[],
        );
        batch.push_altchunk_block(block.clone(), collect_hints);
    }
}

fn charge_block_text_for_ctx(block: &Block, ctx: &Ctx<'_>) {
    if let Some(budget) = ctx.text_budget {
        super::altchunk::charge_blocks_text(std::slice::from_ref(block), budget);
    }
}

fn read_content_control_blocks_alternate_content(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    control: &mut Option<AuthoredContentControl>,
    batch: &mut BlockBatch,
    collect_hints: bool,
) {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return;
    }
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        read_content_control_blocks_alternate_content_branch(
                            r,
                            ctx,
                            depth + 1,
                            control,
                            batch,
                            name,
                            collect_hints,
                        );
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_content_control_blocks_alternate_content_branch(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    control: &mut Option<AuthoredContentControl>,
    batch: &mut BlockBatch,
    branch: &[u8],
    collect_hints: bool,
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"sdtPr" => *control = read_content_control_pr(r),
                b"sdtContent" => {
                    batch.extend(read_blocks_with_mode(r, ctx, depth + 1, collect_hints))
                }
                b"p" => read_paragraph_into_batch(batch, r, ctx, depth + 1, collect_hints),
                b"tbl" => {
                    if let Some((table, pagination)) =
                        read_table_block(r, ctx, depth + 1, collect_hints)
                    {
                        batch.push_table(table, pagination, collect_hints);
                    }
                }
                b"sdt" => {
                    batch.extend(read_content_control_blocks_with_mode(
                        r,
                        ctx,
                        depth + 1,
                        collect_hints,
                    ));
                }
                b"customXml" | b"smartTag" | b"ins" | b"moveTo" => {
                    batch.extend(read_blocks_with_mode(r, ctx, depth + 1, collect_hints))
                }
                b"AlternateContent" => read_content_control_blocks_alternate_content(
                    r,
                    ctx,
                    depth + 1,
                    control,
                    batch,
                    collect_hints,
                ),
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) if matches!(local(e.name().as_ref()), b"p" | b"tbl") => {
                ctx.capture_empty_source_block();
                if local(e.name().as_ref()) == b"p" {
                    ctx.capture_empty_paragraph_element();
                    batch.push_empty_paragraph();
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn apply_content_control_to_blocks(blocks: &mut [Block], control: Option<AuthoredContentControl>) {
    let Some(control) = control else {
        return;
    };
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => {
                apply_content_control(&mut paragraph.runs, Some(control.clone()));
            }
            Block::Table(table) => {
                for row in &mut table.rows {
                    for cell in &mut row.cells {
                        apply_content_control_to_blocks(&mut cell.blocks, Some(control.clone()));
                    }
                }
            }
            Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
        }
    }
}

/// Read a `<w:p>`: its `w:pPr` properties and inline runs.
fn read_paragraph(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
) -> (
    Paragraph,
    Vec<Chart>,
    Option<ParsedSectionSetup>,
    PaginationHint,
    Vec<TabStop>,
    Option<LineSpacingHint>,
) {
    if depth > MAX_DEPTH {
        ctx.invalidate_inline_note_ref_capture();
        skip_over_depth_subtree(r, ctx);
        return (
            Paragraph::default(),
            Vec::new(),
            None,
            PaginationHint::default(),
            Vec::new(),
            None,
        );
    }
    ctx.begin_paragraph_charts();
    ctx.begin_inline_note_ref_paragraph();
    let mut borrowed_scratch = ctx.paragraph_runs_scratch.try_borrow_mut().ok();
    let mut local_runs: Vec<Run> = Vec::new();
    let runs: &mut Vec<Run> = match borrowed_scratch.as_deref_mut() {
        Some(scratch) => {
            scratch.clear();
            scratch
        }
        None => &mut local_runs,
    };
    let mut pp = PPr::default();
    let mut sequence_heading_applied = false;
    let mut complex_field = ComplexFieldTracker::default();
    let mut bookmarks = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"pPr" => {
                    pp = read_ppr(r, depth + 1);
                    apply_sequence_heading_scope(&pp, ctx, &mut sequence_heading_applied);
                }
                b"r" => {
                    let start = runs.len();
                    read_run_into(
                        r,
                        ctx,
                        pp.style_id.as_deref(),
                        None,
                        depth + 1,
                        Some(&mut complex_field),
                        runs,
                    );
                    complex_field.apply_pending(runs);
                    apply_active_bookmark(runs, start, &bookmarks);
                }
                b"hyperlink" => {
                    let start = runs.len();
                    read_hyperlink_into(r, &e, ctx, pp.style_id.as_deref(), depth, runs);
                    mark_complex_field_result_runs(&mut complex_field, runs, start);
                    apply_active_bookmark(runs, start, &bookmarks);
                }
                b"fldSimple" => {
                    ctx.mark_inline_note_ref_ineligible();
                    let start = runs.len();
                    runs.extend(read_fldsimple(r, &e, ctx, pp.style_id.as_deref(), depth));
                    mark_complex_field_result_runs(&mut complex_field, runs, start);
                    apply_active_bookmark(runs, start, &bookmarks);
                }
                b"sdt" => {
                    let start = runs.len();
                    append_content_control_runs_with_complex(
                        r,
                        ctx,
                        pp.style_id.as_deref(),
                        None,
                        depth + 1,
                        runs,
                        &mut complex_field,
                    );
                    apply_active_bookmark(runs, start, &bookmarks);
                }
                b"customXml" | b"ins" | b"moveTo" | b"smartTag" | b"sdtContent" | b"bdo"
                | b"dir" => {
                    let start = runs.len();
                    append_runs_container_with_complex(
                        r,
                        ctx,
                        pp.style_id.as_deref(),
                        None,
                        depth + 1,
                        runs,
                        &mut complex_field,
                    );
                    apply_active_bookmark(runs, start, &bookmarks);
                }
                b"AlternateContent" => {
                    ctx.mark_inline_note_ref_ineligible();
                    let start = runs.len();
                    append_alternate_content_runs_with_complex(
                        r,
                        ctx,
                        pp.style_id.as_deref(),
                        None,
                        depth + 1,
                        runs,
                        &mut complex_field,
                    );
                    apply_active_bookmark(runs, start, &bookmarks);
                }
                b"bookmarkStart" => {
                    push_active_bookmark(&mut bookmarks, &e);
                    skip_subtree(r);
                }
                b"bookmarkEnd" => {
                    remove_active_bookmark(&mut bookmarks, &e);
                    skip_subtree(r);
                }
                // `w:del` = tracked deletion (removed text) → drop.
                other => {
                    if !matches!(
                        other,
                        b"del"
                            | b"moveFrom"
                            | b"proofErr"
                            | b"permStart"
                            | b"permEnd"
                            | b"commentRangeStart"
                            | b"commentRangeEnd"
                    ) {
                        ctx.mark_inline_note_ref_ineligible();
                    }
                    skip_subtree(r);
                }
            },
            Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"bookmarkStart" => push_active_bookmark(&mut bookmarks, &e),
                b"bookmarkEnd" => remove_active_bookmark(&mut bookmarks, &e),
                b"fldSimple" => {
                    ctx.mark_inline_note_ref_ineligible();
                    let start = runs.len();
                    push_empty_fldsimple_run(runs, &e, ctx);
                    mark_complex_field_result_runs(&mut complex_field, runs, start);
                    apply_active_bookmark(runs, start, &bookmarks);
                }
                _ => {}
            },
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    ctx.finish_inline_note_ref_paragraph(runs, pp.had_inline_marker_risk);
    let final_runs = match borrowed_scratch {
        Some(mut scratch) => {
            let mut out = Vec::with_capacity(scratch.len());
            out.extend(scratch.drain(..));
            drop(scratch);
            out
        }
        None => local_runs,
    };
    apply_sequence_heading_scope(&pp, ctx, &mut sequence_heading_applied);
    let section = pp.section.take();
    let (paragraph, pagination, tab_stops, line_spacing) = finalize_paragraph(final_runs, pp, ctx);
    let charts = ctx.end_paragraph_charts();
    (
        paragraph,
        charts,
        section,
        pagination,
        tab_stops,
        line_spacing,
    )
}

fn push_active_bookmark(bookmarks: &mut Vec<(String, String)>, e: &BytesStart<'_>) {
    let Some(id) = attr_local_trimmed(e, b"id") else {
        return;
    };
    let Some(name) = attr_local_trimmed(e, b"name") else {
        return;
    };
    bookmarks.push((id, name));
}

fn remove_active_bookmark(bookmarks: &mut Vec<(String, String)>, e: &BytesStart<'_>) {
    let Some(id) = attr_local_trimmed(e, b"id") else {
        return;
    };
    if let Some(index) = bookmarks
        .iter()
        .rposition(|(active_id, _)| active_id == &id)
    {
        bookmarks.remove(index);
    }
}

fn apply_active_bookmark(runs: &mut [Run], start: usize, bookmarks: &[(String, String)]) {
    let Some((_, name)) = bookmarks.last() else {
        return;
    };
    for run in runs.iter_mut().skip(start) {
        if run.bookmark.is_none() {
            run.bookmark = Some(name.clone());
        }
    }
}

fn mark_complex_field_result_runs(
    complex_field: &mut ComplexFieldTracker,
    runs: &[Run],
    start: usize,
) {
    if !complex_field.in_result() {
        return;
    }
    for (index, run) in runs.iter().enumerate().skip(start) {
        if !run.text.is_empty() {
            complex_field.push_result_run(index, &run.text, false);
        }
    }
}

struct ParagraphBlockData {
    blocks: Vec<Block>,
    pagination: PaginationHint,
    line_spacing: Option<LineSpacingHint>,
    tab_stops: Vec<TabStop>,
    section_column_gap_pt: Option<f32>,
    section_column_layout: Option<SectionColumnLayoutHints>,
    section_column_separator: bool,
    section_column_rtl: bool,
    column_break_offsets: Vec<Vec<usize>>,
}

fn read_paragraph_into_batch(
    batch: &mut BlockBatch,
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    collect_hints: bool,
) {
    let (paragraph, charts, section, pagination, tab_stops, line_spacing) =
        read_paragraph(r, ctx, depth);
    batch.leading_keep_next.get_or_insert(pagination.keep_next);

    // Fast path: ordinary single paragraph with no charts, no section break, and no
    // inline page/column breaks (the vast majority of paragraphs). Avoids allocating
    // any intermediate `ParagraphBlockData` or `BlockBatch` vectors.
    if charts.is_empty()
        && section.is_none()
        && !paragraph.runs.iter().any(|run| {
            run.text.contains(PAGE_BREAK_MARKER) || run.text.contains(COLUMN_BREAK_MARKER)
        })
    {
        let keep = !paragraph.is_blank() || paragraph_has_field_runs(&paragraph);
        ctx.capture_single_paragraph_block(
            keep,
            &paragraph.props,
            pagination,
            line_spacing,
            &tab_stops,
        );
        if keep {
            batch.unkept_blank = false;
            batch.push_block_with_hints(
                Block::Paragraph(paragraph),
                BatchBlockHints {
                    pagination: Some(pagination),
                    line_spacing,
                    tab_stops,
                    ..BatchBlockHints::default()
                },
                collect_hints,
            );
        } else {
            if collect_hints {
                batch.push_dropped_blank_paragraph(
                    &paragraph.props,
                    pagination,
                    line_spacing,
                    &tab_stops,
                );
            }
            if !pagination.keep_next {
                batch.unkept_blank = true;
            }
        }
        return;
    }

    let blank_props = paragraph.props.clone();
    let mut split = if !charts.is_empty() && paragraph.runs.is_empty() {
        let blocks = charts.into_iter().map(Block::Chart).collect::<Vec<_>>();
        let column_break_offsets = vec![Vec::new(); blocks.len()];
        ParagraphBlockSplit {
            blocks,
            column_break_offsets,
        }
    } else {
        split_page_breaks(paragraph)
    };
    let mut section_column_gap_pt = None;
    let mut section_column_layout = None;
    let mut section_column_separator = false;
    let mut section_column_rtl = false;
    if let Some(mut section) = section {
        if section.setup.section_break.is_none() {
            section.setup.section_break = Some(SectionBreakKind::NextPage);
        }
        section_column_gap_pt = section.column_gap_pt;
        section_column_layout = section.column_layout;
        section_column_separator = section.column_separator;
        section_column_rtl = section.column_rtl;
        split.push(Block::SectionBreak(section.setup), Vec::new());
    }
    let data = ParagraphBlockData {
        blocks: split.blocks,
        pagination,
        line_spacing,
        tab_stops,
        section_column_gap_pt,
        section_column_layout,
        section_column_separator,
        section_column_rtl,
        column_break_offsets: split.column_break_offsets,
    };
    ctx.capture_paragraph_blocks(&data);
    if data.blocks.is_empty() {
        ctx.capture_dropped_blank_paragraph(
            &blank_props,
            data.pagination,
            data.line_spacing,
            &data.tab_stops,
        );
        if collect_hints {
            batch.push_dropped_blank_paragraph(
                &blank_props,
                data.pagination,
                data.line_spacing,
                &data.tab_stops,
            );
        }
    }
    let unkept_blank = data.blocks.is_empty() && !data.pagination.keep_next;
    if data.blocks.is_empty() {
        batch.unkept_blank |= unkept_blank;
    } else {
        batch.unkept_blank = unkept_blank;
        if collect_hints {
            let block_count = data.blocks.len();
            batch.blocks.reserve(block_count);
            batch.pagination.reserve(block_count);
            for (block, col_breaks) in data.blocks.into_iter().zip(data.column_break_offsets) {
                let is_para = matches!(block, Block::Paragraph(_));
                batch.push_block_with_hints(
                    block,
                    BatchBlockHints {
                        pagination: is_para.then_some(data.pagination),
                        line_spacing: if is_para { data.line_spacing } else { None },
                        nested_table: None,
                        tab_stops: if is_para {
                            data.tab_stops.clone()
                        } else {
                            Vec::new()
                        },
                        column_breaks: col_breaks,
                    },
                    true,
                );
            }
        } else {
            batch.blocks.extend(data.blocks);
        }
    }
}

#[derive(Default)]
struct ParagraphBlockSplit {
    blocks: Vec<Block>,
    column_break_offsets: Vec<Vec<usize>>,
}

impl ParagraphBlockSplit {
    fn push(&mut self, block: Block, offsets: Vec<usize>) {
        self.blocks.push(block);
        self.column_break_offsets.push(offsets);
    }
}

fn flush_split_paragraph(
    split: &mut ParagraphBlockSplit,
    current: &mut Paragraph,
    props: &ParaProps,
    column_break_offsets: &mut Vec<usize>,
) {
    if !current.is_blank() || paragraph_has_field_runs(current) {
        let paragraph = std::mem::replace(
            current,
            Paragraph {
                props: props.clone(),
                runs: Vec::new(),
            },
        );
        split.push(
            Block::Paragraph(paragraph),
            std::mem::take(column_break_offsets),
        );
    } else {
        current.runs.clear();
        column_break_offsets.clear();
    }
}

fn normalize_column_breaks(
    text: &str,
    visible: bool,
    source_chars: &mut usize,
    offsets: &mut Vec<usize>,
) -> String {
    let mut normalized = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch == COLUMN_BREAK_MARKER {
            if visible {
                offsets.push(*source_chars);
            }
            normalized.push('\n');
        } else {
            normalized.push(ch);
        }
        *source_chars = source_chars.saturating_add(1);
    }
    normalized
}

fn split_page_breaks(paragraph: Paragraph) -> ParagraphBlockSplit {
    if !paragraph
        .runs
        .iter()
        .any(|run| run.text.contains(PAGE_BREAK_MARKER) || run.text.contains(COLUMN_BREAK_MARKER))
    {
        let mut split = ParagraphBlockSplit::default();
        if !paragraph.is_blank() || paragraph_has_field_runs(&paragraph) {
            split.push(Block::Paragraph(paragraph), Vec::new());
        }
        return split;
    }

    let props = paragraph.props;
    let mut split = ParagraphBlockSplit::default();
    let mut current = Paragraph {
        props: props.clone(),
        runs: Vec::new(),
    };
    let mut column_break_offsets = Vec::new();
    let mut source_chars = 0usize;
    for run in paragraph.runs {
        let parts: Vec<_> = run
            .text
            .split(PAGE_BREAK_MARKER)
            .map(str::to_owned)
            .collect();
        for (index, part) in parts.into_iter().enumerate() {
            if index > 0 {
                flush_split_paragraph(&mut split, &mut current, &props, &mut column_break_offsets);
                split.push(Block::PageBreak, Vec::new());
                source_chars = 0;
            }
            let part = normalize_column_breaks(
                &part,
                !run.props.hidden,
                &mut source_chars,
                &mut column_break_offsets,
            );
            if !part.is_empty() {
                let mut split_run = run.clone();
                split_run.text = part;
                current.runs.push(split_run);
            }
        }
    }
    flush_split_paragraph(&mut split, &mut current, &props, &mut column_break_offsets);
    split
}

fn paragraph_has_field_runs(paragraph: &Paragraph) -> bool {
    paragraph
        .runs
        .iter()
        .any(|run| !matches!(run.field, FieldRole::Other))
}

#[derive(Default)]
struct ComplexFieldTracker {
    instruction: String,
    phase: Option<ComplexFieldPhase>,
    result_runs: Vec<ComplexFieldResultRun>,
    result_text: String,
    result_start: Option<usize>,
    pending: Option<PendingComplexField>,
    preserve_empty_runs: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ComplexFieldPhase {
    Instruction,
    Result,
}

struct PendingComplexField {
    instruction: String,
    text: Option<String>,
    preserve_instruction: bool,
    unsupported_reason: Option<FieldUnsupportedReason>,
    result_runs: Vec<ComplexFieldResultRun>,
    insert_at: usize,
}

#[derive(Clone, Copy)]
struct ComplexFieldResultRun {
    index: usize,
    preserve_hyperlink: bool,
}

impl ComplexFieldTracker {
    fn begin(&mut self) {
        self.instruction.clear();
        self.result_runs.clear();
        self.result_text.clear();
        self.result_start = None;
        self.phase = Some(ComplexFieldPhase::Instruction);
        self.pending = None;
    }

    fn separate(&mut self, index: usize) {
        if self.phase.is_some() {
            self.phase = Some(ComplexFieldPhase::Result);
            self.result_start = Some(index);
        }
    }

    fn end(&mut self, ctx: &Ctx<'_>, index: usize) {
        if self.phase.is_some() {
            let instruction = normalized_field_instruction(&self.instruction);
            if !instruction.is_empty() {
                let current_result = self.result_text.as_str();
                let text = computed_simple_field_result(&instruction, ctx, current_result);
                let preserve_instruction =
                    text.is_some() && preserves_computed_field_instruction(&instruction, ctx);
                let unsupported_reason = text
                    .is_none()
                    .then(|| unsupported_simple_field_reason_hint(&instruction, ctx))
                    .flatten();
                let insert_at = self.result_start.unwrap_or(index);
                self.pending = Some(PendingComplexField {
                    text,
                    instruction,
                    preserve_instruction,
                    unsupported_reason,
                    result_runs: std::mem::take(&mut self.result_runs),
                    insert_at,
                });
            }
        }
        self.instruction.clear();
        self.result_runs.clear();
        self.result_text.clear();
        self.result_start = None;
        self.phase = None;
    }

    fn push_instruction(&mut self, text: &str) {
        if self.phase == Some(ComplexFieldPhase::Instruction) {
            self.instruction.push_str(text);
        }
    }

    fn in_result(&self) -> bool {
        self.phase == Some(ComplexFieldPhase::Result)
    }

    fn push_result_run(&mut self, index: usize, text: &str, preserve_hyperlink: bool) {
        if self.in_result() {
            self.result_runs.push(ComplexFieldResultRun {
                index,
                preserve_hyperlink,
            });
            self.result_text.push_str(text);
        }
    }

    fn apply_pending(&mut self, runs: &mut Vec<Run>) {
        let Some(computed) = self.pending.take() else {
            return;
        };
        if computed.result_runs.is_empty() {
            if let Some(text) = computed.text {
                runs.insert(
                    computed.insert_at.min(runs.len()),
                    computed_simple_field_run(
                        computed.instruction,
                        text,
                        computed.preserve_instruction,
                    ),
                );
            } else {
                runs.insert(
                    computed.insert_at.min(runs.len()),
                    empty_simple_field_run(computed.instruction, computed.unsupported_reason),
                );
            }
            return;
        }
        let collapse_dynamic_page = computed.text.is_none()
            && computed.result_runs.len() > 1
            && is_dynamic_page_field_instruction(&computed.instruction);
        let merged_dynamic_text = collapse_dynamic_page.then(|| {
            computed
                .result_runs
                .iter()
                .filter_map(|result_run| runs.get(result_run.index))
                .map(|run| run.text.as_str())
                .collect::<String>()
        });
        for (offset, result_run) in computed.result_runs.iter().copied().enumerate() {
            let Some(run) = runs.get_mut(result_run.index) else {
                continue;
            };
            if computed.text.is_some() {
                run.field = if result_run.preserve_hyperlink
                    && matches!(run.field, FieldRole::Hyperlink { .. })
                {
                    run.field.clone()
                } else if offset == 0 && computed.preserve_instruction {
                    FieldRole::Simple {
                        instruction: computed.instruction.clone(),
                    }
                } else {
                    FieldRole::Other
                };
                run.field_unsupported_reason = None;
            } else if collapse_dynamic_page {
                if offset == 0 {
                    run.field = FieldRole::Simple {
                        instruction: computed.instruction.clone(),
                    };
                    run.field_unsupported_reason = computed.unsupported_reason;
                    if let Some(merged) = merged_dynamic_text.as_deref() {
                        run.text = merged.to_string();
                    }
                } else if run.image.is_none() && run.note.is_none() {
                    run.field = FieldRole::Other;
                    run.field_unsupported_reason = None;
                    run.text.clear();
                } else {
                    run.field = FieldRole::Other;
                    run.field_unsupported_reason = None;
                }
            } else {
                run.field = FieldRole::Simple {
                    instruction: computed.instruction.clone(),
                };
                run.field_unsupported_reason = computed.unsupported_reason;
            }
            if let Some(text) = computed.text.as_deref() {
                run.text = if offset == 0 {
                    text.to_string()
                } else {
                    String::new()
                };
            }
        }
    }
}

fn computed_field_run(text: String) -> Run {
    Run {
        text,
        props: CharProps::default(),
        field: FieldRole::Other,
        field_dirty: false,
        field_unsupported_reason: None,
        image: None,
        comment: None,
        revision: None,
        content_control: None,
        bookmark: None,
        note: None,
    }
}

fn computed_simple_field_run(instruction: String, text: String, preserve_instruction: bool) -> Run {
    if preserve_instruction {
        Run {
            text,
            field: FieldRole::Simple { instruction },
            ..Default::default()
        }
    } else {
        computed_field_run(text)
    }
}

fn preserves_computed_field_instruction(instruction: &str, ctx: &Ctx<'_>) -> bool {
    preserves_context_free_computed_field_instruction(instruction)
        || super::fields::computed_preserved_document_info_result(
            instruction,
            ctx.core_properties,
            ctx.custom_properties,
        )
        .is_some()
        || super::fields::computed_preserved_revision_number_result(
            instruction,
            ctx.core_properties,
        )
        .is_some()
        || (ctx.preserve_note_local_fields
            && super::fields::computed_preserved_note_local_ref_result(
                instruction,
                ctx.ref_targets,
            )
            .is_some())
        || (ctx.preserve_note_local_fields
            && super::fields::computed_preserved_sequence_reset_result(instruction).is_some())
        || (ctx.preserve_note_local_fields
            && super::fields::computed_preserved_listnum_start_result(instruction).is_some())
        || (ctx.preserve_note_local_fields
            && super::fields::preserved_note_local_style_ref_target(instruction).is_some())
        || (ctx.preserve_note_local_fields
            && ctx.last_formula_field_used_table_context.get()
            && matches!(
                FieldKind::from_instruction(instruction),
                FieldKind::Dynamic(kind) if kind == "="
            ))
}

fn preserves_context_free_computed_field_instruction(instruction: &str) -> bool {
    preserves_computed_empty_field_instruction(instruction)
        || preserves_dynamic_page_field_instruction(instruction)
        || super::fields::supports_computed_symbol_field_syntax(instruction)
        || super::fields::supports_quote_field_syntax(instruction)
        || super::fields::supports_context_free_if_compare_field_syntax(instruction)
        || super::fields::supports_context_free_formula_field_syntax(instruction)
        || super::fields::supports_context_free_fill_in_field_syntax(instruction)
        || super::fields::supports_context_free_display_field_syntax(instruction)
}

pub(super) fn is_dynamic_page_field_instruction(instruction: &str) -> bool {
    matches!(FieldKind::from_instruction(instruction), FieldKind::Page)
        || preserves_dynamic_page_field_instruction(instruction)
}

fn preserves_dynamic_page_field_instruction(instruction: &str) -> bool {
    match FieldKind::from_instruction(instruction) {
        FieldKind::DocumentInfo(kind) => kind.eq_ignore_ascii_case("NUMPAGES"),
        FieldKind::DocumentStructure(kind) => kind.eq_ignore_ascii_case("SECTIONPAGES"),
        _ => false,
    }
}

fn preserves_computed_empty_field_instruction(instruction: &str) -> bool {
    match FieldKind::from_instruction(instruction) {
        FieldKind::TocEntry => super::fields::supports_toc_entry_field_syntax(instruction),
        FieldKind::ReferenceIndex(_) => {
            super::fields::supports_reference_index_marker_syntax(instruction)
        }
        _ => false,
    }
}

fn empty_simple_field_run(
    instruction: String,
    unsupported_reason: Option<FieldUnsupportedReason>,
) -> Run {
    Run {
        text: String::new(),
        field: FieldRole::Simple { instruction },
        field_unsupported_reason: unsupported_reason,
        ..Default::default()
    }
}

/// Collected `<w:pPr>` properties.
#[derive(Default)]
struct PPr {
    style_id: Option<String>,
    num: Option<(String, u8)>,
    jc: Option<Jc>,
    outline: Option<u8>,
    layout: ParagraphLayoutProps,
    indent: Indent,
    indent_start_pt: Option<f32>,
    indent_end_pt: Option<f32>,
    bidi: Option<bool>,
    keep_next: Option<bool>,
    keep_lines: Option<bool>,
    widow_control: Option<bool>,
    tab_stops: Vec<TabStop>,
    section: Option<ParsedSectionSetup>,
    had_inline_marker_risk: bool,
}

fn read_runs_container_with_complex(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    link: Option<&str>,
    depth: u32,
    preserve_empty_runs: bool,
) -> Vec<Run> {
    let mut runs = Vec::new();
    let mut complex_field = ComplexFieldTracker {
        preserve_empty_runs,
        ..ComplexFieldTracker::default()
    };
    append_runs_container_with_complex(
        r,
        ctx,
        paragraph_style_id,
        link,
        depth,
        &mut runs,
        &mut complex_field,
    );
    runs
}

fn append_runs_container_with_complex(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    link: Option<&str>,
    depth: u32,
    runs: &mut Vec<Run>,
    complex_field: &mut ComplexFieldTracker,
) {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return;
    }
    loop {
        if ctx.text_budget_exceeded() {
            break;
        }
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"r" => {
                    read_run_into(
                        r,
                        ctx,
                        paragraph_style_id,
                        link,
                        depth + 1,
                        Some(complex_field),
                        runs,
                    );
                    complex_field.apply_pending(runs);
                }
                b"hyperlink" => {
                    let start = runs.len();
                    read_hyperlink_into(r, &e, ctx, paragraph_style_id, depth, runs);
                    mark_complex_field_result_runs(complex_field, runs, start);
                }
                b"fldSimple" => {
                    ctx.mark_inline_note_ref_ineligible();
                    let start = runs.len();
                    runs.extend(read_fldsimple(r, &e, ctx, paragraph_style_id, depth));
                    mark_complex_field_result_runs(complex_field, runs, start);
                }
                b"sdt" => append_content_control_runs_with_complex(
                    r,
                    ctx,
                    paragraph_style_id,
                    link,
                    depth + 1,
                    runs,
                    complex_field,
                ),
                b"customXml" | b"ins" | b"moveTo" | b"smartTag" | b"sdtContent" | b"bdo"
                | b"dir" => append_runs_container_with_complex(
                    r,
                    ctx,
                    paragraph_style_id,
                    link,
                    depth + 1,
                    runs,
                    complex_field,
                ),
                b"AlternateContent" => {
                    ctx.mark_inline_note_ref_ineligible();
                    append_alternate_content_runs_with_complex(
                        r,
                        ctx,
                        paragraph_style_id,
                        link,
                        depth + 1,
                        runs,
                        complex_field,
                    );
                }
                other => {
                    if !matches!(
                        other,
                        b"del"
                            | b"moveFrom"
                            | b"proofErr"
                            | b"permStart"
                            | b"permEnd"
                            | b"commentRangeStart"
                            | b"commentRangeEnd"
                            | b"bookmarkStart"
                            | b"bookmarkEnd"
                    ) {
                        ctx.mark_inline_note_ref_ineligible();
                    }
                    skip_subtree(r);
                }
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"fldSimple" => {
                ctx.mark_inline_note_ref_ineligible();
                let start = runs.len();
                push_empty_fldsimple_run(runs, &e, ctx);
                mark_complex_field_result_runs(complex_field, runs, start);
            }
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn append_content_control_runs_with_complex(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    link: Option<&str>,
    depth: u32,
    runs: &mut Vec<Run>,
    complex_field: &mut ComplexFieldTracker,
) {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return;
    }
    let start = runs.len();
    let mut control = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"sdtPr" => control = read_content_control_pr(r),
                b"sdtContent" => append_runs_container_with_complex(
                    r,
                    ctx,
                    paragraph_style_id,
                    link,
                    depth + 1,
                    runs,
                    complex_field,
                ),
                b"r" => {
                    read_run_into(
                        r,
                        ctx,
                        paragraph_style_id,
                        link,
                        depth + 1,
                        Some(complex_field),
                        runs,
                    );
                    complex_field.apply_pending(runs);
                }
                b"hyperlink" => {
                    let start = runs.len();
                    read_hyperlink_into(r, &e, ctx, paragraph_style_id, depth, runs);
                    mark_complex_field_result_runs(complex_field, runs, start);
                }
                b"fldSimple" => {
                    ctx.mark_inline_note_ref_ineligible();
                    let start = runs.len();
                    runs.extend(read_fldsimple(r, &e, ctx, paragraph_style_id, depth));
                    mark_complex_field_result_runs(complex_field, runs, start);
                }
                b"sdt" => append_content_control_runs_with_complex(
                    r,
                    ctx,
                    paragraph_style_id,
                    link,
                    depth + 1,
                    runs,
                    complex_field,
                ),
                b"customXml" | b"ins" | b"moveTo" | b"smartTag" | b"bdo" | b"dir" => {
                    append_runs_container_with_complex(
                        r,
                        ctx,
                        paragraph_style_id,
                        link,
                        depth + 1,
                        runs,
                        complex_field,
                    )
                }
                b"AlternateContent" => {
                    ctx.mark_inline_note_ref_ineligible();
                    append_content_control_runs_alternate_content_with_complex(
                        r,
                        ctx,
                        paragraph_style_id,
                        link,
                        depth + 1,
                        &mut ContentControlSink {
                            control: &mut control,
                            runs: &mut *runs,
                            complex_field: &mut *complex_field,
                        },
                    );
                }
                other => {
                    if !matches!(
                        other,
                        b"del"
                            | b"moveFrom"
                            | b"proofErr"
                            | b"permStart"
                            | b"permEnd"
                            | b"commentRangeStart"
                            | b"commentRangeEnd"
                            | b"bookmarkStart"
                            | b"bookmarkEnd"
                    ) {
                        ctx.mark_inline_note_ref_ineligible();
                    }
                    skip_subtree(r);
                }
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"fldSimple" => {
                ctx.mark_inline_note_ref_ineligible();
                let start = runs.len();
                push_empty_fldsimple_run(runs, &e, ctx);
                mark_complex_field_result_runs(complex_field, runs, start);
            }
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    apply_content_control(&mut runs[start..], control);
}

/// Content-control accumulation state threaded through the `AlternateContent`
/// readers under an `sdt`: the authored control being built, the runs collected
/// so far, and the complex-field tracker. Bundled so these readers pass one
/// borrow instead of three.
struct ContentControlSink<'a> {
    control: &'a mut Option<AuthoredContentControl>,
    runs: &'a mut Vec<Run>,
    complex_field: &'a mut ComplexFieldTracker,
}

fn append_content_control_runs_alternate_content_with_complex(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    link: Option<&str>,
    depth: u32,
    sink: &mut ContentControlSink<'_>,
) {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return;
    }
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        append_content_control_runs_alternate_content_branch_with_complex(
                            r,
                            ctx,
                            paragraph_style_id,
                            link,
                            depth + 1,
                            sink,
                            name,
                        );
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn append_content_control_runs_alternate_content_branch_with_complex(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    link: Option<&str>,
    depth: u32,
    sink: &mut ContentControlSink<'_>,
    branch: &[u8],
) {
    let control = &mut *sink.control;
    let runs = &mut *sink.runs;
    let complex_field = &mut *sink.complex_field;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"sdtPr" => *control = read_content_control_pr(r),
                b"sdtContent" => append_runs_container_with_complex(
                    r,
                    ctx,
                    paragraph_style_id,
                    link,
                    depth + 1,
                    runs,
                    complex_field,
                ),
                b"r" => {
                    read_run_into(
                        r,
                        ctx,
                        paragraph_style_id,
                        link,
                        depth + 1,
                        Some(complex_field),
                        runs,
                    );
                    complex_field.apply_pending(runs);
                }
                b"hyperlink" => {
                    let start = runs.len();
                    read_hyperlink_into(r, &e, ctx, paragraph_style_id, depth, runs);
                    mark_complex_field_result_runs(complex_field, runs, start);
                }
                b"fldSimple" => {
                    ctx.mark_inline_note_ref_ineligible();
                    let start = runs.len();
                    runs.extend(read_fldsimple(r, &e, ctx, paragraph_style_id, depth));
                    mark_complex_field_result_runs(complex_field, runs, start);
                }
                b"sdt" => append_content_control_runs_with_complex(
                    r,
                    ctx,
                    paragraph_style_id,
                    link,
                    depth + 1,
                    runs,
                    complex_field,
                ),
                b"customXml" | b"ins" | b"moveTo" | b"smartTag" | b"bdo" | b"dir" => {
                    append_runs_container_with_complex(
                        r,
                        ctx,
                        paragraph_style_id,
                        link,
                        depth + 1,
                        runs,
                        complex_field,
                    )
                }
                b"AlternateContent" => append_content_control_runs_alternate_content_with_complex(
                    r,
                    ctx,
                    paragraph_style_id,
                    link,
                    depth + 1,
                    &mut ContentControlSink {
                        control: &mut *control,
                        runs: &mut *runs,
                        complex_field: &mut *complex_field,
                    },
                ),
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"fldSimple" => {
                let start = runs.len();
                push_empty_fldsimple_run(runs, &e, ctx);
                mark_complex_field_result_runs(complex_field, runs, start);
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn append_alternate_content_runs_with_complex(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    link: Option<&str>,
    depth: u32,
    runs: &mut Vec<Run>,
    complex_field: &mut ComplexFieldTracker,
) {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return;
    }
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"Choice" | b"Fallback" if !took => {
                    took = true;
                    append_runs_container_with_complex(
                        r,
                        ctx,
                        paragraph_style_id,
                        link,
                        depth + 1,
                        runs,
                        complex_field,
                    );
                }
                _ => skip_subtree(r),
            },
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_content_control_pr(r: &mut Xml<'_>) -> Option<AuthoredContentControl> {
    let mut control = AuthoredContentControl::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_content_control_pr_alternate_content(r, &mut control);
            }
            Ok(Event::Start(e)) => {
                read_content_control_pr_item(&mut control, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => read_content_control_pr_item(&mut control, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sdtPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    content_control_if_present(control)
}

fn read_content_control_pr_alternate_content(
    r: &mut Xml<'_>,
    control: &mut AuthoredContentControl,
) {
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        read_content_control_pr_alternate_content_branch(r, control, name);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_content_control_pr_alternate_content_branch(
    r: &mut Xml<'_>,
    control: &mut AuthoredContentControl,
    branch: &[u8],
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_content_control_pr_alternate_content(r, control);
            }
            Ok(Event::Start(e)) => {
                read_content_control_pr_item(control, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => read_content_control_pr_item(control, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_content_control_pr_item(control: &mut AuthoredContentControl, e: &BytesStart<'_>) {
    match local(e.name().as_ref()) {
        b"alias" => control.alias = attr_local_trimmed(e, b"val"),
        b"tag" => control.tag = attr_local_trimmed(e, b"val"),
        b"dataBinding" => {
            control.data_binding_xpath = attr_local_trimmed(e, b"xpath");
            control.data_binding_store_item_id = attr_local_trimmed(e, b"storeItemID");
        }
        _ => {}
    }
}

fn content_control_if_present(control: AuthoredContentControl) -> Option<AuthoredContentControl> {
    (control.alias.is_some()
        || control.tag.is_some()
        || control.data_binding_xpath.is_some()
        || control.data_binding_store_item_id.is_some())
    .then_some(control)
}

fn apply_content_control(runs: &mut [Run], control: Option<AuthoredContentControl>) {
    let Some(control) = control else {
        return;
    };
    for run in runs {
        if run.content_control.is_none() {
            run.content_control = Some(control.clone());
        }
    }
}

/// Read `<w:pPr>` properties (flattening `w:numPr`'s `w:ilvl`/`w:numId`).
fn read_ppr(r: &mut Xml<'_>, depth: u32) -> PPr {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return PPr::default();
    }
    let mut pp = PPr::default();
    let mut num_id: Option<String> = None;
    let mut ilvl: u8 = 0;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                read_ppr_child(r, &mut pp, &e, &mut num_id, &mut ilvl, depth, true)
            }
            Ok(Event::Empty(e)) => {
                read_ppr_child(r, &mut pp, &e, &mut num_id, &mut ilvl, depth, false)
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"pPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if let Some(id) = num_id {
        pp.num = Some((id, ilvl));
    }
    pp
}

fn is_ppr_leaf(name: &[u8]) -> bool {
    matches!(
        name,
        b"pStyle"
            | b"jc"
            | b"outlineLvl"
            | b"pageBreakBefore"
            | b"bidi"
            | b"keepNext"
            | b"keepLines"
            | b"widowControl"
            | b"spacing"
            | b"ind"
            | b"shd"
    )
}

fn read_ppr_child(
    r: &mut Xml<'_>,
    pp: &mut PPr,
    e: &BytesStart<'_>,
    num_id: &mut Option<String>,
    ilvl: &mut u8,
    depth: u32,
    is_start: bool,
) {
    match local(e.name().as_ref()) {
        b"pPrChange" if is_start => {
            pp.had_inline_marker_risk = true;
            skip_subtree(r);
        }
        b"AlternateContent" if is_start => {
            pp.had_inline_marker_risk = true;
            read_ppr_alternate_content(r, pp, num_id, ilvl, depth + 1);
        }
        b"sectPr" if is_start => pp.section = Some(read_sect_pr(r, depth + 1)),
        b"sectPr" => pp.section = Some(ParsedSectionSetup::default()),
        b"numPr" if is_start => read_num_pr(r, num_id, ilvl, depth + 1),
        b"tabs" if is_start => {
            pp.had_inline_marker_risk = true;
            read_ppr_tabs(r, pp, depth + 1);
        }
        b"tab" => {
            pp.had_inline_marker_risk = true;
            if is_start {
                skip_subtree(r);
            }
        }
        name if is_ppr_leaf(name) => {
            read_ppr_item(pp, e, num_id, ilvl);
            if is_start {
                skip_subtree(r);
            }
        }
        _ if is_start => skip_subtree(r),
        _ => {}
    }
}

fn read_num_pr(r: &mut Xml<'_>, num_id: &mut Option<String>, ilvl: &mut u8, depth: u32) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    read_num_pr_content(r, num_id, ilvl, b"numPr", depth);
}

pub(crate) fn read_num_pr_content(
    r: &mut Xml<'_>,
    num_id: &mut Option<String>,
    ilvl: &mut u8,
    end: &[u8],
    depth: u32,
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"AlternateContent" => {
                    read_num_pr_alternate_content(r, num_id, ilvl, depth + 1);
                }
                b"ilvl" | b"numId" => {
                    apply_num_pr_child(&e, num_id, ilvl);
                    skip_subtree(r);
                }
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) if matches!(local(e.name().as_ref()), b"ilvl" | b"numId") => {
                apply_num_pr_child(&e, num_id, ilvl);
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn apply_num_pr_child(e: &BytesStart<'_>, num_id: &mut Option<String>, ilvl: &mut u8) {
    match local(e.name().as_ref()) {
        b"ilvl" => {
            if let Some(value) = attr_u8(e, b"val") {
                *ilvl = value;
            }
        }
        b"numId" => *num_id = attr_local_trimmed(e, b"val"),
        _ => {}
    }
}

fn read_num_pr_alternate_content(
    r: &mut Xml<'_>,
    num_id: &mut Option<String>,
    ilvl: &mut u8,
    depth: u32,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        read_num_pr_content(r, num_id, ilvl, name, depth);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if !took && matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_ppr_tabs(r: &mut Xml<'_>, pp: &mut PPr, depth: u32) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    read_ppr_tabs_content(r, pp, b"tabs", depth);
}

fn read_ppr_tabs_content(r: &mut Xml<'_>, pp: &mut PPr, end: &[u8], depth: u32) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"AlternateContent" => read_ppr_tabs_alternate_content(r, pp, depth + 1),
                b"tab" => {
                    push_ppr_tab_stop(pp, &e);
                    skip_subtree(r);
                }
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"tab" => {
                push_ppr_tab_stop(pp, &e);
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn push_ppr_tab_stop(pp: &mut PPr, e: &BytesStart<'_>) {
    if pp.tab_stops.len() < MAX_TAB_STOPS {
        if let Some(tab) = super::styles::tab_stop(e) {
            pp.tab_stops.push(tab);
        }
    }
}

fn read_ppr_tabs_alternate_content(r: &mut Xml<'_>, pp: &mut PPr, depth: u32) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        read_ppr_tabs_content(r, pp, name, depth);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if !took && matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_ppr_alternate_content(
    r: &mut Xml<'_>,
    pp: &mut PPr,
    num_id: &mut Option<String>,
    ilvl: &mut u8,
    depth: u32,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        read_ppr_alternate_content_branch(r, pp, num_id, ilvl, name, depth);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if !took && matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_ppr_alternate_content_branch(
    r: &mut Xml<'_>,
    pp: &mut PPr,
    num_id: &mut Option<String>,
    ilvl: &mut u8,
    branch: &[u8],
    depth: u32,
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => read_ppr_child(r, pp, &e, num_id, ilvl, depth, true),
            Ok(Event::Empty(e)) => read_ppr_child(r, pp, &e, num_id, ilvl, depth, false),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_ppr_item(pp: &mut PPr, e: &BytesStart<'_>, num_id: &mut Option<String>, ilvl: &mut u8) {
    match local(e.name().as_ref()) {
        b"pStyle" => {
            pp.style_id = attr_local_cow(e, b"val").map(|value| value.trim().to_owned());
        }
        b"ilvl" => {
            if let Some(v) = attr_u8(e, b"val") {
                *ilvl = v;
            }
        }
        b"numId" => *num_id = attr_local_trimmed(e, b"val"),
        b"jc" => pp.jc = Jc::from_element(e),
        b"outlineLvl" => pp.outline = attr_u8(e, b"val"),
        b"bidi" => pp.bidi = Some(attr_toggle(e, b"val")),
        b"keepNext" => pp.keep_next = Some(attr_toggle(e, b"val")),
        b"keepLines" => pp.keep_lines = Some(attr_toggle(e, b"val")),
        b"widowControl" => pp.widow_control = Some(attr_toggle(e, b"val")),
        b"pageBreakBefore" | b"spacing" | b"shd" => {
            apply_paragraph_layout_child(&mut pp.layout, e);
        }
        b"ind" => {
            let mut left = None;
            let mut right = None;
            let mut start = None;
            let mut end = None;
            let mut hanging_chars = None;
            let mut hanging = None;
            let mut first_line_chars = None;
            let mut first_line = None;
            for attr in e.attributes().with_checks(false).flatten() {
                let key = local(attr.key.as_ref());
                let Ok(val) = attr
                    .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
                else {
                    continue;
                };
                match key {
                    b"left" if left.is_none() => left = Some(val),
                    b"right" if right.is_none() => right = Some(val),
                    b"start" if start.is_none() => start = Some(val),
                    b"end" if end.is_none() => end = Some(val),
                    b"hangingChars" if hanging_chars.is_none() => hanging_chars = Some(val),
                    b"hanging" if hanging.is_none() => hanging = Some(val),
                    b"firstLineChars" if first_line_chars.is_none() => first_line_chars = Some(val),
                    b"firstLine" if first_line.is_none() => first_line = Some(val),
                    _ => {}
                }
            }
            pp.indent.left_pt = left.as_deref().and_then(twips_to_pt);
            pp.indent.right_pt = right.as_deref().and_then(twips_to_pt);
            pp.indent_start_pt = start.as_deref().and_then(twips_to_pt);
            pp.indent_end_pt = end.as_deref().and_then(twips_to_pt);
            super::styles::apply_paragraph_first_line_indent_values(
                &mut pp.layout,
                hanging_chars.as_deref(),
                hanging.as_deref(),
                first_line_chars.as_deref(),
                first_line.as_deref(),
            );
        }
        b"tab" if pp.tab_stops.len() < MAX_TAB_STOPS => {
            if let Some(tab) = super::styles::tab_stop(e) {
                pp.tab_stops.push(tab);
            }
        }
        _ => {}
    }
}

#[derive(Default)]
struct ParsedSectionSetup {
    setup: SectionSetup,
    column_gap_pt: Option<f32>,
    column_layout: Option<SectionColumnLayoutHints>,
    column_separator: bool,
    column_rtl: bool,
}

fn read_sect_pr(r: &mut Xml<'_>, depth: u32) -> ParsedSectionSetup {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return ParsedSectionSetup::default();
    }
    let mut section = ParsedSectionSetup::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_sect_pr_alternate_content(r, &mut section, depth + 1);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"cols" => {
                apply_parsed_section_columns(&mut section, read_section_columns_element(r, &e));
            }
            Ok(Event::Start(e)) if is_sect_pr_leaf(local(e.name().as_ref())) => {
                apply_sect_pr_child(&mut section, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) if is_sect_pr_leaf(local(e.name().as_ref())) => {
                apply_sect_pr_child(&mut section, &e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sectPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    section
}

fn read_sect_pr_alternate_content(r: &mut Xml<'_>, section: &mut ParsedSectionSetup, depth: u32) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        read_sect_pr_alternate_content_branch(r, section, name, depth);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if !took && matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_sect_pr_alternate_content_branch(
    r: &mut Xml<'_>,
    section: &mut ParsedSectionSetup,
    branch: &[u8],
    depth: u32,
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_sect_pr_alternate_content(r, section, depth + 1);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"cols" => {
                apply_parsed_section_columns(section, read_section_columns_element(r, &e));
            }
            Ok(Event::Start(e)) if is_sect_pr_leaf(local(e.name().as_ref())) => {
                apply_sect_pr_child(section, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) if is_sect_pr_leaf(local(e.name().as_ref())) => {
                apply_sect_pr_child(section, &e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn is_sect_pr_leaf(name: &[u8]) -> bool {
    matches!(
        name,
        b"pgSz"
            | b"type"
            | b"pgMar"
            | b"pgNumType"
            | b"cols"
            | b"textDirection"
            | b"docGrid"
            | b"titlePg"
            | b"bidi"
    )
}

fn apply_sect_pr_child(section: &mut ParsedSectionSetup, e: &BytesStart<'_>) {
    match local(e.name().as_ref()) {
        b"pgSz" => {
            if let Some(size) = section_page_size(e) {
                apply_section_page_size(&mut section.setup.page, size);
            }
        }
        b"type" => {
            section.setup.section_break =
                attr_local(e, b"val").and_then(|value| SectionBreakKind::from_wml_value(&value));
        }
        b"pgMar" => {
            apply_section_page_margins(&mut section.setup.page, section_page_margins(e));
        }
        b"pgNumType" => {
            section.setup.page_number_start = section_page_number_start(e);
            section.setup.page_number_format = section_page_number_format(e);
        }
        b"cols" => {
            apply_parsed_section_columns(section, section_columns_from_attrs(e));
        }
        b"textDirection" => {
            section.setup.text_direction = section_text_direction(e);
        }
        b"docGrid" => {
            section.setup.doc_grid = doc_grid_from_attrs(e);
        }
        b"titlePg" => {
            section.setup.title_page = toggle_on(attr_local(e, b"val"));
        }
        b"bidi" => {
            section.column_rtl = toggle_on(attr_local(e, b"val"));
        }
        _ => {}
    }
}

fn apply_parsed_section_columns(section: &mut ParsedSectionSetup, columns: ParsedSectionColumns) {
    section.setup.columns = columns.count;
    section.column_gap_pt = columns.gap_pt;
    section.column_layout = columns.layout;
    section.column_separator = columns.separator;
}

fn computed_dynamic_field_result(instruction: &str, ctx: &Ctx<'_>) -> Option<String> {
    if matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Dynamic(kind) if kind == "="
    ) {
        let index = {
            let mut cursor = ctx.formula_field_cursor.borrow_mut();
            let index = *cursor;
            *cursor += 1;
            index
        };
        match ctx.table_formula_context.result(index) {
            TableFormulaResult::Computed(result) => {
                ctx.last_formula_field_used_table_context.set(true);
                return Some(result);
            }
            TableFormulaResult::Refused => return None,
            TableFormulaResult::NotTable => {}
        }
        let field_bookmarks = ctx.field_bookmarks.borrow();
        return super::fields::computed_formula_result_with_bookmark_context(
            instruction,
            ctx.ref_targets,
            &field_bookmarks,
        );
    }
    if matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Dynamic(kind) if kind == "IF" || kind == "COMPARE"
    ) {
        let field_bookmarks = ctx.field_bookmarks.borrow();
        return super::fields::computed_if_compare_result_with_bookmark_context(
            instruction,
            ctx.ref_targets,
            &field_bookmarks,
        );
    }
    if matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Dynamic(kind) if kind == "NEXTIF" || kind == "SKIPIF"
    ) {
        let field_bookmarks = ctx.field_bookmarks.borrow();
        return super::fields::computed_merge_control_result_with_bookmark_context(
            instruction,
            ctx.ref_targets,
            &field_bookmarks,
        );
    }
    let field_bookmarks = ctx.field_bookmarks.borrow();
    super::fields::computed_dynamic_result_with_bookmarks(instruction, &field_bookmarks)
}

fn ref_field_positions(
    instruction: &str,
    ctx: &Ctx<'_>,
) -> (
    Option<super::fields::RefFieldPosition>,
    Option<super::fields::NoteRefFieldPosition>,
) {
    if FieldKind::from_instruction(instruction) != FieldKind::Ref {
        return (None, None);
    }
    let index = {
        let mut cursor = ctx.ref_field_cursor.borrow_mut();
        let index = *cursor;
        *cursor += 1;
        index
    };
    (
        ctx.ref_position_context.field_position(index),
        ctx.note_ref_context.ref_field_position(index),
    )
}

fn apply_sequence_heading_scope(pp: &PPr, ctx: &Ctx<'_>, applied: &mut bool) {
    if *applied {
        return;
    }
    let Some(level) = sequence_heading_level(pp, ctx.styles) else {
        return;
    };
    let mut counts = ctx.sequence_heading_counts.borrow_mut();
    counts[usize::from(level - 1)] = counts[usize::from(level - 1)].saturating_add(1);
    *applied = true;
}

fn sequence_heading_level(pp: &PPr, styles: &Styles) -> Option<u8> {
    match pp.outline {
        Some(level) if level <= 8 => Some(level + 1),
        Some(_) => None,
        None => pp
            .style_id
            .as_deref()
            .and_then(|style_id| styles.heading_level(style_id)),
    }
}

/// Extract a URL from a `HYPERLINK "…"` field instruction (matches the `.doc`
/// field-code parser).
pub(crate) fn hyperlink_instr_url(instr: &str) -> Option<String> {
    crate::annotation::hyperlink_field_url(instr)
}

/// Resolve paragraph-level properties (heading level, alignment, list) from the
/// collected `w:pPr` fields — mirroring `assemble.rs::take_paragraph` precedence
/// (explicit outline level wins; a heading suppresses list rendering).
fn resolve_tab_stops(changes: impl IntoIterator<Item = TabStop>) -> Vec<TabStop> {
    let mut resolved: Vec<TabStop> = Vec::new();
    for change in changes {
        resolved.retain(|stop| (stop.position_pt - change.position_pt).abs() >= 0.01);
        if change.alignment != TabAlignment::Clear && resolved.len() < MAX_TAB_STOPS {
            resolved.push(change);
        }
    }
    resolved.sort_by(|left, right| left.position_pt.total_cmp(&right.position_pt));
    resolved
}

fn finalize_paragraph(
    runs: Vec<Run>,
    pp: PPr,
    ctx: &Ctx<'_>,
) -> (
    Paragraph,
    PaginationHint,
    Vec<TabStop>,
    Option<LineSpacingHint>,
) {
    let PPr {
        style_id,
        num,
        jc,
        outline,
        layout: direct_layout,
        mut indent,
        indent_start_pt,
        indent_end_pt,
        bidi,
        keep_next,
        keep_lines,
        widow_control,
        tab_stops,
        section: _,
        had_inline_marker_risk: _,
    } = pp;
    let inherited = ctx.styles.paragraph_props_ref(style_id.as_deref());
    let mut resolved_layout = inherited.layout;
    resolved_layout.overlay(direct_layout);
    let resolved_tab_stops =
        resolve_tab_stops(inherited.tab_stops.iter().copied().chain(tab_stops));
    let pagination = PaginationHint {
        keep_next: keep_next.or(inherited.keep_next).unwrap_or(false),
        keep_lines: keep_lines.or(inherited.keep_lines).unwrap_or(false),
        widow_control: widow_control.or(inherited.widow_control).unwrap_or(true),
        after_blank: false,
    };
    // A paragraph style may declare list membership; the paragraph's own
    // `w:numPr` wins when it has one.
    let num = num.or_else(|| inherited.num.clone());
    let bidi = bidi.or(inherited.bidi).unwrap_or(false);
    let jc = jc.or(inherited.jc);
    let direct_logical_left = if bidi { indent_end_pt } else { indent_start_pt };
    let direct_logical_right = if bidi { indent_start_pt } else { indent_end_pt };
    let inherited_logical_left = if bidi {
        inherited.indent_end_pt
    } else {
        inherited.indent_start_pt
    };
    let inherited_logical_right = if bidi {
        inherited.indent_start_pt
    } else {
        inherited.indent_end_pt
    };
    indent.left_pt = indent
        .left_pt
        .or(direct_logical_left)
        .or(inherited.indent_left_pt)
        .or(inherited_logical_left);
    indent.right_pt = indent
        .right_pt
        .or(direct_logical_right)
        .or(inherited.indent_right_pt)
        .or(inherited_logical_right);
    resolved_layout.apply_indent(&mut indent);
    // A heading is determined by its style. `w:outlineLvl` records an outline
    // position only, which Word also sets on ordinary body paragraphs, so it no
    // longer promotes a paragraph to a heading on its own.
    let heading_level = style_id
        .as_deref()
        .and_then(|s| ctx.styles.heading_level(s));
    let style_name = style_id
        .as_deref()
        .and_then(|s| ctx.styles.name(s))
        .map(str::to_string);
    let style_id = style_id.filter(|style_id| !style_id.is_empty());
    let align = Jc::resolve_align(jc, bidi);
    // A heading takes precedence over list-item rendering. `numId == "0"` is the
    // OOXML "no list" sentinel.
    let list = if heading_level.is_some() {
        None
    } else {
        match num {
            Some((num_id, ilvl)) if num_id != "0" => {
                let ordered = ctx.numbering.ordered(&num_id, ilvl).unwrap_or(true);
                // Advance the live counters (document order) and format the label.
                let label = {
                    let mut map = ctx.counters.borrow_mut();
                    let c = map.entry(num_id.clone()).or_insert([0; 9]);
                    ctx.numbering.label(&num_id, ilvl, c).unwrap_or_default()
                };
                Some(ListInfo {
                    level: ilvl,
                    ordered,
                    label,
                })
            }
            _ => None,
        }
    };
    let spacing = resolved_layout.spacing();
    let line_spacing = resolved_layout.line_spacing_hint();
    let shading = resolved_layout.shading();
    let page_break_before = resolved_layout.page_break_before();
    let paragraph = Paragraph {
        props: ParaProps {
            style_id,
            style_name,
            heading_level,
            align,
            outline_level: outline,
            list,
            spacing,
            indent,
            shading,
            page_break_before,
            bidi,
        },
        runs,
    };
    (paragraph, pagination, resolved_tab_stops, line_spacing)
}

const DEFAULT_HORIZONTAL_CELL_MARGIN_TWIPS: u32 = 115;

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CellMarginSpec {
    top: Option<u32>,
    trailing: Option<u32>,
    bottom: Option<u32>,
    leading: Option<u32>,
}

#[derive(Clone, Copy, Default)]
struct MarginDeclaration {
    present: bool,
    value: Option<u32>,
}

impl MarginDeclaration {
    fn record(&mut self, value: Option<u32>) {
        self.present = true;
        if value.is_some() {
            self.value = value;
        }
    }
}

#[derive(Clone, Copy, Default)]
struct ParsedCellMargins {
    top: Option<u32>,
    legacy_trailing: Option<u32>,
    trailing: MarginDeclaration,
    bottom: Option<u32>,
    legacy_leading: Option<u32>,
    leading: MarginDeclaration,
}

impl ParsedCellMargins {
    fn finish(self) -> CellMarginSpec {
        CellMarginSpec {
            top: self.top,
            trailing: if self.trailing.present {
                self.trailing.value
            } else {
                self.legacy_trailing
            },
            bottom: self.bottom,
            leading: if self.leading.present {
                self.leading.value
            } else {
                self.legacy_leading
            },
        }
    }
}

impl CellMarginSpec {
    pub(crate) fn overlay(&mut self, other: Self) {
        if other.top.is_some() {
            self.top = other.top;
        }
        if other.trailing.is_some() {
            self.trailing = other.trailing;
        }
        if other.bottom.is_some() {
            self.bottom = other.bottom;
        }
        if other.leading.is_some() {
            self.leading = other.leading;
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        self.top.is_none()
            && self.trailing.is_none()
            && self.bottom.is_none()
            && self.leading.is_none()
    }

    #[cfg(test)]
    pub(crate) fn logical_values(self) -> (Option<u32>, Option<u32>, Option<u32>, Option<u32>) {
        (self.top, self.trailing, self.bottom, self.leading)
    }
}

fn resolve_cell_margins(
    style: CellMarginSpec,
    table: CellMarginSpec,
    cell: CellMarginSpec,
    bidi_visual: bool,
) -> CellMargins {
    // ECMA-376 §17.4.43: omitted tblCellMar still uses the per-side defaults:
    // zero top/bottom (§17.4.76/§17.4.5), 115 twips leading/trailing. Resolve
    // these even when no table, style, row, or cell declares any margins.
    let mut effective = CellMarginSpec {
        top: Some(0),
        trailing: Some(DEFAULT_HORIZONTAL_CELL_MARGIN_TWIPS),
        bottom: Some(0),
        leading: Some(DEFAULT_HORIZONTAL_CELL_MARGIN_TWIPS),
    };
    effective.overlay(style);
    effective.overlay(table);
    effective.overlay(cell);
    let top = effective.top.unwrap_or(0);
    let trailing = effective
        .trailing
        .unwrap_or(DEFAULT_HORIZONTAL_CELL_MARGIN_TWIPS);
    let bottom = effective.bottom.unwrap_or(0);
    let leading = effective
        .leading
        .unwrap_or(DEFAULT_HORIZONTAL_CELL_MARGIN_TWIPS);
    let (right, left) = if bidi_visual {
        (leading, trailing)
    } else {
        (trailing, leading)
    };
    CellMargins {
        top,
        right,
        bottom,
        left,
    }
}

#[derive(Clone, Copy)]
enum CellStyleRegionSpec {
    Named(NamedCellStyleRegions),
    Transitional(TableCellStyleRegions),
}

impl CellStyleRegionSpec {
    fn resolve(self, bidi_visual: bool) -> TableCellStyleRegions {
        match self {
            Self::Transitional(regions) => regions,
            Self::Named(named) => named.resolve(bidi_visual),
        }
    }
}

#[derive(Clone, Copy, Default)]
struct NamedCellStyleRegions {
    regions: TableCellStyleRegions,
    first_row_last_column: bool,
    first_row_first_column: bool,
    last_row_last_column: bool,
    last_row_first_column: bool,
}

impl NamedCellStyleRegions {
    fn resolve(self, bidi_visual: bool) -> TableCellStyleRegions {
        let mut regions = self.regions;
        if bidi_visual {
            regions.north_west = self.first_row_last_column;
            regions.north_east = self.first_row_first_column;
            regions.south_west = self.last_row_last_column;
            regions.south_east = self.last_row_first_column;
        } else {
            regions.north_west = self.first_row_first_column;
            regions.north_east = self.first_row_last_column;
            regions.south_west = self.last_row_first_column;
            regions.south_east = self.last_row_last_column;
        }
        regions
    }
}

/// A streamed cell before vertical-merge resolution.
struct CellRaw {
    blocks: Vec<Block>,
    pagination: Vec<Option<PaginationHint>>,
    line_spacing: Vec<Option<LineSpacingHint>>,
    nested_tables: Vec<Option<TablePaginationHints>>,
    tab_stops: Vec<Vec<TabStop>>,
    column_break_offsets: Vec<Vec<usize>>,
    blank_paragraphs: Vec<BlankParagraphWriteHint>,
    col_span: u16,
    vmerge: VMerge,
    shading: Option<Color>,
    shading_declared: bool,
    valign: VCell,
    valign_declared: bool,
    width_pct: Option<f32>,
    width_pct_declared: bool,
    margins: CellMarginSpec,
    style_regions: Option<CellStyleRegionSpec>,
    leading_keep_next: bool,
}

struct RowRaw {
    cells: Vec<CellRaw>,
    props: RowProps,
}

#[derive(Clone, Copy, Default)]
struct RowProps {
    header: Option<bool>,
    cant_split: Option<bool>,
    height: Option<Option<TableRowHeightHint>>,
    style_regions: Option<TableRowStyleRegions>,
    cell_margins: Option<CellMarginSpec>,
}

impl RowProps {
    fn merge(&mut self, other: Self) {
        if other.header.is_some() {
            self.header = other.header;
        }
        if other.cant_split.is_some() {
            self.cant_split = other.cant_split;
        }
        if other.height.is_some() {
            self.height = other.height;
        }
        if other.style_regions.is_some() {
            self.style_regions = other.style_regions;
        }
        self.overlay_cell_margins(other.cell_margins);
    }

    fn overlay_cell_margins(&mut self, other: Option<CellMarginSpec>) {
        let Some(other) = other else {
            return;
        };
        if let Some(current) = &mut self.cell_margins {
            current.overlay(other);
        } else {
            self.cell_margins = Some(other);
        }
    }

    fn pagination(
        self,
        style_cant_split: Option<bool>,
        style_height: Option<TableRowHeightHint>,
        keep_next: bool,
    ) -> TableRowPaginationHint {
        TableRowPaginationHint {
            cant_split: self.cant_split.or(style_cant_split).unwrap_or(false),
            keep_next,
            height: self.height.unwrap_or(style_height),
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum VMerge {
    None,
    Restart,
    Continue,
}

#[cfg(test)]
mod tests;
