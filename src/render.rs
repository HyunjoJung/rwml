//! Native typesetting renderer: `DocModel` → A4 **PDF** via `parley` (layout,
//! shaping, Korean/CJK line-breaking + font fallback) and `krilla` (PDF emit with
//! subsetted embedded fonts and selectable text). Behind the `render` feature.
//!
//! Pipeline: blocks are laid out into a stream of flow items — text lines and
//! table rows — which are flowed top-to-bottom onto fixed A4 pages, then each
//! page's glyph runs and table borders are drawn with krilla. A table that spans
//! pages repeats its header rows after each break. Opened DOCX rows may split at
//! legal cell line boundaries unless effective `w:cantSplit` from direct row
//! properties or a resolved table-style chain keeps a fitting row together.
//! Nested tables reuse the same grid layout recursively and expose legal row
//! fragments to the outer paginator, retaining protected boundaries while an
//! over-tall row still splits to guarantee progress.
//! Tables are rendered as a
//! real grid: columns are reconstructed
//! (including `col_span`/`row_span` placement), sized to authored `col_widths_pct`
//! or to content, then bordered; cells carry rich per-run text (bold/italic/color/
//! size/font), background shading, and vertical alignment. Images (block-level
//! and inline) are decoded and drawn as raster pictures; model-backed clockwise
//! rotation contributes to their fitted visual bounds and pagination.
//!
//! Fonts come from the system font collection (parley's default `FontContext`),
//! so Korean renders when a Hangul-capable face is installed. For headless/server
//! use without system CJK fonts, a caller can register its own font bytes via
//! [`crate::render_pdf_with_fonts`] (the renderer does not embed a multi-megabyte
//! CJK font into the crate; install one — e.g. Noto Sans CJK — or supply it).

#[cfg(test)]
mod flow;
mod paginate;
mod paragraph_flow;
mod pdf;
mod scene;
mod shape;
mod table;
#[cfg(test)]
#[cfg(feature = "docx")]
mod table_keep_tests;

use paginate::*;
#[cfg(test)]
use paragraph_flow::layout_paragraph;
use paragraph_flow::{
    reserve_paragraph_page_fields, BlockFlowSink, BodyFlowQueue, ParagraphFlowRequest,
    TableFlowRequest,
};
use shape::*;
use table::*;

#[cfg(test)]
use scene::SceneLinkRect;
use scene::{
    LinkClip, PageScene, PageSceneOp, SceneFontId, SceneFontResource, SceneGlyph, SceneGlyphRun,
    SceneImageEncoding, SceneImageId, SceneImageResource, ScenePoint, SceneRect, SceneTransform,
    TextDecoration,
};

use std::borrow::Cow;
use std::collections::HashMap;
use std::num::NonZeroUsize;
use std::rc::Rc;
use std::sync::Arc;

use krilla::color::rgb;
use krilla::image::Image as PdfImage;
use krilla::page::PageSettings;
use krilla::text::{Font, GlyphId, KrillaGlyph};
use krilla::{Data, Document as PdfDoc};
use parley::layout::{Alignment, IndentOptions};
use parley::style::{FontFamily, FontFamilyName, FontStyle, FontWeight, StyleProperty};
use parley::{FontContext, Layout, LayoutContext};

use crate::annotation::{
    apply_field_text_format, instruction_parts, page_field_format_syntax_tail, FieldTextFormat,
};
use crate::model::{
    Align, Block, Cell, CellMargins, CharProps, Chart, ChartKind, ChartShape, Color, DocModel,
    FieldRole, Image, LineSpacingHint, ListInfo, PageSetup, PaginationHint, ParaProps, Paragraph,
    Run, RunningSurfaceDistanceHints, RunningSurfaceLineSpacingHints, RunningSurfaceTabStopHints,
    RunningSurfaceTableCellTabStopHints, SectionBreakKind, SectionColumnLayoutHints, SectionSetup,
    Spacing, TabAlignment, TabLeader, TabStop, Table, TableBorderSide, TableCellLineSpacingHints,
    TableCellNestedPaginationHints, TableCellPaginationHints, TableCellTabStopHints,
    TablePaginationHints, TableRowPaginationHint, VCell, VertAlign,
};
use crate::page_number::{format_page_number, PageNumberFormat};
use crate::report::{self, FeatureInventory, RenderReport, RenderWarning, RenderedPdf};
use crate::symbols::{self, SymbolFont};
use crate::{Error, Result};
use crate::{FieldKind, FloatingShape, ShapePosition};

// A4 fallback page geometry, in PDF points (used when the model has no page setup).
const PAGE_W: f32 = 595.0;
const PAGE_H: f32 = 842.0;
const MARGIN: f32 = 56.0;

/// Per-document page geometry in PDF points, derived from the model's `PageSetup`
/// (so Letter, A3, custom margins, and landscape all render at the right size
/// instead of a fixed A4). Replaces the former page-size constants.
#[derive(Clone, Copy, PartialEq)]
struct Geom {
    page_w: f32,
    page_h: f32,
    left: f32,
    right: f32,
    top_m: f32,
    bottom_m: f32,
}

impl Geom {
    fn from_setup(p: &PageSetup) -> Geom {
        let page_w = if p.width_pt > 72.0 {
            p.width_pt
        } else {
            PAGE_W
        };
        let page_h = if p.height_pt > 72.0 {
            p.height_pt
        } else {
            PAGE_H
        };
        // Clamp each side so the content box stays positive even on odd margins.
        let max_h = (page_w / 2.0 - 20.0).max(0.0);
        let max_v = (page_h / 2.0 - 20.0).max(0.0);
        let pick = |v: f32, dflt: f32, max: f32| (if v > 0.0 { v } else { dflt }).min(max);
        Geom {
            page_w,
            page_h,
            left: pick(p.left(), MARGIN, max_h),
            right: pick(p.right(), MARGIN, max_h),
            top_m: pick(p.top(), MARGIN, max_v),
            bottom_m: pick(p.bottom(), MARGIN, max_v),
        }
    }
    fn content_w(&self) -> f32 {
        (self.page_w - self.left - self.right).max(20.0)
    }
    fn top(&self) -> f32 {
        self.top_m
    }
    fn bottom(&self) -> f32 {
        self.page_h - self.bottom_m
    }

    fn with_content_width(self, width: f32) -> Self {
        let width = width.clamp(MIN_COLUMN_WIDTH_PT, self.content_w());
        Self {
            right: (self.page_w - self.left - width).max(0.0),
            ..self
        }
    }

    fn from_section(setup: &SectionSetup) -> Self {
        Self::from_setup(&setup.page)
    }
}

const PARA_GAP: f32 = 6.0;
const CELL_PAD: f32 = 3.0;
const BORDER: f32 = 0.4;
const MAX_TABLE_BORDER_SIZE_EIGHTHS: u16 = 96;
/// Left indent added per list nesting level, in points.
const LIST_INDENT: f32 = 18.0;
/// Max nesting depth for tables-in-cells laid out by `shape_cell` (panic-free
/// bound against pathologically nested tables). The outermost cell is depth 0, so this
/// draws every table `check_table_nesting` admits; a lower limit would drop text.
const MAX_CELL_DEPTH: u32 = crate::model::MAX_MODEL_TABLE_DEPTH as u32 - 1;
/// Max laid-out lines kept for a single table cell. A cell taller than ~78 pages is not a
/// real document, but an unbounded line count makes the page-split paginator O(L²) (it peels
/// one page-worth per `split_row` pass). Far above any real cell; bounds the worst case.
const MAX_CELL_LINES: usize = 4096;
/// Most cells laid out for the fragments of one row of a nested table, which can break
/// after every line. Reached only by a cell of thousands of lines beside other cells.
const MAX_NESTED_ROW_FRAGMENT_CELLS: usize = 1 << 15;
/// Top of the running-header text band (within the top margin).
const HEADER_Y: f32 = 24.0;
/// Gap below the content box before the running-footer band.
const FOOTER_GAP: f32 = 8.0;
/// Hard cap on grid columns / a cell's column or row span, so a hostile model
/// (e.g. `col_span = u16::MAX`) cannot amplify into millions of cells/elements.
/// Far above any real document (Excel maxes at 16384 columns).
const MAX_TABLE_COLS: usize = 1024;
const EMU_PER_PT: f32 = 12_700.0;
const MAX_FLOATING_SHAPE_OVERLAYS: usize = 64;
const SMALL_CAPS_SCALE: f32 = 0.8;
const VERTICAL_ALIGN_SCALE: f32 = 0.65;
const MAX_CELL_INSET_PT: f32 = 720.0;
const DEFAULT_TAB_STOP_PT: f32 = 36.0;
const COLUMN_GAP_PT: f32 = 18.0;
const COLUMN_SEPARATOR_WIDTH_PT: f32 = 0.5;
const MIN_COLUMN_WIDTH_PT: f32 = 20.0;
const MAX_SECTION_COLUMNS: usize = 64;
const MAX_TARGET_COLUMN_REWRAP_PASSES: usize = 4;
// Keep hostile numeric attributes away from PDF-coordinate overflow while
// leaving every practical document value untouched.
const MAX_ABSOLUTE_LINE_HEIGHT_PT: f32 = 1_000_000.0;
const RIGHT_TO_LEFT_MARK: char = '\u{200F}';
const RIGHT_TO_LEFT_ISOLATE: char = '\u{2067}';
const POP_DIRECTIONAL_ISOLATE: char = '\u{2069}';

