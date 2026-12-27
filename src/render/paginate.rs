//! Bounded flow placement across section pages and columns.

use super::paragraph_flow::{
    layout_paragraph, shape_paragraph_fragment, BodyFlowEntry, FragmentTrack,
    ParagraphFragmentCursor, TableFlowRequest,
};
use super::*;

const MAX_LIVE_PARAGRAPH_FRAGMENTS: usize = 64;

/// Place an item at the current `y` on the last page, then advance `y`.
fn place_item(pages: &mut Pages, cursor: &mut FlowCursor, item: FlowItem, h: f32) {
    if let Some(p) = pages.last_mut() {
        p.push(PlacedItem {
            x: cursor.columns.x(cursor.column_index),
            width: cursor.columns.width(cursor.column_index),
            top: cursor.y,
            item,
        });
    }
    cursor.y += h;
    cursor.column_nonempty = true;
}

/// Whether `h` fits in the column below `y`. There is no tolerance: content exactly as
/// tall as the page can still round to one step too tall, and then does not fit.
///
/// Decide with this, never with `h <= bottom - top`: the two round differently, and
/// a caller that trusts one and waits for the other can add pages forever.
fn fits_below(y: f32, h: f32, geom: Geom) -> bool {
    y + h <= geom.bottom()
}

/// One item of a group that must share a column.
#[derive(Clone, Copy, Debug, PartialEq)]
struct PlacedStep {
    /// How far the item moves the cursor.
    advance: f32,
    /// The room the item needs, which a line can have less of than its advance.
    fit: f32,
}

impl PlacedStep {
    fn gap(height: f32) -> Self {
        Self {
            advance: height,
            fit: 0.0,
        }
    }

    fn solid(height: f32) -> Self {
        Self {
            advance: height,
            fit: height,
        }
    }
}

/// Whether a group fits in the column below `y`. It moves down one item at a time and
/// asks [`fits_below`] for each, exactly as placement does, so that a group admitted here
/// can never break. A sum of the heights rounds differently and could.
fn group_fits_below(mut y: f32, steps: impl IntoIterator<Item = PlacedStep>, geom: Geom) -> bool {
    steps.into_iter().all(|step| {
        let fits = fits_below(y, step.fit, geom);
        y += step.advance;
        fits
    })
}

/// Break to a fresh page if `h` won't fit the remaining space on a non-empty page.
fn ensure(pages: &mut Pages, cursor: &mut FlowCursor, h: f32, geom: Geom) {
    if cursor.y + h > geom.bottom() && cursor.column_nonempty {
        cursor.advance(pages, geom);
    }
}

fn ensure_outside_top_bottom_bands(
    pages: &mut Pages,
    cursor: &mut FlowCursor,
    h: f32,
    geom: Geom,
    bands: &[ActiveTopBottomBand],
    ignored_owner: Option<usize>,
) {
    loop {
        ensure(pages, cursor, h, geom);
        let page_index = pages.len().saturating_sub(1);
        let adjusted_y = top_bottom_adjusted_y(cursor.y, h, page_index, bands, ignored_owner);
        if adjusted_y <= cursor.y {
            break;
        }
        cursor.y = adjusted_y;
    }
}

pub(super) fn top_bottom_adjusted_y(
    mut y: f32,
    h: f32,
    page_index: usize,
    bands: &[ActiveTopBottomBand],
    ignored_owner: Option<usize>,
) -> f32 {
    loop {
        let next_bottom = bands
            .iter()
            .filter(|band| {
                band.page_index == page_index
                    && match ignored_owner {
                        Some(owner) => band.owner_block != Some(owner),
                        None => true,
                    }
                    && y < band.bottom
                    && y + h > band.top
            })
            .map(|band| band.bottom)
            .max_by(f32::total_cmp);
        let Some(next_bottom) = next_bottom else {
            return y;
        };
        if next_bottom <= y {
            return y;
        }
        y = next_bottom;
    }
}

fn activate_reached_top_bottom_bands(
    pending: &mut Vec<PendingTopBottomBand>,
    active: &mut Vec<ActiveTopBottomBand>,
    deferred: &mut Vec<ActiveTopBottomBand>,
    defer_activation: bool,
    current_block: Option<usize>,
    line_range: Option<LineCharRange>,
    page_index: usize,
) {
    let Some(range) = line_range else {
        return;
    };
    let mut index = 0;
    while index < pending.len() {
        let band = pending[index];
        let reached = band.owner_block == current_block && range.contains(band.anchor_offset);
        if reached {
            pending.remove(index);
            if active.len() + deferred.len() < MAX_FLOATING_SHAPE_OVERLAYS {
                let reached_band = ActiveTopBottomBand {
                    owner_block: band.owner_block,
                    page_index,
                    top: band.top,
                    bottom: band.bottom,
                };
                if defer_activation {
                    deferred.push(reached_band);
                } else {
                    active.push(reached_band);
                }
            }
        } else {
            index += 1;
        }
    }
}

/// Re-place the header rows (clones) at the top of the current column.
fn repeat_headers(pages: &mut Pages, cursor: &mut FlowCursor, headers: &[RowLayout]) {
    for h in headers {
        let hr = h.clone();
        let hh = hr.height;
        place_item(pages, cursor, FlowItem::Row(hr), hh);
    }
}

/// Height of the shortest fragment that ends at a legal break in every cell.
pub(super) fn first_row_fragment_height(row: &RowLayout) -> f32 {
    row_fragment_height(row, 0.0)
}

/// [`first_row_fragment_height`] for a fragment that holds at least `least` points of
/// lines from every cell that has as many.
pub(super) fn row_fragment_height(row: &RowLayout, least: f32) -> f32 {
    row.cells
        .iter()
        .map(|cell| {
            let mut extent = 0.0_f32;
            let cut = (1..=cell.lines.len())
                .find(|cut| {
                    extent += cell.lines[cut - 1].cell_extent();
                    *cut == cell.lines.len()
                        || (extent >= least && legal_cell_split(&cell.lines, *cut))
                })
                .unwrap_or(0);
            cell.insets.top
                + extent
                + if cut == cell.lines.len() {
                    cell.insets.bottom
                } else {
                    0.0
                }
        })
        .fold(0.0_f32, f32::max)
        .max(14.0)
        .min(row.height)
}

/// How many rows from the start are each kept with the next one.
pub(super) fn kept_row_count(rows: &[RowLayout]) -> usize {
    rows.iter().take_while(|row| row.keep_next).count()
}

/// The least height a row needs before a page may break inside or after it.
pub(super) fn row_start_height(row: &RowLayout) -> f32 {
    if row.cant_split {
        row.height
    } else {
        first_row_fragment_height(row)
    }
}

enum TableRowFragmentStep {
    MoveToFreshTrack,
    Place {
        row: RowLayout,
        has_continuation: bool,
    },
}

struct TableRowFragmentCursor {
    remaining: Option<RowLayout>,
}

impl TableRowFragmentCursor {
    fn new(row: RowLayout) -> Self {
        Self {
            remaining: Some(row),
        }
    }

    fn next_fragment(
        &mut self,
        y: f32,
        geom: Geom,
        on_fresh_track: bool,
    ) -> Option<TableRowFragmentStep> {
        let row = self.remaining.as_ref()?;
        if fits_below(y, row.height, geom) {
            return Some(TableRowFragmentStep::Place {
                row: self.remaining.take()?,
                has_continuation: false,
            });
        }
        let start_height = first_row_fragment_height(row);
        let start_fits = fits_below(y, start_height, geom);
        if !on_fresh_track && (row.cant_split || !start_fits) {
            return Some(TableRowFragmentStep::MoveToFreshTrack);
        }
        let mut available_height = geom.bottom() - y;
        if start_fits {
            // The subtraction can round to one step less than the start that fits.
            available_height = available_height.max(start_height);
        }
        let row = self.remaining.take()?;
        let (fragment, continuation) = split_row(row, available_height);
        let has_continuation = continuation.is_some();
        self.remaining = continuation;
        Some(TableRowFragmentStep::Place {
            row: fragment,
            has_continuation,
        })
    }
}

/// Place one row, breaking pages as needed. A splittable row uses the remaining
/// column when it can hold a complete line. An authored `cantSplit` row that fits
/// a fresh column moves there whole; an over-tall row still splits at line
/// boundaries. `is_header` rows are never themselves preceded by a header repeat.
fn place_row(
    pages: &mut Pages,
    cursor: &mut FlowCursor,
    row: RowLayout,
    headers: &[RowLayout],
    is_header: bool,
    geom: Geom,
) -> usize {
    let mut on_fresh = !cursor.column_nonempty;
    let mut first_page = None;
    let mut fragment_cursor = TableRowFragmentCursor::new(row);
    loop {
        let Some(step) = fragment_cursor.next_fragment(cursor.y, geom, on_fresh) else {
            return first_page.unwrap_or_else(|| pages.len().saturating_sub(1));
        };
        match step {
            TableRowFragmentStep::MoveToFreshTrack => {
                // Keep authored `cantSplit` rows together when they fit a fresh
                // column; also avoid forcing a partial line into a tiny remainder.
                cursor.advance(pages, geom);
                if !is_header {
                    repeat_headers(pages, cursor, headers);
                }
                on_fresh = true;
            }
            TableRowFragmentStep::Place {
                row,
                has_continuation,
            } => {
                let height = row.height;
                place_item(pages, cursor, FlowItem::Row(row), height);
                let page = pages.len().saturating_sub(1);
                let table_first_page = *first_page.get_or_insert(page);
                if !has_continuation {
                    return table_first_page;
                }
                cursor.advance(pages, geom);
                if !is_header {
                    repeat_headers(pages, cursor, headers);
                }
                on_fresh = true;
            }
        }
    }
}

struct TableContinuationCursor {
    rows: std::vec::IntoIter<RowLayout>,
    next_row: usize,
    repeated_headers: Vec<RowLayout>,
    header_rows: usize,
    /// End of the kept-row group already considered, so that an oversized group
    /// is not reconsidered at each of its rows.
    kept_until: usize,
    /// The kept last row starts or continues a run that no page can hold.
    run_is_split: bool,
    first_page: Option<usize>,
}

impl TableContinuationCursor {
    fn new(rows: Vec<RowLayout>, header_rows: usize, geom: Geom) -> Self {
        let header_rows = header_rows.min(rows.len());
        let mut repeated_headers = rows.iter().take(header_rows).cloned().collect::<Vec<_>>();
        // A repeated header that fills the body would force zero-height fragments forever.
        let page_height = geom.bottom() - geom.top();
        if repeated_headers.iter().map(|row| row.height).sum::<f32>() >= page_height {
            repeated_headers.clear();
        }
        Self {
            rows: rows.into_iter(),
            next_row: 0,
            repeated_headers,
            header_rows,
            kept_until: 0,
            run_is_split: false,
            first_page: None,
        }
    }

    /// Move a group of kept rows that is about to start to a fresh track when it
    /// fits there but not in the remaining space. `following` gives what a kept
    /// last row holds below a table that ends at the position it is passed, and
    /// whether that is the whole run.
    ///
    /// A group too tall for a fresh track is cut to the kept rows alone, then to
    /// the table's headers and the start of its first body row. When not even
    /// those fit, the group breaks where it falls, so this never leaves an empty
    /// track behind.
    fn keep_next_group_together(
        &mut self,
        pages: &mut Pages,
        cursor: &mut FlowCursor,
        geom: Geom,
        following: impl Fn(f32) -> Option<(Vec<PlacedStep>, bool)>,
    ) {
        if self.next_row < self.kept_until {
            return;
        }
        let rows = self.rows.as_slice();
        let kept = kept_row_count(rows);
        if kept == 0 {
            return;
        }
        self.kept_until = self.next_row + kept;
        let repeated_headers = if self.next_row < self.header_rows {
            &[]
        } else {
            self.repeated_headers.as_slice()
        };
        let next_start = |count: usize| {
            rows.get(count)
                .map(|row| vec![PlacedStep::solid(row_start_height(row))])
        };
        let fits_from = |top: f32, headers: &[RowLayout], (count, below): &(usize, Vec<_>)| {
            let rows = headers.iter().chain(&rows[..*count]);
            let steps = rows.map(|row| PlacedStep::solid(row.height));
            group_fits_below(top, steps.chain(below.iter().copied()), geom)
        };
        let whole = next_start(kept).or_else(|| {
            let rows_end = repeated_headers
                .iter()
                .chain(rows)
                .fold(geom.top(), |y, row| y + row.height);
            let held = following(rows_end);
            self.run_is_split = !held.as_ref().is_some_and(|(_, whole_run)| *whole_run);
            held.map(|(steps, _)| steps)
        });
        if !cursor.column_nonempty {
            return;
        }
        let kept_headers = kept.min(self.header_rows.saturating_sub(self.next_row));
        let starts_table = self.next_row == 0;
        let group = [
            Some((kept, whole)),
            starts_table.then(|| (kept_headers, next_start(kept_headers))),
        ]
        .into_iter()
        .flatten()
        .map(|(count, below)| (count, below.unwrap_or_default()))
        .find(|group| fits_from(geom.top(), repeated_headers, group));
        if group.is_some_and(|group| !fits_from(cursor.y, &[], &group)) {
            cursor.advance(pages, geom);
            repeat_headers(pages, cursor, repeated_headers);
        }
    }

    /// Leave the rows at the start of the table where they are. A kept paragraph
    /// above the table has already chosen the track for them.
    fn start_is_placed(&mut self) {
        self.kept_until = kept_row_count(self.rows.as_slice());
    }

    fn place_next(&mut self, pages: &mut Pages, cursor: &mut FlowCursor, geom: Geom) -> bool {
        let Some(row) = self.rows.next() else {
            return false;
        };
        let index = self.next_row;
        self.next_row += 1;
        let page = place_row(
            pages,
            cursor,
            row,
            &self.repeated_headers,
            index < self.header_rows,
            geom,
        );
        self.first_page.get_or_insert(page);
        true
    }

    fn first_page(&self) -> Option<usize> {
        self.first_page
    }
}

/// Paginate a table: place every row, repeating the header rows after each break,
/// until more than `max_pages` pages exist. `following` measures what a kept last row
/// holds below the table. Returns the first page, and whether a group that ends with
/// the last row began here and starts a run that no page can hold.
fn place_table(
    pages: &mut Pages,
    cursor: &mut FlowCursor,
    mut table: TableContinuationCursor,
    geom: Geom,
    max_pages: usize,
    following: impl Fn(f32) -> Option<(Vec<PlacedStep>, bool)>,
) -> (Option<usize>, bool) {
    while pages.len() <= max_pages {
        table.keep_next_group_together(pages, cursor, geom, &following);
        if !table.place_next(pages, cursor, geom) {
            break;
        }
    }
    (table.first_page(), table.run_is_split)
}

#[derive(Default)]
struct BlockProjectionState {
    block_pages: HashMap<usize, usize>,
    block_line_pages: HashMap<usize, Vec<BlockLinePage>>,
    block_line_widths: HashMap<usize, Vec<f32>>,
    pending_block: Option<usize>,
}

impl BlockProjectionState {
    fn mark_pending(&mut self, block_index: usize) {
        self.pending_block = Some(block_index);
    }

    fn record_pending_page(&mut self, page_index: usize) {
        if let Some(block_index) = self.pending_block.take() {
            self.block_pages.entry(block_index).or_insert(page_index);
        }
    }

    fn record_line(
        &mut self,
        current_block: Option<usize>,
        line: &LineLayout,
        page_index: usize,
        width: f32,
    ) {
        let Some(block_index) = current_block else {
            return;
        };
        if let Some(range) = line.char_range {
            self.block_line_pages
                .entry(block_index)
                .or_default()
                .push(BlockLinePage { page_index, range });
        }
        if width.is_finite() && width > 0.0 {
            self.block_line_widths
                .entry(block_index)
                .or_default()
                .push(width);
        }
    }
}

#[derive(Default)]
struct BlockPlacementCursor {
    current_block: Option<usize>,
    current_block_start: Option<usize>,
    current_line_index: usize,
    widow_break_before: Option<usize>,
    next_in_keep_chain: Option<usize>,
    /// The kept paragraph above has already chosen the track for this block.
    held_above: bool,
    /// The block after a kept paragraph whose group could not be kept together.
    next_in_loose_chain: Option<usize>,
    /// The block after a kept paragraph or a kept last row.
    next_in_run: Option<usize>,
    /// The current run of kept blocks holds a table and is too tall for a page. The
    /// largest part that fits has started; from there on each table is kept only with
    /// the paragraphs right above it, so that the run fills its pages.
    run_is_split: bool,
}

impl BlockPlacementCursor {
    fn begin(&mut self, block_index: usize, item_index: usize) {
        self.current_block = Some(block_index);
        self.current_block_start = Some(item_index);
        self.current_line_index = 0;
        self.widow_break_before = None;
    }

    fn reset(&mut self) {
        *self = Self::default();
    }

    fn advance_line(&mut self) {
        self.current_line_index = self.current_line_index.saturating_add(1);
    }

    fn schedule_widow_break(&mut self, lines_after_current: usize) {
        self.widow_break_before = Some(self.current_line_index + lines_after_current);
    }

    fn take_due_widow_break(&mut self) -> bool {
        if self.widow_break_before == Some(self.current_line_index) {
            self.widow_break_before = None;
            true
        } else {
            false
        }
    }
}

#[derive(Default)]
struct BlockExclusionState {
    pending_top_bottom_bands: Vec<PendingTopBottomBand>,
    active_top_bottom_bands: Vec<ActiveTopBottomBand>,
    deferred_top_bottom_bands: Vec<ActiveTopBottomBand>,
    previous_keep_next: bool,
    defer_current_top_bottom_bands: bool,
}

impl BlockExclusionState {
    fn begin_block(&mut self, pagination: PaginationHint) {
        let protected_by_previous_keep = self.previous_keep_next;
        if !protected_by_previous_keep {
            self.active_top_bottom_bands
                .append(&mut self.deferred_top_bottom_bands);
        }
        self.previous_keep_next = pagination.keep_next;
        self.defer_current_top_bottom_bands = protected_by_previous_keep
            || pagination.keep_next
            || pagination.keep_lines
            || pagination.widow_control;
        self.pending_top_bottom_bands.clear();
    }

    fn reset_boundary(&mut self) {
        self.pending_top_bottom_bands.clear();
        self.active_top_bottom_bands.clear();
        self.deferred_top_bottom_bands.clear();
        self.previous_keep_next = false;
        self.defer_current_top_bottom_bands = false;
    }

    fn active_bands(&self) -> &[ActiveTopBottomBand] {
        &self.active_top_bottom_bands
    }

    fn permits_paragraph_fragment_substitution(&self) -> bool {
        self.pending_top_bottom_bands.is_empty()
            && self.active_top_bottom_bands.is_empty()
            && self.deferred_top_bottom_bands.is_empty()
            && !self.previous_keep_next
            && !self.defer_current_top_bottom_bands
    }

    fn push_pending(
        &mut self,
        current_block: Option<usize>,
        anchor_offset: usize,
        top: f32,
        bottom: f32,
        geom: Geom,
    ) {
        if top < bottom && self.pending_top_bottom_bands.len() < MAX_FLOATING_SHAPE_OVERLAYS {
            self.pending_top_bottom_bands.push(PendingTopBottomBand {
                owner_block: current_block,
                anchor_offset,
                top: top.max(geom.top()),
                bottom: bottom.min(geom.bottom()),
            });
        }
    }

    fn activate_reached(
        &mut self,
        current_block: Option<usize>,
        line_range: Option<LineCharRange>,
        page_index: usize,
    ) {
        activate_reached_top_bottom_bands(
            &mut self.pending_top_bottom_bands,
            &mut self.active_top_bottom_bands,
            &mut self.deferred_top_bottom_bands,
            self.defer_current_top_bottom_bands,
            current_block,
            line_range,
            page_index,
        );
    }
}

