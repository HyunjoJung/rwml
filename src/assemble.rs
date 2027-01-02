//! Second pass: turn the piece table + character/paragraph properties + list
//! tables into the rich [`DocModel`].
//!
//! This never runs for the fast [`crate::Document::text`] path; it is built only
//! when a caller asks for the model or an exporter, or for the content warnings of a
//! document that can contain unmapped symbol-font characters. It decodes the pieces a
//! second time into a CP-aligned `(units, fcs, prms)` stream (each UTF-16 code
//! unit tagged with its source `WordDocument` byte offset and PCD modifier) so
//! character properties can be attached per run.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use encoding_rs::Encoding;

use crate::chpx::{highlight_name, patch_symbols, Chp, ChpxTable, InsertedSymbol, PcdPrm1Patch};
use crate::clx::Piece;
use crate::ffn::{self, Font};
use crate::fib::{self, Fib};
use crate::limits::DocumentLimits;
use crate::list::{Lists, Marker, Numberer};
use crate::model::{
    for_each_image_mut, normalize_field_instruction, Align, Block, CharProps, DocGrid, DocGridType,
    DocMeta, DocModel, DocSetup, FieldRole, FieldUnsupportedReason, Image, Indent, LineSpacingHint,
    ListInfo, PageNumberFormat, PageSetup, PaginationHint, ParaProps, Paragraph,
    RunningSurfaceDistanceHints, SectionBreakKind, SectionColumnHint, SectionColumnLayoutHints,
    SectionSetup, SourceRegion, SourceRegionKind, Spacing, Stats, TableCellLineSpacingHints,
    TableCellPaginationHints, TableRowPaginationHint, TextDirection,
};
#[cfg(any(feature = "docx", feature = "render"))]
use crate::model::{
    RunningBlockPaginationHints, RunningSurfaceLineSpacingHints, RunningSurfacePaginationHints,
    RunningSurfaceTabStopHints, RunningSurfaceTableCellTabStopHints, TabStop,
    TableCellTabStopHints,
};
#[cfg(feature = "docx")]
use crate::model::{
    RunningSurfaceColumnBreakHints, RunningSurfaceParts, TableCellColumnBreakHints,
};
use crate::papx::{
    PapxTable, ParagraphIndentOverrides, ParagraphJustification, ParagraphLineSpacing,
    ParagraphSpacingOverrides,
};
use crate::stsh::StyleSheet;
use crate::symbols::{self, SymbolFont};
use crate::table::{self, CellBuild, RowBuild};
use crate::util::{u16le, u32le};

/// Immutable source structures threaded through legacy model assembly: the decoded
/// `(units, fcs, prms)` stream plus the property/style/font tables. Bundled so the region
/// builders take one borrow instead of a long parallel argument list. The
/// `Numberer` is passed alongside because it is mutated per paragraph.
struct LegacySource<'a> {
    units: &'a [u16],
    fcs: &'a [u32],
    prms: &'a [u16],
    prm1_patches: &'a [Option<PcdPrm1Patch>],
    papx: &'a PapxTable,
    chpx: &'a ChpxTable,
    stylesheet: &'a StyleSheet,
    data: &'a [u8],
    fonts: &'a [Font],
    limits: &'a DocumentLimits,
}

/// Positional descriptor for one region emitted by [`push_legacy_region`]: which CP
/// span of the source stream to assemble and how to tag/keep the resulting blocks.
struct RegionSpec {
    kind: SourceRegionKind,
    source_start_cp: usize,
    source_len_cp: usize,
    source_story_index: Option<usize>,
    include_empty: bool,
    suppress_terminal_page_break: bool,
}

/// Parsed structures needed to build the model, passed to [`build_model`].
pub(crate) struct BuildInputs<'a> {
    pub word: &'a [u8],
    pub table: &'a [u8],
    pub pieces: &'a [Piece],
    pub enc: &'static Encoding,
    pub papx: &'a PapxTable,
    pub chpx: &'a ChpxTable,
    pub prm1_patches: &'a [Option<PcdPrm1Patch>],
    pub stylesheet: &'a StyleSheet,
    pub data: &'a [u8],
    pub fonts: &'a [Font],
    pub fib: &'a Fib,
    pub limits: &'a DocumentLimits,
}

pub(crate) struct LegacyBuildOutput {
    pub(crate) model: DocModel,
    pub(crate) promoted_running_block_ranges: Vec<(usize, usize)>,
    pub(crate) pagination_hints: Vec<PaginationHint>,
    pub(crate) line_spacing_hints: Vec<Option<LineSpacingHint>>,
    #[cfg(any(feature = "docx", feature = "render"))]
    pub(crate) tab_stops: Vec<Vec<TabStop>>,
    #[cfg(feature = "render")]
    pub(crate) render_tab_stops: Vec<Vec<TabStop>>,
    #[cfg(feature = "docx")]
    pub(crate) note_reference_anchors: Vec<Vec<LegacyNoteReferenceAnchor>>,
    pub(crate) column_break_offsets: Vec<Vec<usize>>,
    #[cfg(feature = "docx")]
    pub(crate) table_cell_column_break_offsets: Vec<TableCellColumnBreakHints>,
    pub(crate) section_column_gap_pt: Vec<Option<f32>>,
    pub(crate) final_section_column_gap_pt: Option<f32>,
    pub(crate) section_column_layouts: Vec<Option<SectionColumnLayoutHints>>,
    pub(crate) final_section_column_layout: Option<SectionColumnLayoutHints>,
    pub(crate) section_column_separators: Vec<bool>,
    pub(crate) final_section_column_separator: bool,
    pub(crate) section_column_rtl: Vec<bool>,
    pub(crate) final_section_column_rtl: bool,
    pub(crate) table_row_pagination: Vec<Vec<TableRowPaginationHint>>,
    pub(crate) table_cell_pagination: Vec<TableCellPaginationHints>,
    pub(crate) table_cell_line_spacing: Vec<TableCellLineSpacingHints>,
    #[cfg(any(feature = "docx", feature = "render"))]
    pub(crate) table_cell_tab_stops: Vec<TableCellTabStopHints>,
    #[cfg(feature = "render")]
    pub(crate) render_table_cell_tab_stops: Vec<TableCellTabStopHints>,
    #[cfg(any(feature = "docx", feature = "render"))]
    pub(crate) running_line_spacing_hints: Vec<RunningSurfaceLineSpacingHints>,
    #[cfg(any(feature = "docx", feature = "render"))]
    pub(crate) running_pagination_hints: Vec<RunningSurfacePaginationHints>,
    #[cfg(feature = "docx")]
    pub(crate) running_column_break_offsets: Vec<RunningSurfaceColumnBreakHints>,
    #[cfg(any(feature = "docx", feature = "render"))]
    pub(crate) running_tab_stops: Vec<RunningSurfaceTabStopHints>,
    #[cfg(any(feature = "docx", feature = "render"))]
    pub(crate) running_table_cell_tab_stops: Vec<RunningSurfaceTableCellTabStopHints>,
    #[cfg(feature = "docx")]
    pub(crate) running_surface_parts: Vec<RunningSurfaceParts>,
    pub(crate) running_surface_distances: Vec<RunningSurfaceDistanceHints>,
    /// Sections without the header they share with the others, because copying it for
    /// them would exceed [`crate::model::repeat_limits`].
    pub(crate) omitted_header_sections: usize,
    /// Places where a picture lacks its bytes because of a limit.
    pub(crate) omitted_pictures: usize,
}

#[cfg(feature = "docx")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LegacyNoteReferenceAnchor {
    pub(crate) source_cp: usize,
    pub(crate) text_offset: usize,
}

#[cfg(test)]
thread_local! {
    /// Models built on this thread, so tests can tell when one is built needlessly.
    pub(crate) static MODEL_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(crate) fn build_model_with_render_hints(
    inputs: BuildInputs<'_>,
    numberer: &mut Numberer<'_>,
) -> LegacyBuildOutput {
    #[cfg(test)]
    MODEL_BUILDS.with(|builds| builds.set(builds.get() + 1));
    let BuildInputs {
        word,
        table,
        pieces,
        enc,
        papx,
        chpx,
        prm1_patches,
        stylesheet,
        data,
        fonts,
        fib,
        limits,
    } = inputs;
    let (units, fcs, prms) = decode_with_fc_and_prm(word, pieces, enc);
    let section_spans = legacy_section_spans(word, table, fib.ccp_text as usize);
    let src = LegacySource {
        units: &units,
        fcs: &fcs,
        prms: &prms,
        prm1_patches,
        papx,
        chpx,
        stylesheet,
        data,
        fonts,
        limits,
    };
    let LegacyRegionOutput {
        blocks,
        regions,
        mut pagination_hints,
        mut line_spacing_hints,
        #[cfg(any(feature = "docx", feature = "render"))]
        tab_stops,
        #[cfg(feature = "render")]
        note_tab_stops,
        #[cfg(feature = "docx")]
        note_reference_anchors,
        column_break_offsets,
        #[cfg(feature = "docx")]
        table_cell_column_break_offsets,
        mut table_row_pagination,
        mut table_cell_pagination,
        mut table_cell_line_spacing,
        #[cfg(any(feature = "docx", feature = "render"))]
        table_cell_tab_stops,
        #[cfg(feature = "render")]
        note_table_cell_tab_stops,
        #[cfg(any(feature = "docx", feature = "render"))]
        running_tab_regions,
        #[cfg(feature = "docx")]
        running_column_break_regions,
        text_start: _,
        pictures,
    } = build_legacy_region_blocks(&src, numberer, word, fib, table, &section_spans, limits);
    #[cfg(any(feature = "docx", feature = "render"))]
    let shared_tab_size = running_tab_regions
        .iter()
        .filter(|region| region.source_story_index.is_none())
        .map(|region| crate::util::debug_size(&(&region.tab_stops, &region.table_cell_tab_stops)))
        .sum();
    #[cfg(not(any(feature = "docx", feature = "render")))]
    let shared_tab_size = 0;
    let shared_header = legacy_shared_header(
        &blocks,
        &regions,
        shared_tab_size,
        pictures
            .as_ref()
            .map_or(0, |pictures| pictures.repeats_left),
        limits.max_repeated_header_footer_bytes,
    );
    let shared_header_sections = shared_header.sections;
    #[cfg(any(feature = "docx", feature = "render"))]
    let running_line_spacing_hints = legacy_running_line_spacing_from_regions(
        &blocks,
        &regions,
        &line_spacing_hints,
        &table_cell_line_spacing,
        shared_header_sections,
    );
    #[cfg(any(feature = "docx", feature = "render"))]
    let running_pagination_hints = legacy_running_pagination_from_regions(
        &blocks,
        &regions,
        &pagination_hints,
        &table_row_pagination,
        &table_cell_pagination,
        shared_header_sections,
    );
    #[cfg(feature = "docx")]
    let running_column_break_offsets = legacy_running_column_breaks_from_regions(
        &blocks,
        &running_column_break_regions,
        shared_header_sections,
    );
    #[cfg(feature = "docx")]
    let running_surface_parts =
        legacy_running_surface_parts_from_regions(&blocks, &regions, shared_header_sections);
    clear_legacy_running_layout_hints(
        &blocks,
        &regions,
        &mut pagination_hints,
        &mut line_spacing_hints,
        &mut table_row_pagination,
        &mut table_cell_pagination,
        &mut table_cell_line_spacing,
    );
    #[cfg(any(feature = "docx", feature = "render"))]
    let (running_tab_stops, running_table_cell_tab_stops) = legacy_running_tab_stops_from_regions(
        &blocks,
        &running_tab_regions,
        shared_header_sections,
    );
    #[cfg(feature = "render")]
    let render_tab_stops = overlay_aligned_nonempty(&tab_stops, &note_tab_stops);
    #[cfg(feature = "render")]
    let render_table_cell_tab_stops =
        overlay_aligned_nonempty(&table_cell_tab_stops, &note_table_cell_tab_stops);
    let mut blocks = blocks;
    let stats = compute_stats(&blocks);
    let (setup, promoted_running_block_ranges) =
        legacy_doc_setup_from_regions(&mut blocks, &regions, &section_spans, shared_header);
    let (section_column_gap_pt, final_section_column_gap_pt) =
        legacy_section_column_gap_hints(&blocks, &section_spans);
    let (section_column_layouts, final_section_column_layout) =
        legacy_section_column_layout_hints(&blocks, &section_spans);
    let (section_column_separators, final_section_column_separator) =
        legacy_section_column_separator_hints(&blocks, &section_spans);
    let (section_column_rtl, final_section_column_rtl) =
        legacy_section_column_rtl_hints(&blocks, &section_spans);
    let running_surface_distances = legacy_running_surface_distance_hints(&section_spans);
    let section_count = legacy_section_count(&blocks);
    LegacyBuildOutput {
        omitted_header_sections: section_count.saturating_sub(shared_header_sections),
        omitted_pictures: pictures
            .map_or(0, |pictures| pictures.omitted)
            .saturating_add(shared_header.omitted_pictures),
        model: DocModel {
            blocks,
            regions,
            meta: DocMeta {
                codepage: fib.ansi_codepage(),
                lid: fib.lid,
                stats,
            },
            custom_properties: Default::default(),
            custom_xml_items: Vec::new(),
            setup,
        },
        promoted_running_block_ranges,
        pagination_hints,
        line_spacing_hints,
        #[cfg(any(feature = "docx", feature = "render"))]
        tab_stops,
        #[cfg(feature = "render")]
        render_tab_stops,
        #[cfg(feature = "docx")]
        note_reference_anchors,
        column_break_offsets,
        #[cfg(feature = "docx")]
        table_cell_column_break_offsets,
        section_column_gap_pt,
        final_section_column_gap_pt,
        section_column_layouts,
        final_section_column_layout,
        section_column_separators,
        final_section_column_separator,
        section_column_rtl,
        final_section_column_rtl,
        table_row_pagination,
        table_cell_pagination,
        table_cell_line_spacing,
        #[cfg(any(feature = "docx", feature = "render"))]
        table_cell_tab_stops,
        #[cfg(feature = "render")]
        render_table_cell_tab_stops,
        #[cfg(any(feature = "docx", feature = "render"))]
        running_line_spacing_hints,
        #[cfg(any(feature = "docx", feature = "render"))]
        running_pagination_hints,
        #[cfg(feature = "docx")]
        running_column_break_offsets,
        #[cfg(any(feature = "docx", feature = "render"))]
        running_tab_stops,
        #[cfg(any(feature = "docx", feature = "render"))]
        running_table_cell_tab_stops,
        #[cfg(feature = "docx")]
        running_surface_parts,
        running_surface_distances,
    }
}

fn legacy_running_surface_distance_hints(
    section_spans: &[LegacySectionSpan],
) -> Vec<RunningSurfaceDistanceHints> {
    section_spans
        .iter()
        .map(|span| RunningSurfaceDistanceHints {
            header_pt: span.header_distance_pt,
            footer_pt: span.footer_distance_pt,
        })
        .collect()
}

fn legacy_section_column_gap_hints(
    blocks: &[Block],
    section_spans: &[LegacySectionSpan],
) -> (Vec<Option<f32>>, Option<f32>) {
    let mut hints = vec![None; blocks.len()];
    let mut ending_sections = section_spans.iter();
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block, Block::SectionBreak(_)) {
            hints[index] = ending_sections.next().and_then(|span| span.column_gap_pt);
        }
    }
    let final_gap = section_spans.last().and_then(|span| span.column_gap_pt);
    (hints, final_gap)
}

fn legacy_section_column_layout_hints(
    blocks: &[Block],
    section_spans: &[LegacySectionSpan],
) -> (
    Vec<Option<SectionColumnLayoutHints>>,
    Option<SectionColumnLayoutHints>,
) {
    let mut hints = vec![None; blocks.len()];
    let mut ending_sections = section_spans.iter();
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block, Block::SectionBreak(_)) {
            hints[index] = ending_sections
                .next()
                .and_then(|span| span.column_layout.clone());
        }
    }
    let final_layout = section_spans
        .last()
        .and_then(|span| span.column_layout.clone());
    (hints, final_layout)
}

fn legacy_section_column_separator_hints(
    blocks: &[Block],
    section_spans: &[LegacySectionSpan],
) -> (Vec<bool>, bool) {
    let mut hints = vec![false; blocks.len()];
    let mut ending_sections = section_spans.iter();
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block, Block::SectionBreak(_)) {
            hints[index] = ending_sections
                .next()
                .is_some_and(|span| span.column_separator);
        }
    }
    let final_separator = section_spans
        .last()
        .is_some_and(|span| span.column_separator);
    (hints, final_separator)
}

fn legacy_section_column_rtl_hints(
    blocks: &[Block],
    section_spans: &[LegacySectionSpan],
) -> (Vec<bool>, bool) {
    let mut hints = vec![false; blocks.len()];
    let mut ending_sections = section_spans.iter();
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block, Block::SectionBreak(_)) {
            hints[index] = ending_sections.next().is_some_and(|span| span.column_rtl);
        }
    }
    let final_rtl = section_spans.last().is_some_and(|span| span.column_rtl);
    (hints, final_rtl)
}

fn legacy_doc_setup_from_regions(
    blocks: &mut [Block],
    regions: &[SourceRegion],
    section_spans: &[LegacySectionSpan],
    shared_header: LegacySharedHeader,
) -> (DocSetup, Vec<(usize, usize)>) {
    let section_count = blocks
        .iter()
        .filter(|block| matches!(block, Block::SectionBreak(_)))
        .count()
        .saturating_add(1);
    if section_count > 1 {
        return legacy_doc_section_setups_from_regions(
            blocks,
            regions,
            section_count,
            section_spans,
            shared_header,
        );
    }
    let (mut setup, promoted_ranges) = legacy_doc_flat_setup_from_regions(blocks, regions);
    if let [span] = section_spans {
        setup.page = span.page;
        setup.columns = span.columns;
        setup.title_page = span.title_page;
        setup.page_number_start = span.page_number_start;
        setup.page_number_format = span.page_number_format;
        setup.text_direction = span.text_direction;
        setup.doc_grid = span.doc_grid;
    }
    (setup, promoted_ranges)
}