#[derive(Clone, Copy, Default)]
pub(crate) struct SourceRenderHints<'a> {
    pub(crate) pagination: &'a [PaginationHint],
    pub(crate) pagination_boundaries: &'a [usize],
    pub(crate) line_spacing: &'a [Option<LineSpacingHint>],
    pub(crate) tab_stops: &'a [Vec<TabStop>],
    pub(crate) column_break_offsets: &'a [Vec<usize>],
    pub(crate) section_column_gap_pt: &'a [Option<f32>],
    pub(crate) section_column_layouts: &'a [Option<SectionColumnLayoutHints>],
    pub(crate) section_column_separators: &'a [bool],
    pub(crate) section_column_rtl: &'a [bool],
    pub(crate) final_section_column_gap_pt: Option<f32>,
    pub(crate) final_section_column_layout: Option<&'a SectionColumnLayoutHints>,
    pub(crate) final_section_column_separator: bool,
    pub(crate) final_section_column_rtl: bool,
    pub(crate) default_tab_stop_pt: Option<f32>,
    /// Break between a repeated table header and the first body row, as Word does
    /// for documents in a compatibility mode older than Word 2013.
    pub(crate) table_headers_break_alone: bool,
    pub(crate) table_row_pagination: &'a [Vec<TableRowPaginationHint>],
    pub(crate) table_cell_pagination: &'a [TableCellPaginationHints],
    pub(crate) table_cell_line_spacing: &'a [TableCellLineSpacingHints],
    pub(crate) table_nested_pagination: &'a [TableCellNestedPaginationHints],
    pub(crate) table_cell_tab_stops: &'a [TableCellTabStopHints],
    pub(crate) running_line_spacing: &'a [RunningSurfaceLineSpacingHints],
    pub(crate) running_tab_stops: &'a [RunningSurfaceTabStopHints],
    pub(crate) running_table_cell_tab_stops: &'a [RunningSurfaceTableCellTabStopHints],
    pub(crate) running_surface_distances: &'a [RunningSurfaceDistanceHints],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DynamicTextKind {
    PageNumber,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DynamicTextRun {
    kind: DynamicTextKind,
    page_field_index: Option<usize>,
    number_format: Option<PageNumberFormat>,
    text_format: Option<FieldTextFormat>,
    props: CharProps,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PageDisplayNumber {
    value: usize,
    format: Option<PageNumberFormat>,
}

impl PageDisplayNumber {
    fn decimal(value: usize) -> Self {
        Self {
            value,
            format: None,
        }
    }

    fn text(self) -> Option<String> {
        format_page_number(self.value, self.format)
    }
}

/// One drawable run on a line: its x offset within the content box, neutral
/// glyph and font data, the size, the fill color, and the source text (for the
/// ToUnicode map that keeps the PDF text selectable).
#[derive(Clone)]
struct RunDraw {
    x: f32,
    glyphs: Vec<KrillaGlyph>,
    scene_font: SceneFontResource,
    size: f32,
    color: rgb::Color,
    highlight: Option<rgb::Color>,
    ascent: f32,
    descent: f32,
    baseline_shift: f32,
    underline: Option<TextDecoration>,
    strikethrough: Option<TextDecoration>,
    /// Hyperlink target, if this run is part of a `FieldRole::Hyperlink` range.
    link: Option<Rc<str>>,
    /// Dynamic text to re-shape when the final page context is known.
    dynamic: Option<DynamicTextRun>,
    text: Rc<str>,
    is_rtl: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RunPaint {
    color: rgb::Color,
    highlight: Option<rgb::Color>,
    baseline_shift: f32,
    underline: bool,
    strikethrough: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct LineBackground {
    color: rgb::Color,
    width: f32,
}

#[derive(Clone, Copy)]
struct TabLeaderSpan {
    start: f32,
    end: f32,
    style: TabLeader,
    color: rgb::Color,
}

impl RunDraw {
    /// Advance width of the run in points (sum of glyph advances × size).
    fn width(&self) -> f32 {
        self.glyphs.iter().map(|g| g.x_advance).sum::<f32>() * self.size
    }
}

impl SceneGlyph {
    fn from_krilla(glyph: &KrillaGlyph, text: &str) -> Option<Self> {
        let range = glyph.text_range.clone();
        if glyph.location.is_some()
            || range.start >= range.end
            || range.end > text.len()
            || !text.is_char_boundary(range.start)
            || !text.is_char_boundary(range.end)
            || ![
                glyph.x_advance,
                glyph.x_offset,
                glyph.y_offset,
                glyph.y_advance,
            ]
            .into_iter()
            .all(f32::is_finite)
        {
            return None;
        }
        Some(Self {
            glyph_id: glyph.glyph_id.to_u32(),
            text_range: range,
            x_advance: glyph.x_advance,
            x_offset: glyph.x_offset,
            y_offset: glyph.y_offset,
            y_advance: glyph.y_advance,
        })
    }
}

impl PageScene {
    fn push_glyph_run(&mut self, run: &RunDraw, x_abs: f32, baseline_y: f32) -> Result<usize> {
        let Some(origin) = ScenePoint::new(x_abs + run.x, baseline_y + run.baseline_shift) else {
            return Err(Error::Render(
                "page scene contains an invalid glyph run".into(),
            ));
        };
        let decoration_is_valid = |decoration: Option<TextDecoration>| {
            decoration.is_none_or(|decoration| {
                decoration.offset.is_finite()
                    && decoration.thickness.is_finite()
                    && decoration.thickness > 0.0
            })
        };
        if run.glyphs.is_empty()
            || run.text.is_empty()
            || !run.scene_font.is_valid()
            || ![run.size, run.ascent, run.descent]
                .into_iter()
                .all(f32::is_finite)
            || run.size <= 0.0
            || !decoration_is_valid(run.underline)
            || !decoration_is_valid(run.strikethrough)
        {
            return Err(Error::Render(
                "page scene contains an invalid glyph run".into(),
            ));
        }
        if self.operations.len() >= self.operation_limit {
            return Err(Error::Render(format!(
                "page scene exceeds the {}-operation limit",
                self.operation_limit
            )));
        }
        let Some(next_glyph_count) = self.glyph_count.checked_add(run.glyphs.len()) else {
            return Err(Error::Render(format!(
                "page scene exceeds the {}-glyph limit",
                self.glyph_limit
            )));
        };
        if next_glyph_count > self.glyph_limit {
            return Err(Error::Render(format!(
                "page scene exceeds the {}-glyph limit",
                self.glyph_limit
            )));
        }
        let glyphs = run
            .glyphs
            .iter()
            .map(|glyph| SceneGlyph::from_krilla(glyph, &run.text))
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Error::Render("page scene contains an invalid glyph run".into()))?;
        let existing = self
            .font_resources
            .iter()
            .position(|candidate| candidate.shares_source_with(&run.scene_font));
        let font = match existing {
            Some(index) => SceneFontId(index),
            None => {
                if self.font_resources.len() >= self.font_limit {
                    return Err(Error::Render(format!(
                        "page scene exceeds the {}-font-resource limit",
                        self.font_limit
                    )));
                }
                let id = SceneFontId(self.font_resources.len());
                self.font_resources.push(run.scene_font.clone());
                id
            }
        };
        let operation_index = self.operations.len();
        self.operations.push(PageSceneOp::GlyphRun(SceneGlyphRun {
            font,
            origin,
            glyphs: glyphs.into_boxed_slice(),
            text: run.text.clone(),
            size: run.size,
            color: run.color,
            highlight: run.highlight,
            ascent: run.ascent,
            descent: run.descent,
            underline: run.underline,
            strikethrough: run.strikethrough,
            link: run.link.clone(),
            is_rtl: run.is_rtl,
        }));
        self.glyph_count = next_glyph_count;
        Ok(operation_index)
    }
}

/// A laid-out line: its advance height, the baseline offset from the line top,
/// its left indent (0 inside table cells; set for indented/list paragraphs), and
/// its runs.
#[derive(Clone)]
struct LineLayout {
    height: f32,
    /// Visible extent of explicit auto spacing, separate from its line advance.
    fit_height: Option<f32>,
    baseline: f32,
    clip_to_height: bool,
    x_indent: f32,
    char_range: Option<LineCharRange>,
    background: Option<LineBackground>,
    cell_spacing: CellLineSpacing,
    cell_paragraph: Option<CellParagraphLine>,
    cell_cant_split_group: Option<NonZeroUsize>,
    cell_visual: Option<CellVisual>,
    leaders: Vec<TabLeaderSpan>,
    runs: Vec<RunDraw>,
}

impl LineLayout {
    fn fit_height(&self) -> f32 {
        let fit = self
            .fit_height
            .filter(|height| height.is_finite() && *height > 0.0)
            .unwrap_or(self.height);
        let fit = if self.fit_height.is_some() {
            self.leaders.iter().fold(fit, |extent, leader| {
                if !leader.start.is_finite() || !leader.end.is_finite() {
                    return extent;
                }
                // These leader strokes can extend below the font's descent.
                match leader.style {
                    TabLeader::Bar => extent.max(self.height).max(1.8),
                    TabLeader::Underscore if leader.start != leader.end => {
                        extent.max((self.baseline + 1.0) + 0.8)
                    }
                    _ => extent,
                }
            })
        } else {
            fit
        };
        if self.clip_to_height
            || self.background.is_some()
            || self.cell_visual.is_some()
            || self.runs.iter().any(|run| run.link.is_some())
        {
            fit.max(self.height)
        } else {
            fit
        }
    }

    fn cell_extent(&self) -> f32 {
        self.cell_spacing.before + self.height + self.cell_spacing.after
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct CellLineSpacing {
    before: f32,
    after: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CellParagraphLine {
    scope_id: usize,
    paragraph_id: usize,
    line_index: usize,
    line_count: usize,
    pagination: PaginationHint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LineCharRange {
    start: usize,
    end: usize,
}

impl LineCharRange {
    fn contains(self, offset: usize) -> bool {
        self.start <= offset && offset <= self.end
    }
}

/// A bordered table cell: its canonical horizontal edges and modeled width
/// (relative to the content origin), its wrapped rich text lines, the background
/// fill, and the vertical alignment.
#[derive(Clone)]
struct CellBox {
    x: f32,
    right: f32,
    width: f32,
    lines: Vec<LineLayout>,
    insets: CellInsets,
    shading: Option<rgb::Color>,
    valign: VCell,
    border_edges: CellBorderEdges,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CellInsets {
    top: f32,
    right: f32,
    bottom: f32,
    left: f32,
}

impl CellInsets {
    fn zero() -> Self {
        Self {
            top: 0.0,
            right: 0.0,
            bottom: 0.0,
            left: 0.0,
        }
    }
}

/// One table row: its height and the cells across it (including empty cells where
/// a `row_span` from an earlier row covers a column).
#[derive(Clone)]
struct RowLayout {
    height: f32,
    cells: Vec<CellBox>,
    cant_split: bool,
    /// Keep the whole row on the same page as the start of what follows it.
    keep_next: bool,
    border: TableBorderPaints,
    table_id: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TableBorderPaint {
    color: rgb::Color,
    width: f32,
}

impl Default for TableBorderPaint {
    fn default() -> Self {
        Self {
            color: rgb::Color::black(),
            width: BORDER,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TableBorderPaints {
    top: TableBorderPaint,
    left: TableBorderPaint,
    bottom: TableBorderPaint,
    right: TableBorderPaint,
    inside_h: TableBorderPaint,
    inside_v: TableBorderPaint,
}

impl TableBorderPaints {
    fn get(self, side: TableBorderSide) -> TableBorderPaint {
        match side {
            TableBorderSide::Top => self.top,
            TableBorderSide::Left => self.left,
            TableBorderSide::Bottom => self.bottom,
            TableBorderSide::Right => self.right,
            TableBorderSide::InsideHorizontal => self.inside_h,
            TableBorderSide::InsideVertical => self.inside_v,
        }
    }

    fn with_max_width(self, max_width: f32) -> Self {
        let bound = |paint: TableBorderPaint| TableBorderPaint {
            width: paint.width.min(max_width),
            ..paint
        };
        Self {
            top: bound(self.top),
            left: bound(self.left),
            bottom: bound(self.bottom),
            right: bound(self.right),
            inside_h: bound(self.inside_h),
            inside_v: bound(self.inside_v),
        }
    }
}

impl Default for TableBorderPaints {
    fn default() -> Self {
        let paint = TableBorderPaint::default();
        Self {
            top: paint,
            left: paint,
            bottom: paint,
            right: paint,
            inside_h: paint,
            inside_v: paint,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CellBorderEdges {
    top: Option<TableBorderSide>,
    left: Option<TableBorderSide>,
    bottom: Option<TableBorderSide>,
    right: Option<TableBorderSide>,
}

impl CellBorderEdges {
    #[cfg(test)]
    fn outer() -> Self {
        Self {
            top: Some(TableBorderSide::Top),
            left: Some(TableBorderSide::Left),
            bottom: Some(TableBorderSide::Bottom),
            right: Some(TableBorderSide::Right),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CellBorderPaints {
    top: Option<TableBorderPaint>,
    left: Option<TableBorderPaint>,
    bottom: Option<TableBorderPaint>,
    right: Option<TableBorderPaint>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct VerticalBorderLine {
    x: f32,
    paint: TableBorderPaint,
}

struct RenderedRowBorders {
    table_id: usize,
    bottom: f32,
    vertical: Vec<VerticalBorderLine>,
}

impl CellBorderPaints {
    fn resolve(edges: CellBorderEdges, paints: TableBorderPaints) -> Self {
        Self {
            top: edges.top.map(|side| paints.get(side)),
            left: edges.left.map(|side| paints.get(side)),
            bottom: edges.bottom.map(|side| paints.get(side)),
            right: edges.right.map(|side| paints.get(side)),
        }
    }

    #[cfg(test)]
    fn uniform(paint: TableBorderPaint) -> Self {
        Self {
            top: Some(paint),
            left: Some(paint),
            bottom: Some(paint),
            right: Some(paint),
        }
    }
}

#[derive(Clone, Copy)]
struct TopBottomBand {
    top: f32,
    bottom: f32,
    anchor_offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ImageLayout {
    image_w: f32,
    image_h: f32,
    bounds_w: f32,
    bounds_h: f32,
    rotation_degrees: i32,
}

#[derive(Clone)]
struct RenderImage {
    scene: SceneImageResource,
}

#[derive(Clone)]
enum CellVisual {
    Picture {
        image: RenderImage,
        layout: ImageLayout,
    },
    Chart {
        chart: Chart,
        width: f32,
        height: f32,
        layout: ScaledChartLayout,
    },
    NestedRow {
        row: Box<RowLayout>,
    },
}

impl CellVisual {
    fn fit_to_height(&mut self, max_height: f32) -> Option<f32> {
        match self {
            Self::Picture { layout, .. } => {
                let fitted = fit_image_layout_to_box(*layout, layout.bounds_w, max_height)?;
                *layout = fitted;
                Some(fitted.bounds_h)
            }
            Self::Chart {
                width,
                height,
                layout,
                ..
            } => {
                let fitted = fit_chart_layout_to_box(*width, *height, layout.bounds_w, max_height)?;
                *layout = fitted;
                Some(fitted.bounds_h)
            }
            Self::NestedRow { .. } => None,
        }
    }
}

/// A unit of block flow, paginated top-to-bottom. `Table` groups its rows (with the
/// header-row count) so pagination can repeat headers and split oversized rows;
/// `Row` is an individual placed row produced during pagination.
enum FlowItem {
    BlockStart {
        index: usize,
        pagination: PaginationHint,
    },
    TopBottomBand {
        top: f32,
        bottom: f32,
        anchor_offset: usize,
    },
    PaginationBoundary,
    Gap(f32),
    Line(LineLayout),
    Row(RowLayout),
    PageBreak,
    ColumnBreak,
    SectionColumnGap(f32),
    SectionColumnLayout(Rc<SectionColumnLayoutHints>),
    SectionColumnRtl,
    SectionBreak(SectionSetup),
    Table {
        rows: Vec<RowLayout>,
        header_rows: usize,
    },
    Picture {
        image: RenderImage,
        layout: ImageLayout,
    },
    Chart {
        chart: Chart,
        w: f32,
        h: f32,
    },
}

#[derive(Default)]
struct LayoutCapture {
    collect_page_fields: bool,
    page_fields: Vec<Option<usize>>,
    next_table_id: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LayoutCaptureCheckpoint {
    collect_page_fields: bool,
    page_field_count: usize,
    next_table_id: usize,
}

impl LayoutCapture {
    fn page_fields() -> Self {
        Self {
            collect_page_fields: true,
            page_fields: Vec::new(),
            next_table_id: 0,
        }
    }

    fn from_checkpoint(checkpoint: LayoutCaptureCheckpoint) -> Self {
        Self {
            collect_page_fields: checkpoint.collect_page_fields,
            page_fields: vec![None; checkpoint.page_field_count],
            next_table_id: checkpoint.next_table_id,
        }
    }

    fn register_page_field(&mut self) -> Option<usize> {
        if !self.collect_page_fields {
            return None;
        }
        let index = self.page_fields.len();
        self.page_fields.push(None);
        Some(index)
    }

    fn allocate_table_id(&mut self) -> usize {
        let id = self.next_table_id;
        self.next_table_id = self.next_table_id.saturating_add(1);
        id
    }

    fn checkpoint(&self) -> LayoutCaptureCheckpoint {
        LayoutCaptureCheckpoint {
            collect_page_fields: self.collect_page_fields,
            page_field_count: self.page_fields.len(),
            next_table_id: self.next_table_id,
        }
    }
}

#[derive(Clone)]
struct RenderPageSection {
    setup: SectionSetup,
    first_page_index: usize,
    section_index: usize,
}

#[derive(Debug, Clone, PartialEq)]
struct FloatingShapeOverlay {
    page_index: usize,
    behind_doc: bool,
    label: String,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BlockLinePage {
    page_index: usize,
    range: LineCharRange,
}

#[derive(Debug, Clone, Copy)]
enum ShapeAxis {
    Horizontal,
    Vertical,
}

/// Decode embedded image bytes into a neutral scene resource plus the current PDF
/// backend handle, by MIME when known and otherwise by magic-byte sniffing.
fn decode_image(bytes: &[u8], mime: Option<&str>) -> Option<(RenderImage, u32, u32)> {
    let is_webp = bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP";
    let encoding = match mime {
        Some("image/png") => SceneImageEncoding::Png,
        Some("image/jpeg") => SceneImageEncoding::Jpeg,
        Some("image/gif") => SceneImageEncoding::Gif,
        Some("image/webp") => SceneImageEncoding::Webp,
        _ if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) => SceneImageEncoding::Png,
        _ if bytes.starts_with(&[0xFF, 0xD8]) => SceneImageEncoding::Jpeg,
        _ if bytes.starts_with(b"GIF8") => SceneImageEncoding::Gif,
        _ if is_webp => SceneImageEncoding::Webp,
        _ => return None,
    };
    let bytes = Arc::new(bytes.to_vec());
    let data: Data = bytes.clone().into();
    let pdf = match encoding {
        SceneImageEncoding::Png => PdfImage::from_png(data, false),
        SceneImageEncoding::Jpeg => PdfImage::from_jpeg(data, false),
        SceneImageEncoding::Gif => PdfImage::from_gif(data, false),
        SceneImageEncoding::Webp => PdfImage::from_webp(data, false),
        SceneImageEncoding::Rgba8 => return None,
    }
    .ok()?;
    let (width_px, height_px) = pdf.size();
    let scene = SceneImageResource {
        encoding,
        bytes,
        width_px,
        height_px,
    };
    Some((RenderImage { scene }, width_px, height_px))
}

fn decode_model_image(img: &Image) -> Option<(RenderImage, u32, u32)> {
    let bytes = img.bytes.as_ref()?;
    if img.mime.as_deref() == Some(crate::image::MIME_RAW_RGBA) {
        let (width, height) = (img.width_px?, img.height_px?);
        let expected = (width as usize)
            .checked_mul(height as usize)?
            .checked_mul(4)?;
        if bytes.len() != expected {
            return None;
        }
        let scene = SceneImageResource {
            encoding: SceneImageEncoding::Rgba8,
            bytes: Arc::new(bytes.clone()),
            width_px: width,
            height_px: height,
        };
        return Some((RenderImage { scene }, width, height));
    }
    decode_image(bytes, img.mime.as_deref())
}

fn clockwise_rotation_components(degrees: i32) -> (f32, f32) {
    match degrees.rem_euclid(360) {
        0 => (1.0, 0.0),
        90 => (0.0, 1.0),
        180 => (-1.0, 0.0),
        270 => (0.0, -1.0),
        degrees => {
            let radians = (degrees as f32).to_radians();
            (radians.cos(), radians.sin())
        }
    }
}

fn image_layout(
    width_px: u32,
    height_px: u32,
    rotation_degrees: Option<i32>,
    max_w: f32,
    max_h: f32,
) -> Option<ImageLayout> {
    let mut image_w = width_px as f32 * 0.75;
    let mut image_h = height_px as f32 * 0.75;
    let rotation_degrees = rotation_degrees.unwrap_or(0).rem_euclid(360);
    let (cos, sin) = clockwise_rotation_components(rotation_degrees);
    let mut bounds_w = image_w * cos.abs() + image_h * sin.abs();
    let mut bounds_h = image_w * sin.abs() + image_h * cos.abs();
    if ![image_w, image_h, bounds_w, bounds_h, max_w, max_h]
        .into_iter()
        .all(|value| value.is_finite() && value > 0.0)
    {
        return None;
    }

    if bounds_w > max_w {
        let scale = max_w / bounds_w;
        image_w *= scale;
        image_h *= scale;
        bounds_w = max_w;
        bounds_h *= scale;
    }
    if bounds_h > max_h {
        let scale = max_h / bounds_h;
        image_w *= scale;
        image_h *= scale;
        bounds_w *= scale;
        bounds_h = max_h;
    }
    if ![image_w, image_h, bounds_w, bounds_h]
        .into_iter()
        .all(|value| value.is_finite() && value > 0.0)
    {
        return None;
    }
    Some(ImageLayout {
        image_w,
        image_h,
        bounds_w,
        bounds_h,
        rotation_degrees,
    })
}

fn image_paint_transform(layout: ImageLayout, bounds_x: f32, bounds_y: f32) -> SceneTransform {
    if layout.rotation_degrees == 0 {
        return SceneTransform::from_translate(bounds_x, bounds_y);
    }
    let (cos, sin) = clockwise_rotation_components(layout.rotation_degrees);
    let center_x = bounds_x + layout.bounds_w * 0.5;
    let center_y = bounds_y + layout.bounds_h * 0.5;
    let image_center_x = layout.image_w * 0.5;
    let image_center_y = layout.image_h * 0.5;
    SceneTransform::from_row(
        cos,
        sin,
        -sin,
        cos,
        center_x - cos * image_center_x + sin * image_center_y,
        center_y - sin * image_center_x - cos * image_center_y,
    )
}

/// Decode a model image and size it to a [`FlowItem::Picture`] (96-dpi px → PDF
/// points, rotated bounds fit to the content box and one page, aspect preserved).
/// `None` if there are no bytes or the format is undecodable.
fn image_flow_item(img: &Image, geom: Geom) -> Option<FlowItem> {
    let (image, width_px, height_px) = decode_model_image(img)?;
    let layout = image_layout(
        width_px,
        height_px,
        img.rotation_degrees,
        geom.content_w(),
        geom.bottom() - geom.top(),
    )?;
    Some(FlowItem::Picture { image, layout })
}

fn image_is_undecodable(img: &Image) -> bool {
    img.bytes.is_some() && decode_model_image(img).is_none()
}

fn image_missing_bytes(img: &Image) -> bool {
    img.bytes.is_none()
}

fn count_images_matching(blocks: &[Block], matches: fn(&Image) -> bool) -> usize {
    let mut count = 0;
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => {
                count += paragraph
                    .runs
                    .iter()
                    .filter(|run| !run.props.hidden)
                    .filter_map(|run| run.image.as_ref())
                    .filter(|image| matches(image))
                    .count();
            }
            Block::Table(table) => {
                for row in &table.rows {
                    for cell in &row.cells {
                        count += count_images_matching(&cell.blocks, matches);
                    }
                }
            }
            Block::Image(image) if matches(image) => count += 1,
            Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
        }
    }
    count
}

fn count_undecodable_images(blocks: &[Block]) -> usize {
    count_images_matching(blocks, image_is_undecodable)
}

fn count_missing_image_bytes(blocks: &[Block]) -> usize {
    count_images_matching(blocks, image_missing_bytes)
}

fn render_warnings_for_model(
    unsupported: &FeatureInventory,
    model: &DocModel,
) -> Vec<RenderWarning> {
    let mut warnings = report::render_warnings_for(unsupported);
    let missing_image_bytes = count_missing_image_bytes(&model.blocks);
    if missing_image_bytes > 0 {
        warnings.push(RenderWarning::MissingImageBytes {
            count: missing_image_bytes,
        });
    }
    let undecodable_images = count_undecodable_images(&model.blocks);
    if undecodable_images > 0 {
        warnings.push(RenderWarning::UndecodableRasterImages {
            count: undecodable_images,
        });
    }
    warnings
}

/// Size an authored chart block for PDF flow (96-dpi px -> PDF points, fit to
/// the content box and one page). Empty charts are skipped rather than rendered
/// as misleading empty axes.
fn authored_chart_dimensions(chart: &Chart) -> Option<(f32, f32)> {
    if chart.categories.is_empty() || chart.series.is_empty() {
        return None;
    }
    let width = chart.width_px.unwrap_or(480) as f32 * 0.75;
    let height = chart.height_px.unwrap_or(320) as f32 * 0.75;
    (width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0)
        .then_some((width, height))
}

fn chart_flow_item(chart: &Chart, geom: Geom) -> Option<FlowItem> {
    let (width, height) = authored_chart_dimensions(chart)?;
    let layout =
        fit_chart_layout_to_box(width, height, geom.content_w(), geom.bottom() - geom.top())?;
    Some(FlowItem::Chart {
        chart: chart.clone(),
        w: layout.bounds_w,
        h: layout.bounds_h,
    })
}

/// The system font stack, with Windows/Noto Korean faces preferred so Hangul
/// shapes even before fontique's automatic per-script fallback kicks in.
fn font_stack() -> FontFamily<'static> {
    FontFamily::List(Cow::Borrowed(&[
        FontFamilyName::Named(Cow::Borrowed("Malgun Gothic")),
        FontFamilyName::Named(Cow::Borrowed("Noto Sans CJK KR")),
        FontFamilyName::Named(Cow::Borrowed("Noto Sans KR")),
        FontFamilyName::Named(Cow::Borrowed("Noto Sans Arabic")),
        FontFamilyName::Named(Cow::Borrowed("Noto Sans Hebrew")),
        FontFamilyName::Named(Cow::Borrowed("Arial")),
    ]))
}

/// The system stack with a named face tried first (for an authored `CharProps.font`),
/// then the Korean-capable fallbacks.
fn named_stack(name: &str) -> FontFamily<'static> {
    FontFamily::List(Cow::Owned(vec![
        FontFamilyName::Named(Cow::Owned(name.to_string())),
        FontFamilyName::Named(Cow::Borrowed("Malgun Gothic")),
        FontFamilyName::Named(Cow::Borrowed("Noto Sans CJK KR")),
        FontFamilyName::Named(Cow::Borrowed("Noto Sans KR")),
        FontFamilyName::Named(Cow::Borrowed("Noto Sans Arabic")),
        FontFamilyName::Named(Cow::Borrowed("Noto Sans Hebrew")),
        FontFamilyName::Named(Cow::Borrowed("Arial")),
    ]))
}

/// Check boxes and Symbol/Wingdings equivalents that text fonts often lack.
/// Characters with an emoji form are left to the normal emoji fallback.
const SYMBOL_FALLBACK_CHARS: &str = "\
    ☐☑☒✓✗➢➔❖❍❑❒◆◻⧫⬥⬧✦✶✪☞✍∗⏐⎯↵ℑℜ℘⋅⇑⇓⟨⎛⎜⎝⎡⎢⎣⎧⎨\
    ⎩⎪⟩⎮⎞⎟⎠⎤⎥⎦⎫⎬⎭🖉✁🕭🕮✆🖃🗀🗁🗎🗏🗐🖮🖰🖳🖴🖫🖬✇🖎🏱🕆✞🕈✠🙰🙵⌧\
    ⮹🏶❝❞🙢🙠🙡🙣🙞🙜🙝🙟⬝🟂✷✹✵⯐⌖⟡⌑⯑✰⮰⮱⮲⮳⮴⮵⮶⮷🙪🙫🙕🙔🙗🙖🙐🙑🙒\
    🙓⌫⌦⮘⮙⮛⮈⮊⮉⮋⬉⬈⬋⬊⬄⇳⬁⬀⬃⬂\
";

fn needs_symbol_fallback(ch: char) -> bool {
    // The range test keeps ordinary text from searching the list.
    matches!(ch, '\u{2010}'..='\u{2BFF}' | '\u{1F300}'..='\u{1F8FF}')
        && SYMBOL_FALLBACK_CHARS.contains(ch)
}

/// Common-script fallback can miss these glyphs even when a system symbol font
/// covers them. Keep authored and normal fallback faces first.
fn add_symbol_fallbacks(
    builder: &mut parley::RangedBuilder<'_, rgb::Color>,
    text: &str,
    ranges: &[(usize, usize, CharProps)],
) {
    let mut last = (None, false);
    for (start, ch) in text.char_indices().filter(|(_, ch)| !ch.is_ascii()) {
        let font = props_at(ranges, start)
            .and_then(|props| props.font.as_deref())
            .filter(|name| !name.is_empty());
        if !needs_symbol_fallback(ch) {
            // Neighbors nearly always share a font, so its name is looked up on change.
            if last.0 != font {
                last = (font, font.and_then(SymbolFont::named).is_some());
            }
            if !last.1 {
                continue;
            }
        }
        let mut stack = font.map_or_else(font_stack, named_stack);
        if let FontFamily::List(families) = &mut stack {
            families.to_mut().extend([
                FontFamilyName::Named(Cow::Borrowed("Segoe UI Symbol")),
                FontFamilyName::Named(Cow::Borrowed("Noto Sans Symbols 2")),
            ]);
        }
        builder.push(
            StyleProperty::FontFamily(stack),
            start..start + ch.len_utf8(),
        );
    }
}

/// The `CharProps` range covering byte `pos`.
fn props_at(ranges: &[(usize, usize, CharProps)], pos: usize) -> Option<&CharProps> {
    // `ranges` are appended in run order, so they are sorted by start and non-overlapping:
    // binary-search the one covering `pos` instead of scanning from the front per cluster,
    // which made shaping O(clusters × runs) = O(N²) on a paragraph of many tiny runs.
    let i = ranges.partition_point(|(s, _, _)| *s <= pos);
    if i == 0 {
        return None;
    }
    let (_, e, p) = &ranges[i - 1];
    (pos < *e).then_some(p)
}

fn model_color(color: Color) -> rgb::Color {
    rgb::Color::new(color.r, color.g, color.b)
}

#[cfg(test)]
fn color_at(ranges: &[(usize, usize, CharProps)], pos: usize) -> rgb::Color {
    props_at(ranges, pos)
        .and_then(|props| props.color)
        .map(model_color)
        .unwrap_or_else(|| rgb::Color::new(0, 0, 0))
}

fn word_highlight(value: Option<&str>) -> Option<rgb::Color> {
    let value = value?.trim();
    let color = match value.to_ascii_lowercase().as_str() {
        "black" => (0x00, 0x00, 0x00),
        "blue" => (0x00, 0x00, 0xFF),
        "cyan" => (0x00, 0xFF, 0xFF),
        "green" => (0x00, 0xFF, 0x00),
        "magenta" => (0xFF, 0x00, 0xFF),
        "red" => (0xFF, 0x00, 0x00),
        "yellow" => (0xFF, 0xFF, 0x00),
        "white" => (0xFF, 0xFF, 0xFF),
        "darkblue" => (0x00, 0x00, 0x80),
        "darkcyan" => (0x00, 0x80, 0x80),
        "darkgreen" => (0x00, 0x80, 0x00),
        "darkmagenta" => (0x80, 0x00, 0x80),
        "darkred" => (0x80, 0x00, 0x00),
        "darkyellow" => (0x80, 0x80, 0x00),
        "darkgray" | "darkgrey" => (0x80, 0x80, 0x80),
        "lightgray" | "lightgrey" => (0xC0, 0xC0, 0xC0),
        _ => return None,
    };
    Some(rgb::Color::new(color.0, color.1, color.2))
}

fn synthetic_font_scale(props: &CharProps) -> f32 {
    let small_caps = if props.small_caps {
        SMALL_CAPS_SCALE
    } else {
        1.0
    };
    let vertical = if props.vert_align == VertAlign::Baseline {
        1.0
    } else {
        VERTICAL_ALIGN_SCALE
    };
    small_caps * vertical
}

fn paint_at(ranges: &[(usize, usize, CharProps)], pos: usize, font_size: f32) -> RunPaint {
    let Some(props) = props_at(ranges, pos) else {
        return default_run_paint();
    };
    let baseline_shift = match props.vert_align {
        VertAlign::Baseline => 0.0,
        VertAlign::Super => -font_size * 0.55,
        VertAlign::Sub => font_size * 0.25,
    };
    RunPaint {
        color: props
            .color
            .map(model_color)
            .unwrap_or_else(|| rgb::Color::new(0, 0, 0)),
        highlight: word_highlight(props.highlight.as_deref()),
        baseline_shift,
        underline: props.underline,
        strikethrough: props.strike,
    }
}

fn default_run_paint() -> RunPaint {
    RunPaint {
        color: rgb::Color::new(0, 0, 0),
        highlight: None,
        baseline_shift: 0.0,
        underline: false,
        strikethrough: false,
    }
}

/// Apply `w:caps`/`w:smallCaps` to a run's text for rendering — both display
/// uppercased (small-caps is approximated as full caps). Render-only: the stored
/// model text keeps its original case, so `text()`/exporters match the source.
fn cased(props: &CharProps, text: &str) -> String {
    if props.caps || props.small_caps {
        text.to_uppercase()
    } else {
        text.to_string()
    }
}

/// Decode symbol-font codes to Unicode. With `font_installed`, private-use codes
/// stay as stored: the authored font draws exactly those, and only those.
fn font_mapped_text(props: &CharProps, text: &str, font_installed: bool) -> String {
    let Some(font) = props.font.as_deref().and_then(SymbolFont::named) else {
        return text.to_string();
    };
    text.chars()
        .map(|ch| match font.to_unicode(ch) {
            Some(mapped) if !(font_installed && symbols::is_private_use(ch)) => mapped,
            _ => ch,
        })
        .collect()
}

#[cfg(test)]
fn display_text(props: &CharProps, text: &str) -> String {
    font_mapped_text(props, &cased(props, text), false)
}

struct StyledDisplaySegment {
    text: String,
    props: CharProps,
    source_start: usize,
    source_end: usize,
}

fn styled_display_segments(
    props: &CharProps,
    text: &str,
    font_installed: bool,
) -> Vec<StyledDisplaySegment> {
    let source_len = text.chars().count();
    if text.is_empty() {
        return Vec::new();
    }
    if props.caps || !props.small_caps {
        let mut shaped_props = props.clone();
        // Casing is materialized into the display string. With both properties
        // set, all-caps wins and authored capitals retain their full size.
        shaped_props.caps = false;
        if props.caps {
            shaped_props.small_caps = false;
        }
        return vec![StyledDisplaySegment {
            text: font_mapped_text(props, &cased(props, text), font_installed),
            props: shaped_props,
            source_start: 0,
            source_end: source_len,
        }];
    }

    let mut segments: Vec<StyledDisplaySegment> = Vec::new();
    for (source_start, ch) in text.chars().enumerate() {
        let synthetic_small_cap = ch.is_lowercase();
        let visible = if synthetic_small_cap {
            ch.to_uppercase().collect::<String>()
        } else {
            ch.to_string()
        };
        let mut shaped_props = props.clone();
        shaped_props.caps = false;
        shaped_props.small_caps = synthetic_small_cap;
        let visible = font_mapped_text(&shaped_props, &visible, font_installed);
        if let Some(last) = segments.last_mut() {
            if last.props == shaped_props && last.source_end == source_start {
                last.text.push_str(&visible);
                last.source_end += 1;
                continue;
            }
        }
        segments.push(StyledDisplaySegment {
            text: visible,
            props: shaped_props,
            source_start,
            source_end: source_start + 1,
        });
    }
    segments
}

fn append_directional_control(
    text: &mut String,
    ranges: &mut Vec<(usize, usize, CharProps)>,
    source_char_ranges: Option<&mut Vec<(usize, usize)>>,
    props: CharProps,
    control: char,
    source_offset: usize,
) {
    let start = text.len();
    text.push(control);
    ranges.push((start, text.len(), props));
    if let Some(source_char_ranges) = source_char_ranges {
        source_char_ranges.push((source_offset, source_offset));
    }
}

fn has_visible_text(text: &str) -> bool {
    text.chars()
        .any(|ch| !ch.is_whitespace() && !is_injected_directional_control(ch))
}

fn is_injected_directional_control(ch: char) -> bool {
    matches!(
        ch,
        RIGHT_TO_LEFT_MARK | RIGHT_TO_LEFT_ISOLATE | POP_DIRECTIONAL_ISOLATE
    )
}

fn floor_char_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index > 0 && !text.is_char_boundary(index) {
        index -= 1;
    }
    index
}

fn ceil_char_boundary(text: &str, index: usize) -> usize {
    let mut index = index.min(text.len());
    while index < text.len() && !text.is_char_boundary(index) {
        index += 1;
    }
    index
}

fn clamp_char_range(text: &str, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
    if range.start >= range.end {
        let pos = floor_char_boundary(text, range.start);
        return pos..pos;
    }
    let start = floor_char_boundary(text, range.start);
    let end = ceil_char_boundary(text, range.end);
    if start >= end {
        start..start
    } else {
        start..end
    }
}

fn drawable_text_range(text: &str, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let mut range = clamp_char_range(text, range);
    while let Some(ch) = text
        .get(range.clone())
        .and_then(|slice| slice.chars().next())
    {
        if !is_injected_directional_control(ch) {
            break;
        }
        range.start += ch.len_utf8();
    }
    while let Some(ch) = text
        .get(range.clone())
        .and_then(|slice| slice.chars().next_back())
    {
        if !is_injected_directional_control(ch) {
            break;
        }
        range.end -= ch.len_utf8();
    }
    range
}

fn placeholder_label(count: usize, singular: &str, plural: &str, suffix: &str) -> String {
    let label = if count == 1 { singular } else { plural };
    format!("[rwml preview placeholder: {count} {label} {suffix}]")
}

fn emu_to_pt(value: i64) -> f32 {
    value as f32 / EMU_PER_PT
}

fn format_pt(value: f32) -> String {
    let rounded = value.round();
    if (value - rounded).abs() < 0.05 {
        format!("{}", rounded as i32)
    } else {
        format!("{value:.1}")
    }
}

fn shape_position_label(axis: ShapeAxis, pos: Option<&ShapePosition>) -> String {
    let axis_label = match axis {
        ShapeAxis::Horizontal => "x",
        ShapeAxis::Vertical => "y",
    };
    let Some(pos) = pos else {
        return format!("{axis_label} page");
    };
    let relative_from = pos.relative_from.as_deref().unwrap_or("page");
    if let Some(offset) = pos.offset_emu {
        let sign = if offset < 0 { "-" } else { "+" };
        return format!(
            "{axis_label} {relative_from} {sign} {} pt",
            format_pt(emu_to_pt(offset.saturating_abs()))
        );
    }
    if let Some(align) = pos.align.as_deref() {
        return format!("{axis_label} {relative_from} {align}");
    }
    format!("{axis_label} {relative_from}")
}

fn shape_simple_position_label(axis: ShapeAxis, shape: &FloatingShape) -> Option<String> {
    if shape.simple_position_enabled != Some(true) {
        return None;
    }
    let point = shape.simple_position?;
    let (axis_label, value) = match axis {
        ShapeAxis::Horizontal => ("x", point.x_emu),
        ShapeAxis::Vertical => ("y", point.y_emu),
    };
    Some(format!(
        "{axis_label} simplePos {} pt",
        format_pt(emu_to_pt(value))
    ))
}

fn floating_shape_axis_label(shape: &FloatingShape, axis: ShapeAxis) -> String {
    shape_simple_position_label(axis, shape).unwrap_or_else(|| match axis {
        ShapeAxis::Horizontal => shape_position_label(axis, shape.horizontal_position.as_ref()),
        ShapeAxis::Vertical => shape_position_label(axis, shape.vertical_position.as_ref()),
    })
}

fn floating_shape_name(shape: &FloatingShape, index: usize) -> String {
    for value in [
        shape.name.as_deref(),
        shape.description.as_deref(),
        (!shape.id.is_empty()).then_some(shape.id.as_str()),
    ]
    .into_iter()
    .flatten()
    {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return trimmed.to_string();
        }
    }
    format!("#{index}")
}

fn compact_shape_text_label(prefix: &str, text: &str) -> Option<String> {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() {
        return None;
    }
    let max_chars = 48;
    let value = if normalized.chars().count() > max_chars {
        let mut truncated = normalized.chars().take(max_chars - 3).collect::<String>();
        truncated.push_str("...");
        truncated
    } else {
        normalized
    };
    Some(format!("{prefix} {value}"))
}

fn shape_color_label(prefix: &str, color: crate::Color) -> String {
    format!("{prefix} #{:02X}{:02X}{:02X}", color.r, color.g, color.b)
}

fn shape_effect_extent_label(effect: crate::ShapeEffectExtent) -> String {
    format!(
        "effect l {} pt, t {} pt, r {} pt, b {} pt",
        format_pt(emu_to_pt(effect.left_emu)),
        format_pt(emu_to_pt(effect.top_emu)),
        format_pt(emu_to_pt(effect.right_emu)),
        format_pt(emu_to_pt(effect.bottom_emu))
    )
}

fn shape_distance_label(prefix: &str, distance: crate::ShapeDistance) -> Option<String> {
    let values = [
        ("t", distance.top_emu),
        ("b", distance.bottom_emu),
        ("l", distance.left_emu),
        ("r", distance.right_emu),
    ]
    .into_iter()
    .filter_map(|(label, value)| {
        value.map(|value| format!("{label} {} pt", format_pt(emu_to_pt(value))))
    })
    .collect::<Vec<_>>();
    (!values.is_empty()).then(|| format!("{prefix} {}", values.join(", ")))
}

fn floating_shape_label(shape: &FloatingShape, index: usize, w: f32, h: f32) -> String {
    let mut layout = vec![
        floating_shape_axis_label(shape, ShapeAxis::Horizontal),
        floating_shape_axis_label(shape, ShapeAxis::Vertical),
    ];
    if let Some(relative_height) = shape.relative_height {
        layout.push(format!("z {relative_height}"));
    }
    if let Some(behind_doc) = shape.behind_doc {
        layout.push(if behind_doc { "behind" } else { "front" }.to_string());
    }
    if let Some(distance_label) = shape_distance_label("anchor dist", shape.distance) {
        layout.push(distance_label);
    }
    if let Some(wrapping) = shape.wrapping.as_ref() {
        layout.push(match wrapping.text.as_deref() {
            Some(text) if !text.trim().is_empty() => {
                format!("wrap {} {}", wrapping.kind, text.trim())
            }
            _ => format!("wrap {}", wrapping.kind),
        });
        if let Some(distance_label) = shape_distance_label("wrap dist", wrapping.distance) {
            if let Some(last) = layout.last_mut() {
                last.push(' ');
                last.push_str(&distance_label);
            }
        }
        if !wrapping.polygon.is_empty() {
            if let Some(last) = layout.last_mut() {
                last.push_str(&format!(" wrap polygon {} pts", wrapping.polygon.len()));
            }
        }
    }
    if let Some(geometry) = shape.preset_geometry.as_deref() {
        let geometry = geometry.trim();
        if !geometry.is_empty() {
            layout.push(format!("geometry {geometry}"));
        }
    }
    if let Some(effect) = shape.effect_extent {
        layout.push(shape_effect_extent_label(effect));
    }
    if let Some(color) = shape.fill_color {
        layout.push(shape_color_label("fill", color));
    }
    if let Some(color) = shape.outline_color {
        layout.push(shape_color_label("outline", color));
    }
    if let Some(anchor_label) = shape
        .anchor_text
        .as_deref()
        .and_then(|text| compact_shape_text_label("anchor", text))
    {
        layout.push(anchor_label);
    }
    if let Some(text_label) = shape
        .text
        .as_deref()
        .and_then(|text| compact_shape_text_label("text", text))
    {
        layout.push(text_label);
    }
    format!(
        "floating shape {index}: {} ({} x {} pt, {})",
        floating_shape_name(shape, index),
        format_pt(w),
        format_pt(h),
        layout.join(", ")
    )
}

fn floating_shape_size(shape: &FloatingShape, geom: Geom) -> (f32, f32) {
    let (mut w, mut h) = shape
        .extent
        .map(|extent| (emu_to_pt(extent.cx_emu), emu_to_pt(extent.cy_emu)))
        .unwrap_or((96.0, 48.0));
    let max_w = (geom.page_w - 8.0).max(24.0);
    let max_h = (geom.page_h - 8.0).max(18.0);
    w = w.clamp(24.0, max_w);
    h = h.clamp(18.0, max_h);
    (w, h)
}

fn shape_reference(axis: ShapeAxis, relative_from: Option<&str>, geom: Geom) -> (f32, f32) {
    let relative_from = relative_from.unwrap_or("page").to_ascii_lowercase();
    match axis {
        ShapeAxis::Horizontal => match relative_from.as_str() {
            "page" => (0.0, geom.page_w),
            "leftmargin" => (0.0, geom.left),
            "rightmargin" => (geom.page_w - geom.right, geom.right),
            "margin" => (geom.left, geom.content_w()),
            _ => (geom.left, geom.content_w()),
        },
        ShapeAxis::Vertical => match relative_from.as_str() {
            "page" => (0.0, geom.page_h),
            "topmargin" => (0.0, geom.top_m),
            "bottommargin" => (geom.page_h - geom.bottom_m, geom.bottom_m),
            "margin" => (geom.top(), (geom.bottom() - geom.top()).max(1.0)),
            _ => (geom.top(), (geom.bottom() - geom.top()).max(1.0)),
        },
    }
}

fn aligned_shape_coordinate(base: f32, span: f32, size: f32, align: Option<&str>) -> f32 {
    match align.unwrap_or("left").to_ascii_lowercase().as_str() {
        "center" | "middle" => base + ((span - size) * 0.5).max(0.0),
        "right" | "bottom" | "outside" => base + (span - size).max(0.0),
        _ => base,
    }
}

fn floating_shape_coordinate(
    pos: Option<&ShapePosition>,
    axis: ShapeAxis,
    geom: Geom,
    size: f32,
) -> f32 {
    let (base, span) = shape_reference(axis, pos.and_then(|p| p.relative_from.as_deref()), geom);
    let raw = match pos {
        Some(pos) => pos
            .offset_emu
            .map(|offset| base + emu_to_pt(offset))
            .unwrap_or_else(|| aligned_shape_coordinate(base, span, size, pos.align.as_deref())),
        None => base,
    };
    let page_span = match axis {
        ShapeAxis::Horizontal => geom.page_w,
        ShapeAxis::Vertical => geom.page_h,
    };
    raw.clamp(0.0, (page_span - size).max(0.0))
}

fn floating_shape_simple_coordinate(
    shape: &FloatingShape,
    axis: ShapeAxis,
    size: f32,
    geom: Geom,
) -> Option<f32> {
    if shape.simple_position_enabled != Some(true) {
        return None;
    }
    let point = shape.simple_position?;
    let raw = match axis {
        ShapeAxis::Horizontal => emu_to_pt(point.x_emu),
        ShapeAxis::Vertical => emu_to_pt(point.y_emu),
    };
    let page_span = match axis {
        ShapeAxis::Horizontal => geom.page_w,
        ShapeAxis::Vertical => geom.page_h,
    };
    Some(raw.clamp(0.0, (page_span - size).max(0.0)))
}

fn bounded_top_bottom_vertical_coordinate(
    shape: &FloatingShape,
    geom: Geom,
    height: f32,
) -> Option<f32> {
    if shape.simple_position_enabled == Some(true) {
        return floating_shape_simple_coordinate(shape, ShapeAxis::Vertical, height, geom);
    }
    let position = shape.vertical_position.as_ref()?;
    let relative_from = position.relative_from.as_deref()?.to_ascii_lowercase();
    if !matches!(
        relative_from.as_str(),
        "page" | "margin" | "topmargin" | "bottommargin"
    ) {
        return None;
    }
    let has_supported_coordinate = position.offset_emu.is_some()
        || matches!(
            position
                .align
                .as_deref()
                .map(str::to_ascii_lowercase)
                .as_deref(),
            Some("top" | "center" | "middle" | "bottom")
        );
    has_supported_coordinate.then(|| {
        floating_shape_coordinate(
            shape.vertical_position.as_ref(),
            ShapeAxis::Vertical,
            geom,
            height,
        )
    })
}

fn nonnegative_emu_pt(value: Option<i64>) -> f32 {
    emu_to_pt(value.unwrap_or(0).max(0))
}

fn top_bottom_bands_by_block(
    model: &DocModel,
    shapes: &[FloatingShape],
    base_geom: Geom,
) -> Vec<Vec<TopBottomBand>> {
    let mut bands = vec![Vec::new(); model.blocks.len()];
    let geometries = section_geometries_by_block(&model.blocks, base_geom);
    for shape in shapes.iter().take(MAX_FLOATING_SHAPE_OVERLAYS) {
        let Some(wrapping) = shape
            .wrapping
            .as_ref()
            .filter(|wrapping| wrapping.kind.eq_ignore_ascii_case("topAndBottom"))
        else {
            continue;
        };
        if shape.behind_doc == Some(true) {
            continue;
        }
        let Some(block_index) = shape
            .anchor_block_index
            .filter(|&index| matches!(model.blocks.get(index), Some(Block::Paragraph(_))))
        else {
            continue;
        };
        let geom = geometries.get(block_index).copied().unwrap_or(base_geom);
        let Some(extent) = shape
            .extent
            .filter(|extent| extent.cx_emu > 0 && extent.cy_emu > 0)
        else {
            continue;
        };
        let Some(anchor_offset) = shape.anchor_char_offset else {
            continue;
        };
        let height = emu_to_pt(extent.cy_emu).min(geom.page_h.max(0.0));
        let Some(y) = bounded_top_bottom_vertical_coordinate(shape, geom, height) else {
            continue;
        };
        let effect_top = nonnegative_emu_pt(shape.effect_extent.map(|effect| effect.top_emu));
        let effect_bottom = nonnegative_emu_pt(shape.effect_extent.map(|effect| effect.bottom_emu));
        let distance_top = nonnegative_emu_pt(wrapping.distance.top_emu.or(shape.distance.top_emu));
        let distance_bottom =
            nonnegative_emu_pt(wrapping.distance.bottom_emu.or(shape.distance.bottom_emu));
        let top = (y - effect_top - distance_top).max(geom.top());
        let bottom = (y + height + effect_bottom + distance_bottom).min(geom.bottom());
        if top < bottom {
            bands[block_index].push(TopBottomBand {
                top,
                bottom,
                anchor_offset,
            });
        }
    }
    bands
}

fn floating_shape_overlays_for_pages(
    shapes: &[FloatingShape],
    base_geom: Geom,
    page_geometries: &[Geom],
    block_pages: &HashMap<usize, usize>,
    block_line_pages: &HashMap<usize, Vec<BlockLinePage>>,
) -> Vec<FloatingShapeOverlay> {
    let mut ordered_shapes = shapes
        .iter()
        .take(MAX_FLOATING_SHAPE_OVERLAYS)
        .enumerate()
        .collect::<Vec<_>>();
    ordered_shapes.sort_by_key(|(i, shape)| {
        (
            shape.behind_doc != Some(true),
            shape.relative_height.unwrap_or(0),
            *i,
        )
    });
    ordered_shapes
        .into_iter()
        .map(|(i, shape)| {
            let index = i + 1;
            let page_index =
                floating_shape_anchor_page(shape, block_pages, block_line_pages).unwrap_or(0);
            let geom = page_geometries
                .get(page_index)
                .copied()
                .unwrap_or(base_geom);
            let (w, h) = floating_shape_size(shape, geom);
            let x = floating_shape_simple_coordinate(shape, ShapeAxis::Horizontal, w, geom)
                .unwrap_or_else(|| {
                    floating_shape_coordinate(
                        shape.horizontal_position.as_ref(),
                        ShapeAxis::Horizontal,
                        geom,
                        w,
                    )
                });
            let y = floating_shape_simple_coordinate(shape, ShapeAxis::Vertical, h, geom)
                .unwrap_or_else(|| {
                    floating_shape_coordinate(
                        shape.vertical_position.as_ref(),
                        ShapeAxis::Vertical,
                        geom,
                        h,
                    )
                });
            FloatingShapeOverlay {
                page_index,
                behind_doc: shape.behind_doc == Some(true),
                label: floating_shape_label(shape, index, w, h),
                x,
                y,
                w,
                h,
            }
        })
        .collect()
}

fn floating_shape_anchor_page(
    shape: &FloatingShape,
    block_pages: &HashMap<usize, usize>,
    block_line_pages: &HashMap<usize, Vec<BlockLinePage>>,
) -> Option<usize> {
    let block_index = shape.anchor_block_index?;
    let block_page = block_pages.get(&block_index).copied();
    let Some(anchor_offset) = shape.anchor_char_offset else {
        return block_page;
    };
    block_line_pages
        .get(&block_index)
        .and_then(|lines| {
            lines
                .iter()
                .find(|line| line.range.contains(anchor_offset))
                .map(|line| line.page_index)
        })
        .or(block_page)
}

fn unsupported_placeholder_texts(features: &FeatureInventory) -> Vec<String> {
    let mut placeholders = Vec::new();
    if features.floating_shapes > 0 {
        placeholders.push(placeholder_label(
            features.floating_shapes,
            "floating shape",
            "floating shapes",
            "preserved but not positioned",
        ));
    }
    if features.charts > 0 {
        placeholders.push(placeholder_label(
            features.charts,
            "chart",
            "charts",
            "preserved but not modeled",
        ));
    }
    if features.ole_objects > 0 {
        placeholders.push(placeholder_label(
            features.ole_objects,
            "OLE object",
            "OLE objects",
            "preserved but not modeled",
        ));
    }
    if features.unsupported_metafiles > 0 {
        placeholders.push(placeholder_label(
            features.unsupported_metafiles,
            "WMF/EMF image",
            "WMF/EMF images",
            "preserved but not rendered",
        ));
    }
    placeholders
}

fn unsupported_placeholder_texts_with_known_shapes(
    features: &FeatureInventory,
    known_floating_shapes: usize,
) -> Vec<String> {
    let mut features = features.clone();
    features.floating_shapes = features
        .floating_shapes
        .saturating_sub(known_floating_shapes);
    unsupported_placeholder_texts(&features)
}

fn undecodable_image_placeholder_texts(count: usize) -> Vec<String> {
    if count == 0 {
        Vec::new()
    } else {
        vec![placeholder_label(
            count,
            "raster image",
            "raster images",
            "skipped because the PDF backend could not decode them",
        )]
    }
}

fn missing_image_placeholder_texts(count: usize) -> Vec<String> {
    if count == 0 {
        Vec::new()
    } else {
        vec![placeholder_label(
            count,
            "image",
            "images",
            "unavailable because their bytes were not extracted",
        )]
    }
}

fn placeholder_blocks(texts: Vec<String>) -> Vec<Block> {
    texts
        .into_iter()
        .map(|text| {
            Block::Paragraph(Paragraph {
                props: ParaProps {
                    spacing: Spacing {
                        before_pt: Some(0.0),
                        after_pt: Some(2.0),
                        ..Spacing::default()
                    },
                    ..ParaProps::default()
                },
                runs: vec![Run {
                    text,
                    props: CharProps {
                        italic: true,
                        color: Some(Color::rgb(90, 90, 90)),
                        size_half_pt: Some(18),
                        ..CharProps::default()
                    },
                    ..Run::default()
                }],
            })
        })
        .collect()
}

fn unsupported_placeholder_blocks(
    features: &FeatureInventory,
    known_floating_shapes: usize,
) -> Vec<Block> {
    placeholder_blocks(unsupported_placeholder_texts_with_known_shapes(
        features,
        known_floating_shapes,
    ))
}

fn missing_image_placeholder_blocks(count: usize) -> Vec<Block> {
    placeholder_blocks(missing_image_placeholder_texts(count))
}

fn undecodable_image_placeholder_blocks(count: usize) -> Vec<Block> {
    placeholder_blocks(undecodable_image_placeholder_texts(count))
}

#[cfg(test)]
fn page_field_text(
    props: &CharProps,
    text: &str,
    field: &FieldRole,
    page_number: Option<usize>,
) -> String {
    match (field, page_number) {
        (FieldRole::Simple { instruction }, Some(page_number))
            if FieldKind::from_instruction(instruction) == FieldKind::Page =>
        {
            display_text(props, &page_number.to_string())
        }
        _ => display_text(props, text),
    }
}

fn is_page_field(field: &FieldRole) -> bool {
    matches!(
        field,
        FieldRole::Simple { instruction }
            if FieldKind::from_instruction(instruction) == FieldKind::Page
    )
}

fn page_field_index_for_field(field: &FieldRole, capture: &mut LayoutCapture) -> Option<usize> {
    if is_page_field(field) {
        capture.register_page_field()
    } else {
        None
    }
}

fn dynamic_text_for_field(
    field: &FieldRole,
    props: &CharProps,
    page_field_index: Option<usize>,
) -> Option<DynamicTextRun> {
    match field {
        FieldRole::Simple { instruction }
            if FieldKind::from_instruction(instruction) == FieldKind::Page =>
        {
            let tokens = instruction_parts(instruction);
            let mut parts = tokens.iter().map(String::as_str);
            let kind = parts.next()?;
            if !kind.eq_ignore_ascii_case("PAGE") {
                return None;
            }
            let format = page_field_format_syntax_tail(&mut parts)?;
            let mut props = props.clone();
            props.caps = false;
            props.small_caps = false;
            Some(DynamicTextRun {
                kind: DynamicTextKind::PageNumber,
                page_field_index,
                number_format: format.number_format.map(Into::into),
                text_format: format.text_format,
                props,
            })
        }
        _ => None,
    }
}

fn dynamic_page_number_text(
    dynamic: &DynamicTextRun,
    page_number: PageDisplayNumber,
) -> Option<String> {
    let format = dynamic.number_format.or(page_number.format);
    let text = format_page_number(page_number.value, format)?;
    Some(apply_field_text_format(text, dynamic.text_format))
}

/// The hyperlink URL covering byte `pos`, if any. Like color, a link is not a
/// shaping property, so we look it up per cluster and split draw segments on it.
fn link_at(links: &[(usize, usize, Rc<str>)], pos: usize) -> Option<Rc<str>> {
    // Sorted, non-overlapping (appended in run order) — binary-search rather than scan per
    // cluster, which made shaping O(clusters × link-runs).
    let i = links.partition_point(|(s, _, _)| *s <= pos);
    if i == 0 {
        return None;
    }
    let (_, e, u) = &links[i - 1];
    (pos < *e).then(|| u.clone())
}

fn dynamic_at(ranges: &[(usize, usize, DynamicTextRun)], pos: usize) -> Option<DynamicTextRun> {
    let i = ranges.partition_point(|(s, _, _)| *s <= pos);
    if i == 0 {
        return None;
    }
    let (_, e, dynamic) = &ranges[i - 1];
    (pos < *e).then(|| dynamic.clone())
}

fn heading_size(level: Option<u8>) -> f32 {
    match level {
        Some(1) => 20.0,
        Some(2) => 17.0,
        Some(3) => 15.0,
        Some(4) => 13.5,
        Some(_) => 12.5,
        None => 11.0,
    }
}

/// The shaping/emit context threaded through layout and drawing: parley's font
/// collection and layout arena plus the parley→krilla font cache. These three
/// always travel together, so they are bundled to keep call signatures small.
struct TextCx<'a> {
    font_cx: &'a mut FontContext,
    layout_cx: &'a mut LayoutContext<rgb::Color>,
    font_cache: &'a mut HashMap<u64, Font>,
}

/// The per-character overlay ranges for a shaped string: color/style ranges,
/// hyperlink ranges, and dynamic (page-number) ranges. They are always built and
/// passed as a set, so they travel together.
#[derive(Clone, Copy)]
struct StyledText<'a> {
    ranges: &'a [(usize, usize, CharProps)],
    links: &'a [(usize, usize, Rc<str>)],
    dynamic_ranges: &'a [(usize, usize, DynamicTextRun)],
}

#[derive(Clone, Copy, Default)]
struct ShapeOptions<'a> {
    line_height: Option<f32>,
    text_indent: f32,
    hanging_indent: bool,
    tab_origin: f32,
    tab_stops: &'a [TabStop],
    default_tab_stop_pt: Option<f32>,
    rtl_tabs: bool,
}

#[derive(Clone, Copy)]
struct ParagraphIndentLayout {
    x_indent: f32,
    wrap_width: f32,
    text_indent: f32,
    hanging_indent: bool,
}

/// Per-document ordered-list counters (levels 0..=8). Bullets and reader-captured
/// labels need no counter; an authored ordered item without a label is numbered
/// here.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ListState {
    counters: [u32; 9],
}

impl ListState {
    /// The marker for a list item, advancing/resetting the ordered counters.
    /// Prefers the reader's captured label; otherwise synthesizes `1.`/`2.`… for
    /// ordered lists or a per-level bullet glyph.
    fn marker(&mut self, list: &ListInfo) -> String {
        let lvl = (list.level as usize).min(8);
        if list.ordered {
            for c in self.counters.iter_mut().skip(lvl + 1) {
                *c = 0;
            }
            self.counters[lvl] += 1;
        }
        // An unmapped symbol-font bullet has no glyph outside its own font, so the
        // synthesized bullet stands in; `content_warnings` reports the character.
        let unmapped = |ch| symbols::is_unmapped(None, ch);
        if !list.label.trim().is_empty() && !list.label.trim().chars().all(unmapped) {
            return list.label.trim().to_string();
        }
        if list.ordered {
            format!("{}.", self.counters[lvl])
        } else {
            match lvl % 3 {
                0 => "•",
                1 => "◦",
                _ => "▪",
            }
            .to_string()
        }
    }
}

fn paragraph_list_marker(p: &Paragraph, lists: &mut ListState) -> Option<String> {
    match (&p.props.list, p.props.heading_level) {
        (Some(list), None) => Some(lists.marker(list)),
        _ => None,
    }
}

/// Lay out one paragraph into flow items, with an optional list `marker` and the
/// paragraph's left/right indent (list level adds a per-level indent).
struct ShapedParagraph<'a> {
    lines: Vec<LineLayout>,
    images: Vec<&'a Image>,
}

#[allow(clippy::too_many_arguments)]
fn shape_paragraph_content<'a>(
    p: &'a Paragraph,
    marker: Option<&str>,
    tab_stops: &[TabStop],
    default_tab_stop_pt: Option<f32>,
    line_spacing_hint: Option<LineSpacingHint>,
    available_width: f32,
    cx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
    track_source_ranges: bool,
) -> ShapedParagraph<'a> {
    shape_paragraph_content_with_page_fields(
        p,
        marker,
        tab_stops,
        default_tab_stop_pt,
        line_spacing_hint,
        available_width,
        cx,
        capture,
        track_source_ranges,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn shape_paragraph_content_with_page_fields<'a>(
    p: &'a Paragraph,
    marker: Option<&str>,
    tab_stops: &[TabStop],
    default_tab_stop_pt: Option<f32>,
    line_spacing_hint: Option<LineSpacingHint>,
    available_width: f32,
    cx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
    track_source_ranges: bool,
    page_field_indices: Option<&[Option<usize>]>,
) -> ShapedParagraph<'a> {
    let list_level = p.props.list.as_ref().map(|l| l.level).unwrap_or(0) as f32;
    let indent = paragraph_indent_layout(&p.props, available_width, list_level * LIST_INDENT);

    let mut text = String::new();
    let mut ranges: Vec<(usize, usize, CharProps)> = Vec::new();
    let mut links: Vec<(usize, usize, Rc<str>)> = Vec::new();
    let mut dynamic_ranges: Vec<(usize, usize, DynamicTextRun)> = Vec::new();
    let mut images: Vec<&Image> = Vec::new();
    let mut source_char_ranges = track_source_ranges.then(Vec::new);
    let mut source_chars = 0usize;
    if p.props.bidi {
        append_directional_control(
            &mut text,
            &mut ranges,
            source_char_ranges.as_mut(),
            CharProps {
                rtl: true,
                ..CharProps::default()
            },
            RIGHT_TO_LEFT_MARK,
            source_chars,
        );
    }
    if let Some(m) = marker {
        if !m.is_empty() {
            let marker_start = text.len();
            text.push_str(m);
            text.push(' ');
            ranges.push((marker_start, text.len(), CharProps::default()));
            if let Some(source_char_ranges) = source_char_ranges.as_mut() {
                source_char_ranges.extend(std::iter::repeat_n(
                    (source_chars, source_chars),
                    m.chars().count() + 1,
                ));
            }
        }
    }
    for (run_index, r) in p.runs.iter().enumerate() {
        let run_source_chars = source_char_ranges
            .as_ref()
            .map_or(0, |_| r.text.chars().count());
        if r.props.hidden {
            source_chars = source_chars.saturating_add(run_source_chars);
            continue;
        }
        // The reader carries images as inline runs (Run.image); flow them as
        // block pictures after the paragraph's text.
        if let Some(img) = &r.image {
            images.push(img);
        }
        let page_field_index = match page_field_indices {
            Some(indices) => indices.get(run_index).copied().flatten(),
            None => page_field_index_for_field(&r.field, capture),
        };
        if r.text.is_empty() {
            continue;
        }
        if r.props.rtl {
            append_directional_control(
                &mut text,
                &mut ranges,
                source_char_ranges.as_mut(),
                r.props.clone(),
                RIGHT_TO_LEFT_ISOLATE,
                source_chars,
            );
        }
        let s = text.len();
        let font_installed = r.props.font.as_deref().is_some_and(|font| {
            r.text.chars().any(symbols::is_private_use)
                && cx.font_cx.collection.family_id(font).is_some()
        });
        for segment in styled_display_segments(&r.props, &r.text, font_installed) {
            let segment_start = text.len();
            text.push_str(&segment.text);
            ranges.push((segment_start, text.len(), segment.props));
            if let Some(source_char_ranges) = source_char_ranges.as_mut() {
                let rendered_chars = segment.text.chars().count();
                let segment_source_chars = segment.source_end.saturating_sub(segment.source_start);
                for index in 0..rendered_chars {
                    let source_start = index.saturating_mul(segment_source_chars) / rendered_chars;
                    let source_end = (index + 1)
                        .saturating_mul(segment_source_chars)
                        .saturating_add(rendered_chars - 1)
                        / rendered_chars;
                    source_char_ranges.push((
                        source_chars
                            .saturating_add(segment.source_start)
                            .saturating_add(source_start),
                        source_chars
                            .saturating_add(segment.source_start)
                            .saturating_add(source_end.min(segment_source_chars)),
                    ));
                }
            }
        }
        source_chars = source_chars.saturating_add(run_source_chars);
        if let FieldRole::Hyperlink { url } = &r.field {
            links.push((s, text.len(), Rc::from(url.as_str())));
        }
        if let Some(dynamic) = dynamic_text_for_field(&r.field, &r.props, page_field_index) {
            dynamic_ranges.push((s, text.len(), dynamic));
        }
        if r.props.rtl {
            append_directional_control(
                &mut text,
                &mut ranges,
                source_char_ranges.as_mut(),
                r.props.clone(),
                POP_DIRECTIONAL_ISOLATE,
                source_chars,
            );
        }
    }
    let mut lines = Vec::new();
    if has_visible_text(&text) {
        let align = match p.props.align {
            Align::Left => Alignment::Left,
            Align::Center => Alignment::Center,
            Align::Right => Alignment::Right,
            Align::Justify => Alignment::Justify,
        };
        for mut line in shape_with_options(
            &text,
            StyledText {
                ranges: &ranges,
                links: &links,
                dynamic_ranges: &dynamic_ranges,
            },
            p.props.heading_level,
            align,
            indent.wrap_width,
            ShapeOptions {
                line_height: p.props.spacing.line_pct,
                text_indent: indent.text_indent,
                hanging_indent: indent.hanging_indent,
                tab_origin: if p.props.bidi {
                    (available_width - indent.x_indent - indent.wrap_width).max(0.0)
                } else {
                    indent.x_indent
                },
                tab_stops,
                default_tab_stop_pt,
                rtl_tabs: p.props.bidi,
            },
            cx,
        ) {
            line.x_indent = indent.x_indent;
            line.background = p.props.shading.map(|color| LineBackground {
                color: model_color(color),
                width: indent.wrap_width,
            });
            if let Some(source_char_ranges) = source_char_ranges.as_ref() {
                if let Some(range) = line.char_range {
                    line.char_range = (range.start < range.end)
                        .then(|| source_char_ranges.get(range.start..range.end))
                        .flatten()
                        .and_then(|mapped| {
                            mapped
                                .first()
                                .zip(mapped.last())
                                .map(|(first, last)| LineCharRange {
                                    start: first.0,
                                    end: last.1,
                                })
                        });
                }
            } else {
                line.char_range = None;
            }
            lines.push(line);
        }
    }
    apply_line_spacing_hint(&mut lines, line_spacing_hint);
    ShapedParagraph { lines, images }
}

enum RunningSurfaceItem {
    Gap(f32),
    Line(LineLayout),
    Picture {
        image: RenderImage,
        layout: ImageLayout,
    },
    Chart {
        chart: Chart,
        w: f32,
        h: f32,
    },
    Table {
        rows: Vec<RowLayout>,
    },
}

#[derive(Clone, Copy, Default)]
struct RunningSurfaceLayoutHints<'a> {
    line_spacing: &'a [Option<LineSpacingHint>],
    tab_stops: &'a [Vec<TabStop>],
    table_cell_line_spacing: &'a [TableCellLineSpacingHints],
    table_cell_tab_stops: &'a [TableCellTabStopHints],
    default_tab_stop_pt: Option<f32>,
}

/// Lay out compact running-surface content while retaining paragraph gaps,
/// decoded pictures, model-authored charts, and modeled table rows. Pagination
/// controls remain outside this bounded margin-band path.
fn layout_running_surface_items(
    blocks: &[Block],
    hints: RunningSurfaceLayoutHints<'_>,
    geom: Geom,
    cx: &mut TextCx<'_>,
) -> Vec<RunningSurfaceItem> {
    let mut items = Vec::new();
    let mut capture = LayoutCapture::default();
    collect_blocks_inner(
        blocks,
        &mut items,
        geom,
        cx,
        &mut capture,
        BlockCollectionOptions {
            line_spacing_hints: Some(hints.line_spacing),
            tab_stops: Some(hints.tab_stops),
            table_cell_line_spacing: Some(hints.table_cell_line_spacing),
            table_cell_tab_stops: Some(hints.table_cell_tab_stops),
            default_tab_stop_pt: hints.default_tab_stop_pt,
            ..BlockCollectionOptions::default()
        },
    );
    items
        .into_iter()
        .filter_map(|i| match i {
            FlowItem::Gap(gap) if gap.is_finite() && gap > 0.0 => {
                Some(RunningSurfaceItem::Gap(gap))
            }
            FlowItem::Line(line) => Some(RunningSurfaceItem::Line(line)),
            FlowItem::Picture { image, layout } => {
                Some(RunningSurfaceItem::Picture { image, layout })
            }
            FlowItem::Chart { chart, w, h } => Some(RunningSurfaceItem::Chart { chart, w, h }),
            FlowItem::Table { rows, .. } => Some(RunningSurfaceItem::Table { rows }),
            _ => None,
        })
        .collect()
}

fn normalized_running_surface_distance(distance_pt: Option<f32>) -> Option<f32> {
    distance_pt.filter(|distance| distance.is_finite() && *distance >= 0.0)
}

fn running_surface_items_extent(items: &[RunningSurfaceItem], geom: Geom) -> Option<f32> {
    let mut extent = 0.0_f32;
    for item in items {
        let item_extent = match item {
            RunningSurfaceItem::Gap(gap) => *gap,
            RunningSurfaceItem::Line(line) => line.height,
            RunningSurfaceItem::Picture { layout, .. } => {
                fit_image_layout_to_box(*layout, geom.content_w(), f32::MAX)?.bounds_h
            }
            RunningSurfaceItem::Chart { w, h, .. } => {
                fit_chart_layout_to_box(*w, *h, geom.content_w(), f32::MAX)?.bounds_h
            }
            RunningSurfaceItem::Table { rows } => {
                let mut table_extent = 0.0_f32;
                for row in rows {
                    if !row.height.is_finite() || row.height < 0.0 {
                        return None;
                    }
                    table_extent += row.height;
                    if !table_extent.is_finite() {
                        return None;
                    }
                }
                table_extent
            }
        };
        if !item_extent.is_finite() || item_extent < 0.0 {
            return None;
        }
        extent += item_extent;
        if !extent.is_finite() {
            return None;
        }
    }
    Some(extent)
}

fn running_header_vertical_bounds(geom: Geom, distance_pt: Option<f32>) -> (f32, f32) {
    let limit = geom.top();
    let Some(distance) = normalized_running_surface_distance(distance_pt) else {
        return (HEADER_Y, limit);
    };
    if !limit.is_finite() || limit <= 0.0 {
        return (limit, limit);
    }
    (distance.min(limit), limit)
}

fn running_footer_vertical_bounds(
    geom: Geom,
    distance_pt: Option<f32>,
    content_extent: Option<f32>,
) -> (f32, f32) {
    let Some(distance) = normalized_running_surface_distance(distance_pt) else {
        return (geom.bottom() + FOOTER_GAP, geom.page_h);
    };
    if !geom.page_h.is_finite() || geom.page_h <= 0.0 || !geom.bottom().is_finite() {
        return (0.0, 0.0);
    }
    let body_bottom = geom.bottom().max(0.0).min(geom.page_h);
    let limit = (geom.page_h - distance).max(body_bottom).min(geom.page_h);
    let inner = (body_bottom + FOOTER_GAP).min(limit);
    let start = content_extent
        .filter(|extent| extent.is_finite() && *extent >= 0.0)
        .map(|extent| (limit - extent).max(inner))
        .unwrap_or(inner);
    (start, limit)
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct ScaledChartLayout {
    scale: f32,
    bounds_w: f32,
    bounds_h: f32,
}

fn fit_chart_layout_to_box(
    width: f32,
    height: f32,
    max_width: f32,
    max_height: f32,
) -> Option<ScaledChartLayout> {
    if !width.is_finite()
        || !height.is_finite()
        || !max_width.is_finite()
        || !max_height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || max_width <= 0.0
        || max_height <= 0.0
    {
        return None;
    }
    let scale = (max_width / width).min(max_height / height).min(1.0);
    let bounds_w = width * scale;
    let bounds_h = height * scale;
    if !scale.is_finite()
        || !bounds_w.is_finite()
        || !bounds_h.is_finite()
        || scale <= 0.0
        || bounds_w <= 0.0
        || bounds_h <= 0.0
    {
        return None;
    }
    Some(ScaledChartLayout {
        scale,
        bounds_w,
        bounds_h,
    })
}

fn fit_image_layout_to_box(
    layout: ImageLayout,
    max_width: f32,
    max_height: f32,
) -> Option<ImageLayout> {
    if !max_width.is_finite()
        || !max_height.is_finite()
        || max_width <= 0.0
        || max_height <= 0.0
        || !layout.image_w.is_finite()
        || !layout.image_h.is_finite()
        || !layout.bounds_w.is_finite()
        || !layout.bounds_h.is_finite()
        || layout.image_w <= 0.0
        || layout.image_h <= 0.0
        || layout.bounds_w <= 0.0
        || layout.bounds_h <= 0.0
    {
        return None;
    }
    let scale = (max_width / layout.bounds_w)
        .min(max_height / layout.bounds_h)
        .min(1.0);
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    Some(ImageLayout {
        image_w: layout.image_w * scale,
        image_h: layout.image_h * scale,
        bounds_w: layout.bounds_w * scale,
        bounds_h: layout.bounds_h * scale,
        rotation_degrees: layout.rotation_degrees,
    })
}

fn draw_running_surface_items(
    scene: &mut PageScene,
    items: Vec<RunningSurfaceItem>,
    placement: RunningSurfacePaintPlacement,
    cx: &mut TextCx<'_>,
) -> Result<f32> {
    let (mut y, limit_y) = placement.vertical_bounds;
    let geom = placement.geom;
    let page_number = placement.page_number;
    for item in items {
        match item {
            RunningSurfaceItem::Gap(gap) => {
                let remaining = limit_y - y;
                if !remaining.is_finite() || remaining <= 0.0 {
                    break;
                }
                if gap >= remaining {
                    y = limit_y;
                    break;
                }
                y += gap;
            }
            RunningSurfaceItem::Line(line) => {
                if y + line.height > limit_y {
                    break;
                }
                let baseline = y + line.baseline;
                let x0 = geom.left + line.x_indent;
                let clip_content = if line.clip_to_height {
                    push_page_scene_clip(scene, 0.0, y, line.height, geom.page_w)?
                } else {
                    false
                };
                project_page_scene_line_paint(scene, &line, x0, y, baseline)?;
                for run in line.runs {
                    if let Some(url) = run.link.clone() {
                        let left = x0 + run.x;
                        scene.push_link_ltrb(
                            [left, y, left + run.width(), y + line.height],
                            url,
                            LinkClip::from_ltrb([0.0, y, geom.page_w, limit_y]),
                        )?;
                    }
                    project_page_scene_run_with_page_context(
                        scene,
                        run,
                        x0,
                        baseline,
                        page_number,
                        cx,
                    )?;
                }
                if clip_content {
                    pop_page_scene_clip(scene)?;
                }
                y += line.height;
            }
            RunningSurfaceItem::Picture { image, layout } => {
                let Some(layout) = fit_image_layout_to_box(layout, geom.content_w(), limit_y - y)
                else {
                    break;
                };
                let bounds_x = geom.left + ((geom.content_w() - layout.bounds_w) * 0.5).max(0.0);
                if project_page_scene_image(scene, image, layout, bounds_x, y)? {
                    y += layout.bounds_h;
                }
            }
            RunningSurfaceItem::Chart { chart, w, h } => {
                let Some(layout) = fit_chart_layout_to_box(w, h, geom.content_w(), limit_y - y)
                else {
                    break;
                };
                let x = geom.left + ((geom.content_w() - layout.bounds_w) * 0.5).max(0.0);
                if !push_page_scene_clip(scene, x, y, layout.bounds_h, layout.bounds_w)? {
                    break;
                }
                let transform =
                    SceneTransform::from_row(layout.scale, 0.0, 0.0, layout.scale, x, y);
                if !push_page_scene_transform(scene, transform)? {
                    pop_page_scene_clip(scene)?;
                    break;
                }
                draw_authored_chart(
                    scene,
                    &chart,
                    ChartRect {
                        x: 0.0,
                        y: 0.0,
                        w,
                        h,
                    },
                    cx,
                )?;
                pop_page_scene_transform(scene)?;
                pop_page_scene_clip(scene)?;
                y += layout.bounds_h;
            }
            RunningSurfaceItem::Table { rows } => {
                let mut previous_row_borders = None;
                for row in rows {
                    let remaining = limit_y - y;
                    if !remaining.is_finite() || remaining <= 0.0 {
                        break;
                    }
                    let clipped = row.height > remaining;
                    let band_clip = if clipped {
                        if !push_page_scene_clip(scene, 0.0, y, remaining, geom.page_w)? {
                            break;
                        }
                        true
                    } else {
                        false
                    };
                    let row_height = row.height;
                    let row_top = y;
                    let row_bottom = (y + row_height).min(limit_y);
                    previous_row_borders = draw_row_layout(
                        scene,
                        row,
                        RowPaintPlacement {
                            x_offset: geom.left,
                            top: y,
                            page_number,
                            link_clip: LinkClip::from_ltrb([0.0, row_top, geom.page_w, row_bottom]),
                        },
                        cx,
                        previous_row_borders.as_ref(),
                    )?;
                    if band_clip {
                        pop_page_scene_clip(scene)?;
                        y = limit_y;
                        break;
                    }
                    y += row_height;
                }
            }
        }
    }
    Ok(y)
}

trait RunningSurfaceSetup {
    fn header(&self) -> &[Block];
    fn first_header(&self) -> &[Block];
    fn even_header(&self) -> &[Block];
    fn footer(&self) -> &[Block];
    fn first_footer(&self) -> &[Block];
    fn even_footer(&self) -> &[Block];
    fn title_page(&self) -> bool;
}

#[derive(Clone, Copy)]
enum RunningSurfaceVariant {
    Default,
    First,
    Even,
}

fn running_surface_variants_for_page<T: RunningSurfaceSetup + ?Sized>(
    setup: &T,
    page_number: usize,
    is_first_section_page: bool,
) -> (RunningSurfaceVariant, RunningSurfaceVariant) {
    let title_page = is_first_section_page
        && (setup.title_page()
            || !setup.first_header().is_empty()
            || !setup.first_footer().is_empty());
    let header = if title_page {
        RunningSurfaceVariant::First
    } else if page_number.is_multiple_of(2) && !setup.even_header().is_empty() {
        RunningSurfaceVariant::Even
    } else {
        RunningSurfaceVariant::Default
    };
    let footer = if title_page {
        RunningSurfaceVariant::First
    } else if page_number.is_multiple_of(2) && !setup.even_footer().is_empty() {
        RunningSurfaceVariant::Even
    } else {
        RunningSurfaceVariant::Default
    };
    (header, footer)
}

fn running_surface_line_spacing(
    hints: &RunningSurfaceLineSpacingHints,
    variant: RunningSurfaceVariant,
    header: bool,
) -> &[Option<LineSpacingHint>] {
    match (header, variant) {
        (true, RunningSurfaceVariant::Default) => &hints.header,
        (true, RunningSurfaceVariant::First) => &hints.first_header,
        (true, RunningSurfaceVariant::Even) => &hints.even_header,
        (false, RunningSurfaceVariant::Default) => &hints.footer,
        (false, RunningSurfaceVariant::First) => &hints.first_footer,
        (false, RunningSurfaceVariant::Even) => &hints.even_footer,
    }
}

fn running_surface_tab_stops(
    hints: &RunningSurfaceTabStopHints,
    variant: RunningSurfaceVariant,
    header: bool,
) -> &[Vec<TabStop>] {
    match (header, variant) {
        (true, RunningSurfaceVariant::Default) => &hints.header,
        (true, RunningSurfaceVariant::First) => &hints.first_header,
        (true, RunningSurfaceVariant::Even) => &hints.even_header,
        (false, RunningSurfaceVariant::Default) => &hints.footer,
        (false, RunningSurfaceVariant::First) => &hints.first_footer,
        (false, RunningSurfaceVariant::Even) => &hints.even_footer,
    }
}

fn running_surface_table_cell_line_spacing(
    hints: &RunningSurfaceLineSpacingHints,
    variant: RunningSurfaceVariant,
    header: bool,
) -> &[TableCellLineSpacingHints] {
    match (header, variant) {
        (true, RunningSurfaceVariant::Default) => &hints.header_table_cells,
        (true, RunningSurfaceVariant::First) => &hints.first_header_table_cells,
        (true, RunningSurfaceVariant::Even) => &hints.even_header_table_cells,
        (false, RunningSurfaceVariant::Default) => &hints.footer_table_cells,
        (false, RunningSurfaceVariant::First) => &hints.first_footer_table_cells,
        (false, RunningSurfaceVariant::Even) => &hints.even_footer_table_cells,
    }
}

fn running_surface_table_cell_tab_stops(
    hints: &RunningSurfaceTableCellTabStopHints,
    variant: RunningSurfaceVariant,
    header: bool,
) -> &[TableCellTabStopHints] {
    match (header, variant) {
        (true, RunningSurfaceVariant::Default) => &hints.header,
        (true, RunningSurfaceVariant::First) => &hints.first_header,
        (true, RunningSurfaceVariant::Even) => &hints.even_header,
        (false, RunningSurfaceVariant::Default) => &hints.footer,
        (false, RunningSurfaceVariant::First) => &hints.first_footer,
        (false, RunningSurfaceVariant::Even) => &hints.even_footer,
    }
}

impl RunningSurfaceSetup for crate::model::DocSetup {
    fn header(&self) -> &[Block] {
        &self.header
    }

    fn first_header(&self) -> &[Block] {
        &self.first_header
    }

    fn even_header(&self) -> &[Block] {
        &self.even_header
    }

    fn footer(&self) -> &[Block] {
        &self.footer
    }

    fn first_footer(&self) -> &[Block] {
        &self.first_footer
    }

    fn even_footer(&self) -> &[Block] {
        &self.even_footer
    }

    fn title_page(&self) -> bool {
        self.title_page
    }
}

impl RunningSurfaceSetup for SectionSetup {
    fn header(&self) -> &[Block] {
        &self.header
    }

    fn first_header(&self) -> &[Block] {
        &self.first_header
    }

    fn even_header(&self) -> &[Block] {
        &self.even_header
    }

    fn footer(&self) -> &[Block] {
        &self.footer
    }

    fn first_footer(&self) -> &[Block] {
        &self.first_footer
    }

    fn even_footer(&self) -> &[Block] {
        &self.even_footer
    }

    fn title_page(&self) -> bool {
        self.title_page
    }
}

fn running_header_footer_blocks_for_page<T: RunningSurfaceSetup + ?Sized>(
    setup: &T,
    page_number: usize,
    is_first_section_page: bool,
) -> (&[Block], &[Block]) {
    let (header_variant, footer_variant) =
        running_surface_variants_for_page(setup, page_number, is_first_section_page);
    let header = match header_variant {
        RunningSurfaceVariant::Default => setup.header(),
        RunningSurfaceVariant::First => setup.first_header(),
        RunningSurfaceVariant::Even => setup.even_header(),
    };
    let footer = match footer_variant {
        RunningSurfaceVariant::Default => setup.footer(),
        RunningSurfaceVariant::First => setup.first_footer(),
        RunningSurfaceVariant::Even => setup.even_footer(),
    };
    (header, footer)
}

fn assign_section_to_render_pages(
    page_sections: &mut [Option<RenderPageSection>],
    start_page_index: usize,
    end_page_index: usize,
    setup: &SectionSetup,
    section_index: usize,
) {
    if page_sections.is_empty() {
        return;
    }
    let last_page_index = page_sections.len() - 1;
    let start = start_page_index.min(last_page_index);
    let end = end_page_index.min(last_page_index);
    if start > end {
        return;
    }
    for page_section in &mut page_sections[start..=end] {
        *page_section = Some(RenderPageSection {
            setup: setup.clone(),
            first_page_index: start,
            section_index,
        });
    }
}

fn display_page_numbers(
    page_sections: &[Option<RenderPageSection>],
    fallback_setup: &SectionSetup,
) -> Vec<PageDisplayNumber> {
    let mut active_section = None;
    let mut next_value = 1usize;
    let mut format = None;
    page_sections
        .iter()
        .map(|section| {
            let (section_index, setup) = section
                .as_ref()
                .map(|section| (section.section_index, &section.setup))
                .unwrap_or((usize::MAX, fallback_setup));
            if active_section != Some(section_index) {
                active_section = Some(section_index);
                if let Some(start) = setup.page_number_start {
                    next_value = (start as usize).max(1);
                }
                if let Some(section_format) = setup.page_number_format {
                    format = Some(section_format.into());
                }
            }
            let page_number = PageDisplayNumber {
                value: next_value,
                format,
            };
            next_value = next_value.saturating_add(1);
            page_number
        })
        .collect()
}

fn layout_page_number_line(
    page_number: PageDisplayNumber,
    geom: Geom,
    cx: &mut TextCx<'_>,
) -> Option<LineLayout> {
    let text = page_number.text()?;
    shape(
        &text,
        StyledText::plain(&[(0, text.len(), CharProps::default())]),
        None,
        Alignment::Center,
        geom.content_w(),
        cx,
    )
    .into_iter()
    .next()
}

fn collect_blocks(
    blocks: &[Block],
    out: &mut Vec<FlowItem>,
    geom: Geom,
    cx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
) {
    collect_blocks_inner(
        blocks,
        out,
        geom,
        cx,
        capture,
        BlockCollectionOptions::default(),
    );
}

#[derive(Default)]
struct BlockCollectionOptions<'source, 'options> {
    include_block_anchors: bool,
    paragraph_widths: Option<&'options [Option<f32>]>,
    section_columns: Option<&'options [Option<u16>]>,
    section_column_gap_pt: Option<&'options [Option<f32>]>,
    section_column_layouts: Option<&'options [Option<&'options SectionColumnLayoutHints>]>,
    section_column_rtl: Option<&'options [bool]>,
    section_geometries: Option<&'options [Geom]>,
    pagination_hints: Option<&'options [PaginationHint]>,
    pagination_boundaries: Option<&'options [usize]>,
    line_spacing_hints: Option<&'options [Option<LineSpacingHint>]>,
    tab_stops: Option<&'source [Vec<TabStop>]>,
    column_break_offsets: Option<&'source [Vec<usize>]>,
    default_tab_stop_pt: Option<f32>,
    table_headers_break_alone: bool,
    table_row_pagination: Option<&'source [Vec<TableRowPaginationHint>]>,
    table_cell_pagination: Option<&'source [TableCellPaginationHints]>,
    table_cell_line_spacing: Option<&'source [TableCellLineSpacingHints]>,
    table_nested_pagination: Option<&'source [TableCellNestedPaginationHints]>,
    table_cell_tab_stops: Option<&'source [TableCellTabStopHints]>,
    top_bottom_bands: Option<&'options [Vec<TopBottomBand>]>,
}

struct BodyCollectionSidecars<'source, 'options> {
    paragraph_widths: Option<&'options [Option<f32>]>,
    section_columns: &'options [Option<u16>],
    section_column_gap_pt: &'options [Option<f32>],
    section_column_layouts: &'options [Option<&'options SectionColumnLayoutHints>],
    section_column_rtl: &'options [bool],
    section_geometries: &'options [Geom],
    pagination_hints: &'options [PaginationHint],
    pagination_boundaries: &'options [usize],
    line_spacing_hints: &'options [Option<LineSpacingHint>],
    tab_stops: &'source [Vec<TabStop>],
    column_break_offsets: &'source [Vec<usize>],
    default_tab_stop_pt: Option<f32>,
    table_headers_break_alone: bool,
    table_row_pagination: &'source [Vec<TableRowPaginationHint>],
    table_cell_pagination: &'source [TableCellPaginationHints],
    table_cell_line_spacing: &'source [TableCellLineSpacingHints],
    table_nested_pagination: &'source [TableCellNestedPaginationHints],
    table_cell_tab_stops: &'source [TableCellTabStopHints],
    top_bottom_bands: &'options [Vec<TopBottomBand>],
}

fn collect_blocks_with_block_anchors<'source, 'options, S: BlockFlowSink<'source>>(
    blocks: &'source [Block],
    out: &mut S,
    geom: Geom,
    cx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
    sidecars: BodyCollectionSidecars<'source, 'options>,
) {
    collect_blocks_inner(
        blocks,
        out,
        geom,
        cx,
        capture,
        BlockCollectionOptions {
            include_block_anchors: true,
            paragraph_widths: sidecars.paragraph_widths,
            section_columns: Some(sidecars.section_columns),
            section_column_gap_pt: Some(sidecars.section_column_gap_pt),
            section_column_layouts: Some(sidecars.section_column_layouts),
            section_column_rtl: Some(sidecars.section_column_rtl),
            section_geometries: Some(sidecars.section_geometries),
            pagination_hints: Some(sidecars.pagination_hints),
            pagination_boundaries: Some(sidecars.pagination_boundaries),
            line_spacing_hints: Some(sidecars.line_spacing_hints),
            tab_stops: Some(sidecars.tab_stops),
            column_break_offsets: Some(sidecars.column_break_offsets),
            default_tab_stop_pt: sidecars.default_tab_stop_pt,
            table_headers_break_alone: sidecars.table_headers_break_alone,
            table_row_pagination: Some(sidecars.table_row_pagination),
            table_cell_pagination: Some(sidecars.table_cell_pagination),
            table_cell_line_spacing: Some(sidecars.table_cell_line_spacing),
            table_nested_pagination: Some(sidecars.table_nested_pagination),
            table_cell_tab_stops: Some(sidecars.table_cell_tab_stops),
            top_bottom_bands: Some(sidecars.top_bottom_bands),
        },
    );
}

fn collect_blocks_inner<'source, 'options, S: BlockFlowSink<'source>>(
    blocks: &'source [Block],
    out: &mut S,
    geom: Geom,
    cx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
    options: BlockCollectionOptions<'source, 'options>,
) {
    let mut lists = ListState::default();
    for (block_index, b) in blocks.iter().enumerate() {
        if options
            .pagination_boundaries
            .is_some_and(|boundaries| boundaries.binary_search(&block_index).is_ok())
        {
            out.ready_items().push(FlowItem::PaginationBoundary);
        }
        let section_geom = options
            .section_geometries
            .and_then(|geometries| geometries.get(block_index).copied())
            .unwrap_or(geom);
        let block_geom = options
            .section_columns
            .and_then(|columns| columns.get(block_index).copied())
            .map(|columns| {
                let gap_pt = options
                    .section_column_gap_pt
                    .and_then(|gaps| gaps.get(block_index).copied())
                    .flatten();
                let column_layout = options
                    .section_column_layouts
                    .and_then(|layouts| layouts.get(block_index).copied())
                    .flatten();
                section_geom.with_content_width(
                    ColumnLayout::new_with_layout(section_geom, columns, gap_pt, column_layout)
                        .shaping_width(),
                )
            })
            .unwrap_or(section_geom);
        if options.include_block_anchors {
            out.ready_items().push(FlowItem::BlockStart {
                index: block_index,
                pagination: options
                    .pagination_hints
                    .and_then(|hints| hints.get(block_index))
                    .copied()
                    .unwrap_or_default(),
            });
        }
        match b {
            Block::Paragraph(p) => {
                let paragraph_geom = options
                    .paragraph_widths
                    .and_then(|widths| widths.get(block_index))
                    .copied()
                    .flatten()
                    .filter(|width| width.is_finite() && *width > 0.0)
                    .map(|width| section_geom.with_content_width(width))
                    .unwrap_or(block_geom);
                if p.props.page_break_before && out.has_non_anchor(cx, capture) {
                    out.ready_items().push(FlowItem::PageBreak);
                }
                if let Some(bands) = options
                    .top_bottom_bands
                    .and_then(|bands| bands.get(block_index))
                {
                    out.ready_items()
                        .extend(bands.iter().map(|band| FlowItem::TopBottomBand {
                            top: band.top,
                            bottom: band.bottom,
                            anchor_offset: band.anchor_offset,
                        }));
                }
                let marker = paragraph_list_marker(p, &mut lists);
                if let Some(before) = p
                    .props
                    .spacing
                    .before_pt
                    .filter(|value| value.is_finite() && *value > 0.0)
                {
                    let previous_after = block_index
                        .checked_sub(1)
                        .and_then(|index| blocks.get(index))
                        .filter(|_| {
                            !p.props.page_break_before
                                && !options.pagination_boundaries.is_some_and(|boundaries| {
                                    boundaries.binary_search(&block_index).is_ok()
                                })
                        })
                        .and_then(|block| match block {
                            Block::Paragraph(previous) => Some(
                                previous
                                    .props
                                    .spacing
                                    .after_pt
                                    .filter(|value| value.is_finite())
                                    .map(|value| value.max(0.0))
                                    .unwrap_or(PARA_GAP),
                            ),
                            _ => None,
                        })
                        .unwrap_or(0.0);
                    // ECMA-376 Part 1 §17.3.1.33: adjacent margins use their
                    // maximum; the preceding paragraph already emitted after.
                    let remaining = (before - previous_after).max(0.0);
                    if remaining > 0.0 {
                        out.ready_items().push(FlowItem::Gap(remaining));
                    }
                }
                let tab_stops = options
                    .tab_stops
                    .and_then(|stops| stops.get(block_index))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let column_break_offsets = options
                    .column_break_offsets
                    .and_then(|breaks| breaks.get(block_index))
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let line_spacing_hint = options
                    .line_spacing_hints
                    .and_then(|hints| hints.get(block_index))
                    .copied()
                    .flatten();
                let page_field_indices = reserve_paragraph_page_fields(p, capture);
                out.push_paragraph(
                    ParagraphFlowRequest {
                        paragraph: p,
                        marker: marker.map(Cow::Owned),
                        tab_stops,
                        column_break_offsets,
                        default_tab_stop_pt: options.default_tab_stop_pt,
                        line_spacing_hint,
                        geom: paragraph_geom,
                        page_field_indices,
                    },
                    cx,
                    capture,
                );
                let after = p
                    .props
                    .spacing
                    .after_pt
                    .filter(|value| value.is_finite())
                    .map(|value| value.max(0.0))
                    .unwrap_or(PARA_GAP);
                if after > 0.0 {
                    out.ready_items().push(FlowItem::Gap(after));
                }
            }
            Block::Table(t) => {
                let row_pagination = options
                    .table_row_pagination
                    .and_then(|tables| tables.get(block_index))
                    .map(Vec::as_slice);
                let cell_pagination = options
                    .table_cell_pagination
                    .and_then(|tables| tables.get(block_index));
                let cell_line_spacing = options
                    .table_cell_line_spacing
                    .and_then(|tables| tables.get(block_index));
                let nested_pagination = options
                    .table_nested_pagination
                    .and_then(|tables| tables.get(block_index));
                let cell_tab_stops = options
                    .table_cell_tab_stops
                    .and_then(|tables| tables.get(block_index));
                let pagination = TablePaginationView {
                    rows: row_pagination,
                    cells: cell_pagination,
                    cell_line_spacing,
                    nested: nested_pagination,
                    cell_tabs: cell_tab_stops,
                    default_tab_stop_pt: options.default_tab_stop_pt,
                    headers_break_alone: options.table_headers_break_alone,
                    fresh_height: None,
                    depth: 0,
                };
                let lists_before = lists.clone();
                let capture_start = capture.checkpoint();
                layout_table_with_row_pagination_and_lists(
                    t,
                    out.ready_items(),
                    block_geom,
                    cx,
                    capture,
                    pagination,
                    &mut lists,
                );
                out.retain_table(TableFlowRequest {
                    table: t,
                    pagination,
                    geom: block_geom,
                    lists_before,
                    lists_after: lists.clone(),
                    capture_start,
                    capture_end: capture.checkpoint(),
                });
                out.ready_items().push(FlowItem::Gap(PARA_GAP));
            }
            Block::Image(img) => {
                if let Some(item) = image_flow_item(img, block_geom) {
                    out.ready_items().push(item);
                    out.ready_items().push(FlowItem::Gap(PARA_GAP));
                }
            }
            Block::Chart(chart) => {
                if let Some(item) = chart_flow_item(chart, block_geom) {
                    out.ready_items().push(item);
                    out.ready_items().push(FlowItem::Gap(PARA_GAP));
                }
            }
            Block::PageBreak => out.ready_items().push(FlowItem::PageBreak),
            Block::SectionBreak(section) => {
                if let Some(gap_pt) = options
                    .section_column_gap_pt
                    .and_then(|gaps| gaps.get(block_index).copied())
                    .flatten()
                {
                    out.ready_items().push(FlowItem::SectionColumnGap(gap_pt));
                }
                if let Some(layout) = options
                    .section_column_layouts
                    .and_then(|layouts| layouts.get(block_index).copied())
                    .flatten()
                {
                    out.ready_items()
                        .push(FlowItem::SectionColumnLayout(Rc::new(layout.clone())));
                }
                if options
                    .section_column_rtl
                    .and_then(|directions| directions.get(block_index))
                    .copied()
                    .unwrap_or(false)
                {
                    out.ready_items().push(FlowItem::SectionColumnRtl);
                }
                out.ready_items()
                    .push(FlowItem::SectionBreak(section.clone()));
            }
        }
    }
}

fn fill_circle_color(
    scene: &mut PageScene,
    cx: f32,
    cy: f32,
    radius: f32,
    color: rgb::Color,
) -> Result<()> {
    if radius <= 0.0 {
        return Ok(());
    }
    let steps = 28usize;
    project_page_scene_fill_polygon_iter(
        scene,
        (0..=steps).map(move |step| {
            let angle = std::f32::consts::TAU * step as f32 / steps as f32;
            (cx + radius * angle.cos(), cy + radius * angle.sin())
        }),
        color,
    )
}

fn fill_chart_bar_shape(
    scene: &mut PageScene,
    rect: ChartRect,
    shape: ChartShape,
    color: rgb::Color,
) -> Result<()> {
    let ChartRect { x, y, w, h } = rect;
    if w <= 0.0 || h <= 0.0 {
        return Ok(());
    }
    match shape {
        ChartShape::Cylinder => {
            let radius = (h * 0.5).min(w * 0.5);
            project_page_scene_fill_rect(
                scene,
                x + radius * 0.5,
                y,
                (w - radius).max(1.0),
                h,
                color,
            )?;
            fill_circle_color(scene, x + radius, y + h * 0.5, radius, color)?;
            fill_circle_color(scene, x + w - radius, y + h * 0.5, radius, color)?;
        }
        ChartShape::Cone
        | ChartShape::ConeToMax
        | ChartShape::Pyramid
        | ChartShape::PyramidToMax => {
            project_page_scene_fill_polygon(
                scene,
                &[(x, y), (x, y + h), (x + w, y + h * 0.5)],
                color,
            )?;
        }
        ChartShape::Box => {
            project_page_scene_fill_rect(scene, x, y, w, h, color)?;
        }
    }
    Ok(())
}

fn fill_chart_column_shape(
    scene: &mut PageScene,
    rect: ChartRect,
    shape: ChartShape,
    color: rgb::Color,
) -> Result<()> {
    let ChartRect { x, y, w, h } = rect;
    if w <= 0.0 || h <= 0.0 {
        return Ok(());
    }
    match shape {
        ChartShape::Cylinder => {
            let radius = (w * 0.5).min(h * 0.5);
            project_page_scene_fill_rect(
                scene,
                x,
                y + radius * 0.5,
                w,
                (h - radius).max(1.0),
                color,
            )?;
            fill_circle_color(scene, x + w * 0.5, y + radius, radius, color)?;
            fill_circle_color(scene, x + w * 0.5, y + h - radius, radius, color)?;
        }
        ChartShape::Cone
        | ChartShape::ConeToMax
        | ChartShape::Pyramid
        | ChartShape::PyramidToMax => {
            project_page_scene_fill_polygon(
                scene,
                &[(x + w * 0.5, y), (x, y + h), (x + w, y + h)],
                color,
            )?;
        }
        ChartShape::Box => {
            project_page_scene_fill_rect(scene, x, y, w, h, color)?;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct BorderRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

fn cell_border_rects(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    paints: CellBorderPaints,
) -> Option<[Option<BorderRect>; 4]> {
    if !left.is_finite()
        || !top.is_finite()
        || !right.is_finite()
        || !bottom.is_finite()
        || right <= left
        || bottom <= top
    {
        return None;
    }

    let width = |paint: Option<TableBorderPaint>| {
        paint.map_or(0.0, |paint| {
            if paint.width.is_finite() && paint.width > 0.0 {
                paint.width
            } else {
                f32::NAN
            }
        })
    };
    let top_width = width(paints.top);
    let left_width = width(paints.left);
    let bottom_width = width(paints.bottom);
    let right_width = width(paints.right);
    if [top_width, left_width, bottom_width, right_width]
        .into_iter()
        .any(|width| !width.is_finite())
    {
        return None;
    }

    let horizontal_x = left - left_width * 0.5;
    let horizontal_width = right - left + (left_width + right_width) * 0.5;
    let vertical_y = top - top_width * 0.5;
    let vertical_height = bottom - top + (top_width + bottom_width) * 0.5;
    Some([
        paints.top.map(|_| BorderRect {
            x: horizontal_x,
            y: top - top_width * 0.5,
            w: horizontal_width,
            h: top_width,
        }),
        paints.bottom.map(|_| BorderRect {
            x: horizontal_x,
            y: bottom - bottom_width * 0.5,
            w: horizontal_width,
            h: bottom_width,
        }),
        paints.left.map(|_| BorderRect {
            x: left - left_width * 0.5,
            y: vertical_y,
            w: left_width,
            h: vertical_height,
        }),
        paints.right.map(|_| BorderRect {
            x: right - right_width * 0.5,
            y: vertical_y,
            w: right_width,
            h: vertical_height,
        }),
    ])
}

fn row_vertical_border_lines(row: &RowLayout, x_offset: f32) -> Vec<VerticalBorderLine> {
    let mut lines = Vec::with_capacity(row.cells.len().saturating_mul(2));
    for cell in &row.cells {
        for (x, side) in [
            (cell.x, cell.border_edges.left),
            (cell.right, cell.border_edges.right),
        ] {
            if let Some(side) = side {
                lines.push(VerticalBorderLine {
                    x: x_offset + x,
                    paint: row.border.get(side),
                });
            }
        }
    }
    lines.sort_by(|left, right| left.x.total_cmp(&right.x));
    lines.dedup_by(|left, right| left.x == right.x);
    lines
}

fn top_horizontal_paint_at(row: &RowLayout, x_offset: f32, x: f32) -> Option<TableBorderPaint> {
    let local_x = x - x_offset;
    row.cells.iter().find_map(|cell| {
        let side = cell.border_edges.top?;
        (local_x >= cell.x && local_x <= cell.right).then(|| row.border.get(side))
    })
}

fn terminal_vertical_junctions(
    previous: &[VerticalBorderLine],
    current: &RowLayout,
    current_vertical: &[VerticalBorderLine],
    x_offset: f32,
) -> Vec<(VerticalBorderLine, f32)> {
    previous
        .iter()
        .copied()
        .filter(|line| !current_vertical.iter().any(|current| current.x == line.x))
        .filter_map(|line| {
            let horizontal = top_horizontal_paint_at(current, x_offset, line.x)?;
            (line.paint != horizontal).then_some((line, horizontal.width))
        })
        .collect()
}

#[cfg(test)]
fn table_border_rects(
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    requested_width: f32,
) -> Option<[BorderRect; 4]> {
    let paint = TableBorderPaint {
        color: rgb::Color::black(),
        width: requested_width,
    };
    cell_border_rects(left, top, right, bottom, CellBorderPaints::uniform(paint))
        .map(|rects| rects.map(|rect| rect.expect("uniform paint has every edge")))
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct TableCellPaintPlacement {
    x_offset: f32,
    top: f32,
    bottom: f32,
    row_height: f32,
}

fn project_table_cell_shading(
    scene: &mut PageScene,
    cell: &CellBox,
    placement: TableCellPaintPlacement,
) -> Result<()> {
    let Some(fill) = cell.shading else {
        return Ok(());
    };
    scene.push_fill_rect(
        placement.x_offset + cell.x,
        placement.top,
        cell.width,
        placement.row_height,
        fill,
    )
}

fn project_table_cell_borders(
    scene: &mut PageScene,
    cell: &CellBox,
    placement: TableCellPaintPlacement,
    border: TableBorderPaints,
) -> Result<()> {
    let left = placement.x_offset + cell.x;
    let right = placement.x_offset + cell.right;
    let paints = CellBorderPaints::resolve(cell.border_edges, border);
    if let Some(rects) = cell_border_rects(left, placement.top, right, placement.bottom, paints) {
        for (rect, paint) in [
            (rects[0], paints.top),
            (rects[1], paints.bottom),
            (rects[2], paints.left),
            (rects[3], paints.right),
        ] {
            let (Some(rect), Some(paint)) = (rect, paint) else {
                continue;
            };
            scene.push_fill_rect(rect.x, rect.y, rect.w, rect.h, paint.color)?;
        }
    }
    Ok(())
}

fn project_page_scene_fill_rect(
    scene: &mut PageScene,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    color: rgb::Color,
) -> Result<()> {
    scene.push_fill_rect(x, y, width, height, color)?;
    Ok(())
}

fn project_page_scene_fill_polygon(
    scene: &mut PageScene,
    points: &[(f32, f32)],
    color: rgb::Color,
) -> Result<()> {
    scene.push_fill_polygon(points, color)?;
    Ok(())
}

fn project_page_scene_fill_polygon_iter<I>(
    scene: &mut PageScene,
    points: I,
    color: rgb::Color,
) -> Result<()>
where
    I: Clone + Iterator<Item = (f32, f32)>,
{
    scene.push_fill_polygon_iter(points, color)?;
    Ok(())
}

fn project_page_scene_glyph_run(
    scene: &mut PageScene,
    run: RunDraw,
    x_abs: f32,
    baseline_y: f32,
) -> Result<()> {
    scene.push_glyph_run(&run, x_abs, baseline_y)?;
    Ok(())
}

fn push_page_scene_clip(
    scene: &mut PageScene,
    left: f32,
    top: f32,
    height: f32,
    width: f32,
) -> Result<bool> {
    if !scene.push_clip_rect(left, top, width, height)? {
        return Ok(false);
    }
    Ok(true)
}

fn pop_page_scene_clip(scene: &mut PageScene) -> Result<()> {
    scene.pop_clip()?;
    Ok(())
}

fn push_page_scene_transform(scene: &mut PageScene, transform: SceneTransform) -> Result<bool> {
    if !scene.push_transform(transform)? {
        return Ok(false);
    }
    Ok(true)
}

fn pop_page_scene_transform(scene: &mut PageScene) -> Result<()> {
    scene.pop_transform()?;
    Ok(())
}

fn project_page_scene_image(
    scene: &mut PageScene,
    image: RenderImage,
    layout: ImageLayout,
    bounds_x: f32,
    bounds_y: f32,
) -> Result<bool> {
    let RenderImage { scene: resource } = image;
    let transform = image_paint_transform(layout, bounds_x, bounds_y);
    Ok(scene
        .push_image(resource, layout.image_w, layout.image_h, transform)?
        .is_some())
}

fn draw_terminal_vertical_junction(
    scene: &mut PageScene,
    top: f32,
    line: VerticalBorderLine,
    horizontal_width: f32,
) -> Result<()> {
    project_page_scene_fill_rect(
        scene,
        line.x - line.paint.width * 0.5,
        top - horizontal_width * 0.5,
        line.paint.width,
        horizontal_width,
        line.paint.color,
    )
}

fn cell_line_origin(cell_x: f32, insets: CellInsets, line: &LineLayout) -> f32 {
    cell_x + insets.left + line.x_indent
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct CellContentPlacement {
    x: f32,
    top: f32,
    row_height: f32,
    link_clip: LinkClip,
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct RowPaintPlacement {
    x_offset: f32,
    top: f32,
    page_number: PageDisplayNumber,
    link_clip: LinkClip,
}

#[derive(Clone, Copy)]
struct RunningSurfacePaintPlacement {
    vertical_bounds: (f32, f32),
    geom: Geom,
    page_number: PageDisplayNumber,
}

fn cell_lines_extent(lines: &[LineLayout]) -> f32 {
    lines.iter().map(LineLayout::cell_extent).sum()
}

fn cell_vertical_offset(cell: &CellBox, row_height: f32) -> f32 {
    let available = row_height - cell.insets.top - cell.insets.bottom;
    let slack = (available - cell_lines_extent(&cell.lines)).max(0.0);
    match cell.valign {
        VCell::Top => 0.0,
        VCell::Center => slack * 0.5,
        VCell::Bottom => slack,
    }
}

/// Paint the parts of a cell that table borders must stay on top of: paragraph
/// backgrounds, pictures, and chart frames, including those of nested tables.
fn draw_table_cell_underlay(
    scene: &mut PageScene,
    cell: &CellBox,
    x: f32,
    top: f32,
    row_height: f32,
) -> Result<()> {
    let offset = cell_vertical_offset(cell, row_height);
    let mut line_top = top + cell.insets.top + offset;
    for line in &cell.lines {
        line_top += line.cell_spacing.before;
        let line_x = cell_line_origin(x, cell.insets, line);
        if line.background.is_some() {
            let clip = line.clip_to_height
                && push_page_scene_clip(scene, x, line_top, line.height, cell.width)?;
            project_page_scene_line_background(scene, line, line_x, line_top)?;
            if clip {
                pop_page_scene_clip(scene)?;
            }
        }
        match &line.cell_visual {
            Some(CellVisual::Picture { image, layout }) => {
                let inner_width =
                    (cell.width - cell.insets.left - cell.insets.right).max(layout.bounds_w);
                let visual_x =
                    x + cell.insets.left + ((inner_width - layout.bounds_w) * 0.5).max(0.0);
                project_page_scene_image(scene, image.clone(), *layout, visual_x, line_top)?;
            }
            Some(CellVisual::Chart {
                width,
                height,
                layout,
                ..
            }) => {
                let inner_width =
                    (cell.width - cell.insets.left - cell.insets.right).max(layout.bounds_w);
                let visual_x =
                    x + cell.insets.left + ((inner_width - layout.bounds_w) * 0.5).max(0.0);
                if push_page_scene_clip(
                    scene,
                    visual_x,
                    line_top,
                    layout.bounds_h,
                    layout.bounds_w,
                )? {
                    let transform = SceneTransform::from_row(
                        layout.scale,
                        0.0,
                        0.0,
                        layout.scale,
                        visual_x,
                        line_top,
                    );
                    if push_page_scene_transform(scene, transform)? {
                        project_chart_frame(scene, 0.0, 0.0, *width, *height)?;
                        pop_page_scene_transform(scene)?;
                    }
                    pop_page_scene_clip(scene)?;
                }
            }
            Some(CellVisual::NestedRow { row }) => {
                draw_row_underlay(scene, row, line_x, line_top)?;
            }
            None => {}
        }
        line_top += line.height + line.cell_spacing.after;
    }
    Ok(())
}

/// Paint the cell content that belongs above table borders: text, tab leaders,
/// chart contents, and the borders and text of nested tables. Text stays in
/// source order so extraction from the PDF is unaffected.
fn draw_table_cell_content(
    scene: &mut PageScene,
    cell: CellBox,
    placement: CellContentPlacement,
    page_number: PageDisplayNumber,
    cx: &mut TextCx<'_>,
) -> Result<()> {
    let offset = cell_vertical_offset(&cell, placement.row_height);
    let clip_left = placement.x;
    let clip_width = cell.width;
    let mut line_top = placement.top + cell.insets.top + offset;
    let mut previous_nested_borders: Option<RenderedRowBorders> = None;
    for line in cell.lines {
        line_top += line.cell_spacing.before;
        let baseline = line_top + line.baseline;
        let line_height = line.height;
        let after = line.cell_spacing.after;
        let line_x = cell_line_origin(placement.x, cell.insets, &line);
        let clip_content = if line.clip_to_height {
            push_page_scene_clip(scene, clip_left, line_top, line_height, clip_width)?
        } else {
            false
        };
        project_page_scene_line_leaders(scene, &line, line_x, line_top, baseline)?;
        match line.cell_visual {
            Some(CellVisual::Picture { .. }) => {
                previous_nested_borders = None;
            }
            Some(CellVisual::Chart {
                chart,
                width,
                height,
                layout,
            }) => {
                previous_nested_borders = None;
                let inner_width =
                    (cell.width - cell.insets.left - cell.insets.right).max(layout.bounds_w);
                let x = placement.x
                    + cell.insets.left
                    + ((inner_width - layout.bounds_w) * 0.5).max(0.0);
                if push_page_scene_clip(scene, x, line_top, layout.bounds_h, layout.bounds_w)? {
                    let transform =
                        SceneTransform::from_row(layout.scale, 0.0, 0.0, layout.scale, x, line_top);
                    if push_page_scene_transform(scene, transform)? {
                        draw_authored_chart_contents(
                            scene,
                            &chart,
                            ChartRect {
                                x: 0.0,
                                y: 0.0,
                                w: width,
                                h: height,
                            },
                            cx,
                        )?;
                        pop_page_scene_transform(scene)?;
                    }
                    pop_page_scene_clip(scene)?;
                }
            }
            Some(CellVisual::NestedRow { row }) => {
                let next = draw_row_overlay(
                    scene,
                    *row,
                    RowPaintPlacement {
                        x_offset: line_x,
                        top: line_top,
                        page_number,
                        link_clip: placement.link_clip,
                    },
                    cx,
                    previous_nested_borders.as_ref(),
                )?;
                previous_nested_borders = next;
            }
            None => {
                previous_nested_borders = None;
                for run in line.runs {
                    if let Some(url) = run.link.clone() {
                        let left = line_x + run.x;
                        scene.push_link_ltrb(
                            [left, line_top, left + run.width(), line_top + line_height],
                            url,
                            placement.link_clip,
                        )?;
                    }
                    project_page_scene_run_with_page_context(
                        scene,
                        run,
                        line_x,
                        baseline,
                        page_number,
                        cx,
                    )?;
                }
            }
        }
        if clip_content {
            pop_page_scene_clip(scene)?;
        }
        line_top += line_height + after;
    }
    Ok(())
}

/// Paint a row in two layers. Borders are centered on cell edges, so half of each
/// rule lies inside the cell; opaque content that reaches an unpadded edge would
/// hide it. Everything opaque therefore goes below the borders, and text above.
fn draw_row_layout(
    scene: &mut PageScene,
    row: RowLayout,
    placement: RowPaintPlacement,
    cx: &mut TextCx<'_>,
    previous: Option<&RenderedRowBorders>,
) -> Result<Option<RenderedRowBorders>> {
    draw_row_underlay(scene, &row, placement.x_offset, placement.top)?;
    draw_row_overlay(scene, row, placement, cx, previous)
}

fn draw_row_underlay(
    scene: &mut PageScene,
    row: &RowLayout,
    x_offset: f32,
    top: f32,
) -> Result<()> {
    for cell in &row.cells {
        project_table_cell_shading(
            scene,
            cell,
            TableCellPaintPlacement {
                x_offset,
                top,
                bottom: top + row.height,
                row_height: row.height,
            },
        )?;
    }
    for cell in &row.cells {
        draw_table_cell_underlay(scene, cell, x_offset + cell.x, top, row.height)?;
    }
    Ok(())
}

fn draw_row_overlay(
    scene: &mut PageScene,
    row: RowLayout,
    placement: RowPaintPlacement,
    cx: &mut TextCx<'_>,
    previous: Option<&RenderedRowBorders>,
) -> Result<Option<RenderedRowBorders>> {
    let table_id = row.table_id;
    let border = row.border;
    let row_height = row.height;
    let bottom = placement.top + row_height;
    let current_vertical = row_vertical_border_lines(&row, placement.x_offset);
    let junctions = match (table_id, previous) {
        (Some(table_id), Some(previous))
            if previous.table_id == table_id && (previous.bottom - placement.top).abs() < 0.01 =>
        {
            terminal_vertical_junctions(
                &previous.vertical,
                &row,
                &current_vertical,
                placement.x_offset,
            )
        }
        _ => Vec::new(),
    };
    let cells = row.cells;
    for cell in &cells {
        project_table_cell_borders(
            scene,
            cell,
            TableCellPaintPlacement {
                x_offset: placement.x_offset,
                top: placement.top,
                bottom,
                row_height,
            },
            border,
        )?;
    }
    for (line, horizontal_width) in junctions {
        draw_terminal_vertical_junction(scene, placement.top, line, horizontal_width)?;
    }
    for cell in cells {
        let cell_x = placement.x_offset + cell.x;
        draw_table_cell_content(
            scene,
            cell,
            CellContentPlacement {
                x: cell_x,
                top: placement.top,
                row_height,
                link_clip: placement.link_clip,
            },
            placement.page_number,
            cx,
        )?;
    }
    Ok(table_id.map(|table_id| RenderedRowBorders {
        table_id,
        bottom,
        vertical: current_vertical,
    }))
}

fn project_page_scene_line_paint(
    scene: &mut PageScene,
    line: &LineLayout,
    x_abs: f32,
    top: f32,
    baseline: f32,
) -> Result<()> {
    project_page_scene_line_background(scene, line, x_abs, top)?;
    project_page_scene_line_leaders(scene, line, x_abs, top, baseline)
}

fn project_page_scene_line_background(
    scene: &mut PageScene,
    line: &LineLayout,
    x_abs: f32,
    top: f32,
) -> Result<()> {
    if let Some(background) = line.background {
        scene.push_fill_rect(x_abs, top, background.width, line.height, background.color)?;
    }
    Ok(())
}

fn project_page_scene_line_leaders(
    scene: &mut PageScene,
    line: &LineLayout,
    x_abs: f32,
    top: f32,
    baseline: f32,
) -> Result<()> {
    for leader in &line.leaders {
        let start = x_abs + leader.start.min(leader.end);
        let end = x_abs + leader.start.max(leader.end);
        if !start.is_finite() || !end.is_finite() || !top.is_finite() || !baseline.is_finite() {
            continue;
        }
        if leader.style == TabLeader::Bar {
            scene.push_fill_rect(
                start - 0.4,
                top + 1.0,
                0.8,
                (line.height - 2.0).max(0.8),
                leader.color,
            )?;
            continue;
        }
        let (dash, gap, y, height): (f32, f32, f32, f32) = match leader.style {
            TabLeader::Dot => (1.0, 3.0, baseline - 1.0, 1.0),
            TabLeader::Hyphen => (3.0, 3.0, baseline - 1.2, 0.8),
            TabLeader::Underscore => (end - start, 0.0, baseline + 1.0, 0.8),
            TabLeader::Heavy => (4.0, 2.0, baseline - 1.8, 1.6),
            TabLeader::MiddleDot => (2.0, 3.0, baseline - 1.8, 1.8),
            TabLeader::None | TabLeader::Bar => continue,
        };
        if dash <= 0.0 || !dash.is_finite() || !gap.is_finite() {
            continue;
        }
        let mut x = start;
        let mut segments = 0usize;
        while x < end && segments < 2048 {
            let width = dash.min(end - x);
            scene.push_fill_rect(x, y, width, height, leader.color)?;
            x += dash + gap;
            segments += 1;
        }
    }
    Ok(())
}

fn project_floating_overlay_frame(
    scene: &mut PageScene,
    overlay: &FloatingShapeOverlay,
) -> Result<std::ops::Range<usize>> {
    let start = scene.operations.len();
    scene.push_fill_rect(
        overlay.x,
        overlay.y,
        overlay.w,
        overlay.h,
        rgb::Color::new(0xF6, 0xF8, 0xFA),
    )?;
    let border = rgb::Color::new(0x5D, 0x6B, 0x78);
    scene.push_fill_rect(overlay.x, overlay.y, overlay.w, BORDER, border)?;
    scene.push_fill_rect(
        overlay.x,
        overlay.y + overlay.h - BORDER,
        overlay.w,
        BORDER,
        border,
    )?;
    scene.push_fill_rect(overlay.x, overlay.y, BORDER, overlay.h, border)?;
    scene.push_fill_rect(
        overlay.x + overlay.w - BORDER,
        overlay.y,
        BORDER,
        overlay.h,
        border,
    )?;
    Ok(start..scene.operations.len())
}

fn draw_floating_shape_overlay(
    scene: &mut PageScene,
    overlay: &FloatingShapeOverlay,
    cx: &mut TextCx<'_>,
) -> Result<()> {
    project_floating_overlay_frame(scene, overlay)?;
    draw_chart_text(
        scene,
        &overlay.label,
        ChartTextBox {
            x: overlay.x + 4.0,
            y: overlay.y + 4.0,
            width: (overlay.w - 8.0).max(1.0),
        },
        ChartTextStyle {
            size_pt: 7.5,
            bold: false,
            align: Alignment::Start,
            color: Color::rgb(0x32, 0x3A, 0x43),
        },
        cx,
    )?;
    Ok(())
}

/// The text style for a single chart label: point size, weight, alignment, and
/// fill color. These four are always set together at a `draw_chart_text` call.
#[derive(Clone, Copy)]
struct ChartTextStyle {
    size_pt: f32,
    bold: bool,
    align: Alignment,
    color: Color,
}

#[derive(Clone, Copy)]
struct ChartTextBox {
    x: f32,
    y: f32,
    width: f32,
}

fn draw_chart_text(
    scene: &mut PageScene,
    text: &str,
    text_box: ChartTextBox,
    style: ChartTextStyle,
    cx: &mut TextCx<'_>,
) -> Result<f32> {
    let ChartTextBox { x, y, width } = text_box;
    if text.trim().is_empty() || width <= 0.0 {
        return Ok(0.0);
    }
    let size_half_pt = (style.size_pt * 2.0).round().max(1.0) as u16;
    let props = CharProps {
        bold: style.bold,
        size_half_pt: Some(size_half_pt),
        color: Some(style.color),
        ..CharProps::default()
    };
    let mut consumed = 0.0;
    for line in shape(
        text,
        StyledText::plain(&[(0, text.len(), props)]),
        None,
        style.align,
        width,
        cx,
    )
    .into_iter()
    .take(2)
    {
        let baseline = y + consumed + line.baseline;
        project_page_scene_line_paint(scene, &line, x + line.x_indent, y + consumed, baseline)?;
        for run in line.runs {
            project_page_scene_glyph_run(scene, run, x + line.x_indent, baseline)?;
        }
        consumed += line.height;
    }
    Ok(consumed)
}

fn chart_series_color(index: usize) -> rgb::Color {
    const COLORS: [(u8, u8, u8); 6] = [
        (0x2F, 0x6F, 0xD6),
        (0xD9, 0x4E, 0x4E),
        (0x27, 0x9A, 0x68),
        (0x9B, 0x5D, 0xC8),
        (0xD8, 0x8A, 0x25),
        (0x36, 0x8C, 0xA8),
    ];
    let (r, g, b) = COLORS[index % COLORS.len()];
    rgb::Color::new(r, g, b)
}

fn chart_value_range(chart: &Chart) -> (f64, f64) {
    let mut min = 0.0;
    let mut max = 0.0;
    for value in chart
        .series
        .iter()
        .flat_map(|series| series.values.iter().copied())
        .filter(|value| value.is_finite())
    {
        if value < min {
            min = value;
        }
        if value > max {
            max = value;
        }
    }
    if min == max {
        if max == 0.0 {
            max = 1.0;
        } else if max > 0.0 {
            min = 0.0;
        } else {
            max = 0.0;
        }
    }
    (min, max)
}

fn stacked_chart_max(chart: &Chart, category_count: usize) -> f64 {
    let mut max = 0.0;
    for category_index in 0..category_count {
        let total = stacked_category_total(chart, category_index);
        if total > max {
            max = total;
        }
    }
    max.max(1.0)
}

fn stacked_category_total(chart: &Chart, category_index: usize) -> f64 {
    chart
        .series
        .iter()
        .filter_map(|series| series.values.get(category_index).copied())
        .filter(|value| value.is_finite() && *value > 0.0)
        .sum()
}

fn chart_bubble_size_range(chart: &Chart) -> (f64, f64) {
    let mut max = 1.0;
    for size in chart
        .series
        .iter()
        .flat_map(|series| series.bubble_sizes.iter().copied())
        .filter(|size| size.is_finite() && *size > 0.0)
    {
        if size > max {
            max = size;
        }
    }
    (1.0, max)
}

fn format_chart_tick(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    if (value.fract()).abs() < 0.001 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.1}")
    }
}

fn fill_line_segment(
    scene: &mut PageScene,
    start: (f32, f32),
    end: (f32, f32),
    width: f32,
    color: rgb::Color,
) -> Result<()> {
    let (x1, y1) = start;
    let (x2, y2) = end;
    let dx = x2 - x1;
    let dy = y2 - y1;
    let len = (dx * dx + dy * dy).sqrt();
    if len <= 0.01 {
        return project_page_scene_fill_rect(
            scene,
            x1 - width * 0.5,
            y1 - width * 0.5,
            width,
            width,
            color,
        );
    }
    let px = -dy / len * width * 0.5;
    let py = dx / len * width * 0.5;
    project_page_scene_fill_polygon(
        scene,
        &[
            (x1 + px, y1 + py),
            (x2 + px, y2 + py),
            (x2 - px, y2 - py),
            (x1 - px, y1 - py),
        ],
        color,
    )
}

fn fill_area_shape(
    scene: &mut PageScene,
    points: &[(f32, f32)],
    baseline_y: f32,
    color: rgb::Color,
) -> Result<()> {
    let Some((first_x, _)) = points.first().copied() else {
        return Ok(());
    };
    let Some((last_x, _)) = points.last().copied() else {
        return Ok(());
    };
    project_page_scene_fill_polygon_iter(
        scene,
        std::iter::once((first_x, baseline_y))
            .chain(points.iter().copied())
            .chain(std::iter::once((last_x, baseline_y))),
        color,
    )
}

#[derive(Clone, Copy)]
struct ChartRect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

#[derive(Clone, Copy)]
struct PieSlice {
    cx: f32,
    cy: f32,
    radius: f32,
    start_angle: f32,
    sweep: f32,
}

fn fill_pie_slice(scene: &mut PageScene, slice: PieSlice, color: rgb::Color) -> Result<()> {
    let PieSlice {
        cx,
        cy,
        radius,
        start_angle,
        sweep,
    } = slice;
    if radius <= 0.0 || sweep.abs() <= 0.0001 {
        return Ok(());
    }
    let steps = ((sweep.abs() / (std::f32::consts::PI / 24.0)).ceil() as usize).clamp(2, 96);
    project_page_scene_fill_polygon_iter(
        scene,
        std::iter::once((cx, cy)).chain((0..=steps).map(move |step| {
            let angle = start_angle + sweep * step as f32 / steps as f32;
            (cx + angle.cos() * radius, cy + angle.sin() * radius)
        })),
        color,
    )
}

/// An annular sector (ring slice): center, inner/outer radii, and the start angle
/// and sweep. These six geometry values always describe one slice together.
#[derive(Clone, Copy)]
struct RingSlice {
    cx: f32,
    cy: f32,
    inner_radius: f32,
    outer_radius: f32,
    start_angle: f32,
    sweep: f32,
}

fn fill_ring_slice(scene: &mut PageScene, ring: RingSlice, color: rgb::Color) -> Result<()> {
    let RingSlice {
        cx,
        cy,
        inner_radius,
        outer_radius,
        start_angle,
        sweep,
    } = ring;
    if outer_radius <= inner_radius || sweep.abs() <= 0.0001 {
        return Ok(());
    }
    let steps = ((sweep.abs() / (std::f32::consts::PI / 24.0)).ceil() as usize).clamp(2, 96);
    let outer = (0..=steps).map(move |step| {
        let angle = start_angle + sweep * step as f32 / steps as f32;
        (
            cx + angle.cos() * outer_radius,
            cy + angle.sin() * outer_radius,
        )
    });
    let inner = (0..=steps).rev().map(move |step| {
        let angle = start_angle + sweep * step as f32 / steps as f32;
        (
            cx + angle.cos() * inner_radius,
            cy + angle.sin() * inner_radius,
        )
    });
    project_page_scene_fill_polygon_iter(scene, outer.chain(inner), color)
}

fn draw_pie_chart(
    scene: &mut PageScene,
    chart: &Chart,
    rect: ChartRect,
    doughnut: bool,
    exploded: bool,
) -> Result<()> {
    let Some(series) = chart.series.first() else {
        return Ok(());
    };
    let values = chart
        .categories
        .iter()
        .enumerate()
        .map(|(index, _)| {
            series
                .values
                .get(index)
                .copied()
                .filter(|value| value.is_finite() && *value > 0.0)
                .unwrap_or(0.0)
        })
        .collect::<Vec<_>>();
    let total: f64 = values.iter().sum();
    if total <= 0.0 {
        return Ok(());
    }
    let radius = (rect.w.min(rect.h) * 0.42).max(1.0);
    let cx = rect.x + rect.w * 0.5;
    let cy = rect.y + rect.h * 0.5;
    let explosion = if exploded { radius * 0.08 } else { 0.0 };
    let mut angle = -std::f32::consts::FRAC_PI_2;
    for (index, value) in values.iter().enumerate() {
        if *value <= 0.0 {
            continue;
        }
        let sweep = (*value / total) as f32 * std::f32::consts::TAU;
        let mid_angle = angle + sweep * 0.5;
        let slice_cx = cx + mid_angle.cos() * explosion;
        let slice_cy = cy + mid_angle.sin() * explosion;
        fill_pie_slice(
            scene,
            PieSlice {
                cx: slice_cx,
                cy: slice_cy,
                radius,
                start_angle: angle,
                sweep,
            },
            chart_series_color(index),
        )?;
        angle += sweep;
    }
    if doughnut {
        fill_pie_slice(
            scene,
            PieSlice {
                cx,
                cy,
                radius: radius * 0.52,
                start_angle: -std::f32::consts::FRAC_PI_2,
                sweep: std::f32::consts::TAU,
            },
            rgb::Color::new(0xFF, 0xFF, 0xFF),
        )?;
    }
    Ok(())
}

fn draw_radar_chart(
    scene: &mut PageScene,
    chart: &Chart,
    rect: ChartRect,
    tcx: &mut TextCx<'_>,
) -> Result<()> {
    let ChartRect { x, y, w, h } = rect;
    if chart.categories.is_empty() || chart.series.is_empty() {
        return Ok(());
    }
    let grid = rgb::Color::new(0xE1, 0xE5, 0xEA);
    let axis = rgb::Color::new(0x5D, 0x66, 0x70);
    let max_value = chart
        .series
        .iter()
        .flat_map(|series| series.values.iter().copied())
        .filter(|value| value.is_finite() && *value > 0.0)
        .fold(0.0_f64, f64::max)
        .max(1.0);
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    let radius = (w.min(h) * 0.36).max(1.0);
    let label_radius = radius + 9.0;
    let count = chart.categories.len();
    let point_at = |index: usize, value: f64| {
        let angle =
            -std::f32::consts::FRAC_PI_2 + index as f32 / count as f32 * std::f32::consts::TAU;
        let frac = (value.max(0.0) / max_value).clamp(0.0, 1.0) as f32;
        (
            cx + angle.cos() * radius * frac,
            cy + angle.sin() * radius * frac,
        )
    };
    for ring in 1..=4 {
        let frac = ring as f64 / 4.0;
        let ring_points = (0..count)
            .map(|index| point_at(index, max_value * frac))
            .collect::<Vec<_>>();
        for index in 0..ring_points.len() {
            let (x1, y1) = ring_points[index];
            let (x2, y2) = ring_points[(index + 1) % ring_points.len()];
            fill_line_segment(scene, (x1, y1), (x2, y2), 0.45, grid)?;
        }
    }
    for (index, category) in chart.categories.iter().enumerate() {
        let (spoke_x, spoke_y) = point_at(index, max_value);
        fill_line_segment(scene, (cx, cy), (spoke_x, spoke_y), 0.45, axis)?;
        let angle =
            -std::f32::consts::FRAC_PI_2 + index as f32 / count as f32 * std::f32::consts::TAU;
        let label_x = cx + angle.cos() * label_radius;
        let label_y = cy + angle.sin() * label_radius;
        draw_chart_text(
            scene,
            category,
            ChartTextBox {
                x: label_x - 28.0,
                y: label_y - 5.0,
                width: 56.0,
            },
            ChartTextStyle {
                size_pt: 7.5,
                bold: false,
                align: Alignment::Center,
                color: Color::rgb(0x25, 0x2D, 0x36),
            },
            tcx,
        )?;
    }
    for (series_index, series) in chart.series.iter().enumerate() {
        let color = chart_series_color(series_index);
        let points = (0..count)
            .map(|index| {
                let value = series
                    .values
                    .get(index)
                    .copied()
                    .filter(|value| value.is_finite())
                    .unwrap_or(0.0);
                point_at(index, value)
            })
            .collect::<Vec<_>>();
        for index in 0..points.len() {
            let (x1, y1) = points[index];
            let (x2, y2) = points[(index + 1) % points.len()];
            fill_line_segment(scene, (x1, y1), (x2, y2), 1.5, color)?;
            project_page_scene_fill_rect(scene, x1 - 2.0, y1 - 2.0, 4.0, 4.0, color)?;
        }
    }
    Ok(())
}

fn draw_waterfall_chart(
    scene: &mut PageScene,
    chart: &Chart,
    rect: ChartRect,
    tcx: &mut TextCx<'_>,
) -> Result<()> {
    let ChartRect { x, y, w, h } = rect;
    let Some(series) = chart.series.first() else {
        return Ok(());
    };
    let count = chart.categories.len().max(series.values.len()).max(1);
    let mut segments = Vec::with_capacity(count);
    let mut running = 0.0;
    let mut min_value = 0.0f64;
    let mut max_value = 0.0f64;
    for index in 0..count {
        let value = series
            .values
            .get(index)
            .copied()
            .filter(|value| value.is_finite())
            .unwrap_or(0.0);
        let is_total = index == 0 || index + 1 == count;
        let start = if is_total { 0.0 } else { running };
        let end = if is_total { value } else { running + value };
        running = end;
        min_value = min_value.min(start.min(end));
        max_value = max_value.max(start.max(end));
        segments.push((start, end, is_total));
    }
    let range = (max_value - min_value).max(1.0);
    let value_y = |value: f64| y + h - (((value - min_value) / range) as f32 * h);
    let zero_y = value_y(0.0).clamp(y, y + h);
    for tick in 0..=4 {
        let frac = tick as f32 / 4.0;
        let y_tick = y + h - frac * h;
        project_page_scene_fill_rect(scene, x, y_tick, w, 0.35, rgb::Color::new(0xE1, 0xE5, 0xEA))?;
        let value = min_value + (max_value - min_value) * tick as f64 / 4.0;
        let label = format_chart_tick(value);
        draw_chart_text(
            scene,
            &label,
            ChartTextBox {
                x: x - 48.0,
                y: y_tick - 5.0,
                width: 42.0,
            },
            ChartTextStyle {
                size_pt: 7.5,
                bold: false,
                align: Alignment::End,
                color: Color::rgb(0x4C, 0x55, 0x5F),
            },
            tcx,
        )?;
    }
    project_page_scene_fill_rect(scene, x, zero_y, w, 0.8, rgb::Color::new(0x5D, 0x66, 0x70))?;
    project_page_scene_fill_rect(scene, x, y, 0.8, h, rgb::Color::new(0x5D, 0x66, 0x70))?;

    let band_w = w / count as f32;
    let bar_w = (band_w * 0.58).max(2.0);
    for (index, (start, end, is_total)) in segments.iter().copied().enumerate() {
        let left = x + index as f32 * band_w + (band_w - bar_w) * 0.5;
        let y_start = value_y(start).clamp(y, y + h);
        let y_end = value_y(end).clamp(y, y + h);
        let top = y_start.min(y_end);
        let height = (y_start - y_end).abs().max(1.0);
        let color = if is_total {
            rgb::Color::new(0x3B, 0x6E, 0xA8)
        } else if end >= start {
            rgb::Color::new(0x32, 0x8A, 0x62)
        } else {
            rgb::Color::new(0xC7, 0x52, 0x4A)
        };
        project_page_scene_fill_rect(scene, left, top, bar_w, height, color)?;
        if index > 0 {
            let prev_x = x + index as f32 * band_w - (band_w - bar_w) * 0.5;
            project_page_scene_fill_rect(
                scene,
                prev_x,
                y_start,
                (left - prev_x).max(1.0),
                0.5,
                rgb::Color::new(0x9A, 0xA4, 0xAE),
            )?;
        }
        if let Some(category) = chart.categories.get(index) {
            draw_chart_text(
                scene,
                category,
                ChartTextBox {
                    x: x + index as f32 * band_w,
                    y: y + h + 3.0,
                    width: band_w,
                },
                ChartTextStyle {
                    size_pt: 8.0,
                    bold: false,
                    align: Alignment::Center,
                    color: Color::rgb(0x25, 0x2D, 0x36),
                },
                tcx,
            )?;
        }
    }
    Ok(())
}

fn draw_treemap_chart(
    scene: &mut PageScene,
    chart: &Chart,
    rect: ChartRect,
    tcx: &mut TextCx<'_>,
) -> Result<()> {
    let ChartRect { x, y, w, h } = rect;
    let Some(series) = chart.series.first() else {
        return Ok(());
    };
    let values: Vec<f64> = series
        .values
        .iter()
        .copied()
        .map(|value| if value.is_finite() { value.abs() } else { 0.0 })
        .collect();
    let mut remaining: f64 = values.iter().sum::<f64>().max(1.0);
    let mut rect_x = x;
    let mut rect_y = y;
    let mut rect_w = w;
    let mut rect_h = h;
    for (index, value) in values.iter().copied().enumerate() {
        if rect_w <= 1.0 || rect_h <= 1.0 {
            break;
        }
        let is_last = index + 1 == values.len();
        let share = if is_last {
            1.0
        } else {
            (value / remaining).clamp(0.0, 1.0) as f32
        };
        let (cell_x, cell_y, cell_w, cell_h) = if rect_w >= rect_h {
            let cell_w = if is_last { rect_w } else { rect_w * share };
            let cell = (rect_x, rect_y, cell_w, rect_h);
            rect_x += cell_w;
            rect_w = (rect_w - cell_w).max(0.0);
            cell
        } else {
            let cell_h = if is_last { rect_h } else { rect_h * share };
            let cell = (rect_x, rect_y, rect_w, cell_h);
            rect_y += cell_h;
            rect_h = (rect_h - cell_h).max(0.0);
            cell
        };
        remaining = (remaining - value).max(0.0);
        let color = chart_series_color(index);
        project_page_scene_fill_rect(scene, cell_x, cell_y, cell_w, cell_h, color)?;
        project_page_scene_fill_rect(
            scene,
            cell_x,
            cell_y,
            cell_w,
            0.75,
            rgb::Color::new(0xFF, 0xFF, 0xFF),
        )?;
        project_page_scene_fill_rect(
            scene,
            cell_x,
            cell_y + cell_h - 0.75,
            cell_w,
            0.75,
            rgb::Color::new(0xFF, 0xFF, 0xFF),
        )?;
        project_page_scene_fill_rect(
            scene,
            cell_x,
            cell_y,
            0.75,
            cell_h,
            rgb::Color::new(0xFF, 0xFF, 0xFF),
        )?;
        project_page_scene_fill_rect(
            scene,
            cell_x + cell_w - 0.75,
            cell_y,
            0.75,
            cell_h,
            rgb::Color::new(0xFF, 0xFF, 0xFF),
        )?;
        if let Some(category) = chart.categories.get(index) {
            draw_chart_text(
                scene,
                category,
                ChartTextBox {
                    x: cell_x + 3.0,
                    y: cell_y + 3.0,
                    width: (cell_w - 6.0).max(1.0),
                },
                ChartTextStyle {
                    size_pt: 8.0,
                    bold: false,
                    align: Alignment::Start,
                    color: Color::rgb(0xFF, 0xFF, 0xFF),
                },
                tcx,
            )?;
        }
    }
    Ok(())
}

fn draw_sunburst_chart(
    scene: &mut PageScene,
    chart: &Chart,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> Result<()> {
    let Some(series) = chart.series.first() else {
        return Ok(());
    };
    let values = chart
        .categories
        .iter()
        .enumerate()
        .map(|(index, _)| {
            series
                .values
                .get(index)
                .copied()
                .filter(|value| value.is_finite() && *value > 0.0)
                .unwrap_or(0.0)
        })
        .collect::<Vec<_>>();
    let total: f64 = values.iter().sum();
    if total <= 0.0 {
        return Ok(());
    }
    let radius = (w.min(h) * 0.44).max(1.0);
    let cx = x + w * 0.5;
    let cy = y + h * 0.5;
    fill_circle_color(
        scene,
        cx,
        cy,
        radius * 0.38,
        rgb::Color::new(0xD8, 0xDF, 0xE7),
    )?;
    let mut angle = -std::f32::consts::FRAC_PI_2;
    for (index, value) in values.iter().enumerate() {
        if *value <= 0.0 {
            continue;
        }
        let sweep = (*value / total) as f32 * std::f32::consts::TAU;
        fill_ring_slice(
            scene,
            RingSlice {
                cx,
                cy,
                inner_radius: radius * 0.44,
                outer_radius: radius,
                start_angle: angle,
                sweep,
            },
            chart_series_color(index),
        )?;
        fill_ring_slice(
            scene,
            RingSlice {
                cx,
                cy,
                inner_radius: radius * 0.38,
                outer_radius: radius * 0.43,
                start_angle: angle,
                sweep,
            },
            rgb::Color::new(0xFF, 0xFF, 0xFF),
        )?;
        angle += sweep;
    }
    Ok(())
}

fn draw_box_whisker_chart(
    scene: &mut PageScene,
    chart: &Chart,
    rect: ChartRect,
    tcx: &mut TextCx<'_>,
) -> Result<()> {
    let ChartRect { x, y, w, h } = rect;
    let Some(series) = chart.series.first() else {
        return Ok(());
    };
    let mut values = series
        .values
        .iter()
        .copied()
        .filter(|value| value.is_finite())
        .collect::<Vec<_>>();
    if values.is_empty() {
        return Ok(());
    }
    values.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let min = *values.first().unwrap_or(&0.0);
    let max = *values.last().unwrap_or(&0.0);
    let q1 = percentile(&values, 0.25);
    let median = percentile(&values, 0.5);
    let q3 = percentile(&values, 0.75);
    let range = (max - min).max(1.0);
    let value_y = |value: f64| y + h - (((value - min) / range) as f32 * h);
    for tick in 0..=4 {
        let frac = tick as f32 / 4.0;
        let y_tick = y + h - frac * h;
        project_page_scene_fill_rect(scene, x, y_tick, w, 0.35, rgb::Color::new(0xE1, 0xE5, 0xEA))?;
        let value = min + (max - min) * tick as f64 / 4.0;
        let label = format_chart_tick(value);
        draw_chart_text(
            scene,
            &label,
            ChartTextBox {
                x: x - 48.0,
                y: y_tick - 5.0,
                width: 42.0,
            },
            ChartTextStyle {
                size_pt: 7.5,
                bold: false,
                align: Alignment::End,
                color: Color::rgb(0x4C, 0x55, 0x5F),
            },
            tcx,
        )?;
    }
    let center_x = x + w * 0.5;
    let box_w = (w * 0.28).clamp(32.0, 90.0);
    let q1_y = value_y(q1).clamp(y, y + h);
    let q3_y = value_y(q3).clamp(y, y + h);
    let min_y = value_y(min).clamp(y, y + h);
    let max_y = value_y(max).clamp(y, y + h);
    let median_y = value_y(median).clamp(y, y + h);
    let box_top = q3_y.min(q1_y);
    let box_h = (q1_y - q3_y).abs().max(1.0);
    let line = rgb::Color::new(0x35, 0x43, 0x52);
    project_page_scene_fill_rect(scene, center_x - 0.5, max_y, 1.0, min_y - max_y, line)?;
    project_page_scene_fill_rect(
        scene,
        center_x - box_w * 0.35,
        max_y,
        box_w * 0.7,
        1.0,
        line,
    )?;
    project_page_scene_fill_rect(
        scene,
        center_x - box_w * 0.35,
        min_y,
        box_w * 0.7,
        1.0,
        line,
    )?;
    project_page_scene_fill_rect(
        scene,
        center_x - box_w * 0.5,
        box_top,
        box_w,
        box_h,
        rgb::Color::new(0x7A, 0xA0, 0xC8),
    )?;
    project_page_scene_fill_rect(scene, center_x - box_w * 0.5, box_top, box_w, 1.0, line)?;
    project_page_scene_fill_rect(
        scene,
        center_x - box_w * 0.5,
        box_top + box_h,
        box_w,
        1.0,
        line,
    )?;
    project_page_scene_fill_rect(scene, center_x - box_w * 0.5, box_top, 1.0, box_h, line)?;
    project_page_scene_fill_rect(scene, center_x + box_w * 0.5, box_top, 1.0, box_h, line)?;
    project_page_scene_fill_rect(scene, center_x - box_w * 0.5, median_y, box_w, 1.3, line)?;
    Ok(())
}

fn percentile(sorted: &[f64], frac: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let pos = (sorted.len().saturating_sub(1) as f64 * frac).clamp(0.0, sorted.len() as f64 - 1.0);
    let lower = pos.floor() as usize;
    let upper = pos.ceil() as usize;
    if lower == upper {
        sorted[lower]
    } else {
        let weight = pos - lower as f64;
        sorted[lower] * (1.0 - weight) + sorted[upper] * weight
    }
}

fn draw_funnel_chart(
    scene: &mut PageScene,
    chart: &Chart,
    rect: ChartRect,
    tcx: &mut TextCx<'_>,
) -> Result<()> {
    let ChartRect { x, y, w, h } = rect;
    let Some(series) = chart.series.first() else {
        return Ok(());
    };
    let values = chart
        .categories
        .iter()
        .enumerate()
        .map(|(index, _)| {
            series
                .values
                .get(index)
                .copied()
                .filter(|value| value.is_finite() && *value > 0.0)
                .unwrap_or(0.0)
        })
        .collect::<Vec<_>>();
    let Some(max_value) = values.iter().copied().reduce(f64::max) else {
        return Ok(());
    };
    if max_value <= 0.0 {
        return Ok(());
    }
    let count = values.len().max(1);
    let stage_h = h / count as f32;
    let center_x = x + w * 0.5;
    for (index, value) in values.iter().copied().enumerate() {
        let next = values.get(index + 1).copied().unwrap_or(value * 0.72);
        let top_w = (value / max_value) as f32 * w * 0.88;
        let bottom_w = (next / max_value) as f32 * w * 0.88;
        let top_y = y + index as f32 * stage_h + 1.0;
        let bottom_y = y + (index + 1) as f32 * stage_h - 1.0;
        project_page_scene_fill_polygon(
            scene,
            &[
                (center_x - top_w * 0.5, top_y),
                (center_x + top_w * 0.5, top_y),
                (center_x + bottom_w * 0.5, bottom_y),
                (center_x - bottom_w * 0.5, bottom_y),
            ],
            chart_series_color(index),
        )?;
        if let Some(category) = chart.categories.get(index) {
            draw_chart_text(
                scene,
                category,
                ChartTextBox {
                    x: center_x - top_w.max(bottom_w) * 0.45,
                    y: top_y + stage_h * 0.28,
                    width: top_w.max(bottom_w) * 0.9,
                },
                ChartTextStyle {
                    size_pt: 8.0,
                    bold: false,
                    align: Alignment::Center,
                    color: Color::rgb(0xFF, 0xFF, 0xFF),
                },
                tcx,
            )?;
        }
    }
    Ok(())
}

fn project_chart_frame(
    scene: &mut PageScene,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
) -> Result<std::ops::Range<usize>> {
    let start = scene.operations.len();
    let border = rgb::Color::new(0xA7, 0xB0, 0xBA);
    scene.push_fill_rect(x, y, w, h, rgb::Color::new(0xFF, 0xFF, 0xFF))?;
    scene.push_fill_rect(x, y, w, BORDER, border)?;
    scene.push_fill_rect(x, y + h - BORDER, w, BORDER, border)?;
    scene.push_fill_rect(x, y, BORDER, h, border)?;
    scene.push_fill_rect(x + w - BORDER, y, BORDER, h, border)?;
    Ok(start..scene.operations.len())
}

fn draw_authored_chart(
    scene: &mut PageScene,
    chart: &Chart,
    rect: ChartRect,
    tcx: &mut TextCx<'_>,
) -> Result<()> {
    project_chart_frame(scene, rect.x, rect.y, rect.w, rect.h)?;
    draw_authored_chart_contents(scene, chart, rect, tcx)
}

/// Paint a chart's title, plot, and labels without its opaque frame.
fn draw_authored_chart_contents(
    scene: &mut PageScene,
    chart: &Chart,
    rect: ChartRect,
    tcx: &mut TextCx<'_>,
) -> Result<()> {
    let ChartRect { x, y, w, h } = rect;
    let axis = rgb::Color::new(0x5D, 0x66, 0x70);
    let grid = rgb::Color::new(0xE1, 0xE5, 0xEA);

    let mut content_top = y + 8.0;
    if let Some(title) = chart.title.as_deref() {
        let used = draw_chart_text(
            scene,
            title,
            ChartTextBox {
                x: x + 8.0,
                y: content_top,
                width: (w - 16.0).max(1.0),
            },
            ChartTextStyle {
                size_pt: 11.0,
                bold: true,
                align: Alignment::Center,
                color: Color::rgb(0x1E, 0x2A, 0x36),
            },
            tcx,
        )?;
        content_top += used + 4.0;
    }

    let label_w = (w * 0.24).clamp(54.0, 110.0);
    let legend_h = 18.0;
    let plot_left = x + label_w + 10.0;
    let plot_right = x + w - 12.0;
    let plot_top = content_top;
    let plot_bottom = y + h - legend_h - 18.0;
    let plot_w = (plot_right - plot_left).max(1.0);
    let plot_h = (plot_bottom - plot_top).max(1.0);
    if plot_w <= 8.0 || plot_h <= 8.0 {
        return Ok(());
    }

    if matches!(
        chart.kind,
        ChartKind::Pie
            | ChartKind::ExplodedPie
            | ChartKind::Pie3D
            | ChartKind::ExplodedPie3D
            | ChartKind::PieOfPie
            | ChartKind::BarOfPie
            | ChartKind::Doughnut
            | ChartKind::ExplodedDoughnut
    ) {
        draw_pie_chart(
            scene,
            chart,
            ChartRect {
                x: plot_left,
                y: plot_top,
                w: plot_w,
                h: plot_h,
            },
            matches!(
                chart.kind,
                ChartKind::Doughnut | ChartKind::ExplodedDoughnut
            ),
            matches!(
                chart.kind,
                ChartKind::ExplodedPie | ChartKind::ExplodedPie3D | ChartKind::ExplodedDoughnut
            ),
        )?;
        let mut legend_x = plot_left;
        let legend_y = y + h - 14.0;
        for (index, category) in chart.categories.iter().enumerate() {
            if legend_x >= plot_right - 20.0 {
                break;
            }
            project_page_scene_fill_rect(
                scene,
                legend_x,
                legend_y + 3.0,
                6.0,
                6.0,
                chart_series_color(index),
            )?;
            let used = draw_chart_text(
                scene,
                category,
                ChartTextBox {
                    x: legend_x + 9.0,
                    y: legend_y,
                    width: (plot_right - legend_x - 9.0).max(1.0),
                },
                ChartTextStyle {
                    size_pt: 8.0,
                    bold: false,
                    align: Alignment::Start,
                    color: Color::rgb(0x25, 0x2D, 0x36),
                },
                tcx,
            )?;
            legend_x += 9.0 + (category.chars().count() as f32 * 4.8).max(used * 3.0) + 12.0;
        }
        return Ok(());
    }

    if matches!(
        chart.kind,
        ChartKind::Radar | ChartKind::RadarWithMarkers | ChartKind::FilledRadar
    ) {
        draw_radar_chart(
            scene,
            chart,
            ChartRect {
                x: plot_left,
                y: plot_top,
                w: plot_w,
                h: plot_h,
            },
            tcx,
        )?;
        let mut legend_x = plot_left;
        let legend_y = y + h - 14.0;
        for (index, series) in chart.series.iter().enumerate() {
            if legend_x >= plot_right - 20.0 {
                break;
            }
            project_page_scene_fill_rect(
                scene,
                legend_x,
                legend_y + 3.0,
                6.0,
                6.0,
                chart_series_color(index),
            )?;
            let used = draw_chart_text(
                scene,
                &series.name,
                ChartTextBox {
                    x: legend_x + 9.0,
                    y: legend_y,
                    width: (plot_right - legend_x - 9.0).max(1.0),
                },
                ChartTextStyle {
                    size_pt: 8.0,
                    bold: false,
                    align: Alignment::Start,
                    color: Color::rgb(0x25, 0x2D, 0x36),
                },
                tcx,
            )?;
            legend_x += 9.0 + (series.name.chars().count() as f32 * 4.8).max(used * 3.0) + 12.0;
        }
        return Ok(());
    }

    if chart.kind == ChartKind::Waterfall {
        draw_waterfall_chart(
            scene,
            chart,
            ChartRect {
                x: plot_left,
                y: plot_top,
                w: plot_w,
                h: plot_h,
            },
            tcx,
        )?;
        return Ok(());
    }

    if chart.kind == ChartKind::Treemap {
        draw_treemap_chart(
            scene,
            chart,
            ChartRect {
                x: plot_left,
                y: plot_top,
                w: plot_w,
                h: plot_h,
            },
            tcx,
        )?;
        return Ok(());
    }

    if chart.kind == ChartKind::Sunburst {
        draw_sunburst_chart(scene, chart, plot_left, plot_top, plot_w, plot_h)?;
        return Ok(());
    }

    if chart.kind == ChartKind::BoxWhisker {
        draw_box_whisker_chart(
            scene,
            chart,
            ChartRect {
                x: plot_left,
                y: plot_top,
                w: plot_w,
                h: plot_h,
            },
            tcx,
        )?;
        return Ok(());
    }

    if chart.kind == ChartKind::Funnel {
        draw_funnel_chart(
            scene,
            chart,
            ChartRect {
                x: plot_left,
                y: plot_top,
                w: plot_w,
                h: plot_h,
            },
            tcx,
        )?;
        return Ok(());
    }

    let max_series_points = chart
        .series
        .iter()
        .map(|series| series.values.len())
        .max()
        .unwrap_or(0);
    let category_count = chart.categories.len().max(max_series_points).max(1);
    let series_count = chart.series.len().max(1);
    let (min_value, max_value) = if matches!(
        chart.kind,
        ChartKind::PercentStackedBar
            | ChartKind::PercentStackedBar3D
            | ChartKind::PercentStackedColumn
            | ChartKind::PercentStackedColumn3D
            | ChartKind::PercentStackedLine
            | ChartKind::PercentStackedArea
            | ChartKind::PercentStackedArea3D
    ) {
        (0.0, 1.0)
    } else if matches!(
        chart.kind,
        ChartKind::StackedBar
            | ChartKind::StackedBar3D
            | ChartKind::StackedColumn
            | ChartKind::StackedColumn3D
            | ChartKind::StackedLine
            | ChartKind::StackedArea
            | ChartKind::StackedArea3D
    ) {
        (0.0, stacked_chart_max(chart, category_count))
    } else {
        chart_value_range(chart)
    };
    let range = (max_value - min_value).max(1.0);
    let value_x = |value: f64| plot_left + (((value - min_value) / range) as f32 * plot_w);
    let value_y = |value: f64| plot_bottom - (((value - min_value) / range) as f32 * plot_h);

    match chart.kind {
        ChartKind::StackedBar
        | ChartKind::StackedBar3D
        | ChartKind::PercentStackedBar
        | ChartKind::PercentStackedBar3D => {
            let percent = matches!(
                chart.kind,
                ChartKind::PercentStackedBar | ChartKind::PercentStackedBar3D
            );
            for tick in 0..=4 {
                let frac = tick as f32 / 4.0;
                let x_tick = plot_left + frac * plot_w;
                project_page_scene_fill_rect(scene, x_tick, plot_top, 0.35, plot_h, grid)?;
                let label = if percent {
                    format!("{}%", tick * 25)
                } else {
                    format_chart_tick(max_value * tick as f64 / 4.0)
                };
                draw_chart_text(
                    scene,
                    &label,
                    ChartTextBox {
                        x: x_tick - 18.0,
                        y: plot_bottom + 3.0,
                        width: 36.0,
                    },
                    ChartTextStyle {
                        size_pt: 7.5,
                        bold: false,
                        align: Alignment::Center,
                        color: Color::rgb(0x4C, 0x55, 0x5F),
                    },
                    tcx,
                )?;
            }
            project_page_scene_fill_rect(scene, plot_left, plot_top, 0.8, plot_h, axis)?;
            project_page_scene_fill_rect(scene, plot_left, plot_bottom, plot_w, 0.8, axis)?;

            let band_h = plot_h / category_count as f32;
            let bar_h = (band_h * 0.68).max(3.0);
            for (category_index, category) in chart.categories.iter().enumerate() {
                let band_top = plot_top + category_index as f32 * band_h;
                let label_y = band_top + (band_h - 9.0).max(0.0) * 0.5;
                draw_chart_text(
                    scene,
                    category,
                    ChartTextBox {
                        x: x + 5.0,
                        y: label_y,
                        width: label_w,
                    },
                    ChartTextStyle {
                        size_pt: 8.0,
                        bold: false,
                        align: Alignment::End,
                        color: Color::rgb(0x25, 0x2D, 0x36),
                    },
                    tcx,
                )?;

                let bar_top = band_top + (band_h - bar_h) * 0.5;
                let mut offset = 0.0;
                let total = stacked_category_total(chart, category_index).max(1.0);
                for (series_index, series) in chart.series.iter().enumerate() {
                    let value = series
                        .values
                        .get(category_index)
                        .copied()
                        .filter(|value| value.is_finite() && *value > 0.0)
                        .unwrap_or(0.0);
                    if value <= 0.0 {
                        continue;
                    }
                    let start = if percent { offset / total } else { offset };
                    offset += value;
                    let end = if percent { offset / total } else { offset };
                    let segment_left = value_x(start).clamp(plot_left, plot_right);
                    let segment_right = value_x(end).clamp(plot_left, plot_right);
                    let color = chart_series_color(series_index);
                    if matches!(
                        chart.kind,
                        ChartKind::StackedBar3D | ChartKind::PercentStackedBar3D
                    ) {
                        fill_chart_bar_shape(
                            scene,
                            ChartRect {
                                x: segment_left,
                                y: bar_top,
                                w: (segment_right - segment_left).max(1.0),
                                h: bar_h,
                            },
                            chart.shape,
                            color,
                        )?;
                    } else {
                        project_page_scene_fill_rect(
                            scene,
                            segment_left,
                            bar_top,
                            (segment_right - segment_left).max(1.0),
                            bar_h,
                            color,
                        )?;
                    }
                }
            }
        }
        ChartKind::Bar | ChartKind::Bar3D => {
            let zero_x = value_x(0.0).clamp(plot_left, plot_right);
            for tick in 0..=4 {
                let frac = tick as f32 / 4.0;
                let x_tick = plot_left + frac * plot_w;
                project_page_scene_fill_rect(scene, x_tick, plot_top, 0.35, plot_h, grid)?;
                let value = min_value + (max_value - min_value) * tick as f64 / 4.0;
                let label = format_chart_tick(value);
                draw_chart_text(
                    scene,
                    &label,
                    ChartTextBox {
                        x: x_tick - 18.0,
                        y: plot_bottom + 3.0,
                        width: 36.0,
                    },
                    ChartTextStyle {
                        size_pt: 7.5,
                        bold: false,
                        align: Alignment::Center,
                        color: Color::rgb(0x4C, 0x55, 0x5F),
                    },
                    tcx,
                )?;
            }
            project_page_scene_fill_rect(scene, zero_x, plot_top, 0.8, plot_h, axis)?;
            project_page_scene_fill_rect(scene, plot_left, plot_bottom, plot_w, 0.8, axis)?;

            let band_h = plot_h / category_count as f32;
            let group_h = (band_h * 0.68).max(3.0);
            let bar_h = ((group_h / series_count as f32) - 1.0).max(2.0);
            for (category_index, category) in chart.categories.iter().enumerate() {
                let band_top = plot_top + category_index as f32 * band_h;
                let label_y = band_top + (band_h - 9.0).max(0.0) * 0.5;
                draw_chart_text(
                    scene,
                    category,
                    ChartTextBox {
                        x: x + 5.0,
                        y: label_y,
                        width: label_w,
                    },
                    ChartTextStyle {
                        size_pt: 8.0,
                        bold: false,
                        align: Alignment::End,
                        color: Color::rgb(0x25, 0x2D, 0x36),
                    },
                    tcx,
                )?;

                let group_top = band_top + (band_h - group_h) * 0.5;
                for (series_index, series) in chart.series.iter().enumerate() {
                    let value = series
                        .values
                        .get(category_index)
                        .copied()
                        .filter(|value| value.is_finite())
                        .unwrap_or(0.0);
                    let x_value = value_x(value).clamp(plot_left, plot_right);
                    let bar_left = zero_x.min(x_value);
                    let bar_width = (zero_x - x_value).abs().max(1.0);
                    let bar_top = group_top + series_index as f32 * (bar_h + 1.0);
                    let color = chart_series_color(series_index);
                    if chart.kind == ChartKind::Bar3D {
                        fill_chart_bar_shape(
                            scene,
                            ChartRect {
                                x: bar_left,
                                y: bar_top,
                                w: bar_width,
                                h: bar_h,
                            },
                            chart.shape,
                            color,
                        )?;
                    } else {
                        project_page_scene_fill_rect(
                            scene, bar_left, bar_top, bar_width, bar_h, color,
                        )?;
                    }
                }
            }
        }
        ChartKind::Column
        | ChartKind::StackedColumn
        | ChartKind::PercentStackedColumn
        | ChartKind::Column3D
        | ChartKind::StackedColumn3D
        | ChartKind::PercentStackedColumn3D
        | ChartKind::Histogram
        | ChartKind::Line
        | ChartKind::LineNoMarkers
        | ChartKind::SmoothLine
        | ChartKind::StackedLine
        | ChartKind::PercentStackedLine
        | ChartKind::Line3D
        | ChartKind::Area
        | ChartKind::StackedArea
        | ChartKind::PercentStackedArea
        | ChartKind::Area3D
        | ChartKind::StackedArea3D
        | ChartKind::PercentStackedArea3D
        | ChartKind::Scatter
        | ChartKind::ScatterMarkers
        | ChartKind::ScatterLines
        | ChartKind::ScatterSmooth
        | ChartKind::ScatterSmoothNoMarkers
        | ChartKind::Bubble
        | ChartKind::Bubble3D
        | ChartKind::Surface
        | ChartKind::Surface3D
        | ChartKind::StockHighLowClose
        | ChartKind::Stock => {
            let zero_y = value_y(0.0).clamp(plot_top, plot_bottom);
            for tick in 0..=4 {
                let frac = tick as f32 / 4.0;
                let y_tick = plot_bottom - frac * plot_h;
                project_page_scene_fill_rect(scene, plot_left, y_tick, plot_w, 0.35, grid)?;
                let value = min_value + (max_value - min_value) * tick as f64 / 4.0;
                let label = format_chart_tick(value);
                draw_chart_text(
                    scene,
                    &label,
                    ChartTextBox {
                        x: x + 5.0,
                        y: y_tick - 5.0,
                        width: label_w,
                    },
                    ChartTextStyle {
                        size_pt: 7.5,
                        bold: false,
                        align: Alignment::End,
                        color: Color::rgb(0x4C, 0x55, 0x5F),
                    },
                    tcx,
                )?;
            }
            project_page_scene_fill_rect(scene, plot_left, zero_y, plot_w, 0.8, axis)?;
            project_page_scene_fill_rect(scene, plot_left, plot_top, 0.8, plot_h, axis)?;

            let band_w = plot_w / category_count as f32;
            for (category_index, category) in chart.categories.iter().enumerate() {
                let center_x = plot_left + category_index as f32 * band_w + band_w * 0.5;
                draw_chart_text(
                    scene,
                    category,
                    ChartTextBox {
                        x: center_x - band_w * 0.48,
                        y: plot_bottom + 3.0,
                        width: band_w * 0.96,
                    },
                    ChartTextStyle {
                        size_pt: 8.0,
                        bold: false,
                        align: Alignment::Center,
                        color: Color::rgb(0x25, 0x2D, 0x36),
                    },
                    tcx,
                )?;
            }

            match chart.kind {
                ChartKind::StackedColumn
                | ChartKind::PercentStackedColumn
                | ChartKind::StackedColumn3D
                | ChartKind::PercentStackedColumn3D => {
                    let percent = matches!(
                        chart.kind,
                        ChartKind::PercentStackedColumn | ChartKind::PercentStackedColumn3D
                    );
                    let column_w = (band_w * 0.62).max(2.0);
                    for (category_index, _) in chart.categories.iter().enumerate() {
                        let column_left =
                            plot_left + category_index as f32 * band_w + (band_w - column_w) * 0.5;
                        let mut offset = 0.0;
                        let total = stacked_category_total(chart, category_index).max(1.0);
                        for (series_index, series) in chart.series.iter().enumerate() {
                            let value = series
                                .values
                                .get(category_index)
                                .copied()
                                .filter(|value| value.is_finite() && *value > 0.0)
                                .unwrap_or(0.0);
                            if value <= 0.0 {
                                continue;
                            }
                            let start = if percent { offset / total } else { offset };
                            offset += value;
                            let end = if percent { offset / total } else { offset };
                            let segment_bottom = value_y(start).clamp(plot_top, plot_bottom);
                            let segment_top = value_y(end).clamp(plot_top, plot_bottom);
                            let color = chart_series_color(series_index);
                            if matches!(
                                chart.kind,
                                ChartKind::StackedColumn3D | ChartKind::PercentStackedColumn3D
                            ) {
                                fill_chart_column_shape(
                                    scene,
                                    ChartRect {
                                        x: column_left,
                                        y: segment_top,
                                        w: column_w,
                                        h: (segment_bottom - segment_top).max(1.0),
                                    },
                                    chart.shape,
                                    color,
                                )?;
                            } else {
                                project_page_scene_fill_rect(
                                    scene,
                                    column_left,
                                    segment_top,
                                    column_w,
                                    (segment_bottom - segment_top).max(1.0),
                                    color,
                                )?;
                            }
                        }
                    }
                }
                ChartKind::Column | ChartKind::Column3D | ChartKind::Histogram => {
                    let group_w = (band_w * 0.68).max(3.0);
                    let column_w = ((group_w / series_count as f32) - 2.0).max(2.0);
                    for (category_index, _) in chart.categories.iter().enumerate() {
                        let group_left =
                            plot_left + category_index as f32 * band_w + (band_w - group_w) * 0.5;
                        for (series_index, series) in chart.series.iter().enumerate() {
                            let value = series
                                .values
                                .get(category_index)
                                .copied()
                                .filter(|value| value.is_finite())
                                .unwrap_or(0.0);
                            let y_value = value_y(value).clamp(plot_top, plot_bottom);
                            let column_top = zero_y.min(y_value);
                            let column_h = (zero_y - y_value).abs().max(1.0);
                            let column_left = group_left + series_index as f32 * (column_w + 2.0);
                            let color = chart_series_color(series_index);
                            if chart.kind == ChartKind::Column3D {
                                fill_chart_column_shape(
                                    scene,
                                    ChartRect {
                                        x: column_left,
                                        y: column_top,
                                        w: column_w,
                                        h: column_h,
                                    },
                                    chart.shape,
                                    color,
                                )?;
                            } else {
                                project_page_scene_fill_rect(
                                    scene,
                                    column_left,
                                    column_top,
                                    column_w,
                                    column_h,
                                    color,
                                )?;
                            }
                        }
                    }
                }
                ChartKind::Area
                | ChartKind::StackedArea
                | ChartKind::PercentStackedArea
                | ChartKind::Area3D
                | ChartKind::StackedArea3D
                | ChartKind::PercentStackedArea3D => {
                    if matches!(
                        chart.kind,
                        ChartKind::StackedArea
                            | ChartKind::PercentStackedArea
                            | ChartKind::StackedArea3D
                            | ChartKind::PercentStackedArea3D
                    ) {
                        let percent = matches!(
                            chart.kind,
                            ChartKind::PercentStackedArea | ChartKind::PercentStackedArea3D
                        );
                        for series_index in (0..chart.series.len()).rev() {
                            let color = chart_series_color(series_index);
                            let mut points = Vec::new();
                            for category_index in 0..chart.categories.len() {
                                let mut value = 0.0;
                                for series in chart.series.iter().take(series_index + 1) {
                                    value += series
                                        .values
                                        .get(category_index)
                                        .copied()
                                        .filter(|value| value.is_finite() && *value > 0.0)
                                        .unwrap_or(0.0);
                                }
                                if percent {
                                    value /= stacked_category_total(chart, category_index).max(1.0);
                                }
                                points.push((
                                    plot_left + category_index as f32 * band_w + band_w * 0.5,
                                    value_y(value).clamp(plot_top, plot_bottom),
                                ));
                            }
                            fill_area_shape(scene, &points, zero_y, color)?;
                        }
                    } else {
                        for (series_index, series) in chart.series.iter().enumerate() {
                            let color = chart_series_color(series_index);
                            let mut points = Vec::new();
                            for category_index in 0..chart.categories.len() {
                                let value = series
                                    .values
                                    .get(category_index)
                                    .copied()
                                    .filter(|value| value.is_finite())
                                    .unwrap_or(0.0);
                                points.push((
                                    plot_left + category_index as f32 * band_w + band_w * 0.5,
                                    value_y(value).clamp(plot_top, plot_bottom),
                                ));
                            }
                            fill_area_shape(scene, &points, zero_y, color)?;
                            let mut previous: Option<(f32, f32)> = None;
                            for (point_x, point_y) in points {
                                if let Some((prev_x, prev_y)) = previous {
                                    fill_line_segment(
                                        scene,
                                        (prev_x, prev_y),
                                        (point_x, point_y),
                                        1.4,
                                        color,
                                    )?;
                                }
                                project_page_scene_fill_rect(
                                    scene,
                                    point_x - 2.0,
                                    point_y - 2.0,
                                    4.0,
                                    4.0,
                                    color,
                                )?;
                                previous = Some((point_x, point_y));
                            }
                        }
                    }
                }
                ChartKind::Line
                | ChartKind::LineNoMarkers
                | ChartKind::SmoothLine
                | ChartKind::StackedLine
                | ChartKind::PercentStackedLine
                | ChartKind::Line3D => {
                    for (series_index, series) in chart.series.iter().enumerate() {
                        let color = chart_series_color(series_index);
                        let mut previous: Option<(f32, f32)> = None;
                        for category_index in 0..chart.categories.len() {
                            let value = if matches!(
                                chart.kind,
                                ChartKind::StackedLine | ChartKind::PercentStackedLine
                            ) {
                                let mut value = 0.0;
                                for series in chart.series.iter().take(series_index + 1) {
                                    value += series
                                        .values
                                        .get(category_index)
                                        .copied()
                                        .filter(|value| value.is_finite() && *value > 0.0)
                                        .unwrap_or(0.0);
                                }
                                if chart.kind == ChartKind::PercentStackedLine {
                                    value / stacked_category_total(chart, category_index).max(1.0)
                                } else {
                                    value
                                }
                            } else {
                                series
                                    .values
                                    .get(category_index)
                                    .copied()
                                    .filter(|value| value.is_finite())
                                    .unwrap_or(0.0)
                            };
                            let point_x = plot_left + category_index as f32 * band_w + band_w * 0.5;
                            let point_y = value_y(value).clamp(plot_top, plot_bottom);
                            if let Some((prev_x, prev_y)) = previous {
                                fill_line_segment(
                                    scene,
                                    (prev_x, prev_y),
                                    (point_x, point_y),
                                    1.6,
                                    color,
                                )?;
                            }
                            if chart.kind != ChartKind::LineNoMarkers {
                                project_page_scene_fill_rect(
                                    scene,
                                    point_x - 2.0,
                                    point_y - 2.0,
                                    4.0,
                                    4.0,
                                    color,
                                )?;
                            }
                            previous = Some((point_x, point_y));
                        }
                    }
                }
                ChartKind::StockHighLowClose | ChartKind::Stock => {
                    for category_index in 0..category_count {
                        let point_x = plot_left + category_index as f32 * band_w + band_w * 0.5;
                        let values: Vec<_> = chart
                            .series
                            .iter()
                            .filter_map(|series| {
                                series
                                    .values
                                    .get(category_index)
                                    .copied()
                                    .filter(|value| value.is_finite())
                            })
                            .collect();
                        if values.is_empty() {
                            continue;
                        }
                        let low = values.iter().copied().fold(f64::INFINITY, f64::min);
                        let high = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                        let y_low = value_y(low).clamp(plot_top, plot_bottom);
                        let y_high = value_y(high).clamp(plot_top, plot_bottom);
                        project_page_scene_fill_rect(
                            scene,
                            point_x - 0.7,
                            y_high,
                            1.4,
                            (y_low - y_high).abs().max(1.0),
                            axis,
                        )?;
                        if chart.kind == ChartKind::Stock {
                            if let Some(open) = values.first().copied() {
                                let y_open = value_y(open).clamp(plot_top, plot_bottom);
                                project_page_scene_fill_rect(
                                    scene,
                                    point_x - band_w * 0.18,
                                    y_open - 0.8,
                                    band_w * 0.18,
                                    1.6,
                                    chart_series_color(0),
                                )?;
                            }
                        }
                        if let Some(close) = values.last().copied() {
                            let color_index = if chart.kind == ChartKind::Stock {
                                3.min(chart.series.len().saturating_sub(1))
                            } else {
                                2.min(chart.series.len().saturating_sub(1))
                            };
                            let y_close = value_y(close).clamp(plot_top, plot_bottom);
                            project_page_scene_fill_rect(
                                scene,
                                point_x,
                                y_close - 0.8,
                                band_w * 0.18,
                                1.6,
                                chart_series_color(color_index),
                            )?;
                        }
                    }
                }
                ChartKind::Scatter
                | ChartKind::ScatterMarkers
                | ChartKind::ScatterLines
                | ChartKind::ScatterSmooth
                | ChartKind::ScatterSmoothNoMarkers => {
                    for (series_index, series) in chart.series.iter().enumerate() {
                        let color = chart_series_color(series_index);
                        let mut previous: Option<(f32, f32)> = None;
                        for value_index in 0..series.values.len() {
                            let value = series
                                .values
                                .get(value_index)
                                .copied()
                                .filter(|value| value.is_finite())
                                .unwrap_or(0.0);
                            let point_x = plot_left + value_index as f32 * band_w + band_w * 0.5;
                            let point_y = value_y(value).clamp(plot_top, plot_bottom);
                            if chart.kind != ChartKind::ScatterMarkers {
                                if let Some((prev_x, prev_y)) = previous {
                                    fill_line_segment(
                                        scene,
                                        (prev_x, prev_y),
                                        (point_x, point_y),
                                        1.3,
                                        color,
                                    )?;
                                }
                            }
                            if !matches!(
                                chart.kind,
                                ChartKind::ScatterLines | ChartKind::ScatterSmoothNoMarkers
                            ) {
                                project_page_scene_fill_rect(
                                    scene,
                                    point_x - 2.5,
                                    point_y - 2.5,
                                    5.0,
                                    5.0,
                                    color,
                                )?;
                            }
                            previous = Some((point_x, point_y));
                        }
                    }
                }
                ChartKind::Bubble | ChartKind::Bubble3D => {
                    let (_, max_bubble_size) = chart_bubble_size_range(chart);
                    let max_radius = (band_w.min(plot_h) * 0.22).clamp(3.5, 14.0);
                    for (series_index, series) in chart.series.iter().enumerate() {
                        let color = chart_series_color(series_index);
                        for value_index in 0..series.values.len() {
                            let value = series
                                .values
                                .get(value_index)
                                .copied()
                                .filter(|value| value.is_finite())
                                .unwrap_or(0.0);
                            let size = series
                                .bubble_sizes
                                .get(value_index)
                                .copied()
                                .filter(|size| size.is_finite() && *size > 0.0)
                                .unwrap_or(1.0);
                            let point_x = plot_left + value_index as f32 * band_w + band_w * 0.5;
                            let point_y = value_y(value).clamp(plot_top, plot_bottom);
                            let radius = ((size / max_bubble_size).sqrt() as f32 * max_radius)
                                .clamp(2.5, max_radius);
                            fill_circle_color(scene, point_x, point_y, radius, color)?;
                        }
                    }
                }
                ChartKind::Surface | ChartKind::Surface3D => {
                    let row_count = chart.series.len().max(1);
                    let cell_h = (plot_h / row_count as f32).max(2.0);
                    for (series_index, series) in chart.series.iter().enumerate() {
                        let row_top = plot_top + series_index as f32 * cell_h;
                        draw_chart_text(
                            scene,
                            &series.name,
                            ChartTextBox {
                                x: x + 5.0,
                                y: row_top + (cell_h - 8.0).max(0.0) * 0.5,
                                width: label_w,
                            },
                            ChartTextStyle {
                                size_pt: 7.5,
                                bold: false,
                                align: Alignment::End,
                                color: Color::rgb(0x25, 0x2D, 0x36),
                            },
                            tcx,
                        )?;
                        for category_index in 0..category_count {
                            let value = series
                                .values
                                .get(category_index)
                                .copied()
                                .filter(|value| value.is_finite())
                                .unwrap_or(0.0);
                            let intensity = ((value - min_value) / range).clamp(0.0, 1.0);
                            let shade = (0xEA as f64 - intensity * 0x70 as f64) as u8;
                            let color = rgb::Color::new(shade, (shade as f32 * 0.95) as u8, 0xF4);
                            let cell_left = plot_left + category_index as f32 * band_w + 1.0;
                            let cell_top = row_top + 1.0;
                            let cell_w = (band_w - 2.0).max(1.0);
                            let cell_h_inner = (cell_h - 2.0).max(1.0);
                            if chart.wireframe {
                                project_page_scene_fill_rect(
                                    scene, cell_left, cell_top, cell_w, 0.45, color,
                                )?;
                                project_page_scene_fill_rect(
                                    scene,
                                    cell_left,
                                    cell_top + cell_h_inner,
                                    cell_w,
                                    0.45,
                                    color,
                                )?;
                                project_page_scene_fill_rect(
                                    scene,
                                    cell_left,
                                    cell_top,
                                    0.45,
                                    cell_h_inner,
                                    color,
                                )?;
                                project_page_scene_fill_rect(
                                    scene,
                                    cell_left + cell_w,
                                    cell_top,
                                    0.45,
                                    cell_h_inner,
                                    color,
                                )?;
                            } else {
                                project_page_scene_fill_rect(
                                    scene,
                                    cell_left,
                                    cell_top,
                                    cell_w,
                                    cell_h_inner,
                                    color,
                                )?;
                                project_page_scene_fill_rect(
                                    scene, cell_left, cell_top, cell_w, 0.35, grid,
                                )?;
                            }
                        }
                    }
                }
                ChartKind::Bar
                | ChartKind::StackedBar
                | ChartKind::PercentStackedBar
                | ChartKind::Bar3D
                | ChartKind::StackedBar3D
                | ChartKind::PercentStackedBar3D
                | ChartKind::Radar
                | ChartKind::RadarWithMarkers
                | ChartKind::FilledRadar
                | ChartKind::Pie
                | ChartKind::ExplodedPie
                | ChartKind::Pie3D
                | ChartKind::ExplodedPie3D
                | ChartKind::PieOfPie
                | ChartKind::BarOfPie
                | ChartKind::Doughnut
                | ChartKind::ExplodedDoughnut
                | ChartKind::Waterfall
                | ChartKind::Treemap
                | ChartKind::Sunburst
                | ChartKind::BoxWhisker
                | ChartKind::Funnel => {}
            }
        }
        ChartKind::Radar
        | ChartKind::RadarWithMarkers
        | ChartKind::FilledRadar
        | ChartKind::Pie
        | ChartKind::ExplodedPie
        | ChartKind::Pie3D
        | ChartKind::ExplodedPie3D
        | ChartKind::PieOfPie
        | ChartKind::BarOfPie
        | ChartKind::Doughnut
        | ChartKind::ExplodedDoughnut
        | ChartKind::Waterfall
        | ChartKind::Treemap
        | ChartKind::Sunburst
        | ChartKind::BoxWhisker
        | ChartKind::Funnel => {}
    }

    let mut legend_x = plot_left;
    let legend_y = y + h - 14.0;
    for (index, series) in chart.series.iter().enumerate() {
        if legend_x >= plot_right - 20.0 {
            break;
        }
        project_page_scene_fill_rect(
            scene,
            legend_x,
            legend_y + 3.0,
            6.0,
            6.0,
            chart_series_color(index),
        )?;
        let used = draw_chart_text(
            scene,
            &series.name,
            ChartTextBox {
                x: legend_x + 9.0,
                y: legend_y,
                width: (plot_right - legend_x - 9.0).max(1.0),
            },
            ChartTextStyle {
                size_pt: 8.0,
                bold: false,
                align: Alignment::Start,
                color: Color::rgb(0x25, 0x2D, 0x36),
            },
            tcx,
        )?;
        legend_x += 9.0 + (series.name.chars().count() as f32 * 4.8).max(used * 3.0) + 12.0;
    }
    Ok(())
}

fn project_page_scene_run_with_page_context(
    scene: &mut PageScene,
    run: RunDraw,
    x_abs: f32,
    baseline_y: f32,
    page_number: PageDisplayNumber,
    tcx: &mut TextCx<'_>,
) -> Result<()> {
    let Some(dynamic) = run.dynamic.clone() else {
        return project_page_scene_glyph_run(scene, run, x_abs, baseline_y);
    };

    let text = match dynamic.kind {
        DynamicTextKind::PageNumber => dynamic_page_number_text(&dynamic, page_number),
    };
    let Some(text) = text else {
        return project_page_scene_glyph_run(scene, run, x_abs, baseline_y);
    };
    let Some(line) = shape(
        &text,
        StyledText::plain(&[(0, text.len(), dynamic.props)]),
        None,
        Alignment::Start,
        1024.0,
        tcx,
    )
    .into_iter()
    .next() else {
        return project_page_scene_glyph_run(scene, run, x_abs, baseline_y);
    };

    for replacement in line.runs {
        project_page_scene_glyph_run(scene, replacement, x_abs + run.x, baseline_y)?;
    }
    Ok(())
}

struct PlacedItem {
    x: f32,
    width: f32,
    top: f32,
    item: FlowItem,
}

type Pages = Vec<Vec<PlacedItem>>;

#[derive(Debug, Clone, Copy)]
struct ColumnLayout {
    count: usize,
    widths: [f32; MAX_SECTION_COLUMNS],
    origins: [f32; MAX_SECTION_COLUMNS],
}

impl ColumnLayout {
    fn new_with_layout(
        geom: Geom,
        requested: Option<u16>,
        gap_pt: Option<f32>,
        custom: Option<&SectionColumnLayoutHints>,
    ) -> Self {
        if let Some(layout) = custom.and_then(|layout| Self::from_custom(geom, layout)) {
            return layout;
        }
        Self::equal(geom, requested, gap_pt)
    }

    fn equal(geom: Geom, requested: Option<u16>, gap_pt: Option<f32>) -> Self {
        let content_width = geom.content_w();
        let gap = gap_pt
            .filter(|gap| gap.is_finite() && *gap >= 0.0)
            .unwrap_or(COLUMN_GAP_PT);
        let max_by_width = ((content_width + gap) / (MIN_COLUMN_WIDTH_PT + gap))
            .floor()
            .max(1.0) as usize;
        let count = usize::from(requested.unwrap_or(1).max(1))
            .min(MAX_SECTION_COLUMNS)
            .min(max_by_width);
        let gaps = gap * count.saturating_sub(1) as f32;
        let width = ((content_width - gaps) / count as f32).max(MIN_COLUMN_WIDTH_PT);
        let mut widths = [0.0; MAX_SECTION_COLUMNS];
        let mut origins = [0.0; MAX_SECTION_COLUMNS];
        for index in 0..count {
            widths[index] = width;
            origins[index] = index as f32 * (width + gap);
        }
        Self {
            count,
            widths,
            origins,
        }
    }

    fn from_custom(geom: Geom, layout: &SectionColumnLayoutHints) -> Option<Self> {
        let count = layout.columns.len();
        if count == 0 || count > MAX_SECTION_COLUMNS {
            return None;
        }
        if layout.columns.iter().any(|column| {
            !column.width_pt.is_finite()
                || column.width_pt <= 0.0
                || !column.space_after_pt.is_finite()
                || column.space_after_pt < 0.0
        }) {
            return None;
        }
        let source_total = layout
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                column.width_pt
                    + if index + 1 < count {
                        column.space_after_pt
                    } else {
                        0.0
                    }
            })
            .sum::<f32>();
        if !source_total.is_finite() || source_total <= 0.0 {
            return None;
        }
        let content_width = geom.content_w();
        let scale = if source_total > content_width {
            content_width / source_total
        } else {
            1.0
        };
        if scale < 1.0
            && layout
                .columns
                .iter()
                .any(|column| column.width_pt * scale < MIN_COLUMN_WIDTH_PT)
        {
            return None;
        }

        let mut widths = [0.0; MAX_SECTION_COLUMNS];
        let mut origins = [0.0; MAX_SECTION_COLUMNS];
        let mut x = 0.0;
        for (index, column) in layout.columns.iter().enumerate() {
            origins[index] = x;
            widths[index] = column.width_pt * scale;
            x += widths[index];
            if index + 1 < count {
                x += column.space_after_pt * scale;
            }
        }
        Some(Self {
            count,
            widths,
            origins,
        })
    }

    fn x(self, index: usize) -> f32 {
        self.origins[index.min(self.count.saturating_sub(1))]
    }

    fn width(self, index: usize) -> f32 {
        self.widths[index.min(self.count.saturating_sub(1))]
    }

    fn shaping_width(self) -> f32 {
        self.widths[..self.count]
            .iter()
            .copied()
            .reduce(f32::min)
            .unwrap_or_else(|| self.widths[0])
    }

    fn separator_x(self, index: usize) -> Option<f32> {
        let next = index.checked_add(1)?;
        if next >= self.count {
            return None;
        }
        Some((self.origins[index] + self.widths[index] + self.origins[next]) * 0.5)
    }
}

#[derive(Clone, Copy, Default)]
struct SectionColumnPaintHints<'a> {
    gap_pt: Option<f32>,
    layout: Option<&'a SectionColumnLayoutHints>,
    separator: bool,
}

fn draw_section_column_separators(
    scene: &mut PageScene,
    geom: Geom,
    setup: &SectionSetup,
    hints: SectionColumnPaintHints<'_>,
) -> Result<()> {
    if !hints.separator {
        return Ok(());
    }
    let layout = ColumnLayout::new_with_layout(geom, setup.columns, hints.gap_pt, hints.layout);
    let top = geom.top();
    let height = (geom.bottom() - top).max(0.0);
    for index in 0..layout.count.saturating_sub(1) {
        let Some(separator_x) = layout.separator_x(index) else {
            continue;
        };
        project_page_scene_fill_rect(
            scene,
            geom.left + separator_x - COLUMN_SEPARATOR_WIDTH_PT * 0.5,
            top,
            COLUMN_SEPARATOR_WIDTH_PT,
            height,
            rgb::Color::new(0, 0, 0),
        )?;
    }
    Ok(())
}

struct FlowCursor {
    columns: ColumnLayout,
    column_index: usize,
    rtl: bool,
    y: f32,
    column_nonempty: bool,
}

/// More pages than any unit test lays out.
#[cfg(test)]
const MAX_TEST_PAGES: usize = 10_000;

impl FlowCursor {
    fn new(
        geom: Geom,
        columns: Option<u16>,
        column_gap_pt: Option<f32>,
        column_layout: Option<&SectionColumnLayoutHints>,
        rtl: bool,
    ) -> Self {
        let columns = ColumnLayout::new_with_layout(geom, columns, column_gap_pt, column_layout);
        Self {
            column_index: Self::initial_column_index(columns, rtl),
            columns,
            rtl,
            y: geom.top(),
            column_nonempty: false,
        }
    }

    fn set_columns(
        &mut self,
        geom: Geom,
        columns: Option<u16>,
        column_gap_pt: Option<f32>,
        column_layout: Option<&SectionColumnLayoutHints>,
        rtl: bool,
    ) {
        self.columns = ColumnLayout::new_with_layout(geom, columns, column_gap_pt, column_layout);
        self.rtl = rtl;
        self.column_index = Self::initial_column_index(self.columns, self.rtl);
        self.y = geom.top();
        self.column_nonempty = false;
    }

    fn advance(&mut self, pages: &mut Pages, geom: Geom) {
        if self.rtl && self.column_index > 0 {
            self.column_index -= 1;
        } else if !self.rtl && self.column_index + 1 < self.columns.count {
            self.column_index += 1;
        } else {
            Self::push_page(pages);
            self.column_index = Self::initial_column_index(self.columns, self.rtl);
        }
        self.y = geom.top();
        self.column_nonempty = false;
    }

    fn push_page(pages: &mut Pages) {
        // A paginator that stops making progress must fail its test, not use up
        // the memory of the machine that runs it.
        #[cfg(test)]
        assert!(pages.len() < MAX_TEST_PAGES, "pagination does not end");
        pages.push(Vec::new());
    }

    fn force_page(&mut self, pages: &mut Pages, geom: Geom) {
        Self::push_page(pages);
        self.column_index = Self::initial_column_index(self.columns, self.rtl);
        self.y = geom.top();
        self.column_nonempty = false;
    }

    fn initial_column_index(columns: ColumnLayout, rtl: bool) -> usize {
        if rtl {
            columns.count.saturating_sub(1)
        } else {
            0
        }
    }
}

/// Layout-derived page map from rwml's preview-grade pagination.
///
/// This matches rwml's own PDF output, not Microsoft Word's pagination. Page
/// indices are physical, 1-based page numbers; section page-number restarts and
/// formats are intentionally not applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayoutPages {
    /// Total number of physical pages produced by rwml's preview paginator.
    pub pages: usize,
    /// First physical page each top-level body block touches, in model order.
    pub block_pages: Vec<Option<usize>>,
    /// Physical page for each body `PAGE` field occurrence, in model order.
    pub page_fields: Vec<Option<usize>>,
}

struct PdfRender {
    pdf: Vec<u8>,
    pages: usize,
}

struct Pagination {
    pages: Pages,
    page_sections: Vec<Option<RenderPageSection>>,
    block_pages: HashMap<usize, usize>,
    block_line_pages: HashMap<usize, Vec<BlockLinePage>>,
    block_line_widths: HashMap<usize, Vec<f32>>,
    final_section_start_page_index: usize,
}

#[derive(Clone, Copy)]
struct ActiveTopBottomBand {
    owner_block: Option<usize>,
    page_index: usize,
    top: f32,
    bottom: f32,
}

#[derive(Clone, Copy)]
struct PendingTopBottomBand {
    owner_block: Option<usize>,
    anchor_offset: usize,
    top: f32,
    bottom: f32,
}

#[cfg(test)]
fn collect_pdf_flow_items<'source>(
    model: &'source DocModel,
    geom: Geom,
    tcx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
    source_hints: SourceRenderHints<'source>,
    floating_shapes: &[FloatingShape],
    unsupported_features: Option<&FeatureInventory>,
) -> Vec<FlowItem> {
    collect_pdf_body_flow(
        model,
        geom,
        tcx,
        capture,
        source_hints,
        floating_shapes,
        unsupported_features,
    )
    .lower(tcx, capture)
}

#[allow(clippy::too_many_arguments)]
fn collect_pdf_body_flow<'source>(
    model: &'source DocModel,
    geom: Geom,
    tcx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
    source_hints: SourceRenderHints<'source>,
    floating_shapes: &[FloatingShape],
    unsupported_features: Option<&FeatureInventory>,
) -> BodyFlowQueue<'source> {
    collect_pdf_body_flow_with_paragraph_widths(
        model,
        geom,
        tcx,
        capture,
        source_hints,
        floating_shapes,
        unsupported_features,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
fn collect_pdf_body_flow_with_paragraph_widths<'source>(
    model: &'source DocModel,
    geom: Geom,
    tcx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
    source_hints: SourceRenderHints<'source>,
    floating_shapes: &[FloatingShape],
    unsupported_features: Option<&FeatureInventory>,
    paragraph_widths: Option<&[Option<f32>]>,
) -> BodyFlowQueue<'source> {
    let mut body_flow = BodyFlowQueue::default();
    let final_section_setup = SectionSetup::from(&model.setup);
    let body_columns = section_columns_by_block(&model.blocks, final_section_setup.columns);
    let body_column_gaps = section_column_gaps_by_block(
        &model.blocks,
        source_hints.section_column_gap_pt,
        source_hints.final_section_column_gap_pt,
    );
    let body_column_layouts = section_column_layouts_by_block(
        &model.blocks,
        source_hints.section_column_layouts,
        source_hints.final_section_column_layout,
    );
    let body_geometries = section_geometries_by_block(&model.blocks, geom);
    let top_bottom_bands = top_bottom_bands_by_block(model, floating_shapes, geom);
    collect_blocks_with_block_anchors(
        &model.blocks,
        &mut body_flow,
        geom,
        tcx,
        capture,
        BodyCollectionSidecars {
            paragraph_widths,
            section_columns: &body_columns,
            section_column_gap_pt: &body_column_gaps,
            section_column_layouts: &body_column_layouts,
            section_column_rtl: source_hints.section_column_rtl,
            section_geometries: &body_geometries,
            pagination_hints: source_hints.pagination,
            pagination_boundaries: source_hints.pagination_boundaries,
            line_spacing_hints: source_hints.line_spacing,
            tab_stops: source_hints.tab_stops,
            column_break_offsets: source_hints.column_break_offsets,
            default_tab_stop_pt: source_hints.default_tab_stop_pt,
            table_headers_break_alone: source_hints.table_headers_break_alone,
            table_row_pagination: source_hints.table_row_pagination,
            table_cell_pagination: source_hints.table_cell_pagination,
            table_cell_line_spacing: source_hints.table_cell_line_spacing,
            table_nested_pagination: source_hints.table_nested_pagination,
            table_cell_tab_stops: source_hints.table_cell_tab_stops,
            top_bottom_bands: &top_bottom_bands,
        },
    );
    body_flow.push_ready(FlowItem::PaginationBoundary);
    let final_column_geom = geom.with_content_width(
        ColumnLayout::new_with_layout(
            geom,
            final_section_setup.columns,
            source_hints.final_section_column_gap_pt,
            source_hints.final_section_column_layout,
        )
        .shaping_width(),
    );
    if let Some(features) = unsupported_features {
        let placeholders = unsupported_placeholder_blocks(
            features,
            floating_shapes.len().min(MAX_FLOATING_SHAPE_OVERLAYS),
        );
        if !placeholders.is_empty() {
            body_flow.push_ready(FlowItem::Gap(PARA_GAP));
            let mut placeholder_items = Vec::new();
            collect_blocks(
                &placeholders,
                &mut placeholder_items,
                final_column_geom,
                tcx,
                capture,
            );
            body_flow.extend_ready(placeholder_items);
        }
    }
    let missing_image_placeholders =
        missing_image_placeholder_blocks(count_missing_image_bytes(&model.blocks));
    if !missing_image_placeholders.is_empty() {
        body_flow.push_ready(FlowItem::Gap(PARA_GAP));
        let mut placeholder_items = Vec::new();
        collect_blocks(
            &missing_image_placeholders,
            &mut placeholder_items,
            final_column_geom,
            tcx,
            capture,
        );
        body_flow.extend_ready(placeholder_items);
    }
    let undecodable_placeholders =
        undecodable_image_placeholder_blocks(count_undecodable_images(&model.blocks));
    if !undecodable_placeholders.is_empty() {
        body_flow.push_ready(FlowItem::Gap(PARA_GAP));
        let mut placeholder_items = Vec::new();
        collect_blocks(
            &undecodable_placeholders,
            &mut placeholder_items,
            final_column_geom,
            tcx,
            capture,
        );
        body_flow.extend_ready(placeholder_items);
    }
    body_flow
}

fn section_columns_by_block(blocks: &[Block], final_columns: Option<u16>) -> Vec<Option<u16>> {
    let mut columns = vec![final_columns; blocks.len()];
    let mut section_start = 0usize;
    for (index, block) in blocks.iter().enumerate() {
        if let Block::SectionBreak(setup) = block {
            columns[section_start..=index].fill(setup.columns);
            section_start = index + 1;
        }
    }
    columns
}

fn section_column_gaps_by_block(
    blocks: &[Block],
    ending_section_gap_pt: &[Option<f32>],
    final_section_gap_pt: Option<f32>,
) -> Vec<Option<f32>> {
    let mut gaps = vec![final_section_gap_pt; blocks.len()];
    let mut section_start = 0usize;
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block, Block::SectionBreak(_)) {
            let gap = ending_section_gap_pt.get(index).copied().flatten();
            gaps[section_start..=index].fill(gap);
            section_start = index + 1;
        }
    }
    gaps
}