fn section_columns_by_item(items: &[FlowItem], final_columns: Option<u16>) -> Vec<Option<u16>> {
    let mut columns = vec![final_columns; items.len()];
    let mut section_start = 0usize;
    for (index, item) in items.iter().enumerate() {
        if let FlowItem::SectionBreak(setup) = item {
            columns[section_start..=index].fill(setup.columns);
            section_start = index + 1;
        }
    }
    columns
}

pub(super) fn section_column_gaps_by_item(
    items: &[FlowItem],
    final_column_gap_pt: Option<f32>,
) -> Vec<Option<f32>> {
    let mut gaps = vec![final_column_gap_pt; items.len()];
    let mut section_start = 0usize;
    let mut ending_gap = None;
    for (index, item) in items.iter().enumerate() {
        match item {
            FlowItem::SectionColumnGap(gap_pt) => ending_gap = Some(*gap_pt),
            FlowItem::SectionBreak(_) => {
                gaps[section_start..=index].fill(ending_gap);
                section_start = index + 1;
                ending_gap = None;
            }
            _ => {}
        }
    }
    gaps
}

pub(super) fn section_column_layouts_by_item(
    items: &[FlowItem],
    final_layout: Option<&SectionColumnLayoutHints>,
) -> Vec<Option<Rc<SectionColumnLayoutHints>>> {
    let mut layouts = vec![final_layout.cloned().map(Rc::new); items.len()];
    let mut section_start = 0usize;
    let mut ending_layout = None;
    for (index, item) in items.iter().enumerate() {
        match item {
            FlowItem::SectionColumnLayout(layout) => ending_layout = Some(Rc::clone(layout)),
            FlowItem::SectionBreak(_) => {
                layouts[section_start..=index].fill(ending_layout.clone());
                section_start = index + 1;
                ending_layout = None;
            }
            _ => {}
        }
    }
    layouts
}

pub(super) fn section_column_rtl_by_item(items: &[FlowItem], final_rtl: bool) -> Vec<bool> {
    let mut directions = vec![final_rtl; items.len()];
    let mut section_start = 0usize;
    let mut ending_rtl = false;
    for (index, item) in items.iter().enumerate() {
        match item {
            FlowItem::SectionColumnRtl => ending_rtl = true,
            FlowItem::SectionBreak(_) => {
                directions[section_start..=index].fill(ending_rtl);
                section_start = index + 1;
                ending_rtl = false;
            }
            _ => {}
        }
    }
    directions
}

fn same_section_column_layout(
    left: &Option<Rc<SectionColumnLayoutHints>>,
    right: &Option<Rc<SectionColumnLayoutHints>>,
) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => Rc::ptr_eq(left, right),
        (None, None) => true,
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq)]
struct BlockPaginationMetrics {
    pagination: PaginationHint,
    next_start: Option<usize>,
    line_heights: Vec<f32>,
    line_fit_heights: Vec<f32>,
    first_line_extent: f32,
    last_line_extent: f32,
    total_height: f32,
    /// The space above the first line and below the last line or the table.
    gap_above: f32,
    gap_below: f32,
    is_paragraph: bool,
    table: Option<TableKeepMetrics>,
}

impl BlockPaginationMetrics {
    /// The first `lines` lines of a paragraph as placement adds them.
    fn line_steps(&self, lines: usize) -> impl Iterator<Item = PlacedStep> + Clone + '_ {
        let lines = self
            .line_heights
            .iter()
            .zip(&self.line_fit_heights)
            .take(lines);
        std::iter::once(PlacedStep::gap(self.gap_above))
            .chain(lines.map(|(&advance, &fit)| PlacedStep { advance, fit }))
    }
}

/// What a table needs directly below a paragraph that is kept with it.
#[derive(Clone, Debug, PartialEq)]
struct TableKeepMetrics {
    /// Heights of the leading kept rows.
    kept_rows: Vec<f32>,
    /// How many of them are headers, and the start of the row below those.
    kept_headers: usize,
    start_below_headers: Option<f32>,
    /// The start of the first row that is not kept. Without one the group continues
    /// into the next block.
    start_below_kept: Option<f32>,
}

impl TableKeepMetrics {
    fn new(rows: &[RowLayout], header_rows: usize) -> Option<Self> {
        if rows.is_empty() {
            return None;
        }
        let kept = kept_row_count(rows);
        let kept_headers = kept.min(header_rows);
        Some(Self {
            kept_rows: rows[..kept].iter().map(|row| row.height).collect(),
            kept_headers,
            start_below_headers: rows.get(kept_headers).map(row_start_height),
            start_below_kept: rows.get(kept).map(row_start_height),
        })
    }

    /// The first `kept` kept rows and the start of the row below them.
    fn steps(
        &self,
        kept: usize,
        start: Option<f32>,
    ) -> impl Iterator<Item = PlacedStep> + Clone + '_ {
        let rows = self.kept_rows[..kept].iter().copied().chain(start);
        rows.map(PlacedStep::solid)
    }
}

struct BlockPaginationMetricAccumulator {
    line_heights: Vec<f32>,
    line_fit_heights: Vec<f32>,
    extent: f32,
    first_line_extent: Option<f32>,
    last_line_extent: f32,
    gap_above: f32,
    gap_below: f32,
    is_paragraph: bool,
    table: Option<TableKeepMetrics>,
}

impl Default for BlockPaginationMetricAccumulator {
    fn default() -> Self {
        Self {
            line_heights: Vec::new(),
            line_fit_heights: Vec::new(),
            extent: 0.0,
            first_line_extent: None,
            last_line_extent: 0.0,
            gap_above: 0.0,
            gap_below: 0.0,
            is_paragraph: true,
            table: None,
        }
    }
}

impl BlockPaginationMetricAccumulator {
    fn observe(&mut self, item: &FlowItem) {
        match item {
            FlowItem::Gap(height) => {
                let height = height.max(0.0);
                self.extent += height;
                if self.line_heights.is_empty() && self.table.is_none() {
                    self.gap_above += height;
                } else {
                    self.gap_below += height;
                }
            }
            FlowItem::Line(line) => {
                let height = line.height.max(0.0);
                let fit_extent = self.extent + line.fit_height();
                self.first_line_extent.get_or_insert(fit_extent);
                self.last_line_extent = fit_extent;
                self.extent += height;
                self.line_heights.push(height);
                self.line_fit_heights.push(line.fit_height());
            }
            FlowItem::BlockStart { .. } => self.is_paragraph = false,
            FlowItem::TopBottomBand { .. } => {}
            FlowItem::Table { rows, header_rows } => {
                self.is_paragraph = false;
                self.table = TableKeepMetrics::new(rows, *header_rows);
                self.extent += rows.iter().map(|row| row.height).sum::<f32>();
            }
            FlowItem::PaginationBoundary
            | FlowItem::Row(_)
            | FlowItem::PageBreak
            | FlowItem::ColumnBreak
            | FlowItem::SectionColumnGap(_)
            | FlowItem::SectionColumnLayout(_)
            | FlowItem::SectionColumnRtl
            | FlowItem::SectionBreak(_)
            | FlowItem::Picture { .. }
            | FlowItem::Chart { .. } => self.is_paragraph = false,
        }
    }

    fn finish(
        self,
        pagination: PaginationHint,
        next_start: Option<usize>,
    ) -> BlockPaginationMetrics {
        BlockPaginationMetrics {
            pagination,
            next_start,
            first_line_extent: self.first_line_extent.unwrap_or(0.0),
            last_line_extent: self.last_line_extent,
            total_height: self.extent,
            gap_above: self.gap_above,
            gap_below: self.gap_below,
            is_paragraph: self.is_paragraph && !self.line_heights.is_empty(),
            line_heights: self.line_heights,
            line_fit_heights: self.line_fit_heights,
            table: self.table,
        }
    }
}

struct PendingBlockPaginationMetrics {
    start: usize,
    pagination: PaginationHint,
    metric: BlockPaginationMetricAccumulator,
}

#[derive(Default)]
struct StreamingBlockPaginationMetrics {
    active: Option<PendingBlockPaginationMetrics>,
    completed: Vec<(usize, BlockPaginationMetrics)>,
    item_count: usize,
}

impl StreamingBlockPaginationMetrics {
    fn observe(&mut self, item: &FlowItem) {
        let index = self.item_count;
        self.item_count = self.item_count.saturating_add(1);
        match item {
            FlowItem::BlockStart { pagination, .. } => {
                self.finish_active(Some(index));
                self.active = Some(PendingBlockPaginationMetrics {
                    start: index,
                    pagination: *pagination,
                    metric: BlockPaginationMetricAccumulator::default(),
                });
            }
            FlowItem::PaginationBoundary => self.finish_active(None),
            _ => {
                if let Some(active) = self.active.as_mut() {
                    active.metric.observe(item);
                }
            }
        }
    }

    fn finish(mut self) -> Vec<Option<BlockPaginationMetrics>> {
        self.finish_active(None);
        let mut metrics = vec![None; self.item_count];
        for (start, metric) in self.completed {
            metrics[start] = Some(metric);
        }
        metrics
    }

    fn finish_active(&mut self, next_start: Option<usize>) {
        let Some(active) = self.active.take() else {
            return;
        };
        self.completed.push((
            active.start,
            active.metric.finish(active.pagination, next_start),
        ));
    }
}

// Retained beside eager fallback spans until fragment eligibility is selected.
struct RetainedParagraphFlow<'a> {
    request: ParagraphFlowRequest<'a>,
    item_range: std::ops::Range<usize>,
}

struct RetainedTableFlow<'a> {
    request: TableFlowRequest<'a>,
    item_index: usize,
}

fn same_f32(left: f32, right: f32) -> bool {
    left.to_bits() == right.to_bits()
}

fn table_flow_items_equivalent(left: &FlowItem, right: &FlowItem) -> bool {
    let (
        FlowItem::Table {
            rows: left_rows,
            header_rows: left_headers,
        },
        FlowItem::Table {
            rows: right_rows,
            header_rows: right_headers,
        },
    ) = (left, right)
    else {
        return false;
    };
    left_headers == right_headers
        && left_rows.len() == right_rows.len()
        && left_rows
            .iter()
            .zip(right_rows)
            .all(|(left, right)| row_layouts_equivalent(left, right))
}

fn row_layouts_equivalent(left: &RowLayout, right: &RowLayout) -> bool {
    same_f32(left.height, right.height)
        && left.cant_split == right.cant_split
        && left.keep_next == right.keep_next
        && left.border == right.border
        && left.table_id == right.table_id
        && left.cells.len() == right.cells.len()
        && left
            .cells
            .iter()
            .zip(&right.cells)
            .all(|(left, right)| cell_boxes_equivalent(left, right))
}

fn cell_boxes_equivalent(left: &CellBox, right: &CellBox) -> bool {
    same_f32(left.x, right.x)
        && same_f32(left.right, right.right)
        && same_f32(left.width, right.width)
        && left.insets == right.insets
        && left.shading == right.shading
        && left.valign == right.valign
        && left.border_edges == right.border_edges
        && left.lines.len() == right.lines.len()
        && left
            .lines
            .iter()
            .zip(&right.lines)
            .all(|(left, right)| line_layouts_equivalent(left, right))
}

fn line_layouts_equivalent(left: &LineLayout, right: &LineLayout) -> bool {
    same_f32(left.height, right.height)
        && left.fit_height.map(f32::to_bits) == right.fit_height.map(f32::to_bits)
        && same_f32(left.baseline, right.baseline)
        && left.clip_to_height == right.clip_to_height
        && same_f32(left.x_indent, right.x_indent)
        && left.char_range == right.char_range
        && left.background == right.background
        && left.cell_spacing == right.cell_spacing
        && left.cell_paragraph == right.cell_paragraph
        && left.cell_cant_split_group == right.cell_cant_split_group
        && cell_visuals_equivalent(left.cell_visual.as_ref(), right.cell_visual.as_ref())
        && left.leaders.len() == right.leaders.len()
        && left
            .leaders
            .iter()
            .zip(&right.leaders)
            .all(|(left, right)| {
                same_f32(left.start, right.start)
                    && same_f32(left.end, right.end)
                    && left.style == right.style
                    && left.color == right.color
            })
        && left.runs.len() == right.runs.len()
        && left
            .runs
            .iter()
            .zip(&right.runs)
            .all(|(left, right)| run_draws_equivalent(left, right))
}

fn cell_visuals_equivalent(left: Option<&CellVisual>, right: Option<&CellVisual>) -> bool {
    match (left, right) {
        (None, None) => true,
        (
            Some(CellVisual::Picture {
                image: left_image,
                layout: left_layout,
            }),
            Some(CellVisual::Picture {
                image: right_image,
                layout: right_layout,
            }),
        ) => left_image.scene == right_image.scene && left_layout == right_layout,
        (
            Some(CellVisual::Chart {
                chart: left_chart,
                width: left_width,
                height: left_height,
                layout: left_layout,
            }),
            Some(CellVisual::Chart {
                chart: right_chart,
                width: right_width,
                height: right_height,
                layout: right_layout,
            }),
        ) => {
            left_chart == right_chart
                && same_f32(*left_width, *right_width)
                && same_f32(*left_height, *right_height)
                && left_layout == right_layout
        }
        (Some(CellVisual::NestedRow { row: left }), Some(CellVisual::NestedRow { row: right })) => {
            row_layouts_equivalent(left, right)
        }
        _ => false,
    }
}

fn run_draws_equivalent(left: &RunDraw, right: &RunDraw) -> bool {
    same_f32(left.x, right.x)
        && left.scene_font.shares_source_with(&right.scene_font)
        && same_f32(left.size, right.size)
        && left.color == right.color
        && left.highlight == right.highlight
        && same_f32(left.ascent, right.ascent)
        && same_f32(left.descent, right.descent)
        && same_f32(left.baseline_shift, right.baseline_shift)
        && left.underline == right.underline
        && left.strikethrough == right.strikethrough
        && left.link == right.link
        && left.dynamic == right.dynamic
        && left.text == right.text
        && left.is_rtl == right.is_rtl
        && left.glyphs.len() == right.glyphs.len()
        && left.glyphs.iter().zip(&right.glyphs).all(|(left, right)| {
            left.glyph_id.to_u32() == right.glyph_id.to_u32()
                && left.text_range == right.text_range
                && same_f32(left.x_advance, right.x_advance)
                && same_f32(left.x_offset, right.x_offset)
                && same_f32(left.y_offset, right.y_offset)
                && same_f32(left.y_advance, right.y_advance)
                && left.location.is_none()
                && right.location.is_none()
        })
}

fn retained_table_replays_eager(
    retained: &RetainedTableFlow<'_>,
    items: &[FlowItem],
    cx: &mut TextCx<'_>,
) -> bool {
    let Some(eager) = items.get(retained.item_index) else {
        return false;
    };
    let request = &retained.request;
    let mut capture = LayoutCapture::from_checkpoint(request.capture_start);
    let mut lists = request.lists_before.clone();
    let mut replay = Vec::with_capacity(1);
    layout_table_with_row_pagination_and_lists(
        request.table,
        &mut replay,
        request.geom,
        cx,
        &mut capture,
        request.pagination,
        &mut lists,
    );
    replay.len() == 1
        && table_flow_items_equivalent(eager, &replay[0])
        && lists == request.lists_after
        && capture.checkpoint() == request.capture_end
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ParagraphFragmentCandidate {
    block_start_index: usize,
    pagination: PaginationHint,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParagraphFragmentFallbackReason {
    InvalidFallbackRange,
    InvalidPageFieldSidecar,
    ColumnBreak,
    InlineMedia,
    NoVisibleText,
    NoTextLines,
    NonLineFallback,
    MissingSourceRange,
    MissingBlockStart,
}

// Advisory until the placement loop can substitute a fragment for its eager span.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParagraphFragmentClassification {
    Candidate(ParagraphFragmentCandidate),
    EagerFallback(ParagraphFragmentFallbackReason),
}

struct PlannedParagraphFlow<'a> {
    request: ParagraphFlowRequest<'a>,
    item_range: std::ops::Range<usize>,
    classification: ParagraphFragmentClassification,
}

struct LoweredBodyFlow<'a> {
    items: Vec<FlowItem>,
    block_metrics: Vec<Option<BlockPaginationMetrics>>,
    paragraphs: Vec<RetainedParagraphFlow<'a>>,
    tables: Vec<RetainedTableFlow<'a>>,
}

struct PaginationPlan<'a> {
    items: Vec<FlowItem>,
    columns_by_item: Vec<Option<u16>>,
    column_gaps_by_item: Vec<Option<f32>>,
    column_layouts_by_item: Vec<Option<Rc<SectionColumnLayoutHints>>>,
    column_rtl_by_item: Vec<bool>,
    geometries_by_item: Vec<Geom>,
    block_metrics: Vec<Option<BlockPaginationMetrics>>,
    paragraphs: Vec<PlannedParagraphFlow<'a>>,
    tables: Vec<RetainedTableFlow<'a>>,
}

struct PlannedPaginationItem {
    item_index: usize,
    item: FlowItem,
    paragraph_index: Option<usize>,
}

struct PaginationItemCursor<'plan, 'source> {
    items: std::vec::IntoIter<FlowItem>,
    item_index: usize,
    paragraphs: &'plan [PlannedParagraphFlow<'source>],
    next_paragraph: usize,
}

impl<'plan, 'source> PaginationItemCursor<'plan, 'source> {
    fn new(items: Vec<FlowItem>, paragraphs: &'plan [PlannedParagraphFlow<'source>]) -> Self {
        Self {
            items: items.into_iter(),
            item_index: 0,
            paragraphs,
            next_paragraph: 0,
        }
    }

    fn next_item(&mut self) -> Option<PlannedPaginationItem> {
        let item_index = self.item_index;
        let item = self.items.next()?;
        self.item_index = self.item_index.saturating_add(1);
        let paragraph_index = self.paragraph_starting_at(item_index);
        Some(PlannedPaginationItem {
            item_index,
            item,
            paragraph_index,
        })
    }

    fn paragraph_starting_at(&mut self, item_index: usize) -> Option<usize> {
        loop {
            let paragraph = self.paragraphs.get(self.next_paragraph)?;
            if paragraph.item_range.is_empty() || paragraph.item_range.start < item_index {
                self.next_paragraph += 1;
                continue;
            }
            if paragraph.item_range.start == item_index {
                let paragraph_index = self.next_paragraph;
                self.next_paragraph += 1;
                return Some(paragraph_index);
            }
            return None;
        }
    }

    // Live substitution will consume this after receiving a candidate's first eager item.
    #[cfg_attr(not(test), allow(dead_code))]
    fn skip_paragraph_fallback(&mut self, paragraph_index: usize) -> bool {
        let Some(paragraph) = self.paragraphs.get(paragraph_index) else {
            return false;
        };
        let Some(after_start) = paragraph.item_range.start.checked_add(1) else {
            return false;
        };
        if self.item_index != after_start
            || paragraph.item_range.end < self.item_index
            || paragraph.item_range.end - self.item_index > self.items.len()
        {
            return false;
        }
        while self.item_index < paragraph.item_range.end {
            let Some(_) = self.items.next() else {
                return false;
            };
            self.item_index += 1;
        }
        true
    }
}

#[derive(Clone, Copy)]
struct PlannedItemContext<'a> {
    geom: Geom,
    columns: Option<u16>,
    column_gap_pt: Option<f32>,
    column_layout: &'a Option<Rc<SectionColumnLayoutHints>>,
    column_rtl: bool,
    block_metric: Option<&'a BlockPaginationMetrics>,
}