/// Whether the document has several sections and a header story that all of them show.
pub(crate) fn sections_may_share_header(word: &[u8], table: &[u8], fib: &Fib) -> bool {
    fib.ccp_hdd > 0
        && !has_header_footer_setup_stories(&header_footer_story_ranges(fib, table))
        && legacy_section_spans(word, table, fib.ccp_text as usize).len() > 1
}

fn legacy_section_count(blocks: &[Block]) -> usize {
    blocks
        .iter()
        .filter(|block| matches!(block, Block::SectionBreak(_)))
        .count()
        .saturating_add(1)
}

/// Who gets a copy of the header story that has no section of its own.
#[derive(Clone, Copy)]
struct LegacySharedHeader {
    /// The number of sections, from the first, that get one.
    sections: usize,
    /// How many of these get the bytes of its pictures too.
    sections_with_pictures: usize,
    /// Pictures without bytes in the others.
    omitted_pictures: usize,
}

/// Give every section a copy of the shared header story, unless that exceeds
/// `header_footer_limit`. `hints_size` is the size of the layout values copied along with
/// the blocks, and `picture_bytes_left` what is left of the limit for pictures.
fn legacy_shared_header(
    blocks: &[Block],
    regions: &[SourceRegion],
    hints_size: usize,
    picture_bytes_left: usize,
    header_footer_limit: usize,
) -> LegacySharedHeader {
    let shared = regions.iter().find(|region| {
        region.kind == SourceRegionKind::HeaderFooter
            && region.source_story_index.is_none()
            && region.block_start < region.block_end
    });
    let section_count = legacy_section_count(blocks);
    let Some(shared) = shared.filter(|_| section_count > 1) else {
        return LegacySharedHeader {
            sections: section_count,
            sections_with_pictures: section_count,
            omitted_pictures: 0,
        };
    };
    let end = shared.block_end.min(blocks.len());
    let mut header = blocks[shared.block_start.min(end)..end].to_vec();
    let mut pictures = 0usize;
    let mut picture_bytes = 0usize;
    for_each_image_mut(&mut header, &mut |image| {
        if let Some(bytes) = image.bytes.take() {
            pictures += 1;
            picture_bytes += bytes.len();
        }
    });
    let size = crate::util::debug_size(&header).saturating_add(hints_size);
    let within = |limit: usize, size: usize| (limit / size.max(1)).saturating_add(1);
    let sections = section_count.min(within(header_footer_limit, size));
    let sections_with_pictures = match picture_bytes {
        0 => sections,
        bytes => sections.min(within(picture_bytes_left, bytes)),
    };
    LegacySharedHeader {
        sections,
        sections_with_pictures,
        omitted_pictures: (sections - sections_with_pictures).saturating_mul(pictures),
    }
}

fn legacy_doc_flat_setup_from_regions(
    blocks: &[Block],
    regions: &[SourceRegion],
) -> (DocSetup, Vec<(usize, usize)>) {
    let mut setup = DocSetup::default();
    let mut promoted_ranges = Vec::new();
    for region in regions.iter().filter(|region| {
        region.kind == SourceRegionKind::HeaderFooter && region.block_start < region.block_end
    }) {
        let start = region.block_start.min(blocks.len());
        let end = region.block_end.min(blocks.len());
        if start < end {
            let slot = legacy_header_footer_setup_slot(&mut setup, region.source_story_index);
            if slot.is_empty() {
                *slot = blocks[start..end].to_vec();
                promoted_ranges.push((start, end));
            }
        }
    }
    (setup, promoted_ranges)
}

fn legacy_doc_section_setups_from_regions(
    blocks: &mut [Block],
    regions: &[SourceRegion],
    section_count: usize,
    section_spans: &[LegacySectionSpan],
    shared_header: LegacySharedHeader,
) -> (DocSetup, Vec<(usize, usize)>) {
    let mut section_setups = vec![SectionSetup::default(); section_count];
    let mut promoted_ranges = Vec::new();
    for (setup, span) in section_setups.iter_mut().zip(section_spans) {
        setup.page = span.page;
        setup.columns = span.columns;
        setup.title_page = span.title_page;
        setup.page_number_start = span.page_number_start;
        setup.page_number_format = span.page_number_format;
        setup.text_direction = span.text_direction;
        setup.doc_grid = span.doc_grid;
        setup.section_break = Some(span.section_break);
    }
    for region in regions.iter().filter(|region| {
        region.kind == SourceRegionKind::HeaderFooter && region.block_start < region.block_end
    }) {
        let start = region.block_start.min(blocks.len());
        let end = region.block_end.min(blocks.len());
        if start >= end {
            continue;
        }
        if region.source_story_index.is_none() {
            let mut promoted = false;
            let mut header = Cow::Borrowed(&blocks[start..end]);
            for (index, section_setup) in section_setups
                .iter_mut()
                .take(shared_header.sections)
                .enumerate()
            {
                if index == shared_header.sections_with_pictures {
                    for_each_image_mut(header.to_mut(), &mut |image| image.bytes = None);
                }
                if section_setup.header.is_empty() {
                    section_setup.header = header.to_vec();
                    promoted = true;
                }
            }
            if promoted {
                promoted_ranges.push((start, end));
            }
            continue;
        }
        let Some(section_index) = legacy_header_footer_section_index(region.source_story_index)
        else {
            continue;
        };
        let Some(section_setup) = section_setups.get_mut(section_index) else {
            continue;
        };
        let Some(slot) =
            legacy_header_footer_section_setup_slot(section_setup, region.source_story_index)
        else {
            continue;
        };
        if slot.is_empty() {
            *slot = blocks[start..end].to_vec();
            promoted_ranges.push((start, end));
        }
    }

    let mut setup = DocSetup::default();
    if let Some(final_section) = section_setups.last() {
        apply_legacy_section_setup_to_doc_setup(final_section, &mut setup);
    }
    let section_breaks = blocks.iter_mut().filter_map(|block| match block {
        Block::SectionBreak(setup) => Some(setup),
        _ => None,
    });
    for (setup, section_setup) in section_breaks.zip(section_setups) {
        *setup = section_setup;
    }
    (setup, promoted_ranges)
}

fn apply_legacy_section_setup_to_doc_setup(section: &SectionSetup, setup: &mut DocSetup) {
    setup.page = section.page;
    setup.columns = section.columns;
    setup.header = section.header.clone();
    setup.first_header = section.first_header.clone();
    setup.even_header = section.even_header.clone();
    setup.footer = section.footer.clone();
    setup.first_footer = section.first_footer.clone();
    setup.even_footer = section.even_footer.clone();
    setup.title_page = section.title_page;
    setup.page_number_start = section.page_number_start;
    setup.page_number_format = section.page_number_format;
    setup.text_direction = section.text_direction;
    setup.doc_grid = section.doc_grid;
}

fn legacy_note_text_ranges(
    word: &[u8],
    table: &[u8],
    fib: &Fib,
    ref_slot: usize,
    txt_slot: usize,
    ccp_note: u32,
    max_notes: usize,
) -> Option<Vec<(usize, usize)>> {
    let (ref_fc, ref_lcb) = crate::fib::fc_lcb_pair(word, ref_slot)?;
    let refs = crate::annotation::legacy_doc_note_reference_cps(
        table,
        ref_fc,
        ref_lcb,
        fib.ccp_text,
        max_notes,
    );
    if refs.is_empty() {
        return None;
    }
    let (txt_fc, txt_lcb) = crate::fib::fc_lcb_pair(word, txt_slot)?;
    crate::annotation::legacy_doc_note_text_cp_ranges(
        table,
        txt_fc,
        txt_lcb,
        ccp_note,
        refs.len(),
        max_notes,
    )
}

fn build_legacy_region_blocks(
    src: &LegacySource<'_>,
    numberer: &mut Numberer<'_>,
    word: &[u8],
    fib: &Fib,
    table: &[u8],
    section_spans: &[LegacySectionSpan],
    limits: &DocumentLimits,
) -> LegacyRegionOutput {
    let mut output = LegacyRegionOutput::default();
    let mut source_start_cp = 0usize;
    let header_stories = header_footer_story_ranges(fib, table);
    let has_setup_stories = has_header_footer_setup_stories(&header_stories);
    let max_notes = limits
        .max_text_bytes
        .min(crate::annotation::MAX_LEGACY_DOC_NOTE_RANGES);
    let footnote_ranges = legacy_note_text_ranges(word, table, fib, 2, 3, fib.ccp_ftn, max_notes);
    let endnote_ranges = legacy_note_text_ranges(word, table, fib, 46, 47, fib.ccp_edn, max_notes);

    for (kind, source_len_cp) in legacy_region_specs(fib) {
        if kind == SourceRegionKind::Main && section_spans.len() > 1 {
            push_legacy_main_section_regions(
                src,
                numberer,
                &mut output,
                source_start_cp,
                section_spans,
            );
        } else if kind == SourceRegionKind::Footnote && footnote_ranges.is_some() {
            if let Some(ranges) = &footnote_ranges {
                for (index, &(start_cp, end_cp)) in ranges.iter().enumerate() {
                    push_legacy_region(
                        src,
                        numberer,
                        &mut output,
                        RegionSpec {
                            kind,
                            source_start_cp: source_start_cp.saturating_add(start_cp),
                            source_len_cp: end_cp.saturating_sub(start_cp),
                            source_story_index: Some(index),
                            include_empty: true,
                            suppress_terminal_page_break: false,
                        },
                    );
                }
            }
        } else if kind == SourceRegionKind::Endnote && endnote_ranges.is_some() {
            if let Some(ranges) = &endnote_ranges {
                for (index, &(start_cp, end_cp)) in ranges.iter().enumerate() {
                    push_legacy_region(
                        src,
                        numberer,
                        &mut output,
                        RegionSpec {
                            kind,
                            source_start_cp: source_start_cp.saturating_add(start_cp),
                            source_len_cp: end_cp.saturating_sub(start_cp),
                            source_story_index: Some(index),
                            include_empty: true,
                            suppress_terminal_page_break: false,
                        },
                    );
                }
            }
        } else if kind == SourceRegionKind::HeaderFooter && has_setup_stories {
            for story in header_stories
                .iter()
                .filter(|story| story.story_index >= HEADER_FOOTER_STORY_BASE)
            {
                push_legacy_region(
                    src,
                    numberer,
                    &mut output,
                    RegionSpec {
                        kind,
                        source_start_cp: source_start_cp.saturating_add(story.start_cp),
                        source_len_cp: story.end_cp.saturating_sub(story.start_cp),
                        source_story_index: Some(story.story_index),
                        include_empty: false,
                        suppress_terminal_page_break: false,
                    },
                );
            }
        } else {
            push_legacy_region(
                src,
                numberer,
                &mut output,
                RegionSpec {
                    kind,
                    source_start_cp,
                    source_len_cp,
                    source_story_index: None,
                    include_empty: kind == SourceRegionKind::Main,
                    suppress_terminal_page_break: false,
                },
            );
        }

        source_start_cp = source_start_cp.saturating_add(source_len_cp);
    }

    output
}

fn push_legacy_main_section_regions(
    src: &LegacySource<'_>,
    numberer: &mut Numberer<'_>,
    output: &mut LegacyRegionOutput,
    source_start_cp: usize,
    section_spans: &[LegacySectionSpan],
) {
    for (index, span) in section_spans.iter().enumerate() {
        push_legacy_region(
            src,
            numberer,
            output,
            RegionSpec {
                kind: SourceRegionKind::Main,
                source_start_cp: source_start_cp.saturating_add(span.start_cp),
                source_len_cp: span.end_cp.saturating_sub(span.start_cp),
                source_story_index: None,
                include_empty: true,
                suppress_terminal_page_break: index + 1 < section_spans.len(),
            },
        );
        if index + 1 < section_spans.len() {
            output
                .blocks
                .push(Block::SectionBreak(legacy_section_break_setup(
                    span.page,
                    span.section_break,
                    span.columns,
                )));
            output.pagination_hints.push(PaginationHint::default());
            output.line_spacing_hints.push(None);
            #[cfg(any(feature = "docx", feature = "render"))]
            output.tab_stops.push(Vec::new());
            #[cfg(feature = "render")]
            output.note_tab_stops.push(Vec::new());
            #[cfg(feature = "docx")]
            output.note_reference_anchors.push(Vec::new());
            output.column_break_offsets.push(Vec::new());
            #[cfg(feature = "docx")]
            output.table_cell_column_break_offsets.push(Vec::new());
            output.table_row_pagination.push(Vec::new());
            output.table_cell_pagination.push(Vec::new());
            output.table_cell_line_spacing.push(Vec::new());
            #[cfg(any(feature = "docx", feature = "render"))]
            output.table_cell_tab_stops.push(Vec::new());
            #[cfg(feature = "render")]
            output.note_table_cell_tab_stops.push(Vec::new());
        }
    }
}

fn legacy_section_break_setup(
    page: PageSetup,
    section_break: SectionBreakKind,
    columns: Option<u16>,
) -> SectionSetup {
    SectionSetup {
        section_break: Some(section_break),
        page,
        columns,
        ..SectionSetup::default()
    }
}

fn push_legacy_region(
    src: &LegacySource<'_>,
    numberer: &mut Numberer<'_>,
    output: &mut LegacyRegionOutput,
    spec: RegionSpec,
) {
    let RegionSpec {
        kind,
        source_start_cp,
        source_len_cp,
        source_story_index,
        include_empty,
        suppress_terminal_page_break,
    } = spec;
    let block_start = output.blocks.len();
    let actual_start = source_start_cp.min(src.units.len()).min(src.fcs.len());
    let actual_end = source_start_cp
        .saturating_add(source_len_cp)
        .min(src.units.len())
        .min(src.fcs.len());
    let mut region_output = if actual_start < actual_end {
        let mut asm = Asm::new(
            src.papx,
            src.chpx,
            src.stylesheet,
            src.data,
            src.fonts,
            numberer,
        );
        asm.prm1_patches = src.prm1_patches;
        asm.suppress_terminal_page_break = suppress_terminal_page_break;
        asm.pictures = output
            .pictures
            .take()
            .unwrap_or_else(|| LegacyPictures::with_limits(src.data.len(), src.limits));
        let prm_start = actual_start.min(src.prms.len());
        let prm_end = actual_end.min(src.prms.len());
        asm.run_with_prms(
            &src.units[actual_start..actual_end],
            &src.fcs[actual_start..actual_end],
            &src.prms[prm_start..prm_end],
            actual_start,
        );
        output.pictures = Some(std::mem::take(&mut asm.pictures));
        asm.finish_with_render_hints()
    } else {
        LegacyBlockOutput::default()
    };
    let text_len = compute_stats(&region_output.blocks).text_chars;
    if kind == SourceRegionKind::Main {
        region_output = promote_legacy_manual_page_breaks(region_output);
    }
    #[cfg(feature = "render")]
    let mut note_tab_stops =
        if matches!(kind, SourceRegionKind::Footnote | SourceRegionKind::Endnote) {
            std::mem::take(&mut region_output.tab_stops)
        } else {
            vec![Vec::new(); region_output.blocks.len()]
        };
    #[cfg(feature = "render")]
    let mut note_table_cell_tab_stops =
        if matches!(kind, SourceRegionKind::Footnote | SourceRegionKind::Endnote) {
            std::mem::take(&mut region_output.table_cell_tab_stops)
        } else {
            vec![Vec::new(); region_output.blocks.len()]
        };
    #[cfg(feature = "docx")]
    let mut note_reference_anchors = if kind == SourceRegionKind::Main {
        std::mem::take(&mut region_output.note_reference_anchors)
    } else {
        vec![Vec::new(); region_output.blocks.len()]
    };
    #[cfg(any(feature = "docx", feature = "render"))]
    let running_tab_region = (kind == SourceRegionKind::HeaderFooter
        && !region_output.blocks.is_empty())
    .then(|| LegacyRunningTabRegion {
        source_story_index,
        tab_stops: std::mem::take(&mut region_output.tab_stops),
        table_cell_tab_stops: std::mem::take(&mut region_output.table_cell_tab_stops),
    });
    #[cfg(feature = "docx")]
    let running_column_break_region = (kind == SourceRegionKind::HeaderFooter
        && !region_output.blocks.is_empty())
    .then(|| LegacyRunningColumnBreakRegion {
        source_story_index,
        column_break_offsets: std::mem::take(&mut region_output.column_break_offsets),
    });
    #[cfg(any(feature = "docx", feature = "render"))]
    if kind != SourceRegionKind::Main {
        region_output.tab_stops = vec![Vec::new(); region_output.blocks.len()];
        region_output.table_cell_tab_stops = vec![Vec::new(); region_output.blocks.len()];
    }
    let mut column_break_offsets = if kind == SourceRegionKind::Main {
        std::mem::take(&mut region_output.column_break_offsets)
    } else {
        vec![Vec::new(); region_output.blocks.len()]
    };
    #[cfg(feature = "docx")]
    let mut table_cell_column_break_offsets = if kind == SourceRegionKind::Main {
        std::mem::take(&mut region_output.table_cell_column_break_offsets)
    } else {
        vec![Vec::new(); region_output.blocks.len()]
    };
    output.blocks.append(&mut region_output.blocks);
    output
        .pagination_hints
        .append(&mut region_output.pagination_hints);
    output
        .line_spacing_hints
        .append(&mut region_output.line_spacing_hints);
    #[cfg(any(feature = "docx", feature = "render"))]
    output.tab_stops.append(&mut region_output.tab_stops);
    #[cfg(feature = "render")]
    output.note_tab_stops.append(&mut note_tab_stops);
    #[cfg(feature = "docx")]
    output
        .note_reference_anchors
        .append(&mut note_reference_anchors);
    output
        .column_break_offsets
        .append(&mut column_break_offsets);
    #[cfg(feature = "docx")]
    output
        .table_cell_column_break_offsets
        .append(&mut table_cell_column_break_offsets);
    output
        .table_row_pagination
        .append(&mut region_output.table_row_pagination);
    output
        .table_cell_pagination
        .append(&mut region_output.table_cell_pagination);
    output
        .table_cell_line_spacing
        .append(&mut region_output.table_cell_line_spacing);
    #[cfg(any(feature = "docx", feature = "render"))]
    output
        .table_cell_tab_stops
        .append(&mut region_output.table_cell_tab_stops);
    #[cfg(feature = "render")]
    output
        .note_table_cell_tab_stops
        .append(&mut note_table_cell_tab_stops);
    #[cfg(any(feature = "docx", feature = "render"))]
    if let Some(region) = running_tab_region {
        output.running_tab_regions.push(region);
    }
    #[cfg(feature = "docx")]
    if let Some(region) = running_column_break_region {
        output.running_column_break_regions.push(region);
    }
    let block_end = output.blocks.len();

    if source_len_cp > 0 || include_empty {
        output.regions.push(SourceRegion {
            kind,
            source_story_index,
            block_start,
            block_end,
            source_start_cp,
            source_len_cp,
            text_start: output.text_start,
            text_len,
        });
    }

    output.text_start = output.text_start.saturating_add(text_len);
}