fn section_column_layouts_by_block<'a>(
    blocks: &[Block],
    ending_section_layouts: &'a [Option<SectionColumnLayoutHints>],
    final_section_layout: Option<&'a SectionColumnLayoutHints>,
) -> Vec<Option<&'a SectionColumnLayoutHints>> {
    let mut layouts = vec![final_section_layout; blocks.len()];
    let mut section_start = 0usize;
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block, Block::SectionBreak(_)) {
            let layout = ending_section_layouts.get(index).and_then(Option::as_ref);
            layouts[section_start..=index].fill(layout);
            section_start = index + 1;
        }
    }
    layouts
}

fn section_column_paint_hints_by_section<'a>(
    blocks: &[Block],
    ending_section_gap_pt: &[Option<f32>],
    ending_section_layouts: &'a [Option<SectionColumnLayoutHints>],
    ending_section_separators: &[bool],
    final_section_gap_pt: Option<f32>,
    final_section_layout: Option<&'a SectionColumnLayoutHints>,
    final_section_separator: bool,
) -> Vec<SectionColumnPaintHints<'a>> {
    let mut hints = Vec::new();
    for (index, block) in blocks.iter().enumerate() {
        if matches!(block, Block::SectionBreak(_)) {
            hints.push(SectionColumnPaintHints {
                gap_pt: ending_section_gap_pt.get(index).copied().flatten(),
                layout: ending_section_layouts.get(index).and_then(Option::as_ref),
                separator: ending_section_separators
                    .get(index)
                    .copied()
                    .unwrap_or(false),
            });
        }
    }
    hints.push(SectionColumnPaintHints {
        gap_pt: final_section_gap_pt,
        layout: final_section_layout,
        separator: final_section_separator,
    });
    hints
}