struct ActivePlacementTrack {
    geom: Geom,
    columns: Option<u16>,
    column_gap_pt: Option<f32>,
    column_layout: Option<Rc<SectionColumnLayoutHints>>,
    cursor: FlowCursor,
    column_rtl: bool,
}

impl ActivePlacementTrack {
    fn new(
        geom: Geom,
        columns: Option<u16>,
        column_gap_pt: Option<f32>,
        column_layout: Option<Rc<SectionColumnLayoutHints>>,
        column_rtl: bool,
    ) -> Self {
        let cursor = FlowCursor::new(
            geom,
            columns,
            column_gap_pt,
            column_layout.as_deref(),
            column_rtl,
        );
        Self {
            geom,
            columns,
            column_gap_pt,
            column_layout,
            cursor,
            column_rtl,
        }
    }

    fn synchronize(&mut self, context: PlannedItemContext<'_>) {
        if context.geom != self.geom {
            self.geom = context.geom;
            self.reset_columns(context);
        }
        if context.columns != self.columns
            || context.column_gap_pt != self.column_gap_pt
            || !same_section_column_layout(context.column_layout, &self.column_layout)
            || context.column_rtl != self.column_rtl
        {
            self.reset_columns(context);
        }
    }

    fn reset_columns(&mut self, context: PlannedItemContext<'_>) {
        self.cursor.set_columns(
            self.geom,
            context.columns,
            context.column_gap_pt,
            context.column_layout.as_deref(),
            context.column_rtl,
        );
        self.columns = context.columns;
        self.column_gap_pt = context.column_gap_pt;
        self.column_layout = context.column_layout.as_ref().map(Rc::clone);
        self.column_rtl = context.column_rtl;
    }
}

enum ForcedBreak {
    Page,
    Column,
}

fn admit_forced_break(
    pages: &mut Pages,
    track: &mut ActivePlacementTrack,
    block_projection: &mut BlockProjectionState,
    kind: ForcedBreak,
) {
    match kind {
        ForcedBreak::Page => track.cursor.force_page(pages, track.geom),
        ForcedBreak::Column => track.cursor.advance(pages, track.geom),
    }
    block_projection.record_pending_page(pages.len().saturating_sub(1));
}

struct BlockStartAdmission<'a> {
    item_index: usize,
    block_index: usize,
    pagination: PaginationHint,
    metric: Option<&'a BlockPaginationMetrics>,
    block_metrics: &'a [Option<BlockPaginationMetrics>],
    columns_by_item: &'a [Option<u16>],
}

fn admit_block_start(
    pages: &mut Pages,
    track: &mut ActivePlacementTrack,
    block_projection: &mut BlockProjectionState,
    block_cursor: &mut BlockPlacementCursor,
    block_exclusions: &mut BlockExclusionState,
    input: BlockStartAdmission<'_>,
) {
    let continues_keep_chain = block_cursor.next_in_keep_chain.take() == Some(input.item_index);
    block_cursor.held_above = continues_keep_chain;
    let continues_loose_chain = block_cursor.next_in_loose_chain.take() == Some(input.item_index)
        && !input.pagination.after_blank;
    let continues_run =
        block_cursor.next_in_run.take() == Some(input.item_index) && !input.pagination.after_blank;
    block_cursor.run_is_split &= continues_run;
    block_exclusions.begin_block(input.pagination);
    block_projection.record_pending_page(pages.len().saturating_sub(1));
    if let Some(metric) = input.metric {
        if input.pagination.keep_next {
            let chain = if continues_keep_chain || !metric.is_paragraph {
                None
            } else {
                keep_next_chain(
                    input.item_index,
                    input.block_metrics,
                    input.columns_by_item,
                    track.geom.top(),
                    track.geom,
                    block_cursor.run_is_split,
                )
                // Below the start of a run too tall to keep, only the paragraph
                // right above the table stays with it. Any other would break the
                // page at an arbitrary point of the run.
                .filter(|chain| {
                    let above_table = metric
                        .next_start
                        .and_then(|next| input.block_metrics.get(next)?.as_ref())
                        .is_some_and(|next| next.table.is_some());
                    !continues_loose_chain || above_table || !chain.has_table
                })
            };
            if chain.is_none() && !continues_keep_chain && metric.is_paragraph {
                block_cursor.next_in_loose_chain = metric.next_start;
            }
            block_cursor.next_in_run = metric.next_start;
            if !continues_keep_chain {
                block_cursor.run_is_split |= !chain.as_ref().is_some_and(|chain| chain.whole_run);
            }
            match &chain {
                Some(chain) if chain.has_table => {
                    let page_index = pages.len().saturating_sub(1);
                    let bands = block_exclusions.active_bands();
                    let y = top_bottom_adjusted_y(
                        track.cursor.y,
                        chain.height,
                        page_index,
                        bands,
                        None,
                    );
                    // The group fits an empty column, so one move is enough.
                    if group_fits_below(y, chain.steps.iter().copied(), track.geom) {
                        track.cursor.y = y;
                    } else if track.cursor.column_nonempty {
                        track.cursor.advance(pages, track.geom);
                    }
                }
                Some(chain) => {
                    move_to_fresh_column_for_required_height(
                        pages,
                        &mut track.cursor,
                        chain.height,
                        track.geom,
                        block_exclusions.active_bands(),
                    );
                }
                None => {}
            }
            if continues_keep_chain || chain.is_some() {
                // ECMA-376 §17.3.1.14: an oversized keepNext group starts on a
                // fresh page, then breaks as needed. Admit its bounded chain
                // once, instead of moving each smaller suffix independently.
                block_cursor.next_in_keep_chain = metric.next_start;
            }
        }
        let keep_whole_paragraph = input.pagination.keep_lines
            || (input.pagination.widow_control
                && metric.line_heights.len() <= 3
                && fits_below(track.geom.top(), metric.last_line_extent, track.geom));
        if keep_whole_paragraph {
            move_to_fresh_column_for_required_height(
                pages,
                &mut track.cursor,
                metric.last_line_extent,
                track.geom,
                block_exclusions.active_bands(),
            );
        }
    }
    block_projection.mark_pending(input.block_index);
    block_cursor.begin(input.block_index, input.item_index);
}

struct LineAdmission<'a> {
    line: LineLayout,
    block_metric: Option<&'a BlockPaginationMetrics>,
}

fn admit_line(
    pages: &mut Pages,
    track: &mut ActivePlacementTrack,
    block_projection: &mut BlockProjectionState,
    block_cursor: &mut BlockPlacementCursor,
    block_exclusions: &mut BlockExclusionState,
    input: LineAdmission<'_>,
) {
    let active_geom = track.geom;
    let cursor = &mut track.cursor;
    let line = input.line;
    let height = line.height;
    let fit_height = line.fit_height();
    ensure_outside_top_bottom_bands(
        pages,
        cursor,
        fit_height,
        active_geom,
        block_exclusions.active_bands(),
        None,
    );
    if let Some(metric) = input
        .block_metric
        .filter(|metric| metric.pagination.widow_control)
    {
        loop {
            if block_cursor.take_due_widow_break() {
                cursor.advance(pages, active_geom);
                continue;
            }
            if block_cursor.widow_break_before.is_none()
                && block_cursor.current_line_index < metric.line_heights.len()
            {
                let remaining = metric.line_heights.len() - block_cursor.current_line_index;
                let fits = fitting_line_count_with_bands(
                    &metric.line_heights[block_cursor.current_line_index..],
                    &metric.line_fit_heights[block_cursor.current_line_index..],
                    cursor.y,
                    pages.len().saturating_sub(1),
                    active_geom,
                    block_exclusions.active_bands(),
                );
                if fits < remaining {
                    if fits < 2 && cursor.column_nonempty {
                        cursor.advance(pages, active_geom);
                        continue;
                    }
                    if remaining - fits == 1 {
                        let bottom_lines = fits.saturating_sub(1);
                        if bottom_lines >= 2 {
                            block_cursor.schedule_widow_break(bottom_lines);
                        } else {
                            let remaining_height = metric.line_heights
                                [block_cursor.current_line_index..]
                                .iter()
                                .sum::<f32>()
                                - metric.line_heights.last().copied().unwrap_or_default()
                                + metric.line_fit_heights.last().copied().unwrap_or_default();
                            if cursor.column_nonempty
                                && fits_below(active_geom.top(), remaining_height, active_geom)
                            {
                                cursor.advance(pages, active_geom);
                                continue;
                            }
                        }
                    }
                }
            }
            break;
        }
    }
    ensure_outside_top_bottom_bands(
        pages,
        cursor,
        fit_height,
        active_geom,
        block_exclusions.active_bands(),
        None,
    );
    let page_index = pages.len().saturating_sub(1);
    block_projection.record_pending_page(page_index);
    block_projection.record_line(
        block_cursor.current_block,
        &line,
        page_index,
        cursor.columns.width(cursor.column_index),
    );
    let line_range = line.char_range;
    place_item(pages, cursor, FlowItem::Line(line), height);
    block_exclusions.activate_reached(block_cursor.current_block, line_range, page_index);
    block_cursor.advance_line();
}

#[cfg(test)]
impl PaginationPlan<'static> {
    #[allow(clippy::too_many_arguments)]
    fn new(
        items: Vec<FlowItem>,
        supplied_block_metrics: Option<Vec<Option<BlockPaginationMetrics>>>,
        geom: Geom,
        final_section_setup: &SectionSetup,
        final_column_gap_pt: Option<f32>,
        final_column_layout: Option<&SectionColumnLayoutHints>,
        final_column_rtl: bool,
    ) -> Self {
        Self::with_paragraphs(
            items,
            supplied_block_metrics,
            Vec::new(),
            Vec::new(),
            geom,
            final_section_setup,
            final_column_gap_pt,
            final_column_layout,
            final_column_rtl,
        )
    }
}

impl<'a> PaginationPlan<'a> {
    #[allow(clippy::too_many_arguments)]
    fn with_paragraphs(
        items: Vec<FlowItem>,
        supplied_block_metrics: Option<Vec<Option<BlockPaginationMetrics>>>,
        paragraphs: Vec<RetainedParagraphFlow<'a>>,
        tables: Vec<RetainedTableFlow<'a>>,
        geom: Geom,
        final_section_setup: &SectionSetup,
        final_column_gap_pt: Option<f32>,
        final_column_layout: Option<&SectionColumnLayoutHints>,
        final_column_rtl: bool,
    ) -> Self {
        let paragraphs = paragraphs
            .into_iter()
            .map(|paragraph| plan_paragraph_fragment(&items, paragraph))
            .collect();
        let columns_by_item = section_columns_by_item(&items, final_section_setup.columns);
        let column_gaps_by_item = section_column_gaps_by_item(&items, final_column_gap_pt);
        let column_layouts_by_item = section_column_layouts_by_item(&items, final_column_layout);
        let column_rtl_by_item = section_column_rtl_by_item(&items, final_column_rtl);
        let geometries_by_item = section_geometries_by_item(&items, geom);
        let block_metrics = supplied_block_metrics
            .filter(|metrics| metrics.len() == items.len())
            .unwrap_or_else(|| block_pagination_metrics(&items));
        Self {
            items,
            columns_by_item,
            column_gaps_by_item,
            column_layouts_by_item,
            column_rtl_by_item,
            geometries_by_item,
            block_metrics,
            paragraphs,
            tables,
        }
    }

    fn retained_paragraphs_are_valid(&self) -> bool {
        let records_are_valid = self.paragraphs.iter().all(|paragraph| {
            paragraph.item_range.start <= paragraph.item_range.end
                && paragraph.item_range.end <= self.items.len()
                && paragraph
                    .request
                    .page_field_indices
                    .as_ref()
                    .is_none_or(|indices| indices.len() == paragraph.request.paragraph.runs.len())
                && paragraph.classification
                    == classify_paragraph_fragment(
                        &self.items,
                        &paragraph.request,
                        &paragraph.item_range,
                    )
        });
        let spans_are_ordered = self
            .paragraphs
            .windows(2)
            .all(|pair| pair[0].item_range.end <= pair[1].item_range.start);
        records_are_valid && spans_are_ordered
    }

    fn retained_tables_are_valid(&self) -> bool {
        let records_are_valid = self.tables.iter().all(|table| {
            self.items
                .get(table.item_index)
                .is_some_and(|item| matches!(item, FlowItem::Table { .. }))
                && table.request.capture_start.collect_page_fields
                    == table.request.capture_end.collect_page_fields
                && table.request.capture_start.page_field_count
                    <= table.request.capture_end.page_field_count
                && table.request.capture_start.next_table_id.saturating_add(1)
                    <= table.request.capture_end.next_table_id
        });
        let indices_are_ordered = self
            .tables
            .windows(2)
            .all(|pair| pair[0].item_index < pair[1].item_index);
        records_are_valid && indices_are_ordered
    }

    fn item_context(&self, index: usize) -> Option<PlannedItemContext<'_>> {
        Some(PlannedItemContext {
            geom: *self.geometries_by_item.get(index)?,
            columns: *self.columns_by_item.get(index)?,
            column_gap_pt: *self.column_gaps_by_item.get(index)?,
            column_layout: self.column_layouts_by_item.get(index)?,
            column_rtl: *self.column_rtl_by_item.get(index)?,
            block_metric: self.block_metrics.get(index)?.as_ref(),
        })
    }
}

fn plan_paragraph_fragment<'a>(
    items: &[FlowItem],
    paragraph: RetainedParagraphFlow<'a>,
) -> PlannedParagraphFlow<'a> {
    let classification =
        classify_paragraph_fragment(items, &paragraph.request, &paragraph.item_range);
    PlannedParagraphFlow {
        request: paragraph.request,
        item_range: paragraph.item_range,
        classification,
    }
}

fn classify_paragraph_fragment(
    items: &[FlowItem],
    request: &ParagraphFlowRequest<'_>,
    item_range: &std::ops::Range<usize>,
) -> ParagraphFragmentClassification {
    let fallback = ParagraphFragmentClassification::EagerFallback;
    let Some(fallback_items) = items.get(item_range.clone()) else {
        return fallback(ParagraphFragmentFallbackReason::InvalidFallbackRange);
    };
    if request
        .page_field_indices
        .as_ref()
        .is_some_and(|indices| indices.len() != request.paragraph.runs.len())
    {
        return fallback(ParagraphFragmentFallbackReason::InvalidPageFieldSidecar);
    }
    if !request.column_break_offsets.is_empty() {
        return fallback(ParagraphFragmentFallbackReason::ColumnBreak);
    }
    if request
        .paragraph
        .runs
        .iter()
        .any(|run| !run.props.hidden && run.image.is_some())
    {
        return fallback(ParagraphFragmentFallbackReason::InlineMedia);
    }
    if !request
        .paragraph
        .runs
        .iter()
        .any(|run| !run.props.hidden && !run.text.is_empty())
    {
        return fallback(ParagraphFragmentFallbackReason::NoVisibleText);
    }
    if fallback_items.is_empty() {
        return fallback(ParagraphFragmentFallbackReason::NoTextLines);
    }
    for item in fallback_items {
        match item {
            FlowItem::Line(line) if line.char_range.is_none() => {
                return fallback(ParagraphFragmentFallbackReason::MissingSourceRange);
            }
            FlowItem::Line(_) => {}
            FlowItem::ColumnBreak => {
                return fallback(ParagraphFragmentFallbackReason::ColumnBreak);
            }
            FlowItem::Picture { .. } => {
                return fallback(ParagraphFragmentFallbackReason::InlineMedia);
            }
            _ => return fallback(ParagraphFragmentFallbackReason::NonLineFallback),
        }
    }
    let Some((block_start_index, pagination)) = items[..item_range.start]
        .iter()
        .enumerate()
        .rev()
        .find_map(|(index, item)| match item {
            FlowItem::BlockStart { pagination, .. } => Some((index, *pagination)),
            _ => None,
        })
    else {
        return fallback(ParagraphFragmentFallbackReason::MissingBlockStart);
    };
    ParagraphFragmentClassification::Candidate(ParagraphFragmentCandidate {
        block_start_index,
        pagination,
    })
}

struct PreparedParagraphTrack {
    advance_before: bool,
    width: f32,
    lines: Vec<LineLayout>,
}

struct PreparedParagraphFlow {
    tracks: Vec<PreparedParagraphTrack>,
}

#[derive(Clone, Copy)]
struct SimulatedParagraphTrack {
    columns: ColumnLayout,
    column_index: usize,
    rtl: bool,
    y: f32,
    column_nonempty: bool,
}

impl SimulatedParagraphTrack {
    fn from_cursor(cursor: &FlowCursor) -> Self {
        Self {
            columns: cursor.columns,
            column_index: cursor.column_index,
            rtl: cursor.rtl,
            y: cursor.y,
            column_nonempty: cursor.column_nonempty,
        }
    }

    fn width(self) -> f32 {
        self.columns.width(self.column_index)
    }

    fn advance(&mut self, geom: Geom) {
        if self.rtl && self.column_index > 0 {
            self.column_index -= 1;
        } else if !self.rtl && self.column_index + 1 < self.columns.count {
            self.column_index += 1;
        } else {
            self.column_index = FlowCursor::initial_column_index(self.columns, self.rtl);
        }
        self.y = geom.top();
        self.column_nonempty = false;
    }
}

fn prepare_live_paragraph_flow(
    paragraph: &PlannedParagraphFlow<'_>,
    candidate: ParagraphFragmentCandidate,
    block_metric: &BlockPaginationMetrics,
    active_track: &ActivePlacementTrack,
    block_cursor: &BlockPlacementCursor,
    block_exclusions: &BlockExclusionState,
    cx: &mut TextCx<'_>,
) -> Option<PreparedParagraphFlow> {
    let request = &paragraph.request;
    let eager_line_count = paragraph.item_range.len();
    if !candidate.pagination.is_default_flow()
        || block_cursor.current_block_start != Some(candidate.block_start_index)
        || !block_metric.is_paragraph
        || !block_metric.pagination.is_default_flow()
        || block_metric.line_heights.len() != eager_line_count
        || eager_line_count < 2
        || !block_exclusions.permits_paragraph_fragment_substitution()
        || request
            .paragraph
            .runs
            .iter()
            .any(|run| run.props.hidden || run.image.is_some())
    {
        return None;
    }

    let shaping_width = request.geom.content_w();
    let physical_widths = &active_track.cursor.columns.widths[..active_track.cursor.columns.count];
    if !shaping_width.is_finite()
        || shaping_width <= 0.0
        || physical_widths
            .iter()
            .any(|width| !width.is_finite() || *width + 0.01 < shaping_width)
        || !physical_widths
            .iter()
            .any(|width| *width > shaping_width + 0.01)
    {
        return None;
    }

    let total_chars = request
        .paragraph
        .runs
        .iter()
        .map(|run| run.text.chars().count())
        .fold(0usize, usize::saturating_add);
    if total_chars == 0 {
        return None;
    }
    let page_field_indices = request
        .page_field_indices
        .clone()
        .unwrap_or_else(|| Rc::from(vec![None; request.paragraph.runs.len()]));
    let mut fragment_cursor = ParagraphFragmentCursor {
        source_char: 0,
        marker_emitted: false,
        page_field_indices,
        pending_images: Rc::from(Vec::<Image>::new()),
    };
    let mut simulated = SimulatedParagraphTrack::from_cursor(&active_track.cursor);
    let mut scratch_capture = LayoutCapture::default();
    let mut tracks = Vec::new();
    let mut line_count = 0usize;
    let mut advance_before = false;

    for _ in 0..MAX_LIVE_PARAGRAPH_FRAGMENTS {
        let source_before = fragment_cursor.source_char;
        let width = simulated.width();
        let fragment = shape_paragraph_fragment(
            request.paragraph,
            request.marker.as_deref(),
            request.tab_stops,
            request.default_tab_stop_pt,
            request.line_spacing_hint,
            FragmentTrack {
                width,
                height: (active_track.geom.bottom() - simulated.y).max(0.0),
            },
            fragment_cursor.clone(),
            cx,
            &mut scratch_capture,
        );
        if fragment.deferred || !fragment.images.is_empty() || fragment.lines.is_empty() {
            return None;
        }

        let source_after = fragment
            .next
            .as_ref()
            .map_or(total_chars, |next| next.source_char);
        if source_after <= source_before || source_after > total_chars {
            return None;
        }
        let mut expected_char = source_before;
        for line in &fragment.lines {
            let range = line.char_range?;
            if range.start != expected_char || range.end <= range.start {
                return None;
            }
            expected_char = range.end;
        }
        if expected_char != source_after {
            return None;
        }

        let first_height = fragment.lines[0].fit_height();
        if !first_height.is_finite() || first_height <= 0.0 {
            return None;
        }
        if simulated.column_nonempty && simulated.y + first_height > active_track.geom.bottom() {
            simulated.advance(active_track.geom);
            advance_before = true;
            continue;
        }

        for line in &fragment.lines {
            let height = line.height;
            if !height.is_finite()
                || height <= 0.0
                || (simulated.column_nonempty
                    && simulated.y + line.fit_height() > active_track.geom.bottom())
            {
                return None;
            }
            simulated.y += height;
            simulated.column_nonempty = true;
        }
        line_count = line_count.saturating_add(fragment.lines.len());
        if line_count > eager_line_count {
            return None;
        }
        tracks.push(PreparedParagraphTrack {
            advance_before,
            width,
            lines: fragment.lines,
        });
        match fragment.next {
            Some(next) => {
                fragment_cursor = next;
                simulated.advance(active_track.geom);
                advance_before = true;
            }
            None => {
                let first_width = tracks.first()?.width;
                let uses_distinct_widths = tracks
                    .iter()
                    .skip(1)
                    .any(|track| (track.width - first_width).abs() > 0.01);
                return uses_distinct_widths.then_some(PreparedParagraphFlow { tracks });
            }
        }
    }
    None
}