#[derive(Default)]
struct LegacyRegionOutput {
    blocks: Vec<Block>,
    regions: Vec<SourceRegion>,
    pagination_hints: Vec<PaginationHint>,
    line_spacing_hints: Vec<Option<LineSpacingHint>>,
    #[cfg(any(feature = "docx", feature = "render"))]
    tab_stops: Vec<Vec<TabStop>>,
    #[cfg(feature = "render")]
    note_tab_stops: Vec<Vec<TabStop>>,
    #[cfg(feature = "docx")]
    note_reference_anchors: Vec<Vec<LegacyNoteReferenceAnchor>>,
    column_break_offsets: Vec<Vec<usize>>,
    #[cfg(feature = "docx")]
    table_cell_column_break_offsets: Vec<TableCellColumnBreakHints>,
    table_row_pagination: Vec<Vec<TableRowPaginationHint>>,
    table_cell_pagination: Vec<TableCellPaginationHints>,
    table_cell_line_spacing: Vec<TableCellLineSpacingHints>,
    #[cfg(any(feature = "docx", feature = "render"))]
    table_cell_tab_stops: Vec<TableCellTabStopHints>,
    #[cfg(feature = "render")]
    note_table_cell_tab_stops: Vec<TableCellTabStopHints>,
    #[cfg(any(feature = "docx", feature = "render"))]
    running_tab_regions: Vec<LegacyRunningTabRegion>,
    #[cfg(feature = "docx")]
    running_column_break_regions: Vec<LegacyRunningColumnBreakRegion>,
    text_start: usize,
    pictures: Option<LegacyPictures>,
}

#[cfg(any(feature = "docx", feature = "render"))]
struct LegacyRunningTabRegion {
    source_story_index: Option<usize>,
    tab_stops: Vec<Vec<TabStop>>,
    table_cell_tab_stops: Vec<TableCellTabStopHints>,
}

#[cfg(feature = "docx")]
struct LegacyRunningColumnBreakRegion {
    source_story_index: Option<usize>,
    column_break_offsets: Vec<Vec<usize>>,
}