fn section_geometries_by_item(items: &[FlowItem], base: Geom) -> Vec<Geom> {
    let mut current = items
        .iter()
        .find_map(|item| match item {
            FlowItem::SectionBreak(setup) => Some(Geom::from_section(setup)),
            _ => None,
        })
        .unwrap_or(base);
    let mut geometries = Vec::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        geometries.push(current);
        if matches!(item, FlowItem::SectionBreak(_)) {
            current = items[index + 1..]
                .iter()
                .find_map(|next| match next {
                    FlowItem::SectionBreak(setup) => Some(Geom::from_section(setup)),
                    _ => None,
                })
                .unwrap_or(base);
        }
    }
    geometries
}

fn section_geometries_by_block(blocks: &[Block], base: Geom) -> Vec<Geom> {
    let mut current = blocks
        .iter()
        .find_map(|block| match block {
            Block::SectionBreak(setup) => Some(Geom::from_section(setup)),
            _ => None,
        })
        .unwrap_or(base);
    let mut geometries = Vec::with_capacity(blocks.len());
    for (index, block) in blocks.iter().enumerate() {
        geometries.push(current);
        if matches!(block, Block::SectionBreak(_)) {
            current = blocks[index + 1..]
                .iter()
                .find_map(|next| match next {
                    Block::SectionBreak(setup) => Some(Geom::from_section(setup)),
                    _ => None,
                })
                .unwrap_or(base);
        }
    }
    geometries
}