fn admit_prepared_paragraph_flow(
    prepared: PreparedParagraphFlow,
    pages: &mut Pages,
    active_track: &mut ActivePlacementTrack,
    block_projection: &mut BlockProjectionState,
    block_cursor: &mut BlockPlacementCursor,
    block_exclusions: &mut BlockExclusionState,
    block_metric: &BlockPaginationMetrics,
) {
    for prepared_track in prepared.tracks {
        if prepared_track.advance_before {
            active_track.cursor.advance(pages, active_track.geom);
        }
        debug_assert!(
            (active_track
                .cursor
                .columns
                .width(active_track.cursor.column_index)
                - prepared_track.width)
                .abs()
                <= 0.01
        );
        for line in prepared_track.lines {
            admit_line(
                pages,
                active_track,
                block_projection,
                block_cursor,
                block_exclusions,
                LineAdmission {
                    line,
                    block_metric: Some(block_metric),
                },
            );
        }
    }
}

struct PlacementCoordinator {
    pages: Pages,
    page_sections: Vec<Option<RenderPageSection>>,
    section_start_page_index: usize,
    section_index: usize,
    active_track: ActivePlacementTrack,
    block_projection: BlockProjectionState,
    block_cursor: BlockPlacementCursor,
    block_exclusions: BlockExclusionState,
}

impl PlacementCoordinator {
    fn new(
        plan: &PaginationPlan<'_>,
        geom: Geom,
        final_section_setup: &SectionSetup,
        final_column_gap_pt: Option<f32>,
        final_column_rtl: bool,
    ) -> Self {
        let active_geom = plan.geometries_by_item.first().copied().unwrap_or(geom);
        let active_columns = plan
            .columns_by_item
            .first()
            .copied()
            .unwrap_or(final_section_setup.columns);
        let active_column_gap_pt = plan
            .column_gaps_by_item
            .first()
            .copied()
            .unwrap_or(final_column_gap_pt);
        let active_column_layout = plan.column_layouts_by_item.first().cloned().flatten();
        let active_column_rtl = plan
            .column_rtl_by_item
            .first()
            .copied()
            .unwrap_or(final_column_rtl);
        let active_track = ActivePlacementTrack::new(
            active_geom,
            active_columns,
            active_column_gap_pt,
            active_column_layout,
            active_column_rtl,
        );
        Self {
            pages: vec![Vec::new()],
            page_sections: vec![None],
            section_start_page_index: 0,
            section_index: 0,
            active_track,
            block_projection: BlockProjectionState::default(),
            block_cursor: BlockPlacementCursor::default(),
            block_exclusions: BlockExclusionState::default(),
        }
    }
}