#[cfg(feature = "render")]
fn overlay_aligned_nonempty<T: Clone>(base: &[Vec<T>], overlay: &[Vec<T>]) -> Vec<Vec<T>> {
    if base.len() != overlay.len() {
        return base.to_vec();
    }
    base.iter()
        .zip(overlay)
        .map(|(base, overlay)| {
            if overlay.is_empty() {
                base.clone()
            } else {
                overlay.clone()
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct HeaderStoryRange {
    story_index: usize,
    start_cp: usize,
    end_cp: usize,
}

const HEADER_FOOTER_STORY_BASE: usize = 6;
const FIB_FCLCB_PLCF_SED: usize = 6;
const SED_RECORD_LEN: usize = 12;
const MAX_LEGACY_SECTION_COLUMNS: usize = 44;
const SPRM_S_DXA_COL_WIDTH: u16 = 0xF203;
const SPRM_S_DXA_COL_SPACING: u16 = 0xF204;
const SPRM_S_F_EVENLY_SPACED: u16 = 0x3005;
const SPRM_S_BKC: u16 = 0x3009;
const SPRM_S_F_TITLE_PAGE: u16 = 0x300A;
const SPRM_S_C_COLUMNS: u16 = 0x500B;
const SPRM_S_DXA_COLUMNS: u16 = 0x900C;
const SPRM_S_NFC_PGN: u16 = 0x300E;
const SPRM_S_F_PGN_RESTART: u16 = 0x3011;
const SPRM_S_L_BETWEEN: u16 = 0x3019;
const SPRM_S_F_BIDI: u16 = 0x3228;
const SPRM_S_DYA_HDR_TOP: u16 = 0xB017;
const SPRM_S_DYA_HDR_BOTTOM: u16 = 0xB018;
const SPRM_S_PGN_START_97: u16 = 0x501C;
const SPRM_S_B_ORIENTATION: u16 = 0x301D;
const SPRM_S_XA_PAGE: u16 = 0xB01F;
const SPRM_S_YA_PAGE: u16 = 0xB020;
const SPRM_S_DXA_LEFT: u16 = 0xB021;
const SPRM_S_DXA_RIGHT: u16 = 0xB022;
const SPRM_S_DYA_TOP: u16 = 0x9023;
const SPRM_S_DYA_BOTTOM: u16 = 0x9024;
const SPRM_S_DXT_CHAR_SPACE: u16 = 0x7030;
const SPRM_S_DYA_LINE_PITCH: u16 = 0x9031;
const SPRM_S_CLM: u16 = 0x5032;
const SPRM_S_TEXT_FLOW: u16 = 0x5033;
const SPRM_S_PGN_START: u16 = 0x7044;

fn legacy_header_footer_setup_slot(
    setup: &mut DocSetup,
    story_index: Option<usize>,
) -> &mut Vec<Block> {
    let Some(position) = legacy_header_footer_story_position(story_index) else {
        return &mut setup.header;
    };
    match position {
        0 => &mut setup.even_header,
        1 => &mut setup.header,
        2 => &mut setup.even_footer,
        3 => &mut setup.footer,
        4 => &mut setup.first_header,
        _ => &mut setup.first_footer,
    }
}

fn legacy_header_footer_section_setup_slot(
    setup: &mut SectionSetup,
    story_index: Option<usize>,
) -> Option<&mut Vec<Block>> {
    match legacy_header_footer_story_position(story_index)? {
        0 => Some(&mut setup.even_header),
        1 => Some(&mut setup.header),
        2 => Some(&mut setup.even_footer),
        3 => Some(&mut setup.footer),
        4 => Some(&mut setup.first_header),
        _ => Some(&mut setup.first_footer),
    }
}

fn legacy_header_footer_story_position(story_index: Option<usize>) -> Option<usize> {
    story_index?
        .checked_sub(HEADER_FOOTER_STORY_BASE)
        .map(|index| index % 6)
}

fn legacy_header_footer_section_index(story_index: Option<usize>) -> Option<usize> {
    story_index?
        .checked_sub(HEADER_FOOTER_STORY_BASE)
        .map(|index| index / 6)
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_pagination_from_regions(
    blocks: &[Block],
    regions: &[SourceRegion],
    pagination_hints: &[PaginationHint],
    table_row_pagination: &[Vec<TableRowPaginationHint>],
    table_cell_pagination: &[TableCellPaginationHints],
    shared_header_sections: usize,
) -> Vec<RunningSurfacePaginationHints> {
    debug_assert_eq!(blocks.len(), pagination_hints.len());
    debug_assert_eq!(blocks.len(), table_row_pagination.len());
    debug_assert_eq!(blocks.len(), table_cell_pagination.len());
    let section_count = blocks
        .iter()
        .filter(|block| matches!(block, Block::SectionBreak(_)))
        .count()
        .saturating_add(1);
    let mut sections = vec![RunningSurfacePaginationHints::default(); section_count];

    for region in regions.iter().filter(|region| {
        region.kind == SourceRegionKind::HeaderFooter && region.block_start < region.block_end
    }) {
        let start = region.block_start.min(blocks.len());
        let end = region.block_end.min(blocks.len());
        let Some(paragraphs) = pagination_hints.get(start..end).map(|hints| hints.to_vec()) else {
            continue;
        };
        let Some(table_rows) = table_row_pagination
            .get(start..end)
            .map(|hints| hints.to_vec())
        else {
            continue;
        };
        let Some(table_cells) = table_cell_pagination
            .get(start..end)
            .map(|hints| hints.to_vec())
        else {
            continue;
        };
        if paragraphs.is_empty() {
            continue;
        }
        let captured = RunningBlockPaginationHints {
            paragraphs,
            table_rows,
            table_cells,
            #[cfg(feature = "docx")]
            blank_paragraphs: Vec::new(),
        };

        if section_count == 1 {
            let slot = legacy_running_pagination_slot(&mut sections[0], region.source_story_index);
            if slot.paragraphs.is_empty() {
                *slot = captured;
            }
            continue;
        }
        if region.source_story_index.is_none() {
            for section in sections.iter_mut().take(shared_header_sections) {
                if section.header.paragraphs.is_empty() {
                    section.header = captured.clone();
                }
            }
            continue;
        }
        let Some(section_index) = legacy_header_footer_section_index(region.source_story_index)
        else {
            continue;
        };
        let Some(section) = sections.get_mut(section_index) else {
            continue;
        };
        let Some(slot) = legacy_running_pagination_section_slot(section, region.source_story_index)
        else {
            continue;
        };
        if slot.paragraphs.is_empty() {
            *slot = captured;
        }
    }

    sections
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_pagination_slot(
    hints: &mut RunningSurfacePaginationHints,
    story_index: Option<usize>,
) -> &mut RunningBlockPaginationHints {
    match legacy_header_footer_story_position(story_index) {
        Some(0) => &mut hints.even_header,
        Some(1) | None => &mut hints.header,
        Some(2) => &mut hints.even_footer,
        Some(3) => &mut hints.footer,
        Some(4) => &mut hints.first_header,
        _ => &mut hints.first_footer,
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_pagination_section_slot(
    hints: &mut RunningSurfacePaginationHints,
    story_index: Option<usize>,
) -> Option<&mut RunningBlockPaginationHints> {
    match legacy_header_footer_story_position(story_index)? {
        0 => Some(&mut hints.even_header),
        1 => Some(&mut hints.header),
        2 => Some(&mut hints.even_footer),
        3 => Some(&mut hints.footer),
        4 => Some(&mut hints.first_header),
        _ => Some(&mut hints.first_footer),
    }
}

#[cfg(feature = "docx")]
fn legacy_running_column_breaks_from_regions(
    blocks: &[Block],
    regions: &[LegacyRunningColumnBreakRegion],
    shared_header_sections: usize,
) -> Vec<RunningSurfaceColumnBreakHints> {
    let section_count = blocks
        .iter()
        .filter(|block| matches!(block, Block::SectionBreak(_)))
        .count()
        .saturating_add(1);
    let mut sections = vec![RunningSurfaceColumnBreakHints::default(); section_count];

    for region in regions
        .iter()
        .filter(|region| !region.column_break_offsets.is_empty())
    {
        if section_count == 1 {
            let slot =
                legacy_running_column_break_slot(&mut sections[0], region.source_story_index);
            if slot.is_empty() {
                *slot = region.column_break_offsets.clone();
            }
            continue;
        }
        if region.source_story_index.is_none() {
            for section in sections.iter_mut().take(shared_header_sections) {
                if section.header.is_empty() {
                    section.header = region.column_break_offsets.clone();
                }
            }
            continue;
        }
        let Some(section_index) = legacy_header_footer_section_index(region.source_story_index)
        else {
            continue;
        };
        let Some(section) = sections.get_mut(section_index) else {
            continue;
        };
        let Some(slot) =
            legacy_running_column_break_section_slot(section, region.source_story_index)
        else {
            continue;
        };
        if slot.is_empty() {
            *slot = region.column_break_offsets.clone();
        }
    }

    sections
}

/// Identify the header story each section shows. A header story without a section
/// index is copied into every section that has no default header of its own, so
/// those sections share one stored header. Indexed stories belong to one section
/// and are never shared.
#[cfg(feature = "docx")]
fn legacy_running_surface_parts_from_regions(
    blocks: &[Block],
    regions: &[SourceRegion],
    shared_header_sections: usize,
) -> Vec<RunningSurfaceParts> {
    const DEFAULT_HEADER: usize = 0;
    let section_count = blocks
        .iter()
        .filter(|block| matches!(block, Block::SectionBreak(_)))
        .count()
        .saturating_add(1);
    let mut sections = vec![RunningSurfaceParts::default(); section_count];
    for region in regions.iter().filter(|region| {
        region.kind == SourceRegionKind::HeaderFooter && region.block_start < region.block_end
    }) {
        let id = format!("story:{}", region.block_start);
        if region.source_story_index.is_none() {
            for section in sections.iter_mut().take(shared_header_sections) {
                if section[DEFAULT_HEADER].is_empty() {
                    section[DEFAULT_HEADER].push(id.clone());
                }
            }
        } else if legacy_header_footer_story_position(region.source_story_index) == Some(1) {
            let section = legacy_header_footer_section_index(region.source_story_index)
                .and_then(|index| sections.get_mut(index));
            if let Some(section) = section.filter(|section| section[DEFAULT_HEADER].is_empty()) {
                section[DEFAULT_HEADER].push(id);
            }
        }
    }
    sections
}

#[cfg(feature = "docx")]
fn legacy_running_column_break_slot(
    hints: &mut RunningSurfaceColumnBreakHints,
    story_index: Option<usize>,
) -> &mut Vec<Vec<usize>> {
    match legacy_header_footer_story_position(story_index) {
        Some(0) => &mut hints.even_header,
        Some(1) | None => &mut hints.header,
        Some(2) => &mut hints.even_footer,
        Some(3) => &mut hints.footer,
        Some(4) => &mut hints.first_header,
        _ => &mut hints.first_footer,
    }
}

#[cfg(feature = "docx")]
fn legacy_running_column_break_section_slot(
    hints: &mut RunningSurfaceColumnBreakHints,
    story_index: Option<usize>,
) -> Option<&mut Vec<Vec<usize>>> {
    match legacy_header_footer_story_position(story_index)? {
        0 => Some(&mut hints.even_header),
        1 => Some(&mut hints.header),
        2 => Some(&mut hints.even_footer),
        3 => Some(&mut hints.footer),
        4 => Some(&mut hints.first_header),
        _ => Some(&mut hints.first_footer),
    }
}

fn clear_legacy_running_layout_hints(
    blocks: &[Block],
    regions: &[SourceRegion],
    pagination_hints: &mut [PaginationHint],
    line_spacing_hints: &mut [Option<LineSpacingHint>],
    table_row_pagination: &mut [Vec<TableRowPaginationHint>],
    table_cell_pagination: &mut [TableCellPaginationHints],
    table_cell_line_spacing: &mut [TableCellLineSpacingHints],
) {
    for region in regions
        .iter()
        .filter(|region| region.kind == SourceRegionKind::HeaderFooter)
    {
        let start = region.block_start.min(blocks.len());
        let end = region.block_end.min(blocks.len());
        for index in start..end {
            if let Some(hint) = pagination_hints.get_mut(index) {
                *hint = PaginationHint {
                    widow_control: true,
                    ..PaginationHint::default()
                };
            }
            if let Some(hint) = line_spacing_hints.get_mut(index) {
                *hint = None;
            }
            if let Some(rows) = table_row_pagination.get_mut(index) {
                for row in rows {
                    *row = TableRowPaginationHint::default();
                }
            }
            if let Some(rows) = table_cell_pagination.get_mut(index) {
                for cells in rows {
                    for blocks in cells {
                        for paragraph in blocks {
                            *paragraph = None;
                        }
                    }
                }
            }
            if let Some(rows) = table_cell_line_spacing.get_mut(index) {
                for cells in rows {
                    for blocks in cells {
                        for paragraph in blocks {
                            *paragraph = None;
                        }
                    }
                }
            }
        }
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_line_spacing_from_regions(
    blocks: &[Block],
    regions: &[SourceRegion],
    line_spacing_hints: &[Option<LineSpacingHint>],
    table_cell_line_spacing: &[TableCellLineSpacingHints],
    shared_header_sections: usize,
) -> Vec<RunningSurfaceLineSpacingHints> {
    debug_assert_eq!(blocks.len(), line_spacing_hints.len());
    debug_assert_eq!(blocks.len(), table_cell_line_spacing.len());
    let section_count = blocks
        .iter()
        .filter(|block| matches!(block, Block::SectionBreak(_)))
        .count()
        .saturating_add(1);
    let mut sections = vec![RunningSurfaceLineSpacingHints::default(); section_count];

    for region in regions.iter().filter(|region| {
        region.kind == SourceRegionKind::HeaderFooter && region.block_start < region.block_end
    }) {
        let start = region.block_start.min(blocks.len());
        let end = region.block_end.min(blocks.len());
        let Some(spacing) = line_spacing_hints
            .get(start..end)
            .map(|slice| slice.to_vec())
        else {
            continue;
        };
        let Some(table_cell_spacing) = table_cell_line_spacing
            .get(start..end)
            .map(|slice| slice.to_vec())
        else {
            continue;
        };
        if spacing.is_empty() {
            continue;
        }

        if section_count == 1 {
            let (slot, table_cell_slot) =
                legacy_running_line_spacing_slots(&mut sections[0], region.source_story_index);
            if slot.is_empty() {
                *slot = spacing;
                *table_cell_slot = table_cell_spacing;
            }
            continue;
        }
        if region.source_story_index.is_none() {
            for section in sections.iter_mut().take(shared_header_sections) {
                if section.header.is_empty() {
                    section.header = spacing.clone();
                    section.header_table_cells = table_cell_spacing.clone();
                }
            }
            continue;
        }
        let Some(section_index) = legacy_header_footer_section_index(region.source_story_index)
        else {
            continue;
        };
        let Some(section) = sections.get_mut(section_index) else {
            continue;
        };
        let Some((slot, table_cell_slot)) =
            legacy_running_line_spacing_section_slots(section, region.source_story_index)
        else {
            continue;
        };
        if slot.is_empty() {
            *slot = spacing;
            *table_cell_slot = table_cell_spacing;
        }
    }

    sections
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_line_spacing_slots(
    hints: &mut RunningSurfaceLineSpacingHints,
    story_index: Option<usize>,
) -> (
    &mut Vec<Option<LineSpacingHint>>,
    &mut Vec<TableCellLineSpacingHints>,
) {
    let Some(position) = legacy_header_footer_story_position(story_index) else {
        return (&mut hints.header, &mut hints.header_table_cells);
    };
    match position {
        0 => (&mut hints.even_header, &mut hints.even_header_table_cells),
        1 => (&mut hints.header, &mut hints.header_table_cells),
        2 => (&mut hints.even_footer, &mut hints.even_footer_table_cells),
        3 => (&mut hints.footer, &mut hints.footer_table_cells),
        4 => (&mut hints.first_header, &mut hints.first_header_table_cells),
        _ => (&mut hints.first_footer, &mut hints.first_footer_table_cells),
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_line_spacing_section_slots(
    hints: &mut RunningSurfaceLineSpacingHints,
    story_index: Option<usize>,
) -> Option<(
    &mut Vec<Option<LineSpacingHint>>,
    &mut Vec<TableCellLineSpacingHints>,
)> {
    match legacy_header_footer_story_position(story_index)? {
        0 => Some((&mut hints.even_header, &mut hints.even_header_table_cells)),
        1 => Some((&mut hints.header, &mut hints.header_table_cells)),
        2 => Some((&mut hints.even_footer, &mut hints.even_footer_table_cells)),
        3 => Some((&mut hints.footer, &mut hints.footer_table_cells)),
        4 => Some((&mut hints.first_header, &mut hints.first_header_table_cells)),
        _ => Some((&mut hints.first_footer, &mut hints.first_footer_table_cells)),
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_tab_stops_from_regions(
    blocks: &[Block],
    regions: &[LegacyRunningTabRegion],
    shared_header_sections: usize,
) -> (
    Vec<RunningSurfaceTabStopHints>,
    Vec<RunningSurfaceTableCellTabStopHints>,
) {
    let section_count = blocks
        .iter()
        .filter(|block| matches!(block, Block::SectionBreak(_)))
        .count()
        .saturating_add(1);
    let mut paragraph_sections = vec![RunningSurfaceTabStopHints::default(); section_count];
    let mut table_sections = vec![RunningSurfaceTableCellTabStopHints::default(); section_count];

    for region in regions.iter().filter(|region| !region.tab_stops.is_empty()) {
        debug_assert_eq!(region.tab_stops.len(), region.table_cell_tab_stops.len());
        if section_count == 1 {
            let (paragraph_slot, table_slot) = legacy_running_tab_slots(
                &mut paragraph_sections[0],
                &mut table_sections[0],
                region.source_story_index,
            );
            if paragraph_slot.is_empty() {
                *paragraph_slot = region.tab_stops.clone();
                *table_slot = region.table_cell_tab_stops.clone();
            }
            continue;
        }

        if region.source_story_index.is_none() {
            for (paragraph, table) in paragraph_sections
                .iter_mut()
                .zip(&mut table_sections)
                .take(shared_header_sections)
            {
                if paragraph.header.is_empty() {
                    paragraph.header = region.tab_stops.clone();
                    table.header = region.table_cell_tab_stops.clone();
                }
            }
            continue;
        }
        let Some(section_index) = legacy_header_footer_section_index(region.source_story_index)
        else {
            continue;
        };
        let Some((paragraph, table)) = paragraph_sections
            .get_mut(section_index)
            .zip(table_sections.get_mut(section_index))
        else {
            continue;
        };
        let Some((paragraph_slot, table_slot)) =
            legacy_running_tab_section_slots(paragraph, table, region.source_story_index)
        else {
            continue;
        };
        if paragraph_slot.is_empty() {
            *paragraph_slot = region.tab_stops.clone();
            *table_slot = region.table_cell_tab_stops.clone();
        }
    }

    (paragraph_sections, table_sections)
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_tab_slots<'a>(
    paragraph: &'a mut RunningSurfaceTabStopHints,
    table: &'a mut RunningSurfaceTableCellTabStopHints,
    story_index: Option<usize>,
) -> (
    &'a mut Vec<Vec<TabStop>>,
    &'a mut Vec<TableCellTabStopHints>,
) {
    match legacy_header_footer_story_position(story_index) {
        Some(0) => (&mut paragraph.even_header, &mut table.even_header),
        Some(1) => (&mut paragraph.header, &mut table.header),
        Some(2) => (&mut paragraph.even_footer, &mut table.even_footer),
        Some(3) => (&mut paragraph.footer, &mut table.footer),
        Some(4) => (&mut paragraph.first_header, &mut table.first_header),
        Some(_) => (&mut paragraph.first_footer, &mut table.first_footer),
        None => (&mut paragraph.header, &mut table.header),
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_tab_section_slots<'a>(
    paragraph: &'a mut RunningSurfaceTabStopHints,
    table: &'a mut RunningSurfaceTableCellTabStopHints,
    story_index: Option<usize>,
) -> Option<(
    &'a mut Vec<Vec<TabStop>>,
    &'a mut Vec<TableCellTabStopHints>,
)> {
    match legacy_header_footer_story_position(story_index)? {
        0 => Some((&mut paragraph.even_header, &mut table.even_header)),
        1 => Some((&mut paragraph.header, &mut table.header)),
        2 => Some((&mut paragraph.even_footer, &mut table.even_footer)),
        3 => Some((&mut paragraph.footer, &mut table.footer)),
        4 => Some((&mut paragraph.first_header, &mut table.first_header)),
        _ => Some((&mut paragraph.first_footer, &mut table.first_footer)),
    }
}

/// Whether the header story is indexed by section and surface.
fn has_header_footer_setup_stories(stories: &[HeaderStoryRange]) -> bool {
    stories
        .iter()
        .any(|story| story.story_index >= HEADER_FOOTER_STORY_BASE)
}

fn header_footer_story_ranges(fib: &Fib, table: &[u8]) -> Vec<HeaderStoryRange> {
    if fib.ccp_hdd == 0 || fib.lcb_plcf_hdd < 12 {
        return Vec::new();
    }
    let Some(slice) = table.get(fib.fc_plcf_hdd..fib.fc_plcf_hdd.saturating_add(fib.lcb_plcf_hdd))
    else {
        return Vec::new();
    };
    let cp_count = slice.len() / 4;
    if cp_count < 3 {
        return Vec::new();
    }
    let story_count = cp_count.saturating_sub(2);
    let hdd_len = fib.ccp_hdd as usize;
    let mut stories = Vec::new();
    for story_index in 0..story_count {
        let start = u32le(slice, story_index * 4).unwrap_or(0) as usize;
        let end = u32le(slice, (story_index + 1) * 4).unwrap_or(0) as usize;
        let start = start.min(hdd_len);
        let end = end.min(hdd_len);
        if start < end {
            stories.push(HeaderStoryRange {
                story_index,
                start_cp: start,
                end_cp: end,
            });
        }
    }
    stories
}

#[derive(Debug, Clone, PartialEq)]
struct LegacySectionSpan {
    start_cp: usize,
    end_cp: usize,
    page: PageSetup,
    columns: Option<u16>,
    column_gap_pt: Option<f32>,
    column_layout: Option<SectionColumnLayoutHints>,
    column_separator: bool,
    column_rtl: bool,
    title_page: bool,
    page_number_start: Option<u32>,
    page_number_format: Option<PageNumberFormat>,
    text_direction: Option<TextDirection>,
    doc_grid: Option<DocGrid>,
    header_distance_pt: Option<f32>,
    footer_distance_pt: Option<f32>,
    section_break: SectionBreakKind,
}

#[derive(Debug, Clone, PartialEq)]
struct LegacySectionProperties {
    page: PageSetup,
    columns: Option<u16>,
    column_gap_pt: Option<f32>,
    column_layout: Option<SectionColumnLayoutHints>,
    column_separator: bool,
    column_rtl: bool,
    title_page: bool,
    page_number_start: Option<u32>,
    page_number_format: Option<PageNumberFormat>,
    text_direction: Option<TextDirection>,
    doc_grid: Option<DocGrid>,
    header_distance_pt: Option<f32>,
    footer_distance_pt: Option<f32>,
    section_break: SectionBreakKind,
}

fn legacy_section_spans(word: &[u8], table: &[u8], main_len_cp: usize) -> Vec<LegacySectionSpan> {
    parse_legacy_section_spans(word, table, main_len_cp).unwrap_or_default()
}

fn parse_legacy_section_spans(
    word: &[u8],
    table: &[u8],
    main_len_cp: usize,
) -> Option<Vec<LegacySectionSpan>> {
    let (fc, lcb) = fib::fc_lcb_pair(word, FIB_FCLCB_PLCF_SED)?;
    if lcb < 4 {
        return None;
    }
    let payload_len = lcb.checked_sub(4)?;
    let section_width = 4usize.checked_add(SED_RECORD_LEN)?;
    if payload_len % section_width != 0 {
        return None;
    }
    let section_count = payload_len / section_width;
    if section_count == 0 {
        return None;
    }
    let end = fc.checked_add(lcb)?;
    let slice = table.get(fc..end)?;
    let cp_bytes = section_count.checked_add(1)?.checked_mul(4)?;
    if cp_bytes.checked_add(section_count.checked_mul(SED_RECORD_LEN)?)? != lcb {
        return None;
    }

    let mut cps = Vec::with_capacity(section_count + 1);
    for index in 0..=section_count {
        cps.push(u32le(slice, index * 4)? as usize);
    }
    // [MS-DOC] 2.8.26 permits the final CP at or beyond the main-story end.
    if cps.first().copied() != Some(0)
        || cps
            .last()
            .copied()
            .is_none_or(|last_cp| last_cp < main_len_cp)
    {
        return None;
    }
    let mut spans = Vec::with_capacity(section_count);
    for (index, pair) in cps.windows(2).enumerate() {
        let [start_cp, end_cp] = pair else {
            return None;
        };
        let bounded_end_cp = (*end_cp).min(main_len_cp);
        if start_cp >= end_cp || *start_cp >= bounded_end_cp {
            return None;
        }
        let record_offset = cp_bytes.checked_add(index.checked_mul(SED_RECORD_LEN)?)?;
        let fc_sepx = u32le(slice, record_offset.checked_add(2)?)? as i32;
        let properties = legacy_sepx_section_properties_at(word, fc_sepx);
        spans.push(LegacySectionSpan {
            start_cp: *start_cp,
            end_cp: bounded_end_cp,
            page: properties.page,
            columns: properties.columns,
            column_gap_pt: properties.column_gap_pt,
            column_layout: properties.column_layout,
            column_separator: properties.column_separator,
            column_rtl: properties.column_rtl,
            title_page: properties.title_page,
            page_number_start: properties.page_number_start,
            page_number_format: properties.page_number_format,
            text_direction: properties.text_direction,
            doc_grid: properties.doc_grid,
            header_distance_pt: properties.header_distance_pt,
            footer_distance_pt: properties.footer_distance_pt,
            section_break: properties.section_break,
        });
    }
    Some(spans)
}

fn legacy_sepx_section_properties_at(word: &[u8], fc_sepx: i32) -> LegacySectionProperties {
    usize::try_from(fc_sepx)
        .ok()
        .filter(|offset| *offset != 0)
        .and_then(|offset| parse_legacy_sepx_section_properties(word, offset))
        .unwrap_or_else(legacy_section_properties_default)
}

fn parse_legacy_sepx_section_properties(
    word: &[u8],
    offset: usize,
) -> Option<LegacySectionProperties> {
    let cb = u16le(word, offset)? as i16;
    let cb = usize::try_from(cb).ok()?;
    let start = offset.checked_add(2)?;
    let end = start.checked_add(cb)?;
    scan_legacy_section_grpprl(word.get(start..end)?)
}

fn scan_legacy_section_grpprl(grpprl: &[u8]) -> Option<LegacySectionProperties> {
    let mut properties = legacy_section_properties_default();
    // [MS-DOC] 2.6.4 defaults to equal spacing and stores the count minus one.
    let mut column_count = None;
    let mut column_gap_pt = None;
    let mut column_width_twips = [None; MAX_LEGACY_SECTION_COLUMNS];
    let mut column_spacing_twips = [None; MAX_LEGACY_SECTION_COLUMNS];
    let mut columns_evenly_spaced = true;
    let mut page_number_restart = false;
    let mut page_number_start = None;
    // [MS-DOC] 2.6.4 and 2.9.237 require a valid line pitch for every enabled mode.
    let mut doc_grid_type = None;
    let mut doc_grid_line_pitch = None;
    let mut doc_grid_character_space = None;
    let mut pos = 0usize;
    while pos < grpprl.len() {
        let sprm = u16le(grpprl, pos)?;
        let operand_start = pos.checked_add(2)?;
        let operand_len = legacy_sprm_operand_len(sprm, grpprl, operand_start)?;
        let operand_end = operand_start.checked_add(operand_len)?;
        let operand = grpprl.get(operand_start..operand_end)?;

        match sprm {
            SPRM_S_DXA_COL_WIDTH => {
                let index = usize::from(*operand.first()?);
                if index < MAX_LEGACY_SECTION_COLUMNS {
                    if let Some(value @ 718..=31_680) = u16le(operand, 1) {
                        column_width_twips[index] = Some(value);
                    }
                }
            }
            SPRM_S_DXA_COL_SPACING => {
                let index = usize::from(*operand.first()?);
                if index < MAX_LEGACY_SECTION_COLUMNS {
                    if let Some(value @ 0..=31_680) = u16le(operand, 1) {
                        column_spacing_twips[index] = Some(value);
                    }
                }
            }
            SPRM_S_F_EVENLY_SPACED => match operand.first().copied() {
                Some(0) => columns_evenly_spaced = false,
                Some(1) => columns_evenly_spaced = true,
                _ => {}
            },
            SPRM_S_BKC => match operand.first().copied() {
                // Continuous/new-column cannot be represented by the shared model.
                Some(0..=2) => properties.section_break = SectionBreakKind::NextPage,
                Some(3) => properties.section_break = SectionBreakKind::EvenPage,
                Some(4) => properties.section_break = SectionBreakKind::OddPage,
                _ => {}
            },
            SPRM_S_F_TITLE_PAGE => match operand.first().copied() {
                Some(0) => properties.title_page = false,
                Some(1) => properties.title_page = true,
                _ => {}
            },
            SPRM_S_C_COLUMNS => {
                if let Some(value @ 0..=43) = u16le(operand, 0) {
                    column_count = value.checked_add(1);
                }
            }
            SPRM_S_DXA_COLUMNS => {
                let value = u16le(operand, 0)? as i16;
                if (0..=31_680).contains(&value) {
                    column_gap_pt = Some(f32::from(value) / 20.0);
                }
            }
            SPRM_S_NFC_PGN => {
                if let Some(format) = operand.first().copied().and_then(legacy_page_number_format) {
                    properties.page_number_format = Some(format);
                }
            }
            SPRM_S_F_PGN_RESTART => match operand.first().copied() {
                Some(0) => page_number_restart = false,
                Some(1) => page_number_restart = true,
                _ => {}
            },
            SPRM_S_L_BETWEEN => match operand.first().copied() {
                Some(0) => properties.column_separator = false,
                Some(1) => properties.column_separator = true,
                _ => {}
            },
            SPRM_S_F_BIDI => match operand.first().copied() {
                Some(0) => properties.column_rtl = false,
                Some(1) => properties.column_rtl = true,
                _ => {}
            },
            SPRM_S_DYA_HDR_TOP => {
                if let Some(value @ 0..=31_680) = u16le(operand, 0) {
                    properties.header_distance_pt = Some(twips_to_points(value));
                }
            }
            SPRM_S_DYA_HDR_BOTTOM => {
                if let Some(value @ 0..=31_680) = u16le(operand, 0) {
                    properties.footer_distance_pt = Some(twips_to_points(value));
                }
            }
            SPRM_S_PGN_START_97 => {
                if let Some(value) = u16le(operand, 0) {
                    page_number_start = Some(u32::from(value));
                }
            }
            SPRM_S_B_ORIENTATION => match operand.first().copied() {
                // [MS-DOC] 2.9.236: 1 = portrait, 2 = landscape.
                Some(1) => properties.page.landscape = false,
                Some(2) => properties.page.landscape = true,
                _ => {}
            },
            SPRM_S_XA_PAGE => {
                if let Some(value @ 144..=31_680) = u16le(operand, 0) {
                    properties.page.width_pt = twips_to_points(value);
                }
            }
            SPRM_S_YA_PAGE => {
                if let Some(value @ 144..=31_680) = u16le(operand, 0) {
                    properties.page.height_pt = twips_to_points(value);
                }
            }
            SPRM_S_DXA_LEFT => {
                if let Some(value @ 0..=31_680) = u16le(operand, 0) {
                    properties.page.margin_left_pt = Some(twips_to_points(value));
                }
            }
            SPRM_S_DXA_RIGHT => {
                if let Some(value @ 0..=31_680) = u16le(operand, 0) {
                    properties.page.margin_right_pt = Some(twips_to_points(value));
                }
            }
            SPRM_S_DYA_TOP => {
                let value = u16le(operand, 0)? as i16;
                if (0..=31_665).contains(&value) {
                    properties.page.margin_top_pt = Some(f32::from(value) / 20.0);
                }
            }
            SPRM_S_DYA_BOTTOM => {
                let value = u16le(operand, 0)? as i16;
                if (0..=31_665).contains(&value) {
                    properties.page.margin_bottom_pt = Some(f32::from(value) / 20.0);
                }
            }
            SPRM_S_DXT_CHAR_SPACE => {
                let value = u32le(operand, 0)? as i32;
                if (-670_925..=6_488_064).contains(&value) {
                    // The shared model is unsigned; a valid negative value must
                    // still clear an earlier representable source-order value.
                    doc_grid_character_space = u32::try_from(value).ok();
                }
            }
            SPRM_S_DYA_LINE_PITCH => {
                if let Some(value @ 1..=31_680) = u16le(operand, 0) {
                    doc_grid_line_pitch = Some(u32::from(value));
                }
            }
            SPRM_S_CLM => {
                if let Some(value) = u16le(operand, 0) {
                    match value {
                        0 => doc_grid_type = None,
                        1 => doc_grid_type = Some(DocGridType::LinesAndChars),
                        2 => doc_grid_type = Some(DocGridType::Lines),
                        3 => doc_grid_type = Some(DocGridType::SnapToChars),
                        _ => {}
                    }
                }
            }
            SPRM_S_TEXT_FLOW => {
                if let Some(direction) = u16le(operand, 0).and_then(legacy_text_direction) {
                    properties.text_direction = Some(direction);
                }
            }
            SPRM_S_PGN_START => {
                if let Some(value @ 0..=2_147_483_646) = u32le(operand, 0) {
                    page_number_start = Some(value);
                }
            }
            _ => {}
        }
        pos = operand_end;
    }
    if columns_evenly_spaced {
        properties.columns = column_count;
        properties.column_gap_pt = column_count
            .is_some_and(|count| count > 1)
            .then_some(column_gap_pt)
            .flatten();
    } else if column_count == Some(1) {
        properties.columns = Some(1);
    } else if let Some(layout) =
        legacy_custom_column_layout(column_count, &column_width_twips, &column_spacing_twips)
    {
        properties.columns = u16::try_from(layout.columns.len()).ok();
        properties.column_layout = Some(layout);
    }
    properties.page_number_start =
        page_number_restart.then_some(page_number_start.unwrap_or(0).max(1));
    properties.doc_grid = doc_grid_type
        .zip(doc_grid_line_pitch)
        .map(|(grid_type, line_pitch)| DocGrid {
            grid_type,
            line_pitch: Some(line_pitch),
            character_space: doc_grid_character_space,
        });
    Some(properties)
}

fn legacy_custom_column_layout(
    column_count: Option<u16>,
    widths_twips: &[Option<u16>; MAX_LEGACY_SECTION_COLUMNS],
    spacing_twips: &[Option<u16>; MAX_LEGACY_SECTION_COLUMNS],
) -> Option<SectionColumnLayoutHints> {
    let count = usize::from(column_count?);
    if !(2..=MAX_LEGACY_SECTION_COLUMNS).contains(&count) {
        return None;
    }
    let mut columns = Vec::with_capacity(count);
    for index in 0..count {
        columns.push(SectionColumnHint {
            width_pt: twips_to_points(widths_twips[index]?),
            space_after_pt: if index + 1 < count {
                twips_to_points(spacing_twips[index].unwrap_or(0))
            } else {
                0.0
            },
        });
    }
    Some(SectionColumnLayoutHints { columns })
}

fn legacy_text_direction(text_flow: u16) -> Option<TextDirection> {
    // [MS-DOC] 2.6.4 uses [MS-ODRAW] 2.4.5 MSOTXFL. The `A`/`N`
    // distinction carries the glyph rotation represented by ECMA-376 Part 4
    // 14.11.7's transitional `V` directions; Word's value-5 behavior advances
    // subsequent lines to the right, matching `tbLrV`.
    match text_flow {
        0 => Some(TextDirection::LeftToRightTopToBottom),
        1 => Some(TextDirection::TopToBottomRightToLeft),
        2 => Some(TextDirection::BottomToTopLeftToRight),
        3 => Some(TextDirection::TopToBottomRightToLeftVertical),
        4 => Some(TextDirection::LeftToRightTopToBottomVertical),
        5 => Some(TextDirection::TopToBottomLeftToRightVertical),
        _ => None,
    }
}

fn legacy_page_number_format(nfc: u8) -> Option<PageNumberFormat> {
    match nfc {
        0x00 | 0x28 => Some(PageNumberFormat::Decimal),
        0x01 => Some(PageNumberFormat::UpperRoman),
        0x02 => Some(PageNumberFormat::LowerRoman),
        0x03 => Some(PageNumberFormat::UpperLetter),
        0x04 => Some(PageNumberFormat::LowerLetter),
        0x05 => Some(PageNumberFormat::Ordinal),
        0x06 => Some(PageNumberFormat::CardinalText),
        0x07 => Some(PageNumberFormat::OrdinalText),
        0x0E => Some(PageNumberFormat::DecimalFullWidth),
        0x0F => Some(PageNumberFormat::DecimalHalfWidth),
        0x12 => Some(PageNumberFormat::DecimalEnclosedCircle),
        0x13 => Some(PageNumberFormat::DecimalFullWidth2),
        0x16 => Some(PageNumberFormat::DecimalZero),
        0x18 => Some(PageNumberFormat::Ganada),
        0x19 => Some(PageNumberFormat::Chosung),
        0x1A => Some(PageNumberFormat::DecimalEnclosedFullstop),
        0x1B => Some(PageNumberFormat::DecimalEnclosedParen),
        0x29 => Some(PageNumberFormat::KoreanDigital),
        0x2A => Some(PageNumberFormat::KoreanCounting),
        0x2B => Some(PageNumberFormat::KoreanLegal),
        0x2C => Some(PageNumberFormat::KoreanDigital2),
        0x39 => Some(PageNumberFormat::NumberInDash),
        // [MS-DOC] permits fallback for non-counting formats; other formats absent
        // from the shared enum use the same deterministic decimal ceiling.
        0x08..=0x3B | 0xFF => Some(PageNumberFormat::Decimal),
        _ => None,
    }
}

fn legacy_section_properties_default() -> LegacySectionProperties {
    LegacySectionProperties {
        page: legacy_section_page_setup_default(),
        columns: None,
        column_gap_pt: None,
        column_layout: None,
        column_separator: false,
        column_rtl: false,
        title_page: false,
        page_number_start: None,
        page_number_format: None,
        text_direction: None,
        doc_grid: None,
        header_distance_pt: None,
        footer_distance_pt: None,
        section_break: SectionBreakKind::NextPage,
    }
}

fn legacy_section_page_setup_default() -> PageSetup {
    // [MS-DOC] 2.6.4 defaults omitted legacy section sizes to US Letter.
    PageSetup {
        width_pt: 612.0,
        height_pt: 792.0,
        ..PageSetup::default()
    }
}

fn legacy_sprm_operand_len(sprm: u16, data: &[u8], operand_start: usize) -> Option<usize> {
    match (sprm >> 13) & 0x7 {
        0 | 1 => Some(1),
        2 | 4 | 5 => Some(2),
        3 => Some(4),
        7 => Some(3),
        6 => Some(1usize.checked_add(usize::from(*data.get(operand_start)?))?),
        _ => None,
    }
}

fn twips_to_points(value: u16) -> f32 {
    f32::from(value) / 20.0
}

fn legacy_region_specs(fib: &Fib) -> [(SourceRegionKind, usize); 6] {
    [
        (SourceRegionKind::Main, fib.ccp_text as usize),
        (SourceRegionKind::Footnote, fib.ccp_ftn as usize),
        (SourceRegionKind::HeaderFooter, fib.ccp_hdd as usize),
        (SourceRegionKind::Annotation, fib.ccp_atn as usize),
        (SourceRegionKind::Endnote, fib.ccp_edn as usize),
        (SourceRegionKind::TextBox, fib.ccp_txbx as usize),
    ]
}

/// Decode every piece in CP order into UTF-16 code units, recording each unit's
/// source byte offset in the `WordDocument` stream (so CHPX/PAPX FC lookups land
/// on the right character).
pub(crate) fn decode_with_symbols(
    word: &[u8],
    pieces: &[Piece],
    enc: &'static Encoding,
    symbols: &LegacySymbols<'_>,
) -> LegacyText {
    let (units, fcs, prms) = decode_with_fc_and_prm(word, pieces, enc);
    let symbols = units
        .iter()
        .zip(fcs.iter().zip(&prms))
        .enumerate()
        .filter_map(|(cp, (unit, (fc, prm)))| Some((cp, symbols.char_at(*unit, *fc, *prm)?)))
        .collect();
    LegacyText { units, symbols }
}

/// Decoded code units by CP. Symbols are kept aside because one can need two units, which
/// would shift every later CP.
pub(crate) struct LegacyText {
    units: Vec<u16>,
    symbols: BTreeMap<usize, char>,
}

impl LegacyText {
    pub(crate) fn units(&self) -> &[u16] {
        &self.units
    }

    /// The text of the CP range, with the characters that symbols show.
    pub(crate) fn text(&self, start: usize, end: usize) -> String {
        let end = end.min(self.units.len());
        let mut out = String::new();
        let mut from = start;
        for (&cp, &ch) in self.symbols.range(start..end.max(start)) {
            out.push_str(&String::from_utf16_lossy(
                self.units.get(from..cp).unwrap_or_default(),
            ));
            out.push(ch);
            from = cp + 1;
        }
        out.push_str(&String::from_utf16_lossy(
            self.units.get(from..end).unwrap_or_default(),
        ));
        out
    }
}

/// Where symbols are stored, shared by every reader of the text so that they agree.
pub(crate) struct LegacySymbols<'a> {
    pub chpx: &'a ChpxTable,
    pub prm1_patches: &'a [Option<PcdPrm1Patch>],
    pub fonts: &'a [Font],
}

impl LegacySymbols<'_> {
    /// The Unicode character shown for `unit`, if it is a symbol. `None` keeps the unit.
    pub(crate) fn char_at(&self, unit: u16, fc: u32, prm: u16) -> Option<char> {
        if !may_be_symbol(unit) {
            return None;
        }
        let mut chp = self.chpx.chp_at(fc);
        chp.apply_pcd_prm(prm, self.prm1_patches);
        decode_symbol(unit, &mut chp, self.fonts)
    }
}

/// The placeholder that `sprmCSymbol` replaces.
const SYMBOL_PLACEHOLDER: u16 = 0x28;

fn may_be_symbol(unit: u16) -> bool {
    unit == SYMBOL_PLACEHOLDER || symbols::is_private_use_unit(unit)
}

/// The Unicode character shown for `unit` with the properties `chp`, if it is a symbol: a
/// placeholder with `sprmCSymbol`, or a private-use code in a symbol font with a table.
///
/// The font in `chp` changes to one that fits the character. A Unicode character must not
/// stay in a symbol font, which would decode it again, and an unmapped one needs its font.
fn decode_symbol(unit: u16, chp: &mut Chp, fonts: &[Font]) -> Option<char> {
    let encoding = |ftc| ffn::get(fonts, ftc).and_then(Font::encoding);
    if unit != SYMBOL_PLACEHOLDER {
        let mapped = encoding(chp.ftc?)?.to_unicode(char::from_u32(u32::from(unit))?)?;
        chp.ftc = None;
        return Some(mapped);
    }
    let symbol = chp.inserted_symbol()?;
    let ch = inserted_symbol_char(symbol, fonts);
    if symbols::is_private_use(ch) || encoding(symbol.ftc).is_none() {
        chp.ftc = Some(symbol.ftc);
    } else if chp.ftc.and_then(encoding).is_some() {
        chp.ftc = None;
    }
    Some(ch)
}

fn inserted_symbol_char(symbol: InsertedSymbol, fonts: &[Font]) -> char {
    // Without its font nothing tells what the code means.
    let font = ffn::get(fonts, symbol.ftc).map_or(Some(SymbolFont::Unknown), Font::encoding);
    symbols::inserted_char(font, symbol.xchar)
}

/// Whether the model built from these inputs can hold a symbol-font character
/// without a Unicode equivalent. `false` is certain and `true` is not: only the model
/// knows which text is hidden, belongs to a field instruction or is left out.
///
/// Such a character is either private-use or set in a symbol font. Model text comes
/// only from the pieces, the inserted symbols and the list labels, and model fonts only
/// from CHPX ranges and inserted symbols.
pub(crate) fn may_have_unmapped_symbols(
    word: &[u8],
    pieces: &[Piece],
    enc: &'static Encoding,
    chpx: &ChpxTable,
    prm1_patches: &[Option<PcdPrm1Patch>],
    fonts: &[Font],
    lists: &Lists,
) -> bool {
    let uses_symbol_font = fonts.iter().any(Font::is_symbol)
        && chpx
            .font_indexes()
            .any(|ftc| ffn::get(fonts, ftc).is_some_and(Font::is_symbol));
    let inserts_unmapped = chpx
        .inserted_symbols()
        .chain(patch_symbols(prm1_patches))
        .any(|symbol| symbols::is_private_use(inserted_symbol_char(symbol, fonts)));
    if uses_symbol_font || inserts_unmapped || lists.may_label_private_use() {
        return true;
    }
    piece_slices(word, pieces).any(|(piece, slice)| {
        if piece.compressed {
            enc.decode(slice).0.chars().any(symbols::is_private_use)
        } else {
            slice
                .chunks_exact(2)
                .any(|unit| symbols::is_private_use_unit(u16::from_le_bytes([unit[0], unit[1]])))
        }
    })
}

/// The pieces with their bytes, within the same budget as [`decode_piece_stream`], so that
/// overlapping pieces stay cheap.
fn piece_slices<'a>(
    word: &'a [u8],
    pieces: &'a [Piece],
) -> impl Iterator<Item = (&'a Piece, &'a [u8])> {
    let budget = word.len().saturating_add(16);
    let mut consumed = 0usize;
    pieces
        .iter()
        .map_while(move |piece| {
            if consumed >= budget {
                return None;
            }
            let width = if piece.compressed { 1 } else { 2 };
            let end = piece
                .fc
                .saturating_add(piece.cch.saturating_mul(width))
                .min(word.len());
            let slice = word.get(piece.fc..end);
            consumed = consumed.saturating_add(slice.map_or(0, <[u8]>::len));
            Some(slice.map(|slice| (piece, slice)))
        })
        .flatten()
}

/// Whether [`LegacyPictures`] may leave out the bytes of a picture, without building the
/// model. A picture is never longer than its data with the header.
pub(crate) fn may_omit_pictures(
    word: &[u8],
    pieces: &[Piece],
    enc: &'static Encoding,
    chpx: &ChpxTable,
    data: &[u8],
    doc_limits: &DocumentLimits,
) -> bool {
    if doc_limits.skip_image_bytes {
        return false;
    }
    let limits = LegacyPictures::with_limits(data.len(), doc_limits);
    let marks: usize = piece_slices(word, pieces)
        .map(|(piece, slice)| {
            if piece.compressed {
                slice.iter().filter(|&&byte| byte == 1).count()
            } else {
                slice.chunks_exact(2).filter(|unit| *unit == [1, 0]).count()
            }
        })
        .sum();
    // Most documents show few enough pictures to stop here.
    let media_limit = usize::try_from(limits.max_total_media).unwrap_or(usize::MAX);
    if marks.saturating_mul(data.len())
        <= limits.search_left.min(limits.repeats_left).min(media_limit)
    {
        return false;
    }
    if marks > 0 && media_limit < data.len() {
        return true;
    }
    let (units, fcs, _) = decode_piece_stream(word, pieces, enc, false);
    let mut locations = HashSet::new();
    let (mut searched, mut repeated) = (0usize, 0usize);
    for (_, &fc) in units.iter().zip(&fcs).filter(|(unit, _)| **unit == 1) {
        let Some(fc_pic) = chpx.pic_at(fc) else {
            continue;
        };
        let len = legacy_picture_len(data, fc_pic);
        if len > limits.search_left {
            continue;
        }
        if locations.insert(fc_pic) {
            searched = searched.saturating_add(len);
        } else {
            repeated = repeated.saturating_add(len.min(data.len()));
        }
    }
    searched > limits.search_left || repeated > limits.repeats_left
}

fn decode_with_fc_and_prm(
    word: &[u8],
    pieces: &[Piece],
    enc: &'static Encoding,
) -> (Vec<u16>, Vec<u32>, Vec<u16>) {
    decode_piece_stream(word, pieces, enc, true)
}

fn decode_piece_stream(
    word: &[u8],
    pieces: &[Piece],
    enc: &'static Encoding,
    track_prms: bool,
) -> (Vec<u16>, Vec<u32>, Vec<u16>) {
    let mut units: Vec<u16> = Vec::new();
    let mut fcs: Vec<u32> = Vec::new();
    let mut prms: Vec<u16> = Vec::new();
    // Bound cumulative decoded bytes (see `text::decode_pieces`): valid pieces partition the
    // stream (total ≤ word.len()), but overlapping pieces in a crafted piece table would
    // re-decode it per piece — a quadratic memory/CPU DoS. Stop once the budget is reached.
    let budget = word.len().saturating_add(16);
    let mut consumed = 0usize;
    for p in pieces {
        if p.cch == 0 {
            continue;
        }
        if consumed >= budget {
            break;
        }
        if p.compressed {
            let end = p.fc.saturating_add(p.cch).min(word.len());
            let Some(slice) = word.get(p.fc..end) else {
                continue;
            };
            consumed = consumed.saturating_add(slice.len());
            // Decode the whole 8-bit slice (handles multi-byte cp949/cp932), then
            // assign each char its source FC by re-encoding to count its bytes.
            let text = enc.decode(slice).0;
            let mut fc = p.fc as u32;
            let mut tmp = [0u8; 4];
            let mut ubuf = [0u16; 2];
            for ch in text.chars() {
                let chs = ch.encode_utf8(&mut tmp);
                // Re-encode to recover the source byte width. An undecodable byte
                // decodes to U+FFFD, which `encode` would turn into a multi-byte
                // numeric character reference (`&#65533;`) — that would over-count
                // and shift every following FC, misattributing CHPX runs. Guard
                // it: on a round-trip error the source was a single bad byte, and
                // no char in any supported ANSI codepage is wider than 2 bytes.
                let (eb, _, had_err) = enc.encode(chs);
                let blen = if had_err { 1 } else { eb.len().clamp(1, 2) } as u32;
                for u in ch.encode_utf16(&mut ubuf) {
                    push_decoded_unit(&mut units, &mut fcs, &mut prms, track_prms, *u, fc, p.prm);
                }
                fc = fc.saturating_add(blen);
            }
        } else {
            let byte_len = p.cch.saturating_mul(2);
            let end = p.fc.saturating_add(byte_len).min(word.len());
            let Some(slice) = word.get(p.fc..end) else {
                continue;
            };
            consumed = consumed.saturating_add(slice.len());
            for (i, c) in slice.chunks_exact(2).enumerate() {
                push_decoded_unit(
                    &mut units,
                    &mut fcs,
                    &mut prms,
                    track_prms,
                    u16::from_le_bytes([c[0], c[1]]),
                    (p.fc + i * 2) as u32,
                    p.prm,
                );
            }
        }
    }
    (units, fcs, prms)
}

#[inline]
fn push_decoded_unit(
    units: &mut Vec<u16>,
    fcs: &mut Vec<u32>,
    prms: &mut Vec<u16>,
    track_prms: bool,
    unit: u16,
    fc: u32,
    prm: u16,
) {
    units.push(unit);
    fcs.push(fc);
    if track_prms {
        prms.push(prm);
    }
}

// Word control characters.
const CELL_MARK: u16 = 0x07;
const PARA_MARK: u16 = 0x0D;
const FIELD_BEGIN: u16 = 0x13;
const FIELD_SEP: u16 = 0x14;
const FIELD_END: u16 = 0x15;

/// Streaming assembler over the `(units, fcs)` stream.
struct Asm<'a, 'l> {
    papx: &'a PapxTable,
    chpx: &'a ChpxTable,
    prm1_patches: &'a [Option<PcdPrm1Patch>],
    stylesheet: &'a StyleSheet,
    data: &'a [u8],
    fonts: &'a [Font],
    numberer: &'a mut Numberer<'l>,

    blocks: Vec<Block>,
    pagination_hints: Vec<PaginationHint>,
    /// An empty paragraph without keep-with-next was dropped after the last block.
    unkept_blank: bool,
    line_spacing_hints: Vec<Option<LineSpacingHint>>,
    #[cfg(any(feature = "docx", feature = "render"))]
    tab_stops: Vec<Vec<TabStop>>,
    #[cfg(feature = "docx")]
    note_reference_anchors: Vec<Vec<LegacyNoteReferenceAnchor>>,
    column_break_offsets: Vec<Vec<usize>>,
    #[cfg(feature = "docx")]
    table_cell_column_break_offsets: Vec<TableCellColumnBreakHints>,
    page_break_offsets: Vec<Vec<usize>>,
    table_row_pagination: Vec<Vec<TableRowPaginationHint>>,
    table_cell_pagination: Vec<TableCellPaginationHints>,
    table_cell_line_spacing: Vec<TableCellLineSpacingHints>,
    #[cfg(any(feature = "docx", feature = "render"))]
    table_cell_tab_stops: Vec<TableCellTabStopHints>,

    // Current run being coalesced. `run_chp` is the (cheap, `Copy`) source the current
    // `run_props` was built from — comparing it per code unit avoids rebuilding the owned
    // `CharProps` (which clones the font name) and `FieldRole` (which clones the URL) for
    // every character. The URL is constant within a run because every `active_url` change
    // happens at a field mark, which flushes the run first.
    run_buf: Vec<u16>,
    run_chp: Chp,
    run_props: CharProps,
    run_field: FieldRole,

    // Current paragraph's runs.
    para_runs: Vec<Run_>,
    para_text_chars: usize,
    #[cfg(feature = "docx")]
    para_note_reference_anchors: Vec<LegacyNoteReferenceAnchor>,
    para_column_break_offsets: Vec<usize>,
    para_page_break_offsets: Vec<usize>,

    // A non-final PlcfSed range ends in a section mark, not a manual page break.
    suppress_terminal_page_break: bool,

    // Table-building state.
    cur_rows: Vec<RowBuild>,
    cur_row_pagination: Vec<TableRowPaginationHint>,
    cur_table_bidi_visual: Option<bool>,
    cur_row_cells: Vec<CellBuild>,
    cell_blocks: Vec<Block>,
    cell_pagination: Vec<Option<PaginationHint>>,
    cell_line_spacing: Vec<Option<LineSpacingHint>>,
    #[cfg(feature = "docx")]
    cell_column_break_offsets: Vec<Vec<usize>>,
    #[cfg(any(feature = "docx", feature = "render"))]
    cell_tab_stops: Vec<Vec<TabStop>>,

    // Field state. `field_stack` holds one entry per currently-open field
    // (`0x13`..`0x15`), each recording whether that field has passed its `0x14`
    // separator and the instruction parsed at that point. Text is visible only
    // when *every* open field has seen its separator: if any enclosing field is
    // still in its instruction part, the text (even a nested field's result)
    // belongs to that instruction and is dropped. This makes a field with no
    // separator at all, and text after any field ends, correctly return to
    // visible-content mode — a plain bool could never be un-stuck and silently
    // swallowed all trailing text.
    field_stack: Vec<FieldState>,
    // Count of `field_stack` entries still in their instruction part (not yet
    // separated). `in_instruction()` is `unseparated != 0` — an O(1) replacement
    // for scanning `field_stack` per code unit, which a crafted run of N field
    // markers + N text chars turned into O(N²) work (CPU DoS via the model APIs).
    unseparated: usize,
    pictures: LegacyPictures,
}

/// The inline pictures of a document. Many runs can show the picture at one place of the
/// `Data` stream, so it is extracted once, and copies after the first are limited like
/// those of a `.docx`.
#[derive(Default)]
struct LegacyPictures {
    by_location: HashMap<u32, LegacyPicture>,
    /// Bytes that may still be searched for pictures. Real pictures do not overlap, so
    /// together they are no longer than the stream.
    search_left: usize,
    /// Bytes that further copies may still take, out of `max_repeated_picture_bytes`.
    repeats_left: usize,
    /// Cumulative unique picture byte limit (`max_total_media_bytes`).
    max_total_media: u64,
    media_loaded: u64,
    skip_image_bytes: bool,
    /// Places where a picture lacks its bytes because of a limit.
    omitted: usize,
}

struct LegacyPicture {
    image: Image,
    shown: bool,
    /// It was not searched for or loaded because of a limit.
    skipped: bool,
}

impl LegacyPictures {
    fn new(data_len: usize) -> Self {
        Self::with_limits(data_len, &DocumentLimits::for_default_open())
    }

    fn with_limits(data_len: usize, limits: &DocumentLimits) -> Self {
        // Legacy `.doc` had no 256 MiB unique picture cap in v0.1.8; enforce
        // `max_total_media_bytes` on `.doc` only when explicitly tightened below
        // the crate's default 256 MiB `.docx` cap.
        let max_total_media =
            if limits.max_total_media_bytes < crate::limits::DEFAULT_MAX_TOTAL_MEDIA_BYTES {
                limits.max_total_media_bytes
            } else {
                u64::MAX
            };
        Self {
            search_left: data_len.saturating_mul(2).saturating_add(1 << 20),
            repeats_left: limits.max_repeated_picture_bytes,
            max_total_media,
            media_loaded: 0,
            skip_image_bytes: limits.skip_image_bytes,
            ..Self::default()
        }
    }

    /// The picture at `fc_pic` of the `Data` stream. It has no bytes if there is no
    /// supported picture or a limit is reached.
    fn get(&mut self, data: &[u8], fc_pic: u32) -> Image {
        if self.skip_image_bytes {
            return Image::default();
        }
        let max_total_media = self.max_total_media;
        let media_loaded = &mut self.media_loaded;
        let search_left = &mut self.search_left;
        let picture = self.by_location.entry(fc_pic).or_insert_with(|| {
            let len = legacy_picture_len(data, fc_pic);
            let left = search_left.checked_sub(len).filter(|_| len > 0);
            *search_left = left.unwrap_or(*search_left);
            let mut image =
                left.map_or_else(Image::default, |_| crate::image::extract(data, fc_pic));
            let mut skipped = left.is_none() && len > 0 && len <= data.len();
            if let Some(bytes) = &image.bytes {
                let next = media_loaded.saturating_add(bytes.len() as u64);
                if next > max_total_media {
                    *media_loaded = u64::MAX;
                    image.bytes = None;
                    skipped = true;
                } else {
                    *media_loaded = next;
                }
            }
            LegacyPicture {
                image,
                shown: false,
                skipped,
            }
        });
        let len = picture.image.bytes.as_ref().map_or(0, Vec::len);
        let left = if picture.shown {
            self.repeats_left.checked_sub(len)
        } else {
            Some(self.repeats_left)
        };
        picture.shown = true;
        if let (Some(left), false) = (left, picture.skipped) {
            self.repeats_left = left;
            return picture.image.clone();
        }
        self.omitted += 1;
        let bytes = picture.image.bytes.take();
        let placeholder = picture.image.clone();
        picture.image.bytes = bytes;
        placeholder
    }
}

/// The length of the picture data at `fc_pic`, with its header.
fn legacy_picture_len(data: &[u8], fc_pic: u32) -> usize {
    crate::util::u32le(data, fc_pic as usize).unwrap_or(0) as usize
}

#[derive(Default)]
struct FieldState {
    separated: bool,
    instr_buf: Vec<u16>,
    role: FieldRole,
    data_offset: Option<u32>,
    unsupported_reason: Option<FieldUnsupportedReason>,
}

impl FieldState {
    /// Finalize the instruction once, at its separator or (if absent) its end.
    /// Only the checkbox handler interprets U+0001 as a field-data operand.
    fn resolve_instruction(&mut self, data: &[u8]) -> Option<bool> {
        let instr = String::from_utf16_lossy(&self.instr_buf);
        let keyword = instr
            .split(|c: char| c.is_whitespace() || c == '\x01')
            .find(|token| !token.is_empty());
        if !keyword.is_some_and(|s| s.eq_ignore_ascii_case("FORMCHECKBOX")) {
            self.role = field_role_from_instruction(&instr);
            return None;
        }
        let instruction = normalize_field_instruction(&instr.replace('\x01', " "));
        let valid_syntax = crate::annotation::legacy_form_field_syntax(&instruction).is_some();
        self.role = FieldRole::Simple { instruction };
        if !valid_syntax {
            self.unsupported_reason = Some(FieldUnsupportedReason::UnsupportedSwitch);
            return None;
        }
        let state = self
            .data_offset
            .filter(|_| instr.bytes().filter(|&b| b == 1).count() == 1)
            .and_then(|offset| crate::ffdata::checkbox_state(data, offset));
        if state.is_none() {
            self.unsupported_reason = Some(FieldUnsupportedReason::NoComputedResult);
        }
        state
    }
}

// Local alias to the model Run (avoid a name clash with the field below).
use crate::model::Run as Run_;

fn resolve_paragraph_indent(source: ParagraphIndentOverrides, bidi: bool) -> Indent {
    let logical_left_twips = source
        .logical_left_twips
        .map(|left| i32::from(left) + i32::from(source.nest_twips.unwrap_or(0)));
    let logical_right_twips = source.logical_right_twips.map(i32::from);
    let (left_twips, right_twips) = if bidi {
        (logical_right_twips, logical_left_twips)
    } else {
        (logical_left_twips, logical_right_twips)
    };
    let points = |twips: Option<i32>| {
        twips
            .filter(|value| *value != 0)
            .map(|value| value as f32 / 20.0)
    };
    let (first_line_pt, hanging_pt) = match source.first_line_twips.map(i32::from) {
        Some(value) if value > 0 => (Some(value as f32 / 20.0), None),
        Some(value) if value < 0 => (None, Some((-value) as f32 / 20.0)),
        _ => (None, None),
    };
    Indent {
        left_pt: points(left_twips),
        right_pt: points(right_twips),
        first_line_pt,
        hanging_pt,
    }
}

fn resolve_paragraph_spacing(source: ParagraphSpacingOverrides) -> Spacing {
    Spacing {
        before_pt: Some(source.before_twips.unwrap_or(0) as f32 / 20.0),
        after_pt: Some(source.after_twips.unwrap_or(0) as f32 / 20.0),
        line_pct: match source.line {
            Some(ParagraphLineSpacing::ProportionalTwips(value)) => Some(value as f32 / 240.0),
            Some(
                ParagraphLineSpacing::ExactTwips(_)
                | ParagraphLineSpacing::AtLeastTwips(_)
                | ParagraphLineSpacing::Unrepresentable,
            ) => None,
            None => Some(1.0),
        },
    }
}

fn resolve_absolute_line_spacing(source: ParagraphSpacingOverrides) -> Option<LineSpacingHint> {
    match source.line {
        Some(ParagraphLineSpacing::ExactTwips(value)) => {
            Some(LineSpacingHint::Exact(value as f32 / 20.0))
        }
        Some(ParagraphLineSpacing::AtLeastTwips(value)) => {
            Some(LineSpacingHint::AtLeast(value as f32 / 20.0))
        }
        Some(
            ParagraphLineSpacing::ProportionalTwips(_) | ParagraphLineSpacing::Unrepresentable,
        )
        | None => None,
    }
}

struct CompletedLegacyParagraph {
    paragraph: Paragraph,
    pagination: PaginationHint,
    line_spacing_hint: Option<LineSpacingHint>,
    #[cfg(any(feature = "docx", feature = "render"))]
    tab_stops: Vec<TabStop>,
    #[cfg(feature = "docx")]
    note_reference_anchors: Vec<LegacyNoteReferenceAnchor>,
    column_break_offsets: Vec<usize>,
    page_break_offsets: Vec<usize>,
}

impl<'a, 'l> Asm<'a, 'l> {
    fn new(
        papx: &'a PapxTable,
        chpx: &'a ChpxTable,
        stylesheet: &'a StyleSheet,
        data: &'a [u8],
        fonts: &'a [Font],
        numberer: &'a mut Numberer<'l>,
    ) -> Self {
        Asm {
            papx,
            chpx,
            prm1_patches: &[],
            stylesheet,
            data,
            fonts,
            numberer,
            blocks: Vec::new(),
            pagination_hints: Vec::new(),
            unkept_blank: false,
            line_spacing_hints: Vec::new(),
            #[cfg(any(feature = "docx", feature = "render"))]
            tab_stops: Vec::new(),
            #[cfg(feature = "docx")]
            note_reference_anchors: Vec::new(),
            column_break_offsets: Vec::new(),
            #[cfg(feature = "docx")]
            table_cell_column_break_offsets: Vec::new(),
            page_break_offsets: Vec::new(),
            table_row_pagination: Vec::new(),
            table_cell_pagination: Vec::new(),
            table_cell_line_spacing: Vec::new(),
            #[cfg(any(feature = "docx", feature = "render"))]
            table_cell_tab_stops: Vec::new(),
            run_buf: Vec::new(),
            run_chp: Chp::default(),
            run_props: CharProps::default(),
            run_field: FieldRole::None,
            para_runs: Vec::new(),
            para_text_chars: 0,
            #[cfg(feature = "docx")]
            para_note_reference_anchors: Vec::new(),
            para_column_break_offsets: Vec::new(),
            para_page_break_offsets: Vec::new(),
            suppress_terminal_page_break: false,
            cur_rows: Vec::new(),
            cur_row_pagination: Vec::new(),
            cur_table_bidi_visual: None,
            cur_row_cells: Vec::new(),
            cell_blocks: Vec::new(),
            cell_pagination: Vec::new(),
            cell_line_spacing: Vec::new(),
            #[cfg(feature = "docx")]
            cell_column_break_offsets: Vec::new(),
            #[cfg(any(feature = "docx", feature = "render"))]
            cell_tab_stops: Vec::new(),
            field_stack: Vec::new(),
            unseparated: 0,
            pictures: LegacyPictures::new(data.len()),
        }
    }

    /// We are in field-instruction (drop) mode iff *any* open field has not yet
    /// passed its `0x14` separator — a nested field's result is still part of the
    /// enclosing field's instruction. Empty stack ⇒ visible body content. Tracked
    /// as a counter (not a per-call scan of `field_stack`) so this stays O(1).
    fn in_instruction(&self) -> bool {
        self.unseparated != 0
    }

    fn active_field_role(&self) -> FieldRole {
        if self.in_instruction() {
            return FieldRole::None;
        }
        self.field_stack
            .last()
            .map(|field| field.role.clone())
            .unwrap_or_default()
    }

    fn symbols(&self) -> LegacySymbols<'a> {
        LegacySymbols {
            chpx: self.chpx,
            prm1_patches: self.prm1_patches,
            fonts: self.fonts,
        }
    }

    fn push_instruction_unit(&mut self, u: u16) {
        if let Some(field) = self
            .field_stack
            .iter_mut()
            .rev()
            .find(|field| !field.separated)
        {
            field.instr_buf.push(u);
        }
    }

    #[cfg(test)]
    fn run(&mut self, units: &[u16], fcs: &[u32]) {
        self.run_with_prms(units, fcs, &[], 0);
    }

    fn run_with_prms(&mut self, units: &[u16], fcs: &[u32], prms: &[u16], source_cp_base: usize) {
        let mut replaced_result_depth = 0usize;
        for (i, &u) in units.iter().enumerate() {
            // A recovered checkbox replaces its cached result (possibly empty).
            // Resume at its matching end, including in the presence of nested fields.
            if replaced_result_depth != 0 {
                match u {
                    FIELD_BEGIN => replaced_result_depth += 1,
                    FIELD_END => replaced_result_depth -= 1,
                    _ => {}
                }
                if replaced_result_depth != 0 {
                    continue;
                }
            }
            let fc = fcs.get(i).copied().unwrap_or(0);
            let prm = prms.get(i).copied().unwrap_or(0);
            let terminal_section_mark =
                self.suppress_terminal_page_break && i + 1 == units.len() && u == 0x000C;
            match u {
                FIELD_BEGIN => {
                    self.flush_run();
                    self.field_stack.push(FieldState::default());
                    self.unseparated += 1;
                }
                FIELD_SEP | FIELD_END => {
                    self.flush_run();
                    let recovered =
                        self.begin_field_result(fc, prm, source_cp_base.saturating_add(i));
                    if u == FIELD_END {
                        self.field_stack.pop();
                    } else if recovered {
                        replaced_result_depth = 1;
                    }
                }
                _ if self.in_instruction() => {
                    if u == 1 {
                        if let Some(field) = self.field_stack.last_mut().filter(|f| !f.separated) {
                            field.data_offset = self.chpx.field_data_at(fc, prm, self.prm1_patches);
                        }
                    }
                    match self.symbols().char_at(u, fc, prm) {
                        Some(ch) => ch
                            .encode_utf16(&mut [0; 2])
                            .iter()
                            .for_each(|unit| self.push_instruction_unit(*unit)),
                        None => self.push_instruction_unit(u),
                    }
                }
                PARA_MARK => self.end_paragraph(fc, false),
                CELL_MARK => self.end_paragraph(fc, true),
                0x0001 => self.picture(fc),
                _ => self.push_content(
                    u,
                    fc,
                    prm,
                    terminal_section_mark,
                    source_cp_base.saturating_add(i),
                ),
            }
        }
    }

    /// Emit one static control, or retain a field marker that can collect
    /// cached text and explain the missing value even if that text is empty.
    fn begin_field_result(&mut self, fc: u32, prm: u16, source_cp: usize) -> bool {
        let Some(field) = self.field_stack.last_mut().filter(|f| !f.separated) else {
            return false;
        };
        field.separated = true;
        self.unseparated -= 1;
        let checked = field.resolve_instruction(self.data);
        if self.unseparated != 0 || (checked.is_none() && field.unsupported_reason.is_none()) {
            return false;
        }
        // An empty ordinary run separates adjacent identical fields for the
        // model consumers which coalesce consecutive formatted result runs.
        if self
            .para_runs
            .last()
            .is_some_and(|run| run.field == field.role)
        {
            self.para_runs.push(Run_::default());
        }
        if let Some(checked) = checked {
            let glyph = if checked { 0x2612 } else { 0x2610 };
            self.push_content(glyph, fc, prm, false, source_cp);
            self.flush_run();
            true
        } else {
            self.para_runs.push(Run_ {
                field: field.role.clone(),
                field_unsupported_reason: field.unsupported_reason,
                ..Run_::default()
            });
            false
        }
    }

    /// An inline picture special char (`0x01`): if the run is a real picture
    /// (`fSpec` + `sprmCPicLocation`), extract it into an image run; otherwise
    /// (embedded OLE object, form field) drop it.
    fn picture(&mut self, fc: u32) {
        let Some(fc_pic) = self.chpx.pic_at(fc) else {
            return;
        };
        self.flush_run();
        let img = self.pictures.get(self.data, fc_pic);
        self.para_runs.push(Run_ {
            text: String::new(),
            props: CharProps::default(),
            field: FieldRole::None,
            field_dirty: false,
            field_unsupported_reason: None,
            image: Some(img),
            comment: None,
            revision: None,
            content_control: None,
            bookmark: None,
            note: None,
        });
    }

    /// Append a content code unit to the current run, splitting the run when the
    /// character properties or field role change.
    fn push_content(
        &mut self,
        u: u16,
        fc: u32,
        prm: u16,
        terminal_section_mark: bool,
        _source_cp: usize,
    ) {
        if terminal_section_mark {
            return;
        }
        #[cfg(feature = "docx")]
        if u == 0x0002 {
            let buffered_chars = String::from_utf16_lossy(&self.run_buf).chars().count();
            self.para_note_reference_anchors
                .push(LegacyNoteReferenceAnchor {
                    source_cp: _source_cp,
                    text_offset: self.para_text_chars.saturating_add(buffered_chars),
                });
            return;
        }
        // Map Word control characters to plain text; drop the unrenderable ones.
        let mapped: Option<u16> = match u {
            0x0B | 0x0C | 0x0E => Some(0x000A), // line / page / column break → newline
            0x1E => Some(0x002D),               // non-breaking hyphen → '-'
            0xA0 => Some(0x0020),               // non-breaking space → ' '
            0x1F => None,                       // optional hyphen → drop
            0x01 | 0x02 | 0x08 => None,         // picture / footnote / object anchors (Slice 5)
            c if c < 0x20 && c != b'\t' as u16 => None, // other C0 controls
            c => Some(c),
        };
        let Some(unit) = mapped else { return };
        let is_column_break = u == 0x000E;
        let is_page_break = u == 0x000C;

        let mut chp = self.chpx.chp_at(fc);
        chp.apply_pcd_prm(prm, self.prm1_patches);
        let symbol = may_be_symbol(u)
            .then(|| decode_symbol(u, &mut chp, self.fonts))
            .flatten();
        chp.normalize_model_defaults();
        // Start a new run only when the (cheap) char properties change or after a flush
        // (e.g. a field mark, which is also the only place `active_url` changes). The owned
        // `CharProps`/`FieldRole` — which clone the font name and URL — are then built once
        // per run, not once per code unit (the latter was O(metadata × text) work).
        if self.run_buf.is_empty() || chp != self.run_chp {
            self.flush_run();
            self.run_chp = chp;
            self.run_props = CharProps {
                bold: chp.bold,
                italic: chp.italic,
                underline: chp.underline,
                strike: chp.strike,
                hidden: chp.hidden,
                size_half_pt: chp.size_half_pt,
                color: chp.color,
                highlight: chp.highlight.and_then(highlight_name).map(str::to_owned),
                vert_align: chp.vert_align.unwrap_or_default(),
                small_caps: chp.small_caps.unwrap_or(false),
                caps: chp.caps.unwrap_or(false),
                rtl: chp.rtl.unwrap_or(false),
                font: chp.ftc.and_then(|ftc| ffn::name_of(self.fonts, ftc)),
            };
            self.run_field = self.active_field_role();
        }
        if is_page_break || (is_column_break && !chp.hidden) {
            self.flush_run();
            if is_page_break {
                self.para_page_break_offsets.push(self.para_text_chars);
            } else {
                self.para_column_break_offsets.push(self.para_text_chars);
            }
        }
        match symbol {
            Some(ch) => self.run_buf.extend_from_slice(ch.encode_utf16(&mut [0; 2])),
            None => self.run_buf.push(unit),
        }
    }

    fn flush_run(&mut self) {
        if self.run_buf.is_empty() {
            return;
        }
        let text = String::from_utf16_lossy(&self.run_buf);
        self.run_buf.clear();
        self.para_text_chars = self.para_text_chars.saturating_add(text.chars().count());
        self.para_runs.push(Run_ {
            text,
            props: self.run_props.clone(),
            field: self.run_field.clone(),
            field_dirty: false,
            field_unsupported_reason: self
                .field_stack
                .last()
                .and_then(|field| field.unsupported_reason),
            image: None,
            comment: None,
            revision: None,
            content_control: None,
            bookmark: None,
            note: None,
        });
    }

    /// Finalize the runs collected so far into a [`Paragraph`] with list info.
    fn take_paragraph(&mut self, fc: u32) -> CompletedLegacyParagraph {
        self.flush_run();
        let runs = std::mem::take(&mut self.para_runs);
        self.para_text_chars = 0;
        #[cfg(feature = "docx")]
        let note_reference_anchors = std::mem::take(&mut self.para_note_reference_anchors);
        let column_break_offsets = std::mem::take(&mut self.para_column_break_offsets);
        let page_break_offsets = std::mem::take(&mut self.para_page_break_offsets);
        let (ilfo, ilvl) = self.papx.list_at(fc);
        let list = if ilfo > 0 {
            self.numberer.marker(ilfo, ilvl).map(|marker| {
                let (ordered, label) = match marker {
                    Marker::Number(label) => (!label.trim().is_empty(), label),
                    Marker::Bullet(label) => (false, label),
                };
                ListInfo {
                    level: ilvl,
                    ordered,
                    label,
                }
            })
        } else {
            None
        };
        // Heading level: an explicit outline level on the paragraph wins
        // (0..8 → h1..h9, 9 → body); otherwise the paragraph style decides.
        let (istd, outlvl) = self.papx.style_at(fc);
        let layout = self
            .stylesheet
            .paragraph_layout(istd)
            .apply(self.papx.paragraph_layout_overrides_at(fc));
        let bidi = layout.bidi.unwrap_or(false);
        let indent = resolve_paragraph_indent(
            self.stylesheet
                .paragraph_indent(istd)
                .apply(self.papx.paragraph_indent_overrides_at(fc)),
            bidi,
        );
        let source_spacing = self
            .stylesheet
            .paragraph_spacing(istd)
            .apply(self.papx.paragraph_spacing_overrides_at(fc));
        let spacing = resolve_paragraph_spacing(source_spacing);
        let line_spacing_hint = resolve_absolute_line_spacing(source_spacing);
        #[cfg(any(feature = "docx", feature = "render"))]
        let tab_stops = self
            .stylesheet
            .paragraph_tab_stops(istd)
            .and_then(|inherited| self.papx.resolve_paragraph_tab_stops_at(fc, inherited))
            .map(|stops| stops.into_iter().map(|stop| stop.to_model()).collect())
            .unwrap_or_default();
        let source_pagination = self
            .stylesheet
            .paragraph_pagination(istd)
            .apply(self.papx.paragraph_pagination_overrides_at(fc));
        let shading = self
            .papx
            .paragraph_shading_at(fc)
            .or_else(|| self.stylesheet.paragraph_shading(istd))
            .and_then(|shading| shading.flat_color());
        let heading_level = match outlvl {
            Some(o) if o <= 8 => Some(o + 1),
            Some(_) => None,
            None => self.stylesheet.heading_level(istd),
        };
        let align = match layout.justification {
            Some(ParagraphJustification::PhysicalLeft) => Align::Left,
            Some(ParagraphJustification::Center) => Align::Center,
            Some(ParagraphJustification::PhysicalRight) => Align::Right,
            Some(ParagraphJustification::Justify) => Align::Justify,
            Some(ParagraphJustification::LogicalEnd) => {
                if bidi {
                    Align::Left
                } else {
                    Align::Right
                }
            }
            Some(ParagraphJustification::LogicalStart) => {
                if bidi {
                    Align::Right
                } else {
                    Align::Left
                }
            }
            // The modern paragraph-justification default is logical start.
            // The indented value keeps that edge while its indent stays a ceiling.
            Some(ParagraphJustification::UnsupportedIndented) | None => {
                if bidi {
                    Align::Right
                } else {
                    Align::Left
                }
            }
        };
        let style_name = self.stylesheet.name(istd).map(str::to_string);
        // A heading takes precedence over list-item rendering.
        let list = if heading_level.is_some() { None } else { list };
        let paragraph = Paragraph {
            props: ParaProps {
                style_name,
                heading_level,
                align,
                outline_level: outlvl,
                list,
                spacing,
                indent,
                shading,
                page_break_before: source_pagination.page_break_before,
                bidi,
                ..Default::default()
            },
            runs,
        };
        let pagination = PaginationHint {
            keep_next: source_pagination.keep_next,
            keep_lines: source_pagination.keep_lines,
            widow_control: source_pagination.widow_control,
            after_blank: false,
        };
        CompletedLegacyParagraph {
            paragraph,
            pagination,
            line_spacing_hint,
            #[cfg(any(feature = "docx", feature = "render"))]
            tab_stops,
            #[cfg(feature = "docx")]
            note_reference_anchors,
            column_break_offsets,
            page_break_offsets,
        }
    }

    fn push_pagination_hint(&mut self, hint: PaginationHint) {
        self.pagination_hints.push(PaginationHint {
            after_blank: std::mem::take(&mut self.unkept_blank),
            ..hint
        });
    }

    /// Handle a paragraph (`0x0D`) or cell (`0x07`) mark: finalize the paragraph
    /// and route it into the body or the current table.
    fn end_paragraph(&mut self, fc: u32, is_cell_mark: bool) {
        let (in_table, ttp) = self.papx.at(fc);
        let CompletedLegacyParagraph {
            paragraph: para,
            pagination,
            line_spacing_hint,
            #[cfg(any(feature = "docx", feature = "render"))]
            tab_stops,
            #[cfg(feature = "docx")]
            note_reference_anchors,
            column_break_offsets,
            page_break_offsets,
        } = self.take_paragraph(fc);

        if !in_table {
            self.flush_table();
            if !discardable_paragraph(&para)
                || !column_break_offsets.is_empty()
                || !page_break_offsets.is_empty()
            {
                self.blocks.push(Block::Paragraph(para));
                self.push_pagination_hint(pagination);
                self.line_spacing_hints.push(line_spacing_hint);
                #[cfg(any(feature = "docx", feature = "render"))]
                self.tab_stops.push(tab_stops);
                #[cfg(feature = "docx")]
                self.note_reference_anchors.push(note_reference_anchors);
                self.column_break_offsets.push(column_break_offsets);
                #[cfg(feature = "docx")]
                self.table_cell_column_break_offsets.push(Vec::new());
                self.page_break_offsets.push(page_break_offsets);
                self.table_row_pagination.push(Vec::new());
                self.table_cell_pagination.push(Vec::new());
                self.table_cell_line_spacing.push(Vec::new());
                #[cfg(any(feature = "docx", feature = "render"))]
                self.table_cell_tab_stops.push(Vec::new());
            } else if !pagination.keep_next {
                self.unkept_blank = true;
            }
            return;
        }

        // A 0x0D inside a table starts a new paragraph within the SAME cell; a
        // 0x07 closes the cell (and, when it is the row terminator, the row).
        if !is_cell_mark {
            self.cell_blocks.push(Block::Paragraph(para));
            self.cell_pagination.push(Some(pagination));
            self.cell_line_spacing.push(line_spacing_hint);
            #[cfg(feature = "docx")]
            self.cell_column_break_offsets.push(column_break_offsets);
            #[cfg(any(feature = "docx", feature = "render"))]
            self.cell_tab_stops.push(tab_stops);
            return;
        }
        // The row-terminating paragraph (`fTtp`) is an empty marker, not a real
        // cell — don't emit it as a phantom trailing column.
        let blank_terminator = ttp && discardable_paragraph(&para) && self.cell_blocks.is_empty();
        if !blank_terminator {
            self.cell_blocks.push(Block::Paragraph(para));
            self.cell_pagination.push(Some(pagination));
            self.cell_line_spacing.push(line_spacing_hint);
            #[cfg(feature = "docx")]
            self.cell_column_break_offsets.push(column_break_offsets);
            #[cfg(any(feature = "docx", feature = "render"))]
            self.cell_tab_stops.push(tab_stops);
            self.cur_row_cells.push(CellBuild {
                blocks: std::mem::take(&mut self.cell_blocks),
                pagination: std::mem::take(&mut self.cell_pagination),
                line_spacing: std::mem::take(&mut self.cell_line_spacing),
                #[cfg(feature = "docx")]
                column_break_offsets: std::mem::take(&mut self.cell_column_break_offsets),
                #[cfg(any(feature = "docx", feature = "render"))]
                tab_stops: std::mem::take(&mut self.cell_tab_stops),
            });
        } else {
            self.cell_blocks.clear();
            self.cell_pagination.clear();
            self.cell_line_spacing.clear();
            #[cfg(feature = "docx")]
            self.cell_column_break_offsets.clear();
            #[cfg(any(feature = "docx", feature = "render"))]
            self.cell_tab_stops.clear();
        }
        if ttp {
            // The row definition (column geometry + merge flags) is carried on the
            // TTP paragraph's grpprl.
            let def = self.papx.table_def_at(fc).cloned();
            let header = self.papx.table_header_at(fc);
            let bidi_visual = self.papx.table_bidi_visual_at(fc);
            let leading_keep_next = self
                .cur_row_cells
                .first()
                .and_then(|cell| cell.pagination.first().copied().flatten())
                .is_some_and(|hint| hint.keep_next);
            let row = RowBuild {
                cells: std::mem::take(&mut self.cur_row_cells),
                def,
                header,
            };
            let row_pagination = TableRowPaginationHint {
                cant_split: self.papx.table_cant_split_at(fc),
                keep_next: leading_keep_next,
                height: self.papx.table_row_height_at(fc),
            };
            if self
                .cur_table_bidi_visual
                .is_some_and(|current| current != bidi_visual)
            {
                self.flush_table();
            }
            self.cur_table_bidi_visual.get_or_insert(bidi_visual);
            self.cur_rows.push(row);
            self.cur_row_pagination.push(row_pagination);
        }
    }

    /// Emit any in-progress table as a block, resolving cell merges.
    fn flush_table(&mut self) {
        // A dangling row (no row terminator) is still real tabular data.
        if !self.cur_row_cells.is_empty() {
            self.cur_rows.push(RowBuild {
                cells: std::mem::take(&mut self.cur_row_cells),
                def: None,
                header: false,
            });
            self.cur_row_pagination
                .push(TableRowPaginationHint::default());
        }
        self.cell_blocks.clear();
        self.cell_pagination.clear();
        self.cell_line_spacing.clear();
        #[cfg(feature = "docx")]
        self.cell_column_break_offsets.clear();
        #[cfg(any(feature = "docx", feature = "render"))]
        self.cell_tab_stops.clear();
        let bidi_visual = self.cur_table_bidi_visual.take().unwrap_or(false);
        if !self.cur_rows.is_empty() {
            let built =
                table::build_with_direction(std::mem::take(&mut self.cur_rows), bidi_visual);
            let row_pagination = std::mem::take(&mut self.cur_row_pagination);
            if !built.table.rows.is_empty() {
                debug_assert_eq!(row_pagination.len(), built.table.rows.len());
                debug_assert_eq!(built.cell_pagination.len(), built.table.rows.len());
                debug_assert_eq!(built.cell_line_spacing.len(), built.table.rows.len());
                #[cfg(any(feature = "docx", feature = "render"))]
                debug_assert_eq!(built.cell_tab_stops.len(), built.table.rows.len());
                self.blocks.push(Block::Table(built.table));
                self.push_pagination_hint(PaginationHint::default());
                self.line_spacing_hints.push(None);
                #[cfg(any(feature = "docx", feature = "render"))]
                self.tab_stops.push(Vec::new());
                #[cfg(feature = "docx")]
                self.note_reference_anchors.push(Vec::new());
                self.column_break_offsets.push(Vec::new());
                #[cfg(feature = "docx")]
                self.table_cell_column_break_offsets
                    .push(built.cell_column_breaks);
                self.page_break_offsets.push(Vec::new());
                self.table_row_pagination.push(row_pagination);
                self.table_cell_pagination.push(built.cell_pagination);
                self.table_cell_line_spacing.push(built.cell_line_spacing);
                #[cfg(any(feature = "docx", feature = "render"))]
                self.table_cell_tab_stops.push(built.cell_tab_stops);
            }
        }
    }

    /// Flush trailing paragraph/table state at end of stream.
    fn finish_with_render_hints(mut self) -> LegacyBlockOutput {
        // A trailing paragraph with no final mark.
        if !self.para_runs.is_empty() || !self.run_buf.is_empty() {
            let CompletedLegacyParagraph {
                paragraph: para,
                pagination,
                line_spacing_hint,
                #[cfg(any(feature = "docx", feature = "render"))]
                tab_stops,
                #[cfg(feature = "docx")]
                note_reference_anchors,
                column_break_offsets,
                page_break_offsets,
            } = self.take_paragraph(u32::MAX);
            if !discardable_paragraph(&para)
                || !column_break_offsets.is_empty()
                || !page_break_offsets.is_empty()
            {
                self.blocks.push(Block::Paragraph(para));
                self.push_pagination_hint(pagination);
                self.line_spacing_hints.push(line_spacing_hint);
                #[cfg(any(feature = "docx", feature = "render"))]
                self.tab_stops.push(tab_stops);
                #[cfg(feature = "docx")]
                self.note_reference_anchors.push(note_reference_anchors);
                self.column_break_offsets.push(column_break_offsets);
                #[cfg(feature = "docx")]
                self.table_cell_column_break_offsets.push(Vec::new());
                self.page_break_offsets.push(page_break_offsets);
                self.table_row_pagination.push(Vec::new());
                self.table_cell_pagination.push(Vec::new());
                self.table_cell_line_spacing.push(Vec::new());
                #[cfg(any(feature = "docx", feature = "render"))]
                self.table_cell_tab_stops.push(Vec::new());
            }
        }
        self.flush_table();
        debug_assert_eq!(self.pagination_hints.len(), self.blocks.len());
        debug_assert_eq!(self.line_spacing_hints.len(), self.blocks.len());
        #[cfg(any(feature = "docx", feature = "render"))]
        debug_assert_eq!(self.tab_stops.len(), self.blocks.len());
        #[cfg(feature = "docx")]
        debug_assert_eq!(self.note_reference_anchors.len(), self.blocks.len());
        debug_assert_eq!(self.column_break_offsets.len(), self.blocks.len());
        #[cfg(feature = "docx")]
        debug_assert_eq!(
            self.table_cell_column_break_offsets.len(),
            self.blocks.len()
        );
        debug_assert_eq!(self.page_break_offsets.len(), self.blocks.len());
        debug_assert_eq!(self.table_row_pagination.len(), self.blocks.len());
        debug_assert_eq!(self.table_cell_pagination.len(), self.blocks.len());
        debug_assert_eq!(self.table_cell_line_spacing.len(), self.blocks.len());
        #[cfg(any(feature = "docx", feature = "render"))]
        debug_assert_eq!(self.table_cell_tab_stops.len(), self.blocks.len());
        LegacyBlockOutput {
            blocks: self.blocks,
            pagination_hints: self.pagination_hints,
            line_spacing_hints: self.line_spacing_hints,
            #[cfg(any(feature = "docx", feature = "render"))]
            tab_stops: self.tab_stops,
            #[cfg(feature = "docx")]
            note_reference_anchors: self.note_reference_anchors,
            column_break_offsets: self.column_break_offsets,
            #[cfg(feature = "docx")]
            table_cell_column_break_offsets: self.table_cell_column_break_offsets,
            page_break_offsets: self.page_break_offsets,
            table_row_pagination: self.table_row_pagination,
            table_cell_pagination: self.table_cell_pagination,
            table_cell_line_spacing: self.table_cell_line_spacing,
            #[cfg(any(feature = "docx", feature = "render"))]
            table_cell_tab_stops: self.table_cell_tab_stops,
        }
    }

    #[cfg(test)]
    fn finish(self) -> Vec<Block> {
        self.finish_with_render_hints().blocks
    }
}

#[derive(Default)]
struct LegacyBlockOutput {
    blocks: Vec<Block>,
    pagination_hints: Vec<PaginationHint>,
    line_spacing_hints: Vec<Option<LineSpacingHint>>,
    #[cfg(any(feature = "docx", feature = "render"))]
    tab_stops: Vec<Vec<TabStop>>,
    #[cfg(feature = "docx")]
    note_reference_anchors: Vec<Vec<LegacyNoteReferenceAnchor>>,
    column_break_offsets: Vec<Vec<usize>>,
    #[cfg(feature = "docx")]
    table_cell_column_break_offsets: Vec<TableCellColumnBreakHints>,
    page_break_offsets: Vec<Vec<usize>>,
    table_row_pagination: Vec<Vec<TableRowPaginationHint>>,
    table_cell_pagination: Vec<TableCellPaginationHints>,
    table_cell_line_spacing: Vec<TableCellLineSpacingHints>,
    #[cfg(any(feature = "docx", feature = "render"))]
    table_cell_tab_stops: Vec<TableCellTabStopHints>,
}

fn promote_legacy_manual_page_breaks(output: LegacyBlockOutput) -> LegacyBlockOutput {
    let LegacyBlockOutput {
        blocks,
        pagination_hints,
        line_spacing_hints,
        #[cfg(any(feature = "docx", feature = "render"))]
        tab_stops,
        #[cfg(feature = "docx")]
        note_reference_anchors,
        column_break_offsets,
        #[cfg(feature = "docx")]
        table_cell_column_break_offsets,
        page_break_offsets,
        table_row_pagination,
        table_cell_pagination,
        table_cell_line_spacing,
        #[cfg(any(feature = "docx", feature = "render"))]
        table_cell_tab_stops,
    } = output;
    debug_assert_eq!(pagination_hints.len(), blocks.len());
    debug_assert_eq!(line_spacing_hints.len(), blocks.len());
    #[cfg(any(feature = "docx", feature = "render"))]
    debug_assert_eq!(tab_stops.len(), blocks.len());
    #[cfg(feature = "docx")]
    debug_assert_eq!(note_reference_anchors.len(), blocks.len());
    debug_assert_eq!(column_break_offsets.len(), blocks.len());
    #[cfg(feature = "docx")]
    debug_assert_eq!(table_cell_column_break_offsets.len(), blocks.len());
    debug_assert_eq!(page_break_offsets.len(), blocks.len());
    debug_assert_eq!(table_row_pagination.len(), blocks.len());
    debug_assert_eq!(table_cell_pagination.len(), blocks.len());
    debug_assert_eq!(table_cell_line_spacing.len(), blocks.len());
    #[cfg(any(feature = "docx", feature = "render"))]
    debug_assert_eq!(table_cell_tab_stops.len(), blocks.len());

    let mut pagination_hints = pagination_hints.into_iter();
    let mut line_spacing_hints = line_spacing_hints.into_iter();
    #[cfg(any(feature = "docx", feature = "render"))]
    let mut tab_stops = tab_stops.into_iter();
    #[cfg(feature = "docx")]
    let mut note_reference_anchors = note_reference_anchors.into_iter();
    let mut column_break_offsets = column_break_offsets.into_iter();
    #[cfg(feature = "docx")]
    let mut table_cell_column_break_offsets = table_cell_column_break_offsets.into_iter();
    let mut page_break_offsets = page_break_offsets.into_iter();
    let mut table_row_pagination = table_row_pagination.into_iter();
    let mut table_cell_pagination = table_cell_pagination.into_iter();
    let mut table_cell_line_spacing = table_cell_line_spacing.into_iter();
    #[cfg(any(feature = "docx", feature = "render"))]
    let mut table_cell_tab_stops = table_cell_tab_stops.into_iter();
    let mut promoted = LegacyBlockOutput::default();

    for block in blocks {
        let pagination = pagination_hints.next().unwrap_or_default();
        let line_spacing_hint = line_spacing_hints.next().unwrap_or_default();
        #[cfg(any(feature = "docx", feature = "render"))]
        let paragraph_tab_stops = tab_stops.next().unwrap_or_default();
        #[cfg(feature = "docx")]
        let paragraph_note_anchors = note_reference_anchors.next().unwrap_or_default();
        let column_offsets = column_break_offsets.next().unwrap_or_default();
        #[cfg(feature = "docx")]
        let cell_column_offsets = table_cell_column_break_offsets.next().unwrap_or_default();
        let page_offsets = page_break_offsets.next().unwrap_or_default();
        let row_pagination = table_row_pagination.next().unwrap_or_default();
        let cell_pagination = table_cell_pagination.next().unwrap_or_default();
        let cell_line_spacing = table_cell_line_spacing.next().unwrap_or_default();
        #[cfg(any(feature = "docx", feature = "render"))]
        let cell_tab_stops = table_cell_tab_stops.next().unwrap_or_default();
        match block {
            Block::Paragraph(paragraph) if !page_offsets.is_empty() => {
                debug_assert!(row_pagination.is_empty());
                debug_assert!(cell_pagination.is_empty());
                debug_assert!(cell_line_spacing.is_empty());
                #[cfg(feature = "docx")]
                debug_assert!(cell_column_offsets.is_empty());
                #[cfg(any(feature = "docx", feature = "render"))]
                debug_assert!(cell_tab_stops.is_empty());
                promote_legacy_paragraph_page_breaks(
                    paragraph,
                    pagination,
                    line_spacing_hint,
                    #[cfg(any(feature = "docx", feature = "render"))]
                    &paragraph_tab_stops,
                    &column_offsets,
                    &page_offsets,
                    &mut promoted,
                );
            }
            block => {
                debug_assert!(page_offsets.is_empty());
                promoted.blocks.push(block);
                promoted.pagination_hints.push(pagination);
                promoted.line_spacing_hints.push(line_spacing_hint);
                #[cfg(any(feature = "docx", feature = "render"))]
                promoted.tab_stops.push(paragraph_tab_stops);
                #[cfg(feature = "docx")]
                promoted.note_reference_anchors.push(paragraph_note_anchors);
                promoted.column_break_offsets.push(column_offsets);
                #[cfg(feature = "docx")]
                promoted
                    .table_cell_column_break_offsets
                    .push(cell_column_offsets);
                promoted.page_break_offsets.push(Vec::new());
                promoted.table_row_pagination.push(row_pagination);
                promoted.table_cell_pagination.push(cell_pagination);
                promoted.table_cell_line_spacing.push(cell_line_spacing);
                #[cfg(any(feature = "docx", feature = "render"))]
                promoted.table_cell_tab_stops.push(cell_tab_stops);
            }
        }
    }
    promoted
}

fn promote_legacy_paragraph_page_breaks(
    paragraph: Paragraph,
    pagination: PaginationHint,
    line_spacing_hint: Option<LineSpacingHint>,
    #[cfg(any(feature = "docx", feature = "render"))] tab_stops: &[TabStop],
    column_break_offsets: &[usize],
    page_break_offsets: &[usize],
    output: &mut LegacyBlockOutput,
) {
    let props = paragraph.props;
    let mut current = Paragraph {
        props: props.clone(),
        runs: Vec::new(),
    };
    let mut page_breaks = page_break_offsets.iter().copied().peekable();
    let mut source_chars = 0usize;
    let mut segment_start = 0usize;
    let hints = LegacyParagraphPromotionHints {
        pagination,
        line_spacing: line_spacing_hint,
        #[cfg(any(feature = "docx", feature = "render"))]
        tab_stops,
        column_break_offsets,
    };

    for run in paragraph.runs {
        if run.text.is_empty() {
            current.runs.push(run);
            continue;
        }
        let mut text = String::new();
        for ch in run.text.chars() {
            if page_breaks.peek().copied() == Some(source_chars) {
                debug_assert_eq!(ch, '\n');
                push_legacy_run_fragment(&mut current, &run, &mut text);
                push_legacy_page_break_segment(
                    output,
                    &mut current,
                    &props,
                    hints,
                    segment_start..source_chars,
                );
                output.blocks.push(Block::PageBreak);
                output.pagination_hints.push(PaginationHint::default());
                output.line_spacing_hints.push(None);
                #[cfg(any(feature = "docx", feature = "render"))]
                output.tab_stops.push(Vec::new());
                #[cfg(feature = "docx")]
                output.note_reference_anchors.push(Vec::new());
                output.column_break_offsets.push(Vec::new());
                #[cfg(feature = "docx")]
                output.table_cell_column_break_offsets.push(Vec::new());
                output.page_break_offsets.push(Vec::new());
                output.table_row_pagination.push(Vec::new());
                output.table_cell_pagination.push(Vec::new());
                output.table_cell_line_spacing.push(Vec::new());
                #[cfg(any(feature = "docx", feature = "render"))]
                output.table_cell_tab_stops.push(Vec::new());
                page_breaks.next();
                source_chars = source_chars.saturating_add(1);
                segment_start = source_chars;
            } else {
                text.push(ch);
                source_chars = source_chars.saturating_add(1);
            }
        }
        push_legacy_run_fragment(&mut current, &run, &mut text);
    }

    debug_assert!(page_breaks.next().is_none());
    push_legacy_page_break_segment(
        output,
        &mut current,
        &props,
        hints,
        segment_start..source_chars,
    );
}

fn push_legacy_run_fragment(current: &mut Paragraph, run: &Run_, text: &mut String) {
    if text.is_empty() {
        return;
    }
    let mut fragment = run.clone();
    fragment.text = std::mem::take(text);
    current.runs.push(fragment);
}

#[derive(Clone, Copy)]
struct LegacyParagraphPromotionHints<'a> {
    pagination: PaginationHint,
    line_spacing: Option<LineSpacingHint>,
    #[cfg(any(feature = "docx", feature = "render"))]
    tab_stops: &'a [TabStop],
    column_break_offsets: &'a [usize],
}

fn push_legacy_page_break_segment(
    output: &mut LegacyBlockOutput,
    current: &mut Paragraph,
    props: &ParaProps,
    hints: LegacyParagraphPromotionHints<'_>,
    segment: std::ops::Range<usize>,
) {
    if current.runs.is_empty() {
        return;
    }
    let paragraph = std::mem::replace(
        current,
        Paragraph {
            props: props.clone(),
            runs: Vec::new(),
        },
    );
    output.blocks.push(Block::Paragraph(paragraph));
    output.pagination_hints.push(hints.pagination);
    output.line_spacing_hints.push(hints.line_spacing);
    #[cfg(any(feature = "docx", feature = "render"))]
    output.tab_stops.push(hints.tab_stops.to_vec());
    #[cfg(feature = "docx")]
    output.note_reference_anchors.push(Vec::new());
    output.column_break_offsets.push(
        hints
            .column_break_offsets
            .iter()
            .copied()
            .filter(|offset| segment.contains(offset))
            .map(|offset| offset - segment.start)
            .collect(),
    );
    #[cfg(feature = "docx")]
    output.table_cell_column_break_offsets.push(Vec::new());
    output.page_break_offsets.push(Vec::new());
    output.table_row_pagination.push(Vec::new());
    output.table_cell_pagination.push(Vec::new());
    output.table_cell_line_spacing.push(Vec::new());
    #[cfg(any(feature = "docx", feature = "render"))]
    output.table_cell_tab_stops.push(Vec::new());
}

/// Extract the target URL from a `HYPERLINK` field instruction, e.g.
/// `HYPERLINK "https://example.com" \o "tooltip"` → `https://example.com`.
fn parse_hyperlink(instr: &str) -> Option<String> {
    crate::annotation::hyperlink_field_target(instr)
}

fn field_role_from_instruction(instr: &str) -> FieldRole {
    if let Some(url) = parse_hyperlink(instr) {
        return FieldRole::Hyperlink { url };
    }
    let instruction = normalize_field_instruction(instr);
    if instruction.is_empty() {
        FieldRole::None
    } else {
        FieldRole::Simple { instruction }
    }
}

fn discardable_paragraph(para: &Paragraph) -> bool {
    para.is_blank()
        && para
            .runs
            .iter()
            .all(|run| run.field_unsupported_reason.is_none())
}

/// Aggregate paragraph/table/figure/character counts over a block tree. Shared
/// with the `.docx` path so both backends report stats identically.
pub(crate) fn compute_stats<'a>(blocks: impl IntoIterator<Item = &'a Block>) -> Stats {
    let mut s = Stats::default();
    count_blocks(blocks, &mut s);
    s
}

fn count_blocks<'a>(blocks: impl IntoIterator<Item = &'a Block>, s: &mut Stats) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                s.paragraphs = s.paragraphs.saturating_add(1);
                for r in &p.runs {
                    s.text_chars += r.text.chars().count();
                    if r.image.is_some() {
                        s.figures = s.figures.saturating_add(1);
                    }
                }
            }
            Block::Image(_) => s.figures = s.figures.saturating_add(1),
            Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
            Block::Table(t) => {
                s.tables = s.tables.saturating_add(1);
                for row in &t.rows {
                    for cell in &row.cells {
                        count_blocks(&cell.blocks, s);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests;