fn has_source_column_width_variants(source_hints: SourceRenderHints<'_>) -> bool {
    source_hints.final_section_column_layout.is_some()
        || source_hints
            .section_column_layouts
            .iter()
            .any(Option::is_some)
}

fn paragraph_shaping_widths_by_block(
    model: &DocModel,
    geom: Geom,
    source_hints: SourceRenderHints<'_>,
) -> Vec<f32> {
    let final_section_setup = SectionSetup::from(&model.setup);
    let columns = section_columns_by_block(&model.blocks, final_section_setup.columns);
    let gaps = section_column_gaps_by_block(
        &model.blocks,
        source_hints.section_column_gap_pt,
        source_hints.final_section_column_gap_pt,
    );
    let layouts = section_column_layouts_by_block(
        &model.blocks,
        source_hints.section_column_layouts,
        source_hints.final_section_column_layout,
    );
    let geometries = section_geometries_by_block(&model.blocks, geom);
    (0..model.blocks.len())
        .map(|index| {
            ColumnLayout::new_with_layout(
                geometries[index],
                columns[index],
                gaps[index],
                layouts[index],
            )
            .shaping_width()
        })
        .collect()
}

fn target_column_paragraph_widths(
    model: &DocModel,
    pagination: &Pagination,
    shaping_widths: &[f32],
    current_widths: &[Option<f32>],
    suppressed: &[bool],
) -> Vec<Option<f32>> {
    model
        .blocks
        .iter()
        .enumerate()
        .map(|(index, block)| {
            if !matches!(block, Block::Paragraph(_))
                || suppressed.get(index).copied().unwrap_or(true)
            {
                return None;
            }
            let widths = pagination.block_line_widths.get(&index)?;
            let (&first, rest) = widths.split_first()?;
            if current_widths.get(index).copied().flatten().is_some()
                && rest.iter().any(|width| (width - first).abs() > 0.01)
            {
                return None;
            }
            let shaping_width = shaping_widths.get(index).copied().unwrap_or(first);
            (first > shaping_width + 0.01).then_some(first)
        })
        .collect()
}