fn block_pagination_metrics(items: &[FlowItem]) -> Vec<Option<BlockPaginationMetrics>> {
    let starts = items
        .iter()
        .enumerate()
        .filter_map(|(index, item)| match item {
            FlowItem::BlockStart { .. } => Some(index),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut metrics = vec![None; items.len()];
    for (position, &start) in starts.iter().enumerate() {
        let candidate_next = starts.get(position + 1).copied();
        let scan_end = candidate_next.unwrap_or(items.len());
        let boundary = items[start + 1..scan_end]
            .iter()
            .position(|item| matches!(item, FlowItem::PaginationBoundary))
            .map(|offset| start + 1 + offset);
        let end = boundary.unwrap_or(scan_end);
        let next_start = if boundary.is_some() {
            None
        } else {
            candidate_next
        };
        let pagination = match items[start] {
            FlowItem::BlockStart { pagination, .. } => pagination,
            _ => PaginationHint::default(),
        };
        let mut metric = BlockPaginationMetricAccumulator::default();
        for item in &items[start + 1..end] {
            metric.observe(item);
        }
        metrics[start] = Some(metric.finish(pagination, next_start));
    }
    metrics
}

/// What must share a page, from the first block of a kept group.
#[derive(Clone, Debug, PartialEq)]
struct KeepNextChain {
    height: f32,
    /// The group in placement order, up to the first item that no longer fits.
    steps: Vec<PlacedStep>,
    fits_fresh: bool,
    /// Kept paragraphs alone may be too tall for a page. A group that holds a table
    /// is cut to what fits.
    has_table: bool,
    /// Nothing was cut off.
    whole_run: bool,
}

impl KeepNextChain {
    /// Add `steps` at `y` while they fit below it.
    fn push(&mut self, steps: impl Iterator<Item = PlacedStep>, y: &mut f32, geom: Geom) {
        for step in steps {
            self.fits_fresh &= fits_below(*y, step.fit, geom);
            if !self.fits_fresh {
                return;
            }
            *y += step.advance;
            self.steps.push(step);
        }
    }

    /// Note in `fitting` the group so far with `tail` at `y`, if that fits.
    fn cut_after(
        &self,
        tail: impl Iterator<Item = PlacedStep> + Clone,
        y: f32,
        geom: Geom,
        fitting: &mut Option<(usize, Vec<PlacedStep>)>,
    ) -> bool {
        let fits = self.fits_fresh && group_fits_below(y, tail.clone(), geom);
        if fits {
            *fitting = Some((self.steps.len(), tail.collect()));
        }
        fits
    }
}

/// Measure the blocks from `start` that must share a page: each kept paragraph,
/// then the first line of the paragraph or the leading rows of the table after
/// them. In Word a kept paragraph holds on to a following table, and a table
/// whose last row is kept holds on to the block below it.
///
/// A group with a table that does not fit below `fresh_top` is cut to the largest
/// part that does: through a later table or its kept rows, or at least through
/// the headers and the start of the first body row of its first table. The result
/// is `None` when not even that fits.
///
/// In a run that is already `split`, the group ends with its first table, together with
/// the first line of an unkept paragraph below it.
fn keep_next_chain(
    start: usize,
    metrics: &[Option<BlockPaginationMetrics>],
    columns_by_item: &[Option<u16>],
    fresh_top: f32,
    geom: Geom,
    split: bool,
) -> Option<KeepNextChain> {
    const MAX_KEPT_PARAGRAPHS: usize = 32;
    /// Bounds the walk to a table past paragraphs of almost no height.
    const MAX_BLOCKS_WITH_TABLE: usize = 1024;

    let chain_columns = columns_by_item.get(start).copied().flatten();
    let mut current = start;
    let mut crossed_blank = false;
    let mut y = fresh_top;
    let mut group = KeepNextChain {
        height: 0.0,
        steps: Vec::new(),
        fits_fresh: true,
        has_table: false,
        whole_run: false,
    };
    // Whether everything seen so far still fits.
    let mut whole = true;
    // The largest part through a table that still fits a page.
    let mut fitting = None;
    for blocks_above in 0..MAX_BLOCKS_WITH_TABLE {
        // No larger part can fit, and paragraphs alone are not kept this far.
        if !group.fits_fresh && (group.has_table || blocks_above > MAX_KEPT_PARAGRAPHS) {
            break;
        }
        let Some(metric) = metrics.get(current).and_then(Option::as_ref) else {
            break;
        };
        if let Some(table) = &metric.table {
            if split && group.has_table {
                break;
            }
            let kept = table.kept_rows.len();
            for (rows, start) in [
                (table.kept_headers, table.start_below_headers),
                (kept, table.start_below_kept),
            ] {
                if rows < kept && group.has_table {
                    continue;
                }
                whole = group.cut_after(table.steps(rows, start), y, geom, &mut fitting);
            }
            group.has_table = true;
            if table.start_below_kept.is_some() {
                break;
            }
            let gap = PlacedStep::gap(metric.gap_below);
            group.push(table.steps(kept, None).chain([gap]), &mut y, geom);
        } else if !metric.is_paragraph {
            break;
        } else if !metric.pagination.keep_next {
            if group.has_table {
                whole = group.cut_after(metric.line_steps(1), y, geom, &mut fitting);
                break;
            }
            group.push(metric.line_steps(1), &mut y, geom);
            group.height += metric.first_line_extent;
            group.whole_run = true;
            return (blocks_above <= MAX_KEPT_PARAGRAPHS).then_some(group);
        } else {
            if split && group.has_table {
                break;
            }
            let lines = metric.line_heights.len();
            if group.has_table {
                // Whatever follows, this paragraph stays with the table above it.
                whole = group.cut_after(metric.line_steps(lines), y, geom, &mut fitting);
            }
            let gap = PlacedStep::gap(metric.gap_below);
            group.push(metric.line_steps(lines).chain([gap]), &mut y, geom);
        }
        group.height += metric.total_height;
        let Some(next) = metric.next_start else {
            break;
        };
        let Some(next_metric) = metrics.get(next).and_then(Option::as_ref) else {
            break;
        };
        crossed_blank |= next_metric.pagination.after_blank;
        // An empty paragraph that is not kept ends a group with a table.
        if columns_by_item.get(next).copied().flatten() != chain_columns
            || (crossed_blank && (group.has_table || next_metric.table.is_some()))
        {
            break;
        }
        current = next;
    }
    let (kept_steps, tail) = fitting?;
    group.steps.truncate(kept_steps);
    group.steps.extend(tail);
    group.height = group.steps.iter().map(|step| step.advance).sum();
    group.whole_run = whole && group.fits_fresh;
    group.fits_fresh = true;
    Some(group)
}

/// Measure what a table's kept last row holds below the table, starting at the
/// block `next` at `y` on a fresh page, when at least a part of it fits there, and
/// whether that is the whole run. In a run that is already `split`, only an unkept
/// paragraph is held.
fn held_below_table(
    next: usize,
    metrics: &[Option<BlockPaginationMetrics>],
    columns_by_item: &[Option<u16>],
    y: f32,
    geom: Geom,
    split: bool,
) -> Option<(Vec<PlacedStep>, bool)> {
    let metric = metrics.get(next)?.as_ref()?;
    let continues = metric.pagination.keep_next || metric.table.is_some();
    if metric.pagination.after_blank || (split && continues) {
        return None;
    }
    keep_next_chain(next, metrics, columns_by_item, y, geom, false)
        .filter(|chain| chain.fits_fresh)
        .map(|chain| (chain.steps, chain.whole_run))
        // A kept paragraph with nothing measurable below still stays with the table.
        .or_else(|| {
            let lines = metric.line_steps(metric.line_heights.len());
            metric.is_paragraph.then(|| (lines.collect(), false))
        })
        .filter(|(steps, _)| group_fits_below(y, steps.iter().copied(), geom))
}

fn fitting_line_count_with_bands(
    line_heights: &[f32],
    line_fit_heights: &[f32],
    mut y: f32,
    page_index: usize,
    geom: Geom,
    bands: &[ActiveTopBottomBand],
) -> usize {
    let mut count = 0;
    for (&height, &fit_height) in line_heights.iter().zip(line_fit_heights) {
        y = top_bottom_adjusted_y(y, fit_height, page_index, bands, None);
        if !fits_below(y, fit_height, geom) {
            break;
        }
        y += height;
        count += 1;
    }
    count
}

fn move_to_fresh_column_for_required_height(
    pages: &mut Pages,
    cursor: &mut FlowCursor,
    required_height: f32,
    geom: Geom,
    bands: &[ActiveTopBottomBand],
) {
    if !fits_below(geom.top(), required_height, geom) {
        if cursor.column_nonempty {
            cursor.advance(pages, geom);
        }
        return;
    }
    loop {
        let page_index = pages.len().saturating_sub(1);
        let adjusted_y = top_bottom_adjusted_y(cursor.y, required_height, page_index, bands, None);
        if fits_below(adjusted_y, required_height, geom) {
            cursor.y = adjusted_y;
            return;
        }
        // Another column offers no more room than an untouched one, so moving on
        // from it would never end.
        let untouched = !cursor.column_nonempty && cursor.y <= geom.top();
        if untouched && adjusted_y <= cursor.y {
            return;
        }
        cursor.advance(pages, geom);
    }
}

fn page_after_section_break(current_page: usize, section_break: Option<SectionBreakKind>) -> usize {
    let next_page = current_page + 1;
    match section_break.unwrap_or(SectionBreakKind::NextPage) {
        SectionBreakKind::EvenPage if next_page % 2 == 1 => next_page + 1,
        SectionBreakKind::OddPage if next_page.is_multiple_of(2) => next_page + 1,
        SectionBreakKind::NextPage | SectionBreakKind::EvenPage | SectionBreakKind::OddPage => {
            next_page
        }
    }
}

#[cfg(test)]
pub(super) fn paginate(
    items: Vec<FlowItem>,
    geom: Geom,
    final_section_setup: &SectionSetup,
) -> Pagination {
    paginate_with_column_gap(items, geom, final_section_setup, None, None, false)
}

#[cfg(test)]
pub(super) fn paginate_with_column_gap(
    items: Vec<FlowItem>,
    geom: Geom,
    final_section_setup: &SectionSetup,
    final_column_gap_pt: Option<f32>,
    final_column_layout: Option<&SectionColumnLayoutHints>,
    final_column_rtl: bool,
) -> Pagination {
    paginate_with_column_gap_and_metrics(
        items,
        None,
        geom,
        final_section_setup,
        final_column_gap_pt,
        final_column_layout,
        final_column_rtl,
    )
}

#[allow(clippy::too_many_arguments)]
#[cfg(test)]
fn paginate_with_column_gap_and_metrics(
    items: Vec<FlowItem>,
    supplied_block_metrics: Option<Vec<Option<BlockPaginationMetrics>>>,
    geom: Geom,
    final_section_setup: &SectionSetup,
    final_column_gap_pt: Option<f32>,
    final_column_layout: Option<&SectionColumnLayoutHints>,
    final_column_rtl: bool,
) -> Pagination {
    let plan = PaginationPlan::new(
        items,
        supplied_block_metrics,
        geom,
        final_section_setup,
        final_column_gap_pt,
        final_column_layout,
        final_column_rtl,
    );
    paginate_plan(
        plan,
        geom,
        final_section_setup,
        final_column_gap_pt,
        final_column_rtl,
    )
}

#[cfg(test)]
fn paginate_plan(
    plan: PaginationPlan<'_>,
    geom: Geom,
    final_section_setup: &SectionSetup,
    final_column_gap_pt: Option<f32>,
    final_column_rtl: bool,
) -> Pagination {
    paginate_plan_with_fragment_text(
        plan,
        geom,
        final_section_setup,
        final_column_gap_pt,
        final_column_rtl,
        None,
        usize::MAX,
    )
}

fn paginate_plan_with_fragment_text(
    plan: PaginationPlan<'_>,
    geom: Geom,
    final_section_setup: &SectionSetup,
    final_column_gap_pt: Option<f32>,
    final_column_rtl: bool,
    fragment_text: Option<&mut TextCx<'_>>,
    max_pages: usize,
) -> Pagination {
    let state = PlacementCoordinator::new(
        &plan,
        geom,
        final_section_setup,
        final_column_gap_pt,
        final_column_rtl,
    );
    state.paginate(plan, final_section_setup, fragment_text, max_pages)
}

impl PlacementCoordinator {
    fn paginate(
        self,
        plan: PaginationPlan<'_>,
        final_section_setup: &SectionSetup,
        fragment_text: Option<&mut TextCx<'_>>,
        max_pages: usize,
    ) -> Pagination {
        paginate_with_state(self, plan, final_section_setup, fragment_text, max_pages)
    }
}

fn paginate_with_state(
    state: PlacementCoordinator,
    mut plan: PaginationPlan<'_>,
    final_section_setup: &SectionSetup,
    mut fragment_text: Option<&mut TextCx<'_>>,
    max_pages: usize,
) -> Pagination {
    // Paginate flow items top-to-bottom through section columns and then across
    // pages. Tables repeat headers after each break and split oversized rows.
    debug_assert!(
        plan.retained_paragraphs_are_valid(),
        "retained paragraph fallback spans and source sidecars stay valid"
    );
    debug_assert!(
        plan.retained_tables_are_valid(),
        "retained table sources and eager item indices stay valid"
    );
    let items = std::mem::take(&mut plan.items);
    let mut item_cursor = PaginationItemCursor::new(items, &plan.paragraphs);
    let PlacementCoordinator {
        mut pages,
        mut page_sections,
        mut section_start_page_index,
        mut section_index,
        mut active_track,
        mut block_projection,
        mut block_cursor,
        mut block_exclusions,
    } = state;
    while pages.len() <= max_pages {
        let Some(planned_item) = item_cursor.next_item() else {
            break;
        };
        let PlannedPaginationItem {
            item_index,
            item,
            paragraph_index,
        } = planned_item;
        debug_assert!(paragraph_index.is_none_or(|paragraph_index| {
            plan.paragraphs
                .get(paragraph_index)
                .is_some_and(|paragraph| paragraph.item_range.start == item_index)
        }));
        let Some(context) = plan.item_context(item_index) else {
            continue;
        };
        active_track.synchronize(context);
        let active_geom = active_track.geom;
        if let (Some(paragraph_index), Some(cx)) = (paragraph_index, fragment_text.as_deref_mut()) {
            let paragraph = &plan.paragraphs[paragraph_index];
            if let ParagraphFragmentClassification::Candidate(candidate) = paragraph.classification
            {
                let block_metric = plan
                    .block_metrics
                    .get(candidate.block_start_index)
                    .and_then(Option::as_ref);
                if let Some((prepared, block_metric)) = block_metric
                    .and_then(|block_metric| {
                        prepare_live_paragraph_flow(
                            paragraph,
                            candidate,
                            block_metric,
                            &active_track,
                            &block_cursor,
                            &block_exclusions,
                            cx,
                        )
                        .map(|prepared| (prepared, block_metric))
                    })
                    .filter(|_| item_cursor.skip_paragraph_fallback(paragraph_index))
                {
                    admit_prepared_paragraph_flow(
                        prepared,
                        &mut pages,
                        &mut active_track,
                        &mut block_projection,
                        &mut block_cursor,
                        &mut block_exclusions,
                        block_metric,
                    );
                    continue;
                }
            }
        }
        match item {
            FlowItem::BlockStart {
                index: block_index,
                pagination,
            } => {
                admit_block_start(
                    &mut pages,
                    &mut active_track,
                    &mut block_projection,
                    &mut block_cursor,
                    &mut block_exclusions,
                    BlockStartAdmission {
                        item_index,
                        block_index,
                        pagination,
                        metric: context.block_metric,
                        block_metrics: &plan.block_metrics,
                        columns_by_item: &plan.columns_by_item,
                    },
                );
            }
            FlowItem::PaginationBoundary => {
                block_projection.record_pending_page(pages.len().saturating_sub(1));
                block_cursor.reset();
                block_exclusions.reset_boundary();
            }
            FlowItem::TopBottomBand {
                top,
                bottom,
                anchor_offset,
            } => {
                block_exclusions.push_pending(
                    block_cursor.current_block,
                    anchor_offset,
                    top,
                    bottom,
                    active_geom,
                );
            }
            FlowItem::Gap(g) => active_track.cursor.y += g,
            FlowItem::Line(line) => {
                let block_metric = block_cursor
                    .current_block_start
                    .and_then(|start| plan.block_metrics.get(start))
                    .and_then(Option::as_ref);
                admit_line(
                    &mut pages,
                    &mut active_track,
                    &mut block_projection,
                    &mut block_cursor,
                    &mut block_exclusions,
                    LineAdmission { line, block_metric },
                );
            }
            FlowItem::Picture { image, layout } => {
                let cursor = &mut active_track.cursor;
                ensure_outside_top_bottom_bands(
                    &mut pages,
                    cursor,
                    layout.bounds_h,
                    active_geom,
                    block_exclusions.active_bands(),
                    block_cursor.current_block,
                );
                block_projection.record_pending_page(pages.len().saturating_sub(1));
                place_item(
                    &mut pages,
                    cursor,
                    FlowItem::Picture { image, layout },
                    layout.bounds_h,
                );
            }
            FlowItem::Chart { chart, w, h } => {
                let cursor = &mut active_track.cursor;
                ensure_outside_top_bottom_bands(
                    &mut pages,
                    cursor,
                    h,
                    active_geom,
                    block_exclusions.active_bands(),
                    None,
                );
                block_projection.record_pending_page(pages.len().saturating_sub(1));
                place_item(&mut pages, cursor, FlowItem::Chart { chart, w, h }, h);
            }
            FlowItem::Table { rows, header_rows } => {
                let cursor = &mut active_track.cursor;
                let fallback_page = pages.len().saturating_sub(1);
                let next_block = block_cursor
                    .current_block_start
                    .and_then(|start| plan.block_metrics.get(start)?.as_ref()?.next_start);
                let last_row_is_kept = rows.last().is_some_and(|row| row.keep_next);
                let all_rows_are_kept = kept_row_count(&rows) == rows.len();
                // A row that is not kept ends the run above it.
                let split = block_cursor.run_is_split && all_rows_are_kept;
                let following = |table_end: f32| {
                    let gap = PlacedStep::gap(PARA_GAP);
                    let (below, whole_run) = held_below_table(
                        next_block?,
                        &plan.block_metrics,
                        &plan.columns_by_item,
                        table_end + gap.advance,
                        active_geom,
                        split,
                    )?;
                    Some((std::iter::once(gap).chain(below).collect(), whole_run))
                };
                let mut table = TableContinuationCursor::new(rows, header_rows, active_geom);
                if block_cursor.held_above {
                    table.start_is_placed();
                }
                let (first_page, starts_split_run) =
                    place_table(&mut pages, cursor, table, active_geom, max_pages, following);
                if last_row_is_kept {
                    block_cursor.next_in_run = next_block;
                    block_cursor.run_is_split = split || starts_split_run;
                }
                block_projection.record_pending_page(first_page.unwrap_or(fallback_page));
            }
            FlowItem::PageBreak => {
                admit_forced_break(
                    &mut pages,
                    &mut active_track,
                    &mut block_projection,
                    ForcedBreak::Page,
                );
            }
            FlowItem::ColumnBreak => {
                admit_forced_break(
                    &mut pages,
                    &mut active_track,
                    &mut block_projection,
                    ForcedBreak::Column,
                );
            }
            FlowItem::SectionColumnGap(_) => {}
            FlowItem::SectionColumnLayout(_) => {}
            FlowItem::SectionColumnRtl => {}
            FlowItem::SectionBreak(section) => {
                let cursor = &mut active_track.cursor;
                let next_section_page =
                    page_after_section_break(pages.len(), section.section_break);
                while pages.len() < next_section_page {
                    cursor.force_page(&mut pages, active_geom);
                }
                page_sections.resize(pages.len(), None);
                assign_section_to_render_pages(
                    &mut page_sections,
                    section_start_page_index,
                    next_section_page.saturating_sub(2),
                    &section,
                    section_index,
                );
                block_projection.record_pending_page(pages.len().saturating_sub(1));
                section_start_page_index = next_section_page.saturating_sub(1);
                section_index = section_index.saturating_add(1);
            }
            // Rows reach pagination only inside a Table; place defensively.
            FlowItem::Row(r) => {
                let cursor = &mut active_track.cursor;
                let h = r.height;
                ensure_outside_top_bottom_bands(
                    &mut pages,
                    cursor,
                    h,
                    active_geom,
                    block_exclusions.active_bands(),
                    None,
                );
                block_projection.record_pending_page(pages.len().saturating_sub(1));
                place_item(&mut pages, cursor, FlowItem::Row(r), h);
            }
        }
    }
    block_projection.record_pending_page(pages.len().saturating_sub(1));
    page_sections.resize(pages.len(), None);
    assign_section_to_render_pages(
        &mut page_sections,
        section_start_page_index,
        pages.len().saturating_sub(1),
        final_section_setup,
        section_index,
    );
    let BlockProjectionState {
        block_pages,
        block_line_pages,
        block_line_widths,
        ..
    } = block_projection;
    Pagination {
        pages,
        page_sections,
        block_pages,
        block_line_pages,
        block_line_widths,
        final_section_start_page_index: section_start_page_index,
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paginate_body_flow_with_column_gap(
    flow: BodyFlowQueue<'_>,
    cx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
    geom: Geom,
    final_section_setup: &SectionSetup,
    final_column_gap_pt: Option<f32>,
    final_column_layout: Option<&SectionColumnLayoutHints>,
    final_column_rtl: bool,
    max_pages: usize,
) -> Pagination {
    let LoweredBodyFlow {
        items,
        block_metrics,
        paragraphs,
        tables,
    } = lower_body_flow_entries_with_metrics(flow, cx, capture);
    #[cfg(test)]
    assert_eq!(block_metrics, block_pagination_metrics(&items));
    let plan = PaginationPlan::with_paragraphs(
        items,
        Some(block_metrics),
        paragraphs,
        tables,
        geom,
        final_section_setup,
        final_column_gap_pt,
        final_column_layout,
        final_column_rtl,
    );
    paginate_plan_with_fragment_text(
        plan,
        geom,
        final_section_setup,
        final_column_gap_pt,
        final_column_rtl,
        Some(cx),
        max_pages,
    )
}

fn lower_body_flow_entries_with_metrics<'a>(
    flow: BodyFlowQueue<'a>,
    cx: &mut TextCx<'_>,
    capture: &mut LayoutCapture,
) -> LoweredBodyFlow<'a> {
    let mut items = Vec::with_capacity(flow.ready_item_count());
    let mut block_metrics = StreamingBlockPaginationMetrics::default();
    let mut paragraphs = Vec::new();
    let mut tables = Vec::new();
    for entry in flow.into_entries() {
        match entry {
            BodyFlowEntry::Ready(item) => {
                block_metrics.observe(&item);
                items.push(item);
            }
            BodyFlowEntry::Paragraph(request) => {
                let start = items.len();
                layout_paragraph(&request, &mut items, cx, capture);
                for item in &items[start..] {
                    block_metrics.observe(item);
                }
                paragraphs.push(RetainedParagraphFlow {
                    request,
                    item_range: start..items.len(),
                });
            }
            BodyFlowEntry::TableSource(request) => {
                let retained = RetainedTableFlow {
                    request,
                    item_index: items.len().saturating_sub(1),
                };
                debug_assert!(
                    retained_table_replays_eager(&retained, &items, cx),
                    "retained table source replays its eager layout and side effects"
                );
                tables.push(retained);
            }
        }
    }
    LoweredBodyFlow {
        items,
        block_metrics: block_metrics.finish(),
        paragraphs,
        tables,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use parley::fontique::{Blob, Collection, CollectionOptions, SourceCache};
    use parley::{FontContext, LayoutContext};

    use super::*;
    use crate::Row;

    type MetricSnapshot = (
        PaginationHint,
        Option<usize>,
        Vec<u32>,
        Vec<u32>,
        u32,
        u32,
        u32,
        bool,
    );

    fn strict_font_context(font: Vec<u8>) -> FontContext {
        let mut collection = Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        });
        collection.register_fonts(Blob::from(font), None);
        FontContext {
            collection,
            source_cache: SourceCache::default(),
        }
    }

    fn page_field_paragraph(text: &str) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                text: text.to_string(),
                field: FieldRole::Simple {
                    instruction: "PAGE".to_string(),
                },
                ..Run::default()
            }],
            ..Paragraph::default()
        }
    }

    fn metric_snapshots(metrics: &[Option<BlockPaginationMetrics>]) -> Vec<Option<MetricSnapshot>> {
        metrics
            .iter()
            .map(|metric| {
                metric.as_ref().map(|metric| {
                    (
                        metric.pagination,
                        metric.next_start,
                        metric
                            .line_heights
                            .iter()
                            .map(|height| height.to_bits())
                            .collect(),
                        metric
                            .line_fit_heights
                            .iter()
                            .map(|height| height.to_bits())
                            .collect(),
                        metric.first_line_extent.to_bits(),
                        metric.last_line_extent.to_bits(),
                        metric.total_height.to_bits(),
                        metric.is_paragraph,
                    )
                })
            })
            .collect()
    }

    fn dynamic_page_field_indices(items: &[FlowItem]) -> Vec<Option<usize>> {
        items
            .iter()
            .filter_map(|item| match item {
                FlowItem::Line(line) => Some(line),
                _ => None,
            })
            .flat_map(|line| &line.runs)
            .filter_map(|run| run.dynamic.as_ref())
            .map(|dynamic| dynamic.page_field_index)
            .collect()
    }

    fn line(height: f32) -> FlowItem {
        FlowItem::Line(LineLayout {
            height,
            baseline: height * 0.8,
            fit_height: None,
            clip_to_height: false,
            x_indent: 0.0,
            char_range: None,
            background: None,
            cell_spacing: CellLineSpacing::default(),
            cell_paragraph: None,
            cell_cant_split_group: None,
            cell_visual: None,
            leaders: Vec::new(),
            runs: Vec::new(),
        })
    }

    fn page_line_counts(pagination: &Pagination) -> Vec<usize> {
        pagination
            .pages
            .iter()
            .map(|page| {
                page.iter()
                    .filter(|placed| matches!(placed.item, FlowItem::Line(_)))
                    .count()
            })
            .collect()
    }

    #[test]
    fn table_row_fragment_cursor_preserves_move_split_and_terminal_state() {
        let line_layout = |height| match line(height) {
            FlowItem::Line(line) => line,
            _ => unreachable!(),
        };
        let row = RowLayout {
            height: 35.0,
            cells: vec![CellBox {
                x: 0.0,
                right: 50.0,
                width: 50.0,
                lines: vec![line_layout(10.0), line_layout(10.0), line_layout(10.0)],
                insets: CellInsets {
                    top: 2.0,
                    right: 0.0,
                    bottom: 3.0,
                    left: 0.0,
                },
                shading: None,
                valign: VCell::Top,
                border_edges: CellBorderEdges::outer(),
            }],
            cant_split: true,
            keep_next: false,
            border: TableBorderPaints::default(),
            table_id: Some(7),
        };
        let mut cursor = TableRowFragmentCursor::new(row);
        let geom = Geom::from_setup(&PageSetup::default());

        assert!(matches!(
            cursor.next_fragment(geom.bottom() - 15.0, geom, false),
            Some(TableRowFragmentStep::MoveToFreshTrack)
        ));
        let Some(TableRowFragmentStep::Place {
            row: first,
            has_continuation: true,
        }) = cursor.next_fragment(geom.bottom() - 15.0, geom, true)
        else {
            panic!("fresh track must receive the first row fragment");
        };
        assert_eq!(first.height, 15.0);
        assert_eq!(first.table_id, Some(7));
        assert_eq!(first.cells[0].lines.len(), 1);
        assert_eq!(first.cells[0].insets.top, 2.0);
        assert_eq!(first.cells[0].insets.bottom, 0.0);
        assert_eq!(first.cells[0].border_edges.bottom, None);

        let Some(TableRowFragmentStep::Place {
            row: terminal,
            has_continuation: false,
        }) = cursor.next_fragment(geom.bottom() - 23.0, geom, true)
        else {
            panic!("second track must receive the terminal row fragment");
        };
        assert_eq!(terminal.height, 23.0);
        assert_eq!(terminal.table_id, Some(7));
        assert_eq!(terminal.cells[0].lines.len(), 2);
        assert_eq!(terminal.cells[0].insets.top, 0.0);
        assert_eq!(terminal.cells[0].insets.bottom, 3.0);
        assert_eq!(terminal.cells[0].border_edges.top, None);
        assert_eq!(
            terminal.cells[0].border_edges.bottom,
            Some(TableBorderSide::Bottom)
        );
        assert!(cursor
            .next_fragment(geom.bottom() - 100.0, geom, true)
            .is_none());
    }

    #[test]
    fn table_continuation_cursor_owns_headers_rows_and_first_page() {
        let line_layout = |height| match line(height) {
            FlowItem::Line(line) => line,
            _ => unreachable!(),
        };
        let row = |table_id, line_count: usize, line_height: f32| RowLayout {
            height: line_count as f32 * line_height,
            cells: vec![CellBox {
                x: 0.0,
                right: 80.0,
                width: 80.0,
                lines: (0..line_count).map(|_| line_layout(line_height)).collect(),
                insets: CellInsets::zero(),
                shading: None,
                valign: VCell::Top,
                border_edges: CellBorderEdges::outer(),
            }],
            cant_split: false,
            keep_next: false,
            border: TableBorderPaints::default(),
            table_id: Some(table_id),
        };
        let geom = Geom::from_setup(&PageSetup {
            width_pt: 220.0,
            height_pt: 100.0,
            margin_pt: 20.0,
            ..PageSetup::default()
        });
        let mut pages = vec![Vec::new()];
        let mut flow = FlowCursor::new(geom, Some(2), Some(20.0), None, false);
        let mut table =
            TableContinuationCursor::new(vec![row(1, 1, 10.0), row(2, 5, 15.0)], 1, geom);

        assert!(table.place_next(&mut pages, &mut flow, geom));
        assert!(table.place_next(&mut pages, &mut flow, geom));
        assert!(!table.place_next(&mut pages, &mut flow, geom));
        assert_eq!(table.first_page(), Some(0));
        let placed = pages[0]
            .iter()
            .filter_map(|placed| match &placed.item {
                FlowItem::Row(row) => Some((placed.x, row.table_id, row.cells[0].lines.len())),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(
            placed,
            [
                (0.0, Some(1), 1),
                (0.0, Some(2), 3),
                (100.0, Some(1), 1),
                (100.0, Some(2), 2),
            ]
        );
    }

    #[test]
    fn automatic_line_spacing_metrics_retain_full_paragraph_advance() {
        let fit_line = || {
            let FlowItem::Line(mut line) = line(20.0) else {
                unreachable!()
            };
            line.fit_height = Some(12.0);
            FlowItem::Line(line)
        };
        let mut accumulator = BlockPaginationMetricAccumulator::default();
        for item in [
            FlowItem::Gap(5.0),
            fit_line(),
            fit_line(),
            FlowItem::Gap(7.0),
        ] {
            accumulator.observe(&item);
        }
        let metric = accumulator.finish(PaginationHint::default(), None);
        assert_eq!(metric.line_heights, [20.0, 20.0]);
        assert_eq!(metric.line_fit_heights, [12.0, 12.0]);
        assert_eq!(metric.first_line_extent, 17.0);
        assert_eq!(metric.last_line_extent, 37.0);
        assert_eq!(metric.total_height, 52.0);
    }

    #[test]
    fn block_metric_accumulator_preserves_paragraph_extent_semantics() {
        let pagination = PaginationHint {
            keep_next: true,
            widow_control: true,
            ..PaginationHint::default()
        };
        let mut metric = BlockPaginationMetricAccumulator::default();
        for item in [
            FlowItem::Gap(5.0),
            FlowItem::TopBottomBand {
                top: 10.0,
                bottom: 20.0,
                anchor_offset: 0,
            },
            line(10.0),
            line(12.0),
            FlowItem::Gap(7.0),
        ] {
            metric.observe(&item);
        }
        let metric = metric.finish(pagination, Some(8));

        assert_eq!(metric.pagination, pagination);
        assert_eq!(metric.next_start, Some(8));
        assert_eq!(metric.line_heights, vec![10.0, 12.0]);
        assert_eq!(metric.first_line_extent, 15.0);
        assert_eq!(metric.last_line_extent, 27.0);
        assert_eq!(metric.total_height, 34.0);
        assert!(metric.is_paragraph);

        let mut controlled = BlockPaginationMetricAccumulator::default();
        for item in [
            FlowItem::Gap(3.0),
            line(9.0),
            FlowItem::ColumnBreak,
            FlowItem::Gap(4.0),
        ] {
            controlled.observe(&item);
        }
        let controlled = controlled.finish(PaginationHint::default(), None);
        assert_eq!(controlled.first_line_extent, 12.0);
        assert_eq!(controlled.last_line_extent, 12.0);
        assert_eq!(controlled.total_height, 16.0);
        assert!(!controlled.is_paragraph);

        let mut empty = BlockPaginationMetricAccumulator::default();
        empty.observe(&FlowItem::Gap(6.0));
        let empty = empty.finish(PaginationHint::default(), None);
        assert!(empty.line_heights.is_empty());
        assert_eq!(empty.total_height, 6.0);
        assert!(!empty.is_paragraph);
    }

    #[test]
    fn block_metric_scan_stops_at_pagination_boundary() {
        let items = vec![
            FlowItem::BlockStart {
                index: 0,
                pagination: PaginationHint::default(),
            },
            FlowItem::Gap(2.0),
            line(10.0),
            FlowItem::PaginationBoundary,
            FlowItem::Gap(99.0),
            FlowItem::BlockStart {
                index: 1,
                pagination: PaginationHint::default(),
            },
            line(8.0),
        ];
        let metrics = block_pagination_metrics(&items);
        let first = metrics[0].as_ref().expect("first block metric");

        assert_eq!(first.next_start, None);
        assert_eq!(first.line_heights, vec![10.0]);
        assert_eq!(first.first_line_extent, 12.0);
        assert_eq!(first.last_line_extent, 12.0);
        assert_eq!(first.total_height, 12.0);
        assert!(first.is_paragraph);
        assert!(metrics[5].is_some());
    }

    #[test]
    fn metric_bearing_paginator_uses_supplied_block_metrics() {
        let geom = Geom::from_setup(&PageSetup {
            width_pt: 220.0,
            height_pt: 100.0,
            margin_pt: 20.0,
            ..PageSetup::default()
        });
        let items = vec![
            FlowItem::BlockStart {
                index: 0,
                pagination: PaginationHint::default(),
            },
            line(40.0),
            FlowItem::BlockStart {
                index: 1,
                pagination: PaginationHint {
                    keep_lines: true,
                    ..PaginationHint::default()
                },
            },
            line(10.0),
            line(10.0),
            line(10.0),
        ];
        let mut supplied = block_pagination_metrics(&items);
        supplied[2]
            .as_mut()
            .expect("protected paragraph metric")
            .last_line_extent = 0.0;

        let pagination = paginate_with_column_gap_and_metrics(
            items,
            Some(supplied),
            geom,
            &SectionSetup::default(),
            None,
            None,
            false,
        );

        assert_eq!(page_line_counts(&pagination), vec![3, 1]);
    }

    #[test]
    fn pagination_plan_keeps_section_sidecars_and_metrics_item_aligned() {
        let ending = SectionSetup {
            columns: Some(2),
            page: PageSetup {
                width_pt: 240.0,
                height_pt: 320.0,
                margin_pt: 20.0,
                ..PageSetup::default()
            },
            ..SectionSetup::default()
        };
        let final_section = SectionSetup {
            columns: Some(1),
            ..SectionSetup::default()
        };
        let geom = Geom::from_section(&final_section);
        let items = vec![
            FlowItem::BlockStart {
                index: 0,
                pagination: PaginationHint::default(),
            },
            line(10.0),
            FlowItem::SectionColumnGap(8.0),
            FlowItem::SectionColumnRtl,
            FlowItem::SectionBreak(ending.clone()),
            FlowItem::BlockStart {
                index: 1,
                pagination: PaginationHint::default(),
            },
            line(12.0),
        ];
        let metrics = block_pagination_metrics(&items);
        let plan = PaginationPlan::new(
            items,
            Some(metrics),
            geom,
            &final_section,
            Some(5.0),
            None,
            false,
        );

        assert_eq!(plan.items.len(), 7);
        assert_eq!(plan.columns_by_item.len(), plan.items.len());
        assert_eq!(plan.column_gaps_by_item.len(), plan.items.len());
        assert_eq!(plan.column_layouts_by_item.len(), plan.items.len());
        assert_eq!(plan.column_rtl_by_item.len(), plan.items.len());
        assert_eq!(plan.geometries_by_item.len(), plan.items.len());
        assert_eq!(plan.block_metrics.len(), plan.items.len());
        assert!(plan.columns_by_item[..=4]
            .iter()
            .all(|columns| *columns == Some(2)));
        assert!(plan.columns_by_item[5..]
            .iter()
            .all(|columns| *columns == Some(1)));
        assert!(plan.column_gaps_by_item[..=4]
            .iter()
            .all(|gap| *gap == Some(8.0)));
        assert!(plan.column_gaps_by_item[5..]
            .iter()
            .all(|gap| *gap == Some(5.0)));
        assert!(plan.column_rtl_by_item[..=4].iter().all(|rtl| *rtl));
        assert!(plan.column_rtl_by_item[5..].iter().all(|rtl| !rtl));
        assert!(plan.geometries_by_item[..=4]
            .iter()
            .all(|item_geom| *item_geom == Geom::from_section(&ending)));
        assert!(plan.geometries_by_item[5..]
            .iter()
            .all(|item_geom| *item_geom == geom));

        let fallback = PaginationPlan::new(
            vec![
                FlowItem::BlockStart {
                    index: 0,
                    pagination: PaginationHint::default(),
                },
                line(9.0),
            ],
            Some(Vec::new()),
            geom,
            &final_section,
            None,
            None,
            false,
        );
        assert_eq!(fallback.block_metrics.len(), fallback.items.len());
        assert!(fallback.block_metrics[0].is_some());
    }

    #[test]
    fn pagination_plan_exposes_checked_item_contexts() {
        let ending_layout = Rc::new(SectionColumnLayoutHints::default());
        let final_layout = SectionColumnLayoutHints::default();
        let ending = SectionSetup {
            columns: Some(2),
            page: PageSetup {
                width_pt: 240.0,
                height_pt: 320.0,
                margin_pt: 20.0,
                ..PageSetup::default()
            },
            ..SectionSetup::default()
        };
        let final_section = SectionSetup {
            columns: Some(1),
            ..SectionSetup::default()
        };
        let geom = Geom::from_section(&final_section);
        let items = vec![
            FlowItem::BlockStart {
                index: 0,
                pagination: PaginationHint::default(),
            },
            FlowItem::SectionColumnLayout(Rc::clone(&ending_layout)),
            FlowItem::SectionColumnGap(8.0),
            FlowItem::SectionColumnRtl,
            FlowItem::SectionBreak(ending.clone()),
            FlowItem::BlockStart {
                index: 1,
                pagination: PaginationHint::default(),
            },
            line(12.0),
        ];
        let metrics = block_pagination_metrics(&items);
        let plan = PaginationPlan::new(
            items,
            Some(metrics),
            geom,
            &final_section,
            Some(5.0),
            Some(&final_layout),
            false,
        );

        let ending_context = plan.item_context(0).expect("ending-section context");
        assert!(ending_context.geom == Geom::from_section(&ending));
        assert_eq!(ending_context.columns, Some(2));
        assert_eq!(ending_context.column_gap_pt, Some(8.0));
        assert!(Rc::ptr_eq(
            ending_context
                .column_layout
                .as_ref()
                .expect("ending layout"),
            &ending_layout,
        ));
        assert!(ending_context.column_rtl);
        assert!(ending_context.block_metric.is_some());

        let final_context = plan.item_context(5).expect("final-section context");
        assert!(final_context.geom == geom);
        assert_eq!(final_context.columns, Some(1));
        assert_eq!(final_context.column_gap_pt, Some(5.0));
        assert_eq!(
            final_context
                .column_layout
                .as_deref()
                .expect("final layout"),
            &final_layout,
        );
        assert!(!final_context.column_rtl);
        assert!(final_context.block_metric.is_some());
        assert!(plan.item_context(plan.items.len()).is_none());
    }

    #[test]
    fn pagination_plan_consumer_matches_the_vector_entry() {
        let ending = SectionSetup {
            section_break: Some(SectionBreakKind::NextPage),
            columns: Some(2),
            ..SectionSetup::default()
        };
        let final_section = SectionSetup {
            columns: Some(1),
            ..SectionSetup::default()
        };
        let geom = Geom::from_section(&final_section);
        let items = || {
            vec![
                FlowItem::BlockStart {
                    index: 0,
                    pagination: PaginationHint::default(),
                },
                line(10.0),
                FlowItem::SectionColumnGap(8.0),
                FlowItem::SectionColumnRtl,
                FlowItem::SectionBreak(ending.clone()),
                FlowItem::BlockStart {
                    index: 1,
                    pagination: PaginationHint::default(),
                },
                line(12.0),
            ]
        };
        let plan_items = items();
        let plan_metrics = block_pagination_metrics(&plan_items);
        let plan = PaginationPlan::new(
            plan_items,
            Some(plan_metrics),
            geom,
            &final_section,
            Some(5.0),
            None,
            false,
        );

        let planned = paginate_plan(plan, geom, &final_section, Some(5.0), false);
        let vector =
            paginate_with_column_gap(items(), geom, &final_section, Some(5.0), None, false);
        let section_snapshot = |pagination: &Pagination| {
            pagination
                .page_sections
                .iter()
                .map(|section| {
                    section.as_ref().map(|section| {
                        (
                            section.first_page_index,
                            section.section_index,
                            section.setup.clone(),
                        )
                    })
                })
                .collect::<Vec<_>>()
        };

        assert_eq!(page_line_counts(&planned), page_line_counts(&vector));
        assert_eq!(planned.block_pages, vector.block_pages);
        assert_eq!(
            planned.final_section_start_page_index,
            vector.final_section_start_page_index
        );
        assert_eq!(section_snapshot(&planned), section_snapshot(&vector));
    }

    #[test]
    fn placement_coordinator_initializes_from_the_first_planned_track() {
        let ending = SectionSetup {
            columns: Some(2),
            ..SectionSetup::default()
        };
        let final_section = SectionSetup {
            columns: Some(1),
            ..SectionSetup::default()
        };
        let geom = Geom::from_section(&final_section);
        let items = vec![
            FlowItem::BlockStart {
                index: 0,
                pagination: PaginationHint::default(),
            },
            line(10.0),
            FlowItem::SectionColumnGap(8.0),
            FlowItem::SectionColumnRtl,
            FlowItem::SectionBreak(ending.clone()),
        ];
        let metrics = block_pagination_metrics(&items);
        let plan = PaginationPlan::new(
            items,
            Some(metrics),
            geom,
            &final_section,
            Some(5.0),
            None,
            false,
        );

        let state = PlacementCoordinator::new(&plan, geom, &final_section, Some(5.0), false);

        assert_eq!(state.pages.len(), 1);
        assert_eq!(state.page_sections.len(), 1);
        assert!(state.page_sections[0].is_none());
        assert!(state.active_track.geom == Geom::from_section(&ending));
        assert_eq!(state.active_track.columns, Some(2));
        assert_eq!(state.active_track.column_gap_pt, Some(8.0));
        assert!(state.active_track.column_rtl);
        assert_eq!(state.active_track.cursor.columns.count, 2);
        assert_eq!(state.active_track.cursor.y, state.active_track.geom.top());
        assert!(state.block_projection.block_pages.is_empty());
        assert!(state.block_projection.block_line_pages.is_empty());
        assert!(state.block_projection.block_line_widths.is_empty());
    }

    #[test]
    fn active_placement_track_synchronizes_geometry_and_column_changes() {
        let initial_geom = Geom::from_section(&SectionSetup::default());
        let initial_layout = Some(Rc::new(SectionColumnLayoutHints::default()));
        let mut track =
            ActivePlacementTrack::new(initial_geom, Some(2), Some(8.0), initial_layout, true);
        let changed_geom = Geom::from_section(&SectionSetup {
            page: PageSetup {
                width_pt: 240.0,
                height_pt: 320.0,
                margin_pt: 20.0,
                ..PageSetup::default()
            },
            ..SectionSetup::default()
        });
        let geometry_layout = Some(Rc::new(SectionColumnLayoutHints::default()));
        track.cursor.y += 24.0;
        track.cursor.column_nonempty = true;

        track.synchronize(PlannedItemContext {
            geom: changed_geom,
            columns: Some(1),
            column_gap_pt: Some(5.0),
            column_layout: &geometry_layout,
            column_rtl: false,
            block_metric: None,
        });

        assert!(track.geom == changed_geom);
        assert_eq!(track.columns, Some(1));
        assert_eq!(track.column_gap_pt, Some(5.0));
        assert!(!track.column_rtl);
        assert_eq!(track.cursor.column_index, 0);
        assert_eq!(track.cursor.y, changed_geom.top());
        assert!(!track.cursor.column_nonempty);

        let rtl_layout = Some(Rc::new(SectionColumnLayoutHints::default()));
        track.cursor.y += 18.0;
        track.cursor.column_nonempty = true;
        track.synchronize(PlannedItemContext {
            geom: changed_geom,
            columns: Some(2),
            column_gap_pt: Some(7.0),
            column_layout: &rtl_layout,
            column_rtl: true,
            block_metric: None,
        });

        assert_eq!(track.columns, Some(2));
        assert_eq!(track.column_gap_pt, Some(7.0));
        assert!(track.column_rtl);
        assert_eq!(track.cursor.column_index, 1);
        assert_eq!(track.cursor.y, changed_geom.top());
        assert!(!track.cursor.column_nonempty);
    }

    #[test]
    fn block_projection_state_records_first_page_range_and_width() {
        let mut state = BlockProjectionState::default();
        state.mark_pending(7);
        state.record_pending_page(3);
        state.mark_pending(7);
        state.record_pending_page(4);
        let FlowItem::Line(mut line) = line(10.0) else {
            panic!("line fixture");
        };
        let range = LineCharRange { start: 2, end: 5 };
        line.char_range = Some(range);

        state.record_line(Some(7), &line, 4, 72.0);
        state.record_line(Some(7), &line, 5, f32::NAN);

        assert_eq!(state.block_pages.get(&7), Some(&3));
        assert_eq!(
            state.block_line_pages.get(&7),
            Some(&vec![
                BlockLinePage {
                    page_index: 4,
                    range,
                },
                BlockLinePage {
                    page_index: 5,
                    range,
                },
            ]),
        );
        assert_eq!(state.block_line_widths.get(&7), Some(&vec![72.0]));
    }

    #[test]
    fn block_placement_cursor_tracks_lines_and_consumes_widow_break() {
        let mut cursor = BlockPlacementCursor::default();
        cursor.begin(7, 11);
        cursor.schedule_widow_break(2);

        assert_eq!(cursor.current_block, Some(7));
        assert_eq!(cursor.current_block_start, Some(11));
        assert_eq!(cursor.current_line_index, 0);
        assert!(!cursor.take_due_widow_break());
        cursor.advance_line();
        assert!(!cursor.take_due_widow_break());
        cursor.advance_line();
        assert!(cursor.take_due_widow_break());
        assert!(!cursor.take_due_widow_break());

        cursor.reset();
        assert!(cursor.current_block.is_none());
        assert!(cursor.current_block_start.is_none());
        assert_eq!(cursor.current_line_index, 0);
        assert!(cursor.widow_break_before.is_none());
    }

    #[test]
    fn forced_break_admission_moves_track_and_records_pending_page() {
        let geom = Geom::from_section(&SectionSetup {
            columns: Some(2),
            ..SectionSetup::default()
        });
        let mut pages: Pages = vec![Vec::new()];
        let mut track = ActivePlacementTrack::new(geom, Some(2), None, None, true);
        let mut projection = BlockProjectionState::default();
        projection.mark_pending(7);

        admit_forced_break(&mut pages, &mut track, &mut projection, ForcedBreak::Column);

        assert_eq!(pages.len(), 1);
        assert_eq!(track.cursor.column_index, 0);
        assert_eq!(projection.block_pages.get(&7), Some(&0));

        projection.mark_pending(8);
        admit_forced_break(&mut pages, &mut track, &mut projection, ForcedBreak::Page);

        assert_eq!(pages.len(), 2);
        assert_eq!(track.cursor.column_index, 1);
        assert_eq!(track.cursor.y, geom.top());
        assert!(!track.cursor.column_nonempty);
        assert_eq!(projection.block_pages.get(&8), Some(&1));
    }

    #[test]
    fn block_exclusion_state_preserves_keep_protected_deferred_bands() {
        let mut state = BlockExclusionState::default();
        state.deferred_top_bottom_bands.push(ActiveTopBottomBand {
            owner_block: Some(1),
            page_index: 0,
            top: 20.0,
            bottom: 40.0,
        });
        state.pending_top_bottom_bands.push(PendingTopBottomBand {
            owner_block: Some(2),
            anchor_offset: 3,
            top: 30.0,
            bottom: 50.0,
        });

        state.begin_block(PaginationHint {
            keep_next: true,
            ..PaginationHint::default()
        });
        assert_eq!(state.active_top_bottom_bands.len(), 1);
        assert!(state.deferred_top_bottom_bands.is_empty());
        assert!(state.pending_top_bottom_bands.is_empty());
        assert!(state.previous_keep_next);
        assert!(state.defer_current_top_bottom_bands);

        state.deferred_top_bottom_bands.push(ActiveTopBottomBand {
            owner_block: Some(2),
            page_index: 0,
            top: 50.0,
            bottom: 70.0,
        });
        state.begin_block(PaginationHint::default());
        assert_eq!(state.active_top_bottom_bands.len(), 1);
        assert_eq!(state.deferred_top_bottom_bands.len(), 1);
        assert!(!state.previous_keep_next);
        assert!(state.defer_current_top_bottom_bands);

        state.begin_block(PaginationHint::default());
        assert_eq!(state.active_top_bottom_bands.len(), 2);
        assert!(state.deferred_top_bottom_bands.is_empty());
        assert!(!state.defer_current_top_bottom_bands);

        state.reset_boundary();
        assert!(state.pending_top_bottom_bands.is_empty());
        assert!(state.active_top_bottom_bands.is_empty());
        assert!(state.deferred_top_bottom_bands.is_empty());
        assert!(!state.previous_keep_next);
        assert!(!state.defer_current_top_bottom_bands);
    }

    #[test]
    fn oversized_keep_next_chain_starts_once_then_flows_across_pages() {
        let geom = Geom::from_setup(&PageSetup {
            width_pt: 200.0,
            height_pt: 100.0,
            margin_pt: 20.0,
            ..PageSetup::default()
        });
        let block = |index, keep_next| FlowItem::BlockStart {
            index,
            pagination: PaginationHint {
                keep_next,
                ..PaginationHint::default()
            },
        };
        for preceding in [false, true] {
            let mut items = Vec::new();
            if preceding {
                items.extend([block(0, false), line(10.0)]);
            }
            // The full 70 pt chain exceeds the 60 pt body, but its 30 pt
            // suffix fits a fresh page. Do not move that suffix independently.
            items.extend([
                block(1, true),
                line(40.0),
                block(2, true),
                line(10.0),
                block(3, false),
                line(20.0),
            ]);
            let pagination = paginate(items, geom, &SectionSetup::default());
            assert_eq!(
                page_line_counts(&pagination),
                if preceding { vec![1, 2, 1] } else { vec![2, 1] }
            );
            let first_page = usize::from(preceding);
            assert_eq!(pagination.block_pages.get(&1), Some(&first_page));
            assert_eq!(pagination.block_pages.get(&2), Some(&first_page));
            assert_eq!(pagination.block_pages.get(&3), Some(&(first_page + 1)));
        }
    }

    #[test]
    fn content_as_tall_as_the_page_always_ends() {
        const TWIP: f32 = 0.05;
        let hint = |keep_next, keep_lines, widow_control| PaginationHint {
            keep_next,
            keep_lines,
            widow_control,
            after_blank: false,
        };
        let block = |index, pagination| FlowItem::BlockStart { index, pagination };
        let anchor = || match line(14.0) {
            FlowItem::Line(line) => FlowItem::Line(LineLayout {
                char_range: Some(LineCharRange { start: 0, end: 1 }),
                ..line
            }),
            _ => unreachable!(),
        };
        let row = |cant_split, heights: &[f32]| RowLayout {
            height: heights.iter().sum(),
            cells: vec![CellBox {
                x: 0.0,
                right: 50.0,
                width: 50.0,
                lines: heights
                    .iter()
                    .map(|height| match line(*height) {
                        FlowItem::Line(line) => line,
                        _ => unreachable!(),
                    })
                    .collect(),
                insets: CellInsets::zero(),
                shading: None,
                valign: VCell::Top,
                border_edges: CellBorderEdges::outer(),
            }],
            cant_split,
            keep_next: false,
            border: TableBorderPaints::default(),
            table_id: None,
        };
        // Each flow is `height` tall; the count is how many lines it must place.
        type Flow<'a> = (&'a str, usize, Box<dyn Fn(f32) -> Vec<FlowItem> + 'a>);
        let table = |rows, header_rows| FlowItem::Table { rows, header_rows };
        let flows: Vec<Flow<'_>> = vec![
            (
                "kept with next",
                2,
                Box::new(|height| {
                    vec![
                        block(1, hint(true, false, false)),
                        line(12.0),
                        block(2, hint(false, false, false)),
                        line(height - 12.0),
                    ]
                }),
            ),
            (
                "kept lines",
                4,
                Box::new(|height| {
                    let mut items = vec![block(1, hint(false, true, false))];
                    items.extend((0..4).map(|_| line(height / 4.0)));
                    items
                }),
            ),
            (
                "widow control",
                3,
                Box::new(|height| {
                    let mut items = vec![block(1, hint(false, false, true))];
                    items.extend((0..3).map(|_| line(height / 3.0)));
                    items
                }),
            ),
            (
                "one line",
                1,
                Box::new(|height| vec![block(1, hint(false, false, true)), line(height)]),
            ),
            (
                "wrapped shape",
                3,
                Box::new(|height| {
                    vec![
                        block(1, hint(false, false, false)),
                        FlowItem::TopBottomBand {
                            top: 0.0,
                            bottom: 60.0,
                            anchor_offset: 0,
                        },
                        anchor(),
                        block(2, hint(true, false, false)),
                        line(12.0),
                        block(3, hint(false, false, false)),
                        line(height - 12.0),
                    ]
                }),
            ),
            (
                "whole row",
                1,
                Box::new(|height| vec![table(vec![row(true, &[height])], 0)]),
            ),
            (
                "split row",
                3,
                Box::new(|height| vec![table(vec![row(false, &[height / 3.0; 3])], 0)]),
            ),
            (
                "header as tall as the page",
                2,
                Box::new(|height| vec![table(vec![row(true, &[height]), row(true, &[20.0])], 1)]),
            ),
        ];

        let mut uneven_pages = 0usize;
        for page_height in [8400, 11906, 12240, 15840, 16838, 20160] {
            for top in (360..2900).step_by(97).chain([1304, 2563, 2608]) {
                for bottom in [top, 720, 794, 1134, 1417, 1440] {
                    let geom = Geom::from_setup(&PageSetup {
                        width_pt: 612.0,
                        height_pt: page_height as f32 / 20.0,
                        margin_pt: 36.0,
                        margin_top_pt: Some(top as f32 / 20.0),
                        margin_bottom_pt: Some(bottom as f32 / 20.0),
                        ..PageSetup::default()
                    });
                    let body = geom.bottom() - geom.top();
                    uneven_pages += usize::from(!fits_below(geom.top(), body, geom));
                    for height in [
                        body - TWIP,
                        body.next_down(),
                        body,
                        body.next_up(),
                        body + TWIP,
                    ] {
                        for (name, lines, flow) in &flows {
                            for (preceding, columns) in [(0, 1), (1, 1), (1, 2)] {
                                let mut items = Vec::new();
                                if preceding == 1 {
                                    items.extend([block(0, hint(false, false, false)), line(14.0)]);
                                }
                                items.extend(flow(height));
                                let setup = SectionSetup {
                                    columns: Some(columns),
                                    ..SectionSetup::default()
                                };
                                let pagination = paginate(items, geom, &setup);
                                let context = format!(
                                    "{name}, {height} pt on {page_height}/{top}/{bottom}, \
                                     {columns} columns, {preceding} before"
                                );
                                let placed = pagination
                                    .pages
                                    .iter()
                                    .flatten()
                                    .map(|placed| match &placed.item {
                                        FlowItem::Row(row) => row.cells[0].lines.len(),
                                        _ => 1,
                                    })
                                    .sum::<usize>();
                                // A header that leaves any room is drawn again above the rest.
                                let repeated = usize::from(name.starts_with("header"));
                                let expected = lines + preceding;
                                assert!(
                                    (expected..=expected + repeated).contains(&placed),
                                    "{placed} lines: {context}"
                                );
                                assert!(pagination.pages.len() <= 4, "{context}");
                                if *name == "kept with next" && height == body - TWIP {
                                    assert_eq!(
                                        pagination.block_pages.get(&1),
                                        pagination.block_pages.get(&2),
                                        "{context}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
        assert!(uneven_pages > 0, "no page size exercises the rounding");
    }

    #[test]
    fn a_kept_group_that_ends_on_the_bottom_margin_stays_whole() {
        let row = |height, keep_next| RowLayout {
            height,
            cells: vec![CellBox {
                x: 0.0,
                right: 50.0,
                width: 50.0,
                lines: vec![match line(height) {
                    FlowItem::Line(line) => line,
                    _ => unreachable!(),
                }],
                insets: CellInsets::zero(),
                shading: None,
                valign: VCell::Top,
                border_edges: CellBorderEdges::outer(),
            }],
            cant_split: true,
            keep_next,
            border: TableBorderPaints::default(),
            table_id: None,
        };
        let block = |index, keep_next| FlowItem::BlockStart {
            index,
            pagination: PaginationHint {
                keep_next,
                ..PaginationHint::default()
            },
        };
        let points = |twips: i32| twips as f32 / 20.0;
        let (mut stays, mut moves) = (0, 0);
        let mut sum_disagrees = 0;
        for (page_height, top, bottom) in
            [(15840, 2563, 1134), (16838, 1417, 1134), (12240, 1021, 737)]
        {
            let geom = Geom::from_setup(&PageSetup {
                width_pt: 612.0,
                height_pt: points(page_height),
                margin_pt: 36.0,
                margin_top_pt: Some(points(top)),
                margin_bottom_pt: Some(points(bottom)),
                ..PageSetup::default()
            });
            let body = page_height - top - bottom;
            for caption in (201..320).step_by(7) {
                for height in (311..900).step_by(37) {
                    // Text, then a caption and rows that end exactly on the bottom margin.
                    let rows = (body - caption) / height;
                    let above = (body - caption) % height + height * (rows / 3);
                    let heights = vec![points(height); (rows - rows / 3) as usize];
                    let last = heights.len() - 1;
                    let steps = || {
                        std::iter::once(points(caption))
                            .chain(heights.iter().copied())
                            .map(PlacedStep::solid)
                    };
                    let y = geom.top() + points(above);
                    let fits = group_fits_below(y, steps(), geom);
                    let sum = steps().map(|step| step.advance).sum::<f32>();
                    sum_disagrees += usize::from(fits != fits_below(y, sum, geom));
                    let items = vec![
                        block(0, false),
                        line(points(above)),
                        block(1, true),
                        line(points(caption)),
                        block(2, false),
                        FlowItem::Table {
                            rows: heights
                                .iter()
                                .enumerate()
                                .map(|(index, height)| row(*height, index < last))
                                .collect(),
                            header_rows: 0,
                        },
                    ];
                    let pagination = paginate(items, geom, &SectionSetup::default());
                    let placed = pagination.pages.iter().map(Vec::len).collect::<Vec<_>>();
                    let expected = if fits {
                        vec![heights.len() + 2]
                    } else {
                        vec![1, heights.len() + 1]
                    };
                    stays += usize::from(fits);
                    moves += usize::from(!fits);
                    assert_eq!(placed, expected, "{page_height} {caption} {height}");
                }
            }
        }
        assert!(stays > 0 && moves > 0 && sum_disagrees > 0);
    }

    #[test]
    fn a_kept_group_as_tall_as_the_page_fits_only_without_rounding_up() {
        let block = |index, keep_next| FlowItem::BlockStart {
            index,
            pagination: PaginationHint {
                keep_next,
                ..PaginationHint::default()
            },
        };
        // Page height and margins in twips. The body heights are exact in twips, but the
        // second page's do not add up in `f32`, so its full-page group is one step too
        // tall: it starts on a fresh page and breaks there, as an oversized one does.
        for (page_height, top, bottom, shorter_by, expected) in [
            (15840, 1440, 1440, 1, vec![1, 2]),
            (15840, 1440, 1440, 0, vec![1, 2]),
            (15840, 1440, 1440, -1, vec![1, 1, 1]),
            (15840, 2563, 1134, 1, vec![1, 2]),
            (15840, 2563, 1134, 0, vec![1, 1, 1]),
            (15840, 2563, 1134, -1, vec![1, 1, 1]),
        ] {
            let points = |twips: i32| twips as f32 / 20.0;
            let geom = Geom::from_setup(&PageSetup {
                width_pt: 612.0,
                height_pt: points(page_height),
                margin_pt: 36.0,
                margin_top_pt: Some(points(top)),
                margin_bottom_pt: Some(points(bottom)),
                ..PageSetup::default()
            });
            let rest = page_height - top - bottom - 240 - shorter_by;
            let items = vec![
                block(0, false),
                line(14.0),
                block(1, true),
                line(points(240)),
                block(2, false),
                line(points(rest)),
            ];
            let pagination = paginate(items, geom, &SectionSetup::default());
            assert_eq!(
                page_line_counts(&pagination),
                expected,
                "{page_height}/{top}/{bottom}, {shorter_by} twips shorter"
            );
        }
    }

    #[test]
    fn an_untouched_column_is_never_left_for_another() {
        let geom = Geom::from_setup(&PageSetup {
            width_pt: 200.0,
            height_pt: 100.0,
            margin_pt: 20.0,
            ..PageSetup::default()
        });
        for (height, content, bands, pages_after) in [
            (60.0, false, 0, 1),
            (60.0, true, 0, 2),
            (61.0, false, 0, 1),
            (61.0, true, 0, 2),
            (f32::NAN, false, 0, 1),
            (f32::NAN, true, 0, 2),
            // A band leaves too little room on its own page only.
            (60.0, false, 1, 2),
        ] {
            let mut pages: Pages = vec![Vec::new()];
            let mut cursor = FlowCursor::new(geom, Some(1), None, None, false);
            if content {
                cursor.y += 10.0;
                cursor.column_nonempty = true;
            }
            let band = ActiveTopBottomBand {
                owner_block: None,
                page_index: 0,
                top: geom.top(),
                bottom: geom.top() + 5.0,
            };
            move_to_fresh_column_for_required_height(
                &mut pages,
                &mut cursor,
                height,
                geom,
                &[band][..bands],
            );
            assert_eq!(pages.len(), pages_after, "{height} {content} {bands}");
            assert_eq!(cursor.y, geom.top());
        }
    }

    #[test]
    fn keep_next_admission_preserves_fitting_groups_and_boundary_controls() {
        let geom = Geom::from_setup(&PageSetup {
            width_pt: 200.0,
            height_pt: 100.0,
            margin_pt: 20.0,
            ..PageSetup::default()
        });
        let block = |index, keep_next| FlowItem::BlockStart {
            index,
            pagination: PaginationHint {
                keep_next,
                ..PaginationHint::default()
            },
        };
        for boundary in [
            None,
            Some(FlowItem::PaginationBoundary),
            Some(FlowItem::PageBreak),
        ] {
            let mut items = vec![block(0, false), line(10.0), block(1, true), line(40.0)];
            let separates_chain = boundary.is_some();
            if let Some(boundary) = boundary {
                items.push(boundary);
            }
            items.extend([
                block(2, true),
                line(10.0),
                block(3, false),
                line(20.0),
                block(4, true),
                line(20.0),
                block(5, false),
                line(30.0),
            ]);
            let pagination = paginate(items, geom, &SectionSetup::default());
            assert_eq!(
                page_line_counts(&pagination),
                if separates_chain {
                    vec![2, 2, 2]
                } else {
                    vec![1, 2, 1, 2]
                }
            );
            let final_page = if separates_chain { 2 } else { 3 };
            assert_eq!(pagination.block_pages.get(&4), Some(&final_page));
            assert_eq!(pagination.block_pages.get(&5), Some(&final_page));
        }
    }

    #[test]
    fn block_start_admission_moves_keep_chain_and_initializes_owners() {
        let geom = Geom::from_section(&SectionSetup {
            page: PageSetup {
                width_pt: 200.0,
                height_pt: 100.0,
                margin_pt: 20.0,
                ..PageSetup::default()
            },
            ..SectionSetup::default()
        });
        let pagination = PaginationHint {
            keep_next: true,
            ..PaginationHint::default()
        };
        let metrics = vec![
            Some(BlockPaginationMetrics {
                pagination,
                next_start: Some(2),
                line_heights: vec![30.0],
                line_fit_heights: vec![30.0],
                first_line_extent: 30.0,
                last_line_extent: 30.0,
                total_height: 30.0,
                gap_above: 0.0,
                gap_below: 0.0,
                is_paragraph: true,
                table: None,
            }),
            None,
            Some(BlockPaginationMetrics {
                pagination: PaginationHint::default(),
                next_start: None,
                line_heights: vec![20.0],
                line_fit_heights: vec![20.0],
                first_line_extent: 20.0,
                last_line_extent: 20.0,
                total_height: 20.0,
                gap_above: 0.0,
                gap_below: 0.0,
                is_paragraph: true,
                table: None,
            }),
        ];
        let columns = vec![Some(1); metrics.len()];
        let mut pages: Pages = vec![Vec::new()];
        let mut track = ActivePlacementTrack::new(geom, Some(1), None, None, false);
        track.cursor.y = 40.0;
        track.cursor.column_nonempty = true;
        let mut projection = BlockProjectionState::default();
        projection.mark_pending(5);
        let mut cursor = BlockPlacementCursor::default();
        let mut exclusions = BlockExclusionState::default();

        admit_block_start(
            &mut pages,
            &mut track,
            &mut projection,
            &mut cursor,
            &mut exclusions,
            BlockStartAdmission {
                item_index: 0,
                block_index: 7,
                pagination,
                metric: metrics[0].as_ref(),
                block_metrics: &metrics,
                columns_by_item: &columns,
            },
        );

        assert_eq!(pages.len(), 2);
        assert_eq!(track.cursor.y, geom.top());
        assert_eq!(projection.block_pages.get(&5), Some(&0));
        assert_eq!(projection.pending_block, Some(7));
        assert_eq!(cursor.current_block, Some(7));
        assert_eq!(cursor.current_block_start, Some(0));
        assert!(exclusions.previous_keep_next);
        assert!(exclusions.defer_current_top_bottom_bands);
    }

    #[test]
    fn streamed_body_metrics_match_the_legacy_scan_for_mixed_entries() {
        let first = page_field_paragraph("1");
        let broken = page_field_paragraph("2");
        let trailing = page_field_paragraph("3");
        let geom = Geom::from_setup(&PageSetup::default());
        let mut capture = LayoutCapture::page_fields();
        let first_indices = reserve_paragraph_page_fields(&first, &mut capture);
        let broken_indices = reserve_paragraph_page_fields(&broken, &mut capture);
        let trailing_indices = reserve_paragraph_page_fields(&trailing, &mut capture);
        let request = |paragraph, page_field_indices| ParagraphFlowRequest {
            paragraph,
            marker: None,
            tab_stops: &[],
            column_break_offsets: &[],
            default_tab_stop_pt: None,
            line_spacing_hint: None,
            geom,
            page_field_indices,
        };
        let mut flow = BodyFlowQueue::default();
        flow.push_ready(FlowItem::PaginationBoundary);
        flow.push_ready(FlowItem::BlockStart {
            index: 0,
            pagination: PaginationHint {
                keep_next: true,
                ..PaginationHint::default()
            },
        });
        flow.push_ready(FlowItem::Gap(2.0));
        flow.push_paragraph(request(&first, first_indices));
        flow.push_ready(FlowItem::Gap(3.0));
        flow.push_ready(FlowItem::BlockStart {
            index: 1,
            pagination: PaginationHint::default(),
        });
        flow.push_ready(FlowItem::Table {
            rows: Vec::new(),
            header_rows: 0,
        });
        flow.push_ready(FlowItem::BlockStart {
            index: 2,
            pagination: PaginationHint::default(),
        });
        flow.push_ready(FlowItem::PageBreak);
        flow.push_paragraph(request(&broken, broken_indices));
        flow.push_ready(FlowItem::PaginationBoundary);
        flow.push_ready(FlowItem::Gap(99.0));
        flow.push_ready(FlowItem::BlockStart {
            index: 3,
            pagination: PaginationHint::default(),
        });
        flow.push_paragraph(request(&trailing, trailing_indices));
        flow.push_ready(FlowItem::Gap(4.0));

        let mut font_cx = strict_font_context(rwml_fonts::noto_sans_kr_subset().to_vec());
        let mut layout_cx: LayoutContext<rgb::Color> = LayoutContext::new();
        let mut font_cache = HashMap::new();
        let mut text_cx = TextCx {
            font_cx: &mut font_cx,
            layout_cx: &mut layout_cx,
            font_cache: &mut font_cache,
        };
        let lowered = lower_body_flow_entries_with_metrics(flow, &mut text_cx, &mut capture);
        let scanned = block_pagination_metrics(&lowered.items);

        assert_eq!(
            metric_snapshots(&lowered.block_metrics),
            metric_snapshots(&scanned)
        );
        assert_eq!(
            dynamic_page_field_indices(&lowered.items),
            vec![Some(0), Some(1), Some(2)]
        );
        assert_eq!(capture.page_fields, vec![None, None, None]);
    }

    #[test]
    fn lowered_body_flow_retains_requests_with_exact_fallback_ranges() {
        let first = Paragraph {
            runs: vec![Run {
                text: "alpha".to_string(),
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let second = Paragraph {
            runs: vec![Run {
                text: "beta".to_string(),
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let first_breaks = [first.text().chars().count()];
        let geom = Geom::from_setup(&PageSetup::default());
        let mut flow = BodyFlowQueue::default();
        flow.push_ready(FlowItem::PageBreak);
        flow.push_paragraph(ParagraphFlowRequest {
            paragraph: &first,
            marker: Some(std::borrow::Cow::Owned("1.".to_string())),
            tab_stops: &[],
            column_break_offsets: &first_breaks,
            default_tab_stop_pt: None,
            line_spacing_hint: None,
            geom,
            page_field_indices: None,
        });
        flow.push_ready(FlowItem::Gap(3.0));
        flow.push_paragraph(ParagraphFlowRequest {
            paragraph: &second,
            marker: Some(std::borrow::Cow::Owned("2.".to_string())),
            tab_stops: &[],
            column_break_offsets: &[],
            default_tab_stop_pt: None,
            line_spacing_hint: None,
            geom,
            page_field_indices: None,
        });

        let mut font_cx = strict_font_context(rwml_fonts::noto_sans_kr_subset().to_vec());
        let mut layout_cx: LayoutContext<rgb::Color> = LayoutContext::new();
        let mut font_cache = HashMap::new();
        let mut text_cx = TextCx {
            font_cx: &mut font_cx,
            layout_cx: &mut layout_cx,
            font_cache: &mut font_cache,
        };
        let mut capture = LayoutCapture::default();

        let lowered = lower_body_flow_entries_with_metrics(flow, &mut text_cx, &mut capture);

        assert_eq!(lowered.paragraphs.len(), 2);
        assert!(std::ptr::eq(
            lowered.paragraphs[0].request.paragraph,
            &first
        ));
        assert_eq!(lowered.paragraphs[0].request.marker.as_deref(), Some("1."));
        assert_eq!(lowered.paragraphs[0].item_range, 1..3);
        assert!(matches!(lowered.items[1], FlowItem::Line(_)));
        assert!(matches!(lowered.items[2], FlowItem::ColumnBreak));
        assert!(matches!(lowered.items[3], FlowItem::Gap(gap) if gap == 3.0));
        assert!(std::ptr::eq(
            lowered.paragraphs[1].request.paragraph,
            &second
        ));
        assert_eq!(lowered.paragraphs[1].request.marker.as_deref(), Some("2."));
        assert_eq!(lowered.paragraphs[1].item_range, 4..5);
        assert!(matches!(lowered.items[4], FlowItem::Line(_)));
    }

    #[test]
    fn lowered_body_flow_binds_table_source_to_exact_eager_item() {
        let table = Table::default();
        let final_section = SectionSetup::default();
        let geom = Geom::from_section(&final_section);
        let capture_start = LayoutCaptureCheckpoint {
            collect_page_fields: true,
            page_field_count: 4,
            next_table_id: 2,
        };
        let capture_end = LayoutCaptureCheckpoint {
            next_table_id: 3,
            ..capture_start
        };
        let mut flow = BodyFlowQueue::default();
        flow.push_ready(FlowItem::PageBreak);
        flow.push_ready(FlowItem::Table {
            rows: Vec::new(),
            header_rows: 0,
        });
        flow.retain_table(TableFlowRequest {
            table: &table,
            pagination: TablePaginationView::default(),
            geom,
            lists_before: ListState::default(),
            lists_after: ListState::default(),
            capture_start,
            capture_end,
        });
        flow.push_ready(FlowItem::Gap(3.0));

        let mut font_cx = strict_font_context(rwml_fonts::noto_sans_kr_subset().to_vec());
        let mut layout_cx: LayoutContext<rgb::Color> = LayoutContext::new();
        let mut font_cache = HashMap::new();
        let mut text_cx = TextCx {
            font_cx: &mut font_cx,
            layout_cx: &mut layout_cx,
            font_cache: &mut font_cache,
        };
        let mut capture = LayoutCapture::default();
        let lowered = lower_body_flow_entries_with_metrics(flow, &mut text_cx, &mut capture);

        assert_eq!(lowered.tables.len(), 1);
        assert_eq!(lowered.tables[0].item_index, 1);
        assert!(std::ptr::eq(lowered.tables[0].request.table, &table));
        assert!(matches!(lowered.items[0], FlowItem::PageBreak));
        assert!(matches!(lowered.items[1], FlowItem::Table { .. }));
        assert!(matches!(lowered.items[2], FlowItem::Gap(gap) if gap == 3.0));

        let plan = PaginationPlan::with_paragraphs(
            lowered.items,
            Some(lowered.block_metrics),
            lowered.paragraphs,
            lowered.tables,
            geom,
            &final_section,
            None,
            None,
            false,
        );
        assert!(plan.retained_tables_are_valid());
        assert_eq!(plan.tables[0].item_index, 1);
        assert!(std::ptr::eq(plan.tables[0].request.table, &table));
    }

    #[test]
    fn retained_table_replay_isolatedly_matches_layout_and_side_effects() {
        let paragraph = Paragraph {
            props: ParaProps {
                list: Some(ListInfo {
                    level: 0,
                    ordered: true,
                    label: String::new(),
                }),
                ..ParaProps::default()
            },
            runs: vec![Run {
                text: "1".to_string(),
                field: FieldRole::Simple {
                    instruction: "PAGE".to_string(),
                },
                ..Run::default()
            }],
        };
        let table = Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(paragraph)],
                    ..Cell::default()
                }],
            }],
            ..Table::default()
        };
        let rows = vec![TableRowPaginationHint::cant_split(false)];
        let cells = vec![vec![vec![Some(PaginationHint {
            keep_lines: true,
            ..PaginationHint::default()
        })]]];
        let cell_line_spacing = vec![vec![vec![Some(LineSpacingHint::AtLeast(13.0))]]];
        let nested = vec![vec![vec![None]]];
        let cell_tabs = vec![vec![vec![vec![TabStop {
            position_pt: 24.0,
            alignment: TabAlignment::Left,
            leader: TabLeader::Dot,
        }]]]];
        let pagination = TablePaginationView {
            rows: Some(&rows),
            cells: Some(&cells),
            cell_line_spacing: Some(&cell_line_spacing),
            nested: Some(&nested),
            cell_tabs: Some(&cell_tabs),
            default_tab_stop_pt: Some(36.0),
            headers_break_alone: false,
            fresh_height: None,
            depth: 0,
        };
        let geom = Geom::from_setup(&PageSetup::default());
        let mut font_cx = strict_font_context(rwml_fonts::noto_sans_kr_subset().to_vec());
        let mut layout_cx: LayoutContext<rgb::Color> = LayoutContext::new();
        let mut font_cache = HashMap::new();
        let mut text_cx = TextCx {
            font_cx: &mut font_cx,
            layout_cx: &mut layout_cx,
            font_cache: &mut font_cache,
        };
        let mut capture = LayoutCapture::page_fields();
        capture.register_page_field();
        capture.register_page_field();
        let capture_start = capture.checkpoint();
        let mut lists = ListState::default();
        lists.counters[0] = 3;
        let lists_before = lists.clone();
        let mut eager = Vec::new();

        layout_table_with_row_pagination_and_lists(
            &table,
            &mut eager,
            geom,
            &mut text_cx,
            &mut capture,
            pagination,
            &mut lists,
        );
        let capture_end = capture.checkpoint();
        let lists_after = lists.clone();
        let retained = RetainedTableFlow {
            request: TableFlowRequest {
                table: &table,
                pagination,
                geom,
                lists_before,
                lists_after,
                capture_start,
                capture_end,
            },
            item_index: 0,
        };
        let caller_capture = capture.checkpoint();

        assert!(retained_table_replays_eager(
            &retained,
            &eager,
            &mut text_cx
        ));
        assert_eq!(capture.checkpoint(), caller_capture);
        assert_eq!(capture_start.page_field_count, 2);
        assert_eq!(capture_end.page_field_count, 3);
        assert_eq!(capture_start.next_table_id, 0);
        assert_eq!(capture_end.next_table_id, 1);
        assert_eq!(retained.request.lists_before.counters[0], 3);
        assert_eq!(retained.request.lists_after.counters[0], 4);
        let FlowItem::Table { rows, .. } = &eager[0] else {
            unreachable!("eager table")
        };
        let dynamic_indices = rows[0].cells[0].lines[0]
            .runs
            .iter()
            .filter_map(|run| run.dynamic.as_ref())
            .map(|dynamic| dynamic.page_field_index)
            .collect::<Vec<_>>();
        assert_eq!(dynamic_indices, vec![Some(2)]);
    }

    #[test]
    fn pagination_plan_transports_retained_paragraph_fallbacks() {
        let paragraph = Paragraph {
            runs: vec![Run {
                text: "body".to_string(),
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let final_section = SectionSetup::default();
        let geom = Geom::from_section(&final_section);
        let request_geom = Geom::from_setup(&PageSetup {
            width_pt: final_section.page.width_pt + 100.0,
            ..final_section.page
        });
        let mut flow = BodyFlowQueue::default();
        flow.push_ready(FlowItem::Gap(2.0));
        flow.push_paragraph(ParagraphFlowRequest {
            paragraph: &paragraph,
            marker: Some(std::borrow::Cow::Owned("7.".to_string())),
            tab_stops: &[],
            column_break_offsets: &[],
            default_tab_stop_pt: None,
            line_spacing_hint: None,
            geom: request_geom,
            page_field_indices: None,
        });

        let mut font_cx = strict_font_context(rwml_fonts::noto_sans_kr_subset().to_vec());
        let mut layout_cx: LayoutContext<rgb::Color> = LayoutContext::new();
        let mut font_cache = HashMap::new();
        let mut text_cx = TextCx {
            font_cx: &mut font_cx,
            layout_cx: &mut layout_cx,
            font_cache: &mut font_cache,
        };
        let mut capture = LayoutCapture::default();
        let lowered = lower_body_flow_entries_with_metrics(flow, &mut text_cx, &mut capture);
        let plan = PaginationPlan::with_paragraphs(
            lowered.items,
            Some(lowered.block_metrics),
            lowered.paragraphs,
            lowered.tables,
            geom,
            &final_section,
            None,
            None,
            false,
        );

        assert_eq!(plan.items.len(), 2);
        assert_eq!(plan.geometries_by_item.len(), plan.items.len());
        assert_eq!(plan.block_metrics.len(), plan.items.len());
        assert_eq!(plan.paragraphs.len(), 1);
        assert!(std::ptr::eq(
            plan.paragraphs[0].request.paragraph,
            &paragraph
        ));
        assert_eq!(plan.paragraphs[0].request.marker.as_deref(), Some("7."));
        assert_eq!(plan.paragraphs[0].item_range, 1..2);
        assert!(plan.geometries_by_item[1] != request_geom);
        assert!(plan.retained_paragraphs_are_valid());

        let pagination = paginate_plan(plan, geom, &final_section, None, false);
        assert_eq!(page_line_counts(&pagination), vec![1]);
    }

    #[test]
    fn paragraph_fragment_classification_accepts_supported_request_state() {
        let paragraph = Paragraph {
            runs: vec![
                Run {
                    text: "hidden".to_string(),
                    props: CharProps {
                        hidden: true,
                        ..CharProps::default()
                    },
                    ..Run::default()
                },
                Run {
                    text: "A\t".to_string(),
                    ..Run::default()
                },
                Run {
                    text: "1".to_string(),
                    field: FieldRole::Simple {
                        instruction: "PAGE".to_string(),
                    },
                    ..Run::default()
                },
            ],
            ..Paragraph::default()
        };
        let tab_stops = [TabStop {
            position_pt: 45.0,
            alignment: TabAlignment::Left,
            leader: TabLeader::Dot,
        }];
        let pagination = PaginationHint {
            keep_next: true,
            keep_lines: true,
            widow_control: true,
            after_blank: false,
        };
        let final_section = SectionSetup::default();
        let geom = Geom::from_section(&final_section);
        let request_geom = geom.with_content_width(geom.content_w() - 100.0);
        let mut capture = LayoutCapture::page_fields();
        let page_field_indices = reserve_paragraph_page_fields(&paragraph, &mut capture);
        let mut flow = BodyFlowQueue::default();
        flow.push_ready(FlowItem::BlockStart {
            index: 0,
            pagination,
        });
        flow.push_paragraph(ParagraphFlowRequest {
            paragraph: &paragraph,
            marker: Some(std::borrow::Cow::Owned("7.".to_string())),
            tab_stops: &tab_stops,
            column_break_offsets: &[],
            default_tab_stop_pt: Some(DEFAULT_TAB_STOP_PT),
            line_spacing_hint: Some(LineSpacingHint::AtLeast(14.0)),
            geom: request_geom,
            page_field_indices,
        });

        let mut font_cx = strict_font_context(rwml_fonts::noto_sans_kr_subset().to_vec());
        let mut layout_cx: LayoutContext<rgb::Color> = LayoutContext::new();
        let mut font_cache = HashMap::new();
        let mut text_cx = TextCx {
            font_cx: &mut font_cx,
            layout_cx: &mut layout_cx,
            font_cache: &mut font_cache,
        };
        let lowered = lower_body_flow_entries_with_metrics(flow, &mut text_cx, &mut capture);
        let plan = PaginationPlan::with_paragraphs(
            lowered.items,
            Some(lowered.block_metrics),
            lowered.paragraphs,
            lowered.tables,
            geom,
            &final_section,
            None,
            None,
            false,
        );

        assert_eq!(plan.paragraphs.len(), 1);
        assert_eq!(plan.paragraphs[0].request.marker.as_deref(), Some("7."));
        assert_eq!(plan.paragraphs[0].request.tab_stops, &tab_stops);
        assert_eq!(
            plan.paragraphs[0].request.line_spacing_hint,
            Some(LineSpacingHint::AtLeast(14.0))
        );
        assert!(plan.geometries_by_item[plan.paragraphs[0].item_range.start] != request_geom);
        assert_eq!(dynamic_page_field_indices(&plan.items), vec![Some(0)]);
        assert_eq!(
            plan.paragraphs[0].classification,
            ParagraphFragmentClassification::Candidate(ParagraphFragmentCandidate {
                block_start_index: 0,
                pagination,
            })
        );
    }

    #[test]
    fn paragraph_fragment_classification_keeps_breaks_and_media_on_fallback() {
        let broken = Paragraph {
            runs: vec![Run {
                text: "column".to_string(),
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let media = Paragraph {
            runs: vec![Run {
                text: "media".to_string(),
                image: Some(Image {
                    alt: Some("missing bytes".to_string()),
                    ..Image::default()
                }),
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let broken_offsets = [broken.text().chars().count()];
        let final_section = SectionSetup::default();
        let geom = Geom::from_section(&final_section);
        let request = |paragraph, column_break_offsets| ParagraphFlowRequest {
            paragraph,
            marker: None,
            tab_stops: &[],
            column_break_offsets,
            default_tab_stop_pt: None,
            line_spacing_hint: None,
            geom,
            page_field_indices: None,
        };
        let mut flow = BodyFlowQueue::default();
        flow.push_ready(FlowItem::BlockStart {
            index: 0,
            pagination: PaginationHint::default(),
        });
        flow.push_paragraph(request(&broken, &broken_offsets));
        flow.push_ready(FlowItem::BlockStart {
            index: 1,
            pagination: PaginationHint::default(),
        });
        flow.push_paragraph(request(&media, &[]));

        let mut font_cx = strict_font_context(rwml_fonts::noto_sans_kr_subset().to_vec());
        let mut layout_cx: LayoutContext<rgb::Color> = LayoutContext::new();
        let mut font_cache = HashMap::new();
        let mut text_cx = TextCx {
            font_cx: &mut font_cx,
            layout_cx: &mut layout_cx,
            font_cache: &mut font_cache,
        };
        let mut capture = LayoutCapture::default();
        let lowered = lower_body_flow_entries_with_metrics(flow, &mut text_cx, &mut capture);
        let plan = PaginationPlan::with_paragraphs(
            lowered.items,
            Some(lowered.block_metrics),
            lowered.paragraphs,
            lowered.tables,
            geom,
            &final_section,
            None,
            None,
            false,
        );

        assert_eq!(plan.paragraphs.len(), 2);
        assert_eq!(
            plan.paragraphs[0].classification,
            ParagraphFragmentClassification::EagerFallback(
                ParagraphFragmentFallbackReason::ColumnBreak,
            )
        );
        assert_eq!(
            plan.paragraphs[1].classification,
            ParagraphFragmentClassification::EagerFallback(
                ParagraphFragmentFallbackReason::InlineMedia,
            )
        );
    }

    #[test]
    fn line_admission_moves_track_and_projects_source_state() {
        let geom = Geom::from_section(&SectionSetup {
            page: PageSetup {
                width_pt: 200.0,
                height_pt: 100.0,
                margin_pt: 20.0,
                ..PageSetup::default()
            },
            ..SectionSetup::default()
        });
        let FlowItem::Line(mut source_line) = line(10.0) else {
            unreachable!("line helper")
        };
        source_line.char_range = Some(LineCharRange { start: 0, end: 5 });
        let mut pages: Pages = vec![Vec::new()];
        let mut track = ActivePlacementTrack::new(geom, Some(1), None, None, false);
        track.cursor.y = 75.0;
        track.cursor.column_nonempty = true;
        let mut projection = BlockProjectionState::default();
        projection.mark_pending(3);
        let mut block_cursor = BlockPlacementCursor::default();
        block_cursor.begin(3, 0);
        let mut exclusions = BlockExclusionState::default();
        exclusions.push_pending(Some(3), 4, 30.0, 40.0, geom);

        admit_line(
            &mut pages,
            &mut track,
            &mut projection,
            &mut block_cursor,
            &mut exclusions,
            LineAdmission {
                line: source_line,
                block_metric: None,
            },
        );

        assert_eq!(pages.len(), 2);
        assert!(pages[0].is_empty());
        assert_eq!(pages[1].len(), 1);
        assert!((pages[1][0].top - geom.top()).abs() < 0.01);
        assert!(matches!(pages[1][0].item, FlowItem::Line(_)));
        assert!((track.cursor.y - (geom.top() + 10.0)).abs() < 0.01);
        assert_eq!(projection.block_pages.get(&3), Some(&1));
        assert_eq!(
            projection.block_line_pages.get(&3),
            Some(&vec![BlockLinePage {
                page_index: 1,
                range: LineCharRange { start: 0, end: 5 },
            }])
        );
        assert_eq!(projection.block_line_widths.get(&3), Some(&vec![160.0]));
        assert_eq!(block_cursor.current_line_index, 1);
        assert!(exclusions.pending_top_bottom_bands.is_empty());
        assert_eq!(exclusions.active_top_bottom_bands.len(), 1);
        assert_eq!(exclusions.active_top_bottom_bands[0].page_index, 1);
    }

    #[test]
    fn pagination_item_cursor_preserves_eager_order_and_skips_exact_span() {
        let empty = Paragraph::default();
        let candidate = Paragraph {
            runs: vec![Run {
                text: "candidate".to_string(),
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let broken = Paragraph {
            runs: vec![Run {
                text: "broken".to_string(),
                ..Run::default()
            }],
            ..Paragraph::default()
        };
        let broken_offsets = [broken.text().chars().count()];
        let geom = Geom::from_setup(&PageSetup::default());
        let request = |paragraph, column_break_offsets| ParagraphFlowRequest {
            paragraph,
            marker: None,
            tab_stops: &[],
            column_break_offsets,
            default_tab_stop_pt: None,
            line_spacing_hint: None,
            geom,
            page_field_indices: None,
        };
        let paragraphs = vec![
            PlannedParagraphFlow {
                request: request(&candidate, &[]),
                item_range: 1..3,
                classification: ParagraphFragmentClassification::Candidate(
                    ParagraphFragmentCandidate {
                        block_start_index: 0,
                        pagination: PaginationHint::default(),
                    },
                ),
            },
            PlannedParagraphFlow {
                request: request(&empty, &[]),
                item_range: 3..3,
                classification: ParagraphFragmentClassification::EagerFallback(
                    ParagraphFragmentFallbackReason::NoVisibleText,
                ),
            },
            PlannedParagraphFlow {
                request: request(&broken, &broken_offsets),
                item_range: 5..7,
                classification: ParagraphFragmentClassification::EagerFallback(
                    ParagraphFragmentFallbackReason::ColumnBreak,
                ),
            },
        ];
        let items = || {
            vec![
                FlowItem::BlockStart {
                    index: 0,
                    pagination: PaginationHint::default(),
                },
                line(10.0),
                line(11.0),
                FlowItem::Gap(2.0),
                FlowItem::BlockStart {
                    index: 1,
                    pagination: PaginationHint::default(),
                },
                line(12.0),
                FlowItem::ColumnBreak,
                FlowItem::PageBreak,
            ]
        };
        let kind = |item: &FlowItem| match item {
            FlowItem::BlockStart { .. } => "block",
            FlowItem::Line(_) => "line",
            FlowItem::Gap(_) => "gap",
            FlowItem::ColumnBreak => "column-break",
            FlowItem::PageBreak => "page-break",
            _ => "other",
        };

        let mut eager = PaginationItemCursor::new(items(), &paragraphs);
        let mut eager_snapshot = Vec::new();
        while let Some(item) = eager.next_item() {
            eager_snapshot.push((item.item_index, kind(&item.item), item.paragraph_index));
        }
        assert_eq!(
            eager_snapshot,
            vec![
                (0, "block", None),
                (1, "line", Some(0)),
                (2, "line", None),
                (3, "gap", None),
                (4, "block", None),
                (5, "line", Some(2)),
                (6, "column-break", None),
                (7, "page-break", None),
            ]
        );

        let mut skipped = PaginationItemCursor::new(items(), &paragraphs);
        assert!(!skipped.skip_paragraph_fallback(0));
        assert_eq!(skipped.next_item().expect("block").item_index, 0);
        let start = skipped.next_item().expect("candidate start");
        assert_eq!((start.item_index, start.paragraph_index), (1, Some(0)));
        assert!(skipped.skip_paragraph_fallback(0));
        let mut remaining = Vec::new();
        while let Some(item) = skipped.next_item() {
            remaining.push((item.item_index, kind(&item.item), item.paragraph_index));
        }
        assert_eq!(
            remaining,
            vec![
                (3, "gap", None),
                (4, "block", None),
                (5, "line", Some(2)),
                (6, "column-break", None),
                (7, "page-break", None),
            ]
        );
    }
}