fn suppress_unstable_target_paragraphs(
    pagination: &Pagination,
    current_widths: &[Option<f32>],
    suppressed: &mut [bool],
) {
    for (index, current_width) in current_widths.iter().enumerate() {
        let Some(current_width) = current_width else {
            continue;
        };
        if suppressed.get(index).copied().unwrap_or(true) {
            continue;
        }
        let Some(widths) = pagination.block_line_widths.get(&index) else {
            continue;
        };
        let Some((&first, rest)) = widths.split_first() else {
            continue;
        };
        if (first - current_width).abs() > 0.01
            || rest.iter().any(|width| (width - first).abs() > 0.01)
        {
            suppressed[index] = true;
        }
    }
}

fn paragraph_width_maps_equal(left: &[Option<f32>], right: &[Option<f32>]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| match (left, right) {
                (Some(left), Some(right)) => (left - right).abs() <= 0.01,
                (None, None) => true,
                _ => false,
            })
}

#[allow(clippy::too_many_arguments)]
fn collect_and_paginate_pdf_flow<'source>(
    model: &'source DocModel,
    geom: Geom,
    tcx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
    source_hints: SourceRenderHints<'source>,
    floating_shapes: &[FloatingShape],
    unsupported_features: Option<&FeatureInventory>,
    max_pages: usize,
) -> Pagination {
    let final_section_setup = SectionSetup::from(&model.setup);
    if !has_source_column_width_variants(source_hints) {
        let flow = collect_pdf_body_flow(
            model,
            geom,
            tcx,
            capture,
            source_hints,
            floating_shapes,
            unsupported_features,
        );
        return paginate_body_flow_with_column_gap(
            flow,
            tcx,
            capture,
            geom,
            &final_section_setup,
            source_hints.final_section_column_gap_pt,
            source_hints.final_section_column_layout,
            source_hints.final_section_column_rtl,
            max_pages,
        );
    }

    let shaping_widths = paragraph_shaping_widths_by_block(model, geom, source_hints);
    let mut paragraph_widths = vec![None; model.blocks.len()];
    let mut suppressed = vec![false; model.blocks.len()];
    let mut converged = false;
    // Wider-track shaping is retained only when it stabilizes on that physical
    // track. Cross-track paragraphs need resumable fragment layout, so they keep
    // the conservative narrowest-column width.
    for _ in 0..MAX_TARGET_COLUMN_REWRAP_PASSES {
        let mut scratch_capture = LayoutCapture::default();
        let flow = collect_pdf_body_flow_with_paragraph_widths(
            model,
            geom,
            tcx,
            &mut scratch_capture,
            source_hints,
            floating_shapes,
            None,
            paragraph_widths
                .iter()
                .any(Option::is_some)
                .then_some(paragraph_widths.as_slice()),
        );
        let pagination = paginate_body_flow_with_column_gap(
            flow,
            tcx,
            &mut scratch_capture,
            geom,
            &final_section_setup,
            source_hints.final_section_column_gap_pt,
            source_hints.final_section_column_layout,
            source_hints.final_section_column_rtl,
            max_pages,
        );
        if pagination.pages.len() > max_pages {
            return pagination;
        }
        suppress_unstable_target_paragraphs(&pagination, &paragraph_widths, &mut suppressed);
        let next = target_column_paragraph_widths(
            model,
            &pagination,
            &shaping_widths,
            &paragraph_widths,
            &suppressed,
        );
        if paragraph_width_maps_equal(&paragraph_widths, &next) {
            converged = true;
            break;
        }
        paragraph_widths = next;
    }
    if !converged {
        paragraph_widths.fill(None);
    }
    let paragraph_widths = paragraph_widths
        .iter()
        .any(Option::is_some)
        .then_some(paragraph_widths.as_slice());
    let flow = collect_pdf_body_flow_with_paragraph_widths(
        model,
        geom,
        tcx,
        capture,
        source_hints,
        floating_shapes,
        unsupported_features,
        paragraph_widths,
    );
    paginate_body_flow_with_column_gap(
        flow,
        tcx,
        capture,
        geom,
        &final_section_setup,
        source_hints.final_section_column_gap_pt,
        source_hints.final_section_column_layout,
        source_hints.final_section_column_rtl,
        max_pages,
    )
}

fn strict_font_context(fonts: &[Vec<u8>], require_pdf_fonts: bool) -> Result<FontContext> {
    use parley::fontique::{
        Blob, Collection, CollectionOptions, GenericFamily, Script, ScriptExt, SourceCache,
    };
    use skrifa::{raw::TableProvider, MetadataProvider};

    if fonts.is_empty() {
        return Err(Error::Render(
            "fixed-font rendering requires at least one font".to_string(),
        ));
    }

    let mut collection = Collection::new(CollectionOptions {
        shared: false,
        system_fonts: false,
    });
    let mut registered = 0usize;
    let mut families = Vec::new();
    for font in fonts {
        if font.is_empty() {
            continue;
        }
        let data = Blob::from(font.clone());
        let mut faces = collection.register_fonts(data.clone(), None);
        // Collection registration returns hash-map order for multi-family files.
        faces.sort_by_key(|(_, fonts)| fonts.iter().map(|font| font.index()).min());
        let (bytes, _) = data.into_raw_parts();
        for (family, fonts) in faces {
            if !fonts.is_empty() && !families.contains(&family) {
                families.push(family);
            }
            for font in fonts {
                if require_pdf_fonts {
                    let usable = Font::new(bytes.clone().into(), font.index()).is_some()
                        && skrifa::FontRef::from_index(bytes.as_ref().as_ref(), font.index())
                            .is_ok_and(|face| {
                                face.outline_glyphs().format().is_some()
                                    || !face.bitmap_strikes().is_empty()
                                    || face.colr().is_ok()
                            });
                    if !usable {
                        return Err(Error::Render(
                            "fixed-font PDF cannot embed a supplied font face".into(),
                        ));
                    }
                }
                registered += 1;
            }
        }
    }
    if registered == 0 {
        return Err(Error::Render(
            "fixed-font rendering could not register any supplied fonts".to_string(),
        ));
    }

    // Isolated collections have no platform fallback map. Make caller fonts
    // available after authored families, including Parley's emoji fallback.
    for &(script, _) in Script::all_samples() {
        collection.set_fallbacks(script, families.iter().copied());
    }
    for script in [b"Zyyy", b"Zinh", b"Zzzz"] {
        collection.set_fallbacks(Script::from_bytes(*script), families.iter().copied());
    }
    collection.set_generic_families(GenericFamily::Emoji, families.iter().copied());

    Ok(FontContext {
        collection,
        source_cache: SourceCache::default(),
    })
}

fn record_line_page_fields(
    line: &LineLayout,
    page_number: usize,
    page_fields: &mut [Option<usize>],
) {
    for run in &line.runs {
        let Some(index) = run
            .dynamic
            .as_ref()
            .and_then(|dynamic| dynamic.page_field_index)
        else {
            continue;
        };
        if let Some(slot) = page_fields.get_mut(index) {
            if slot.is_none() {
                *slot = Some(page_number);
            }
        }
    }
}

fn record_page_fields(pages: &Pages, page_fields: &mut [Option<usize>]) {
    for (page_index, page_items) in pages.iter().enumerate() {
        let page_number = page_index + 1;
        for placed in page_items {
            match &placed.item {
                FlowItem::Line(line) => record_line_page_fields(line, page_number, page_fields),
                FlowItem::Row(row) => {
                    for cell in &row.cells {
                        for line in &cell.lines {
                            record_line_page_fields(line, page_number, page_fields);
                        }
                    }
                }
                FlowItem::BlockStart { .. }
                | FlowItem::TopBottomBand { .. }
                | FlowItem::PaginationBoundary
                | FlowItem::Gap(_)
                | FlowItem::PageBreak
                | FlowItem::ColumnBreak
                | FlowItem::SectionColumnGap(_)
                | FlowItem::SectionColumnLayout(_)
                | FlowItem::SectionColumnRtl
                | FlowItem::SectionBreak(_)
                | FlowItem::Table { .. }
                | FlowItem::Picture { .. }
                | FlowItem::Chart { .. } => {}
            }
        }
    }
}

/// Return layout-derived page numbers from rwml's preview-grade pagination.
///
/// This matches rwml's own PDF output, not Microsoft Word's pagination. Page
/// indices are physical, 1-based page numbers; section page-number restarts and
/// formats are intentionally not applied. The supplied fonts are used strictly:
/// system fonts are disabled and only successfully registered caller bytes are
/// considered.
pub fn layout_pages_with_fonts(model: &DocModel, fonts: &[Vec<u8>]) -> Result<LayoutPages> {
    layout_pages_with_fonts_and_pagination(model, fonts, SourceRenderHints::default(), &[])
}

pub(crate) fn layout_pages_with_fonts_and_pagination(
    model: &DocModel,
    fonts: &[Vec<u8>],
    source_hints: SourceRenderHints<'_>,
    floating_shapes: &[FloatingShape],
) -> Result<LayoutPages> {
    check_table_nesting(model, crate::model::MAX_MODEL_TABLE_DEPTH)?;
    let mut font_cx = strict_font_context(fonts, false)?;
    let mut layout_cx: LayoutContext<rgb::Color> = LayoutContext::new();
    let mut font_cache: HashMap<u64, Font> = HashMap::new();
    let mut tcx = TextCx {
        font_cx: &mut font_cx,
        layout_cx: &mut layout_cx,
        font_cache: &mut font_cache,
    };
    let geom = Geom::from_setup(&model.setup.page);
    let mut capture = LayoutCapture::page_fields();
    let pagination = collect_and_paginate_pdf_flow(
        model,
        geom,
        &mut tcx,
        &mut capture,
        source_hints,
        floating_shapes,
        None,
        usize::MAX,
    );
    let mut page_fields = capture.page_fields;
    record_page_fields(&pagination.pages, &mut page_fields);
    let block_pages = (0..model.blocks.len())
        .map(|index| pagination.block_pages.get(&index).map(|page| page + 1))
        .collect();

    Ok(LayoutPages {
        pages: pagination.pages.len(),
        block_pages,
        page_fields,
    })
}

/// Render a [`DocModel`] to PDF using system fonts.
pub(crate) fn to_pdf(model: &DocModel) -> Vec<u8> {
    to_pdf_with_fonts(model, &[])
}

/// Fallible variant of [`to_pdf`].
pub(crate) fn try_to_pdf(model: &DocModel) -> Result<Vec<u8>> {
    try_to_pdf_with_fonts(model, &[])
}

/// Render a [`DocModel`] to PDF, first registering each blob in `extra_fonts` into
/// the layout font collection. Lets a caller supply a Korean (or any) font so
/// rendering works in environments without matching system fonts — the font is
/// then available by its own family name and participates in script fallback.
/// Undecodable font blobs are ignored.
pub(crate) fn to_pdf_with_fonts(model: &DocModel, extra_fonts: &[Vec<u8>]) -> Vec<u8> {
    try_to_pdf_with_fonts(model, extra_fonts).unwrap_or_default()
}

/// Fallible variant of [`to_pdf_with_fonts`].
pub(crate) fn try_to_pdf_with_fonts(model: &DocModel, extra_fonts: &[Vec<u8>]) -> Result<Vec<u8>> {
    Ok(render_pdf(model, extra_fonts, None, &[], SourceRenderHints::default())?.pdf)
}

pub(crate) fn to_pdf_with_fonts_and_features_and_shapes(
    model: &DocModel,
    extra_fonts: &[Vec<u8>],
    features: FeatureInventory,
    floating_shapes: &[FloatingShape],
    source_hints: SourceRenderHints<'_>,
) -> Vec<u8> {
    try_to_pdf_with_fonts_and_features_and_shapes(
        model,
        extra_fonts,
        features,
        floating_shapes,
        source_hints,
    )
    .unwrap_or_default()
}

pub(crate) fn try_to_pdf_with_fonts_and_features_and_shapes(
    model: &DocModel,
    extra_fonts: &[Vec<u8>],
    features: FeatureInventory,
    floating_shapes: &[FloatingShape],
    source_hints: SourceRenderHints<'_>,
) -> Result<Vec<u8>> {
    let unsupported = report::render_unsupported_features(&features);
    Ok(render_pdf(
        model,
        extra_fonts,
        Some(&unsupported),
        floating_shapes,
        source_hints,
    )?
    .pdf)
}

pub(crate) fn to_pdf_with_fonts_and_report(
    model: &DocModel,
    extra_fonts: &[Vec<u8>],
    features: FeatureInventory,
) -> RenderedPdf {
    to_pdf_with_fonts_and_report_and_shapes(
        model,
        extra_fonts,
        features,
        &[],
        SourceRenderHints::default(),
    )
}

pub(crate) fn to_pdf_with_fonts_and_report_and_shapes(
    model: &DocModel,
    extra_fonts: &[Vec<u8>],
    features: FeatureInventory,
    floating_shapes: &[FloatingShape],
    source_hints: SourceRenderHints<'_>,
) -> RenderedPdf {
    let unsupported = report::render_unsupported_features(&features);
    let fallback_unsupported = unsupported.clone();
    try_to_pdf_with_fonts_and_report_and_shapes(
        model,
        extra_fonts,
        features,
        floating_shapes,
        source_hints,
    )
    .unwrap_or_else(|_| RenderedPdf {
        pdf: Vec::new(),
        report: RenderReport {
            pages: 0,
            warnings: render_warnings_for_model(&fallback_unsupported, model),
            unsupported: fallback_unsupported,
        },
    })
}

pub(crate) fn try_to_pdf_with_fonts_and_report(
    model: &DocModel,
    extra_fonts: &[Vec<u8>],
    features: FeatureInventory,
) -> Result<RenderedPdf> {
    try_to_pdf_with_fonts_and_report_and_shapes(
        model,
        extra_fonts,
        features,
        &[],
        SourceRenderHints::default(),
    )
}

pub(crate) fn try_to_pdf_with_fonts_and_report_and_shapes(
    model: &DocModel,
    extra_fonts: &[Vec<u8>],
    features: FeatureInventory,
    floating_shapes: &[FloatingShape],
    source_hints: SourceRenderHints<'_>,
) -> Result<RenderedPdf> {
    let unsupported = report::render_unsupported_features(&features);
    let rendered = render_pdf(
        model,
        extra_fonts,
        Some(&unsupported),
        floating_shapes,
        source_hints,
    )?;
    let warnings = render_warnings_for_model(&unsupported, model);
    Ok(RenderedPdf {
        pdf: rendered.pdf,
        report: RenderReport {
            pages: rendered.pages,
            warnings,
            unsupported,
        },
    })
}

pub(crate) fn try_to_pdf_with_fixed_fonts_and_report_and_shapes(
    model: &DocModel,
    fonts: &[Vec<u8>],
    features: FeatureInventory,
    floating_shapes: &[FloatingShape],
    source_hints: SourceRenderHints<'_>,
) -> Result<RenderedPdf> {
    let unsupported = report::render_unsupported_features(&features);
    let rendered = render_pdf_with_font_context(
        model,
        strict_font_context(fonts, true)?,
        Some(&unsupported),
        floating_shapes,
        source_hints,
        true,
        &crate::limits::RenderLimits::unbounded(),
    )?;
    Ok(RenderedPdf {
        pdf: rendered.pdf,
        report: RenderReport {
            pages: rendered.pages,
            warnings: render_warnings_for_model(&unsupported, model),
            unsupported,
        },
    })
}

pub(crate) fn try_to_pdf_with_options_and_report_and_shapes(
    model: &DocModel,
    options: &crate::limits::RenderOptions,
    features: FeatureInventory,
    floating_shapes: &[FloatingShape],
    source_hints: SourceRenderHints<'_>,
) -> Result<RenderedPdf> {
    let unsupported = report::render_unsupported_features(&features);
    let rendered = if options.strict_fonts() {
        render_pdf_with_font_context(
            model,
            strict_font_context(options.fonts(), true)?,
            Some(&unsupported),
            floating_shapes,
            source_hints,
            true,
            options.limits(),
        )?
    } else {
        render_pdf_with_limits(
            model,
            options.fonts(),
            Some(&unsupported),
            floating_shapes,
            source_hints,
            options.limits(),
        )?
    };
    Ok(RenderedPdf {
        pdf: rendered.pdf,
        report: RenderReport {
            pages: rendered.pages,
            warnings: render_warnings_for_model(&unsupported, model),
            unsupported,
        },
    })
}

fn render_pdf(
    model: &DocModel,
    extra_fonts: &[Vec<u8>],
    unsupported_features: Option<&FeatureInventory>,
    floating_shapes: &[FloatingShape],
    source_hints: SourceRenderHints<'_>,
) -> Result<PdfRender> {
    render_pdf_with_limits(
        model,
        extra_fonts,
        unsupported_features,
        floating_shapes,
        source_hints,
        &crate::limits::RenderLimits::unbounded(),
    )
}

fn render_pdf_with_limits(
    model: &DocModel,
    extra_fonts: &[Vec<u8>],
    unsupported_features: Option<&FeatureInventory>,
    floating_shapes: &[FloatingShape],
    source_hints: SourceRenderHints<'_>,
    limits: &crate::limits::RenderLimits,
) -> Result<PdfRender> {
    use parley::fontique::Blob;
    let mut font_cx = FontContext::default();
    for f in extra_fonts {
        if !f.is_empty() {
            font_cx
                .collection
                .register_fonts(Blob::from(f.clone()), None);
        }
    }
    render_pdf_with_font_context(
        model,
        font_cx,
        unsupported_features,
        floating_shapes,
        source_hints,
        false,
        limits,
    )
}

/// Table layout recurses once per nested table, so refuse a model that is too deep.
fn check_table_nesting(model: &DocModel, max_depth: usize) -> Result<()> {
    let cap = max_depth.min(crate::model::MAX_MODEL_TABLE_DEPTH);
    if crate::model::table_nesting_is_bounded_with_limit(model, cap) {
        return Ok(());
    }
    Err(crate::Error::Render(format!(
        "document model: table nesting exceeds {cap} levels"
    )))
}

fn render_pdf_with_font_context(
    model: &DocModel,
    mut font_cx: FontContext,
    unsupported_features: Option<&FeatureInventory>,
    floating_shapes: &[FloatingShape],
    source_hints: SourceRenderHints<'_>,
    fixed_fonts: bool,
    limits: &crate::limits::RenderLimits,
) -> Result<PdfRender> {
    check_table_nesting(model, limits.max_table_depth)?;
    let mut layout_cx: LayoutContext<rgb::Color> = LayoutContext::new();
    let mut font_cache: HashMap<u64, Font> = HashMap::new();
    let mut tcx = TextCx {
        font_cx: &mut font_cx,
        layout_cx: &mut layout_cx,
        font_cache: &mut font_cache,
    };
    // Page geometry from the document (Letter/A4/A3/landscape/custom margins).
    let geom = Geom::from_setup(&model.setup.page);
    let mut capture = LayoutCapture::default();
    let pagination = collect_and_paginate_pdf_flow(
        model,
        geom,
        &mut tcx,
        &mut capture,
        source_hints,
        floating_shapes,
        unsupported_features,
        limits.max_pages,
    );
    if pagination.pages.len() > limits.max_pages {
        return Err(Error::Render(format!(
            "rendered page count exceeds limit ({})",
            limits.max_pages
        )));
    }
    let final_section_setup = SectionSetup::from(&model.setup);
    let section_column_paint_hints = section_column_paint_hints_by_section(
        &model.blocks,
        source_hints.section_column_gap_pt,
        source_hints.section_column_layouts,
        source_hints.section_column_separators,
        source_hints.final_section_column_gap_pt,
        source_hints.final_section_column_layout,
        source_hints.final_section_column_separator,
    );
    let page_geometries = pagination
        .page_sections
        .iter()
        .map(|section| {
            section
                .as_ref()
                .map(|section| Geom::from_section(&section.setup))
                .unwrap_or(geom)
        })
        .collect::<Vec<_>>();
    let page_display_numbers =
        display_page_numbers(&pagination.page_sections, &final_section_setup);
    let pages = pagination.pages;
    let page_sections = pagination.page_sections;
    let section_start_page_index = pagination.final_section_start_page_index;
    let floating_shape_overlays = floating_shape_overlays_for_pages(
        floating_shapes,
        geom,
        &page_geometries,
        &pagination.block_pages,
        &pagination.block_line_pages,
    );

    // Emit.
    let mut document = PdfDoc::new();
    let page_count = pages.len();
    for (page_index, page_items) in pages.into_iter().enumerate() {
        let page_number = page_index + 1;
        let display_page_number = page_display_numbers
            .get(page_index)
            .copied()
            .unwrap_or_else(|| PageDisplayNumber::decimal(page_number));
        let fallback_page_section;
        let page_section = match page_sections.get(page_index).and_then(Option::as_ref) {
            Some(section) => section,
            None => {
                fallback_page_section = RenderPageSection {
                    setup: final_section_setup.clone(),
                    first_page_index: section_start_page_index,
                    section_index: source_hints.running_line_spacing.len().saturating_sub(1),
                };
                &fallback_page_section
            }
        };
        let page_geom = page_geometries.get(page_index).copied().unwrap_or(geom);
        let Some(settings) = PageSettings::from_wh(page_geom.page_w, page_geom.page_h) else {
            continue;
        };
        let mut page_scene = PageScene::default();
        let (header_blocks, footer_blocks) = running_header_footer_blocks_for_page(
            &page_section.setup,
            page_number,
            page_index == page_section.first_page_index,
        );
        let (header_variant, footer_variant) = running_surface_variants_for_page(
            &page_section.setup,
            page_number,
            page_index == page_section.first_page_index,
        );
        let running_spacing = source_hints
            .running_line_spacing
            .get(page_section.section_index);
        let running_tabs = source_hints
            .running_tab_stops
            .get(page_section.section_index);
        let running_table_tabs = source_hints
            .running_table_cell_tab_stops
            .get(page_section.section_index);
        let running_distances = source_hints
            .running_surface_distances
            .get(page_section.section_index)
            .copied()
            .unwrap_or_default();
        let header_spacing = running_spacing
            .map(|hints| running_surface_line_spacing(hints, header_variant, true))
            .unwrap_or_default();
        let footer_spacing = running_spacing
            .map(|hints| running_surface_line_spacing(hints, footer_variant, false))
            .unwrap_or_default();
        let header_tabs = running_tabs
            .map(|hints| running_surface_tab_stops(hints, header_variant, true))
            .unwrap_or_default();
        let footer_tabs = running_tabs
            .map(|hints| running_surface_tab_stops(hints, footer_variant, false))
            .unwrap_or_default();
        let header_table_cell_spacing = running_spacing
            .map(|hints| running_surface_table_cell_line_spacing(hints, header_variant, true))
            .unwrap_or_default();
        let footer_table_cell_spacing = running_spacing
            .map(|hints| running_surface_table_cell_line_spacing(hints, footer_variant, false))
            .unwrap_or_default();
        let header_table_cell_tabs = running_table_tabs
            .map(|hints| running_surface_table_cell_tab_stops(hints, header_variant, true))
            .unwrap_or_default();
        let footer_table_cell_tabs = running_table_tabs
            .map(|hints| running_surface_table_cell_tab_stops(hints, footer_variant, false))
            .unwrap_or_default();
        let header_items = layout_running_surface_items(
            header_blocks,
            RunningSurfaceLayoutHints {
                line_spacing: header_spacing,
                tab_stops: header_tabs,
                table_cell_line_spacing: header_table_cell_spacing,
                table_cell_tab_stops: header_table_cell_tabs,
                default_tab_stop_pt: source_hints.default_tab_stop_pt,
            },
            page_geom,
            &mut tcx,
        );
        let mut footer_items = layout_running_surface_items(
            footer_blocks,
            RunningSurfaceLayoutHints {
                line_spacing: footer_spacing,
                tab_stops: footer_tabs,
                table_cell_line_spacing: footer_table_cell_spacing,
                table_cell_tab_stops: footer_table_cell_tabs,
                default_tab_stop_pt: source_hints.default_tab_stop_pt,
            },
            page_geom,
            &mut tcx,
        );
        let explicit_footer_distance =
            normalized_running_surface_distance(running_distances.footer_pt);
        if page_section.setup.page_numbers && explicit_footer_distance.is_some() {
            if let Some(line) = layout_page_number_line(display_page_number, page_geom, &mut tcx) {
                footer_items.push(RunningSurfaceItem::Line(line));
            }
        }
        let header_bounds = running_header_vertical_bounds(page_geom, running_distances.header_pt);
        let footer_bounds = running_footer_vertical_bounds(
            page_geom,
            explicit_footer_distance,
            running_surface_items_extent(&footer_items, page_geom),
        );
        for overlay in floating_shape_overlays
            .iter()
            .filter(|overlay| overlay.page_index == page_index && overlay.behind_doc)
        {
            draw_floating_shape_overlay(&mut page_scene, overlay, &mut tcx)?;
        }
        // Running surfaces are bounded to their margin bands so text and images
        // cannot bleed into body content or beyond the physical page.
        draw_running_surface_items(
            &mut page_scene,
            header_items,
            RunningSurfacePaintPlacement {
                vertical_bounds: header_bounds,
                geom: page_geom,
                page_number: display_page_number,
            },
            &mut tcx,
        )?;
        let fy = draw_running_surface_items(
            &mut page_scene,
            footer_items,
            RunningSurfacePaintPlacement {
                vertical_bounds: footer_bounds,
                geom: page_geom,
                page_number: display_page_number,
            },
            &mut tcx,
        )?;
        if page_section.setup.page_numbers && explicit_footer_distance.is_none() {
            if let Some(line) = layout_page_number_line(display_page_number, page_geom, &mut tcx) {
                if fy + line.height <= page_geom.page_h {
                    let baseline = fy + line.baseline;
                    let x0 = page_geom.left + line.x_indent;
                    project_page_scene_line_paint(&mut page_scene, &line, x0, fy, baseline)?;
                    for run in line.runs {
                        project_page_scene_glyph_run(&mut page_scene, run, x0, baseline)?;
                    }
                }
            }
        }
        let column_paint_hints = section_column_paint_hints
            .get(page_section.section_index)
            .copied()
            .or_else(|| section_column_paint_hints.last().copied())
            .unwrap_or_default();
        draw_section_column_separators(
            &mut page_scene,
            page_geom,
            &page_section.setup,
            column_paint_hints,
        )?;
        let mut previous_row_borders: Option<RenderedRowBorders> = None;
        for placed in page_items {
            let top = placed.top;
            let column_x = placed.x;
            match placed.item {
                FlowItem::BlockStart { .. }
                | FlowItem::TopBottomBand { .. }
                | FlowItem::PaginationBoundary
                | FlowItem::Gap(_)
                | FlowItem::PageBreak
                | FlowItem::ColumnBreak
                | FlowItem::SectionColumnGap(_)
                | FlowItem::SectionColumnLayout(_)
                | FlowItem::SectionColumnRtl
                | FlowItem::SectionBreak(_)
                | FlowItem::Table { .. } => {}
                FlowItem::Picture { image, layout } => {
                    // Center the rotated visual bounds within the active body column.
                    let bounds_x = page_geom.left
                        + column_x
                        + ((placed.width - layout.bounds_w) * 0.5).max(0.0);
                    project_page_scene_image(&mut page_scene, image, layout, bounds_x, top)?;
                }
                FlowItem::Chart { chart, w, h } => {
                    let x = page_geom.left + column_x + ((placed.width - w) * 0.5).max(0.0);
                    draw_authored_chart(
                        &mut page_scene,
                        &chart,
                        ChartRect { x, y: top, w, h },
                        &mut tcx,
                    )?;
                }
                FlowItem::Line(line) => {
                    let baseline = top + line.baseline;
                    let x0 = page_geom.left + column_x + line.x_indent;
                    let lh = line.height;
                    let clip_content = if line.clip_to_height {
                        push_page_scene_clip(&mut page_scene, 0.0, top, lh, page_geom.page_w)?
                    } else {
                        false
                    };
                    project_page_scene_line_paint(&mut page_scene, &line, x0, top, baseline)?;
                    for run in line.runs {
                        if let Some(url) = run.link.clone() {
                            let l = x0 + run.x;
                            page_scene.push_link_ltrb(
                                [l, top, l + run.width(), top + lh],
                                url,
                                LinkClip::Unbounded,
                            )?;
                        }
                        project_page_scene_run_with_page_context(
                            &mut page_scene,
                            run,
                            x0,
                            baseline,
                            display_page_number,
                            &mut tcx,
                        )?;
                    }
                    if clip_content {
                        pop_page_scene_clip(&mut page_scene)?;
                    }
                }
                FlowItem::Row(row) => {
                    previous_row_borders = draw_row_layout(
                        &mut page_scene,
                        row,
                        RowPaintPlacement {
                            x_offset: page_geom.left + column_x,
                            top,
                            page_number: display_page_number,
                            link_clip: LinkClip::Unbounded,
                        },
                        &mut tcx,
                        previous_row_borders.as_ref(),
                    )?;
                }
            }
        }
        for overlay in floating_shape_overlays
            .iter()
            .filter(|overlay| overlay.page_index == page_index && !overlay.behind_doc)
        {
            draw_floating_shape_overlay(&mut page_scene, overlay, &mut tcx)?;
        }
        page_scene.ensure_balanced()?;
        if fixed_fonts {
            pdf::validate_fixed_glyphs(&page_scene)?;
        }
        let mut page = document.start_page_with(settings);
        let mut surface = page.surface();
        pdf::replay_complete_page_scene(&mut surface, &page_scene)?;
        surface.finish();
        pdf::replay_annotations(&mut page, &page_scene);
        page.finish();
    }
    let pdf = document
        .finish()
        .map_err(|e| Error::Render(e.to_string()))?;
    if pdf.len() > limits.max_pdf_bytes {
        return Err(Error::Render(format!(
            "PDF output ({} bytes) exceeds limit ({} bytes)",
            pdf.len(),
            limits.max_pdf_bytes
        )));
    }
    Ok(PdfRender {
        pdf,
        pages: page_count,
    })
}

#[cfg(test)]
mod tests;
