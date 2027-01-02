//! Table (`w:tbl`) parsing, merge resolution, style inheritance, and grid
//! width normalization.

use super::*;

/// Read a `<w:tbl>` and resolve merges into a [`Table`].
#[inline]
pub(super) fn read_table_block(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    need_return_hints: bool,
) -> Option<(Block, Option<TablePaginationHints>)> {
    ctx.suspend_block_captures();
    let (table, pagination) = read_table(r, ctx, depth);
    ctx.resume_block_captures();
    if table.rows.is_empty() {
        ctx.capture_empty_table_block();
        None
    } else {
        let returned = if need_return_hints {
            ctx.capture_table_block_hints(pagination)
        } else {
            let _ = ctx.capture_table_block_hints(pagination);
            None
        };
        Some((Block::Table(table), returned))
    }
}

pub(super) fn read_table(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
) -> (Table, TablePaginationHints) {
    if depth > MAX_TABLE_START_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return (Table::default(), TablePaginationHints::default());
    }
    let mut rows: Vec<RowRaw> = Vec::new();
    let mut props = TableProps::default();
    let mut grid_widths = Vec::new();
    loop {
        if ctx.text_budget_exceeded() {
            break;
        }
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"tblPr" => props = read_tblpr(r),
                b"tblGrid" => grid_widths = read_tbl_grid(r).unwrap_or_default(),
                b"tr" => rows.push(read_row(r, ctx, depth)),
                b"AlternateContent" => rows.extend(read_table_alternate_content_rows(
                    r,
                    ctx,
                    depth + 1,
                    &mut props,
                )),
                name if is_current_table_structural_wrapper(name) => {}
                _ => skip_subtree(r),
            },
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"tbl" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let row_count = rows.len();
    let table_look = props.look.unwrap_or_else(TableLook::word_default);
    let row_band_size = props
        .row_band_size
        .or_else(|| ctx.styles.table_row_band_size(props.style_id.as_deref()))
        // Word uses zero, rather than ECMA-376's one, when the property is omitted.
        .unwrap_or(0);
    let col_band_size = props
        .col_band_size
        .or_else(|| ctx.styles.table_col_band_size(props.style_id.as_deref()))
        // Word also uses zero for an omitted column-band size.
        .unwrap_or(0);
    let style_geometry = ctx.styles.table_geometry(props.style_id.as_deref());
    if !props.fixed_layout_declared {
        props.fixed_layout = style_geometry.fixed_layout.unwrap_or(props.fixed_layout);
    }
    if !props.bidi_visual_declared {
        props.bidi_visual = style_geometry.bidi_visual.unwrap_or(props.bidi_visual);
    }
    let widest_row = rows
        .iter()
        .map(|row| {
            #[cfg(test)]
            crate::util::work::add(crate::util::work::Work::MeasuredRows, 1);
            row.cells.iter().fold(0usize, |width, cell| {
                width.saturating_add(cell.col_span as usize)
            })
        })
        .max()
        .unwrap_or(0);
    let column_count = grid_widths.len().max(widest_row);
    let row_regions: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(index, row)| {
            row.props.style_regions.unwrap_or_else(|| {
                table_look.row_regions(
                    index,
                    row_count,
                    row_band_size,
                    col_band_size,
                    column_count,
                    row.props.header.unwrap_or(false),
                    props.bidi_visual,
                )
            })
        })
        .collect();
    let row_pagination = rows
        .iter()
        .zip(&row_regions)
        .map(|(row, &regions)| {
            let style_cant_split = ctx
                .styles
                .table_row_cant_split_for_regions(props.style_id.as_deref(), regions);
            let style_height = ctx
                .styles
                .table_row_height_for_regions(props.style_id.as_deref(), regions);
            let keep_next = row.cells.first().is_some_and(|cell| cell.leading_keep_next);
            row.props
                .pagination(style_cant_split, style_height, keep_next)
        })
        .collect();
    let style_cell_props = ctx.styles.table_cell_props(props.style_id.as_deref());
    // A table style's geometry fills in only what the table left unset.
    props.width_pct = props.width_pct.or(style_geometry.width_pct);
    props.indent_twips = props.indent_twips.or(style_geometry.indent_twips);
    props.align = props.align.or(style_geometry.align);
    // A table style's borders apply unless the table declares its own.
    if !props.borders_declared {
        if let Some(borders) = ctx.styles.table_borders(props.style_id.as_deref()) {
            props.border_color = borders.0;
            props.border_colors = borders.1;
            props.border_size_eighths = borders.2;
            props.border_sizes = borders.3;
            props.border_style = borders.4;
            props.border_styles = borders.5;
        }
    }
    let (
        table,
        cell_pagination,
        cell_line_spacing,
        cell_column_breaks,
        cell_blank_paragraphs,
        nested_pagination,
        cell_tab_stops,
    ) = build_table(
        rows,
        props,
        grid_widths,
        style_cell_props,
        row_regions,
        table_look,
        col_band_size,
    );
    (
        table,
        TablePaginationHints {
            rows: row_pagination,
            cells: cell_pagination,
            cell_line_spacing,
            cell_column_breaks,
            cell_blank_paragraphs,
            nested: nested_pagination,
            cell_tabs: cell_tab_stops,
            after_blank: false,
        },
    )
}

pub(super) fn read_tbl_grid(r: &mut Xml<'_>) -> Option<Vec<u32>> {
    let mut widths = Vec::new();
    let mut valid = true;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblGridChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"gridCol" => {
                if widths.len() >= MAX_TABLE_GRID_COLS {
                    valid = false;
                } else if let Some(width) = attr_u32(&e, b"w").filter(|width| *width > 0) {
                    widths.push(width);
                } else {
                    valid = false;
                }
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"gridCol" => {
                if widths.len() >= MAX_TABLE_GRID_COLS {
                    valid = false;
                } else if let Some(width) = attr_u32(&e, b"w").filter(|width| *width > 0) {
                    widths.push(width);
                } else {
                    valid = false;
                }
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"tblGrid" => break,
            Ok(Event::Eof) | Err(_) => {
                valid = false;
                break;
            }
            _ => {}
        }
    }
    (valid && !widths.is_empty()).then_some(widths)
}

pub(super) fn is_current_table_structural_wrapper(name: &[u8]) -> bool {
    matches!(
        name,
        b"sdt" | b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo"
    )
}

pub(super) fn read_table_alternate_content_rows(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    props: &mut TableProps,
) -> Vec<RowRaw> {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return Vec::new();
    }
    let mut rows = Vec::new();
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        rows.extend(read_table_alternate_content_branch_rows(
                            r,
                            ctx,
                            depth + 1,
                            name,
                            props,
                        ));
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    rows
}

pub(super) fn read_table_alternate_content_branch_rows(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    branch: &[u8],
    props: &mut TableProps,
) -> Vec<RowRaw> {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return Vec::new();
    }
    let mut rows = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"tblPr" => *props = read_tblpr(r),
                b"tr" => rows.push(read_row(r, ctx, depth)),
                b"AlternateContent" => {
                    rows.extend(read_table_alternate_content_rows(r, ctx, depth + 1, props))
                }
                name if is_current_table_structural_wrapper(name) => {}
                _ => skip_subtree(r),
            },
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    rows
}

#[derive(Default)]
pub(super) struct TableProps {
    style_id: Option<String>,
    borders_declared: bool,
    fixed_layout_declared: bool,
    bidi_visual_declared: bool,
    look: Option<TableLook>,
    row_band_size: Option<u8>,
    col_band_size: Option<u8>,
    cell_margins: CellMarginSpec,
    bidi_visual: bool,
    fixed_layout: bool,
    indent_twips: Option<i32>,
    align: Option<Align>,
    width_pct: Option<f32>,
    border_color: Option<Color>,
    border_colors: TableBorderColors,
    border_size_eighths: Option<u16>,
    border_sizes: TableBorderSizes,
    border_style: Option<TableBorderStyle>,
    border_styles: TableBorderStyles,
}

#[derive(Clone, Copy, Default)]
pub(super) struct TableLook {
    first_row: bool,
    last_row: bool,
    first_column: bool,
    last_column: bool,
    horizontal_banding: bool,
    vertical_banding: bool,
}

impl TableLook {
    pub(super) fn word_default() -> Self {
        // Word treats an omitted tblLook as 0x04A0: first row, first column,
        // no vertical banding, and horizontal banding enabled.
        Self {
            first_row: true,
            last_row: false,
            first_column: true,
            last_column: false,
            horizontal_banding: true,
            vertical_banding: false,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn row_regions(
        self,
        index: usize,
        row_count: usize,
        row_band_size: u8,
        col_band_size: u8,
        column_count: usize,
        is_header: bool,
        bidi_visual: bool,
    ) -> TableRowStyleRegions {
        let horizontal_band = self
            .horizontal_banding
            .then_some(row_band_size)
            .filter(|size| *size != 0)
            .map(|size| (index / size as usize) % 2);
        let vertical_band = self
            .vertical_banding
            .then_some(col_band_size)
            .filter(|size| *size != 0);
        let first_row = self.first_row && (index == 0 || is_header);
        let last_row = self.last_row && index.checked_add(1) == Some(row_count);
        let first_column = self.first_column && column_count != 0;
        let last_column = self.last_column && column_count != 0;
        let (west, east) = if bidi_visual {
            (last_column, first_column)
        } else {
            (first_column, last_column)
        };
        TableRowStyleRegions {
            first_row,
            last_row,
            first_column,
            last_column,
            band1_vertical: vertical_band.is_some(),
            band2_vertical: vertical_band.is_some_and(|size| column_count > size as usize),
            band1_horizontal: horizontal_band == Some(0),
            band2_horizontal: horizontal_band == Some(1),
            north_west: first_row && index == 0 && west,
            north_east: first_row && index == 0 && east,
            south_west: last_row && index.checked_add(1) == Some(row_count) && west,
            south_east: last_row && index.checked_add(1) == Some(row_count) && east,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn cell_regions(
        self,
        row_regions: TableRowStyleRegions,
        row_index: usize,
        row_count: usize,
        col: usize,
        col_span: u16,
        col_count: usize,
        col_band_size: u8,
        bidi_visual: bool,
    ) -> TableCellStyleRegions {
        let end_col = col.saturating_add(col_span as usize);
        let first_column = self.first_column && col == 0;
        let last_column = self.last_column && end_col == col_count;
        let band = self
            .vertical_banding
            .then_some(col_band_size)
            .filter(|size| *size != 0)
            .map(|size| (col / size as usize) % 2);
        let north = self.first_row && row_index == 0;
        let south = self.last_row && row_index.checked_add(1) == Some(row_count);
        let (west, east) = if bidi_visual {
            (last_column, first_column)
        } else {
            (first_column, last_column)
        };
        let mut regions: TableCellStyleRegions = row_regions.into();
        regions.first_column = first_column;
        regions.last_column = last_column;
        regions.band1_vertical = band == Some(0);
        regions.band2_vertical = band == Some(1);
        regions.north_west = north && west;
        regions.north_east = north && east;
        regions.south_west = south && west;
        regions.south_east = south && east;
        regions
    }
}

pub(super) fn read_table_look(e: &BytesStart<'_>) -> TableLook {
    let has_named_attributes = e.attributes().flatten().any(|attribute| {
        matches!(
            local(attribute.key.as_ref()),
            b"firstRow" | b"lastRow" | b"firstColumn" | b"lastColumn" | b"noHBand" | b"noVBand"
        )
    });
    if has_named_attributes {
        return TableLook {
            first_row: attr_local(e, b"firstRow").is_some_and(|value| toggle_on(Some(value))),
            last_row: attr_local(e, b"lastRow").is_some_and(|value| toggle_on(Some(value))),
            first_column: attr_local(e, b"firstColumn").is_some_and(|value| toggle_on(Some(value))),
            last_column: attr_local(e, b"lastColumn").is_some_and(|value| toggle_on(Some(value))),
            horizontal_banding: !attr_local(e, b"noHBand")
                .is_some_and(|value| toggle_on(Some(value))),
            vertical_banding: !attr_local(e, b"noVBand")
                .is_some_and(|value| toggle_on(Some(value))),
        };
    }

    // ISO/IEC 29500-4 14.4.11 assigns the six selectors to bits 5 through 10.
    let mask = attr_local_trimmed(e, b"val")
        .and_then(|value| u16::from_str_radix(&value, 16).ok())
        .unwrap_or(0);
    TableLook {
        first_row: mask & 0x0020 != 0,
        last_row: mask & 0x0040 != 0,
        first_column: mask & 0x0080 != 0,
        last_column: mask & 0x0100 != 0,
        horizontal_banding: mask & 0x0200 == 0,
        vertical_banding: mask & 0x0400 == 0,
    }
}

pub(super) fn apply_tblpr_child(props: &mut TableProps, e: &BytesStart<'_>) {
    match local(e.name().as_ref()) {
        b"tblStyle" => props.style_id = attr_local_trimmed(e, b"val"),
        b"tblLook" => props.look = Some(read_table_look(e)),
        b"tblStyleRowBandSize" => {
            if let Some(size) = attr_u8(e, b"val").filter(|size| *size <= 3) {
                props.row_band_size = Some(size);
            }
        }
        b"tblStyleColBandSize" => {
            if let Some(size) = attr_u8(e, b"val").filter(|size| *size <= 3) {
                props.col_band_size = Some(size);
            }
        }
        b"bidiVisual" => {
            props.bidi_visual_declared = true;
            props.bidi_visual = attr_toggle(e, b"val");
        }
        b"tblW" if attr_eq_ascii(e, b"type", "pct") => {
            props.width_pct = attr_f32(e, b"w").map(|percentage| percentage / 5000.0);
        }
        b"tblLayout" => {
            props.fixed_layout_declared = true;
            props.fixed_layout = attr_eq_ascii(e, b"type", "fixed");
        }
        b"tblInd" if type_defaults_to_dxa(e) => {
            props.indent_twips = attr_i32(e, b"w");
        }
        b"jc" => {
            props.align = match attr_local_trimmed(e, b"val").as_deref() {
                Some("center") => Some(Align::Center),
                Some("right") | Some("end") => Some(Align::Right),
                Some("both") => Some(Align::Justify),
                Some("left") | Some("start") => Some(Align::Left),
                _ => None,
            };
        }
        _ => {}
    }
}

/// Read `<w:tblPr>` layout metadata.
pub(super) fn read_tblpr(r: &mut Xml<'_>) -> TableProps {
    let mut props = TableProps::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_tblpr_alternate_content(r, &mut props, 0);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                props
                    .cell_margins
                    .overlay(read_cell_margins(r, b"tblCellMar", 0));
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblBorders" => {
                let borders = read_tbl_borders(r, 0);
                props.borders_declared = true;
                props.border_color = borders.0;
                props.border_colors = borders.1;
                props.border_size_eighths = borders.2;
                props.border_sizes = borders.3;
                props.border_style = borders.4;
                props.border_styles = borders.5;
            }
            Ok(Event::Start(e)) => {
                apply_tblpr_child(&mut props, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => apply_tblpr_child(&mut props, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"tblPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

pub(super) fn read_tblpr_alternate_content(r: &mut Xml<'_>, props: &mut TableProps, depth: u32) {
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
                        read_tblpr_alternate_content_branch(r, props, name, depth + 1);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn read_tblpr_alternate_content_branch(
    r: &mut Xml<'_>,
    props: &mut TableProps,
    branch: &[u8],
    depth: u32,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_tblpr_alternate_content(r, props, depth + 1);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                props
                    .cell_margins
                    .overlay(read_cell_margins(r, b"tblCellMar", depth + 1));
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblBorders" => {
                let borders = read_tbl_borders(r, depth + 1);
                props.borders_declared = true;
                props.border_color = borders.0;
                props.border_colors = borders.1;
                props.border_size_eighths = borders.2;
                props.border_sizes = borders.3;
                props.border_style = borders.4;
                props.border_styles = borders.5;
            }
            Ok(Event::Start(e)) => {
                apply_tblpr_child(props, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => apply_tblpr_child(props, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

/// Cell defaults a table style can declare. Declaration flags preserve an
/// explicit clear or unsupported nearer value so it can suppress inheritance.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct TableStyleCellDefaults {
    shading: Option<Color>,
    shading_declared: bool,
    valign: Option<VCell>,
    valign_declared: bool,
    width_pct: Option<f32>,
    width_pct_declared: bool,
}

impl TableStyleCellDefaults {
    pub(crate) fn overlay(&mut self, other: Self) {
        if other.shading_declared {
            self.shading = other.shading;
            self.shading_declared = true;
        }
        if other.valign_declared {
            self.valign = other.valign;
            self.valign_declared = true;
        }
        if other.width_pct_declared {
            self.width_pct = other.width_pct;
            self.width_pct_declared = true;
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        !self.shading_declared && !self.valign_declared && !self.width_pct_declared
    }

    pub(crate) fn shading(self) -> Option<Color> {
        self.shading
    }

    pub(crate) fn valign(self) -> Option<VCell> {
        self.valign
    }

    pub(crate) fn width_pct(self) -> Option<f32> {
        self.width_pct
    }

    /// Record a `w:tcPr` child, reusing the direct cell reader's semantics.
    pub(crate) fn record(&mut self, e: &BytesStart<'_>) {
        let mut t = TcPr {
            gs: 1,
            vm: VMerge::None,
            shading: None,
            shading_declared: false,
            valign: VCell::Top,
            valign_declared: false,
            width_pct: None,
            width_pct_declared: false,
            margins: CellMarginSpec::default(),
            style_regions: None,
        };
        apply_tcpr_child(&mut t, e);
        self.overlay(Self {
            shading: t.shading,
            shading_declared: t.shading_declared,
            valign: t.valign_declared.then_some(t.valign),
            valign_declared: t.valign_declared,
            width_pct: t.width_pct,
            width_pct_declared: t.width_pct_declared,
        });
    }
}

/// Table-level geometry a table style can declare. Only values the model
/// already carries and whose absence is unambiguous participate.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub(crate) struct TableStyleGeometry {
    pub(crate) width_pct: Option<f32>,
    pub(crate) indent_twips: Option<i32>,
    pub(crate) align: Option<Align>,
    pub(crate) fixed_layout: Option<bool>,
    pub(crate) bidi_visual: Option<bool>,
}

impl TableStyleGeometry {
    pub(crate) fn overlay(&mut self, other: Self) {
        if other.width_pct.is_some() {
            self.width_pct = other.width_pct;
        }
        if other.indent_twips.is_some() {
            self.indent_twips = other.indent_twips;
        }
        if other.align.is_some() {
            self.align = other.align;
        }
        if other.fixed_layout.is_some() {
            self.fixed_layout = other.fixed_layout;
        }
        if other.bidi_visual.is_some() {
            self.bidi_visual = other.bidi_visual;
        }
    }

    pub(crate) fn is_empty(self) -> bool {
        self.width_pct.is_none()
            && self.indent_twips.is_none()
            && self.align.is_none()
            && self.fixed_layout.is_none()
            && self.bidi_visual.is_none()
    }

    /// Record a `w:tblPr` child, reusing the direct-table reader's semantics.
    pub(crate) fn record(&mut self, e: &BytesStart<'_>) {
        let mut props = TableProps::default();
        apply_tblpr_child(&mut props, e);
        self.overlay(Self {
            width_pct: props.width_pct,
            indent_twips: props.indent_twips,
            align: props.align,
            fixed_layout: props.fixed_layout_declared.then_some(props.fixed_layout),
            bidi_visual: props.bidi_visual_declared.then_some(props.bidi_visual),
        });
    }
}

pub(crate) type TableBorderTuple = (
    Option<Color>,
    TableBorderColors,
    Option<u16>,
    TableBorderSizes,
    Option<TableBorderStyle>,
    TableBorderStyles,
);

pub(crate) fn read_tbl_borders(
    r: &mut Xml<'_>,
    depth: u32,
) -> (
    Option<Color>,
    TableBorderColors,
    Option<u16>,
    TableBorderSizes,
    Option<TableBorderStyle>,
    TableBorderStyles,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return TableBorderProps::default().finish();
    }
    let mut borders = TableBorderProps::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_tbl_borders_alternate_content(r, &mut borders, depth + 1);
            }
            Ok(Event::Start(e)) => {
                borders.record(&e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => {
                borders.record(&e);
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"tblBorders" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    borders.finish()
}

pub(super) struct TableBorderProps {
    color: Option<Color>,
    colors: TableBorderColors,
    color_seen: bool,
    color_consistent: bool,
    size: Option<u16>,
    sizes: TableBorderSizes,
    size_seen: bool,
    size_consistent: bool,
    style: Option<TableBorderStyle>,
    styles: TableBorderStyles,
    style_seen: bool,
    style_consistent: bool,
}

impl Default for TableBorderProps {
    fn default() -> Self {
        Self {
            color: None,
            colors: TableBorderColors::default(),
            color_seen: false,
            color_consistent: true,
            size: None,
            sizes: TableBorderSizes::default(),
            size_seen: false,
            size_consistent: true,
            style: None,
            styles: TableBorderStyles::default(),
            style_seen: false,
            style_consistent: true,
        }
    }
}

impl TableBorderProps {
    fn record(&mut self, e: &BytesStart<'_>) {
        let Some(side) = table_border_side(e) else {
            return;
        };
        let mut color_seen_attr = false;
        let mut sz_seen_attr = false;
        let mut val_seen_attr = false;
        let mut color = None;
        let mut sz = None;
        let mut style = None;
        for attr in e.attributes().with_checks(false).flatten() {
            let key = local(attr.key.as_ref());
            match key {
                b"color" if !color_seen_attr => {
                    color_seen_attr = true;
                    if let Ok(v) = attr.decoded_and_normalized_value(
                        quick_xml::XmlVersion::Implicit1_0,
                        e.decoder(),
                    ) {
                        color = parse_rgb_hex_color(&v);
                    }
                }
                b"sz" if !sz_seen_attr => {
                    sz_seen_attr = true;
                    if let Ok(v) = attr.decoded_and_normalized_value(
                        quick_xml::XmlVersion::Implicit1_0,
                        e.decoder(),
                    ) {
                        sz = v.trim().parse::<u16>().ok().filter(|v| *v > 0);
                    }
                }
                b"val" if !val_seen_attr => {
                    val_seen_attr = true;
                    if let Ok(v) = attr.decoded_and_normalized_value(
                        quick_xml::XmlVersion::Implicit1_0,
                        e.decoder(),
                    ) {
                        style = TableBorderStyle::from_wml_value(&v);
                    }
                }
                _ => {}
            }
        }
        if let Some(next) = color {
            self.colors.set(side, next);
            self.color_seen = true;
            match self.color {
                Some(current) if current != next => self.color_consistent = false,
                None => self.color = Some(next),
                _ => {}
            }
        }
        if let Some(next) = sz {
            self.sizes.set(side, next);
            self.size_seen = true;
            match self.size {
                Some(current) if current != next => self.size_consistent = false,
                None => self.size = Some(next),
                _ => {}
            }
        }
        if let Some(next) = style {
            self.styles.set(side, next);
            self.style_seen = true;
            match self.style {
                Some(current) if current != next => self.style_consistent = false,
                None => self.style = Some(next),
                _ => {}
            }
        }
    }

    fn finish(
        self,
    ) -> (
        Option<Color>,
        TableBorderColors,
        Option<u16>,
        TableBorderSizes,
        Option<TableBorderStyle>,
        TableBorderStyles,
    ) {
        let uniform_color = if self.color_seen && self.color_consistent {
            self.color
        } else {
            None
        };
        let uniform_size = if self.size_seen && self.size_consistent {
            self.size
        } else {
            None
        };
        let uniform_style = if self.style_seen && self.style_consistent {
            self.style
        } else {
            None
        };
        (
            uniform_color,
            self.colors,
            uniform_size,
            self.sizes,
            uniform_style,
            self.styles,
        )
    }
}

pub(super) fn read_tbl_borders_alternate_content(
    r: &mut Xml<'_>,
    borders: &mut TableBorderProps,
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
                        read_tbl_borders_alternate_content_branch(r, borders, name, depth + 1);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn read_tbl_borders_alternate_content_branch(
    r: &mut Xml<'_>,
    borders: &mut TableBorderProps,
    branch: &[u8],
    depth: u32,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_tbl_borders_alternate_content(r, borders, depth + 1);
            }
            Ok(Event::Start(e)) => {
                borders.record(&e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => {
                borders.record(&e);
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn table_border_side(e: &BytesStart<'_>) -> Option<TableBorderSide> {
    match local(e.name().as_ref()) {
        b"top" => Some(TableBorderSide::Top),
        b"left" => Some(TableBorderSide::Left),
        b"bottom" => Some(TableBorderSide::Bottom),
        b"right" => Some(TableBorderSide::Right),
        b"insideH" => Some(TableBorderSide::InsideHorizontal),
        b"insideV" => Some(TableBorderSide::InsideVertical),
        _ => None,
    }
}

/// Read a `<w:tr>` and its direct row properties.
pub(super) fn read_row(r: &mut Xml<'_>, ctx: &Ctx<'_>, depth: u32) -> RowRaw {
    let mut cells = Vec::new();
    let mut props = RowProps::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"tblPrEx" => {
                    let margins = read_tblprex_cell_margins(r, depth);
                    props.overlay_cell_margins(margins);
                }
                b"trPr" => props.merge(read_trpr(r)),
                b"tc" => cells.push(read_cell(r, ctx, depth + 1)),
                b"AlternateContent" => {
                    let (branch_cells, branch_props) =
                        read_row_alternate_content_cells(r, ctx, depth + 1);
                    cells.extend(branch_cells);
                    if let Some(value) = branch_props {
                        props.merge(value);
                    }
                }
                name if is_current_table_structural_wrapper(name) => {}
                _ => skip_subtree(r),
            },
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"tr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    RowRaw { cells, props }
}

pub(super) fn read_row_alternate_content_cells(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
) -> (Vec<CellRaw>, Option<RowProps>) {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return (Vec::new(), None);
    }
    let mut cells = Vec::new();
    let mut props = None;
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        let (branch_cells, branch_props) =
                            read_row_alternate_content_branch_cells(r, ctx, depth + 1, name);
                        cells.extend(branch_cells);
                        if branch_props.is_some() {
                            props = branch_props;
                        }
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    (cells, props)
}

pub(super) fn read_row_alternate_content_branch_cells(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    branch: &[u8],
) -> (Vec<CellRaw>, Option<RowProps>) {
    let mut cells = Vec::new();
    let mut props: Option<RowProps> = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"tblPrEx" => {
                    let mut merged = props.unwrap_or_default();
                    let margins = read_tblprex_cell_margins(r, depth);
                    merged.overlay_cell_margins(margins);
                    props = Some(merged);
                }
                b"trPr" => {
                    let mut merged = props.unwrap_or_default();
                    merged.merge(read_trpr(r));
                    props = Some(merged);
                }
                b"tc" => cells.push(read_cell(r, ctx, depth + 1)),
                b"AlternateContent" => {
                    let (branch_cells, branch_props) =
                        read_row_alternate_content_cells(r, ctx, depth + 1);
                    cells.extend(branch_cells);
                    if let Some(value) = branch_props {
                        let mut merged = props.unwrap_or_default();
                        merged.merge(value);
                        props = Some(merged);
                    }
                }
                name if is_current_table_structural_wrapper(name) => {}
                _ => skip_subtree(r),
            },
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    (cells, props)
}

pub(super) fn read_tblprex_cell_margins(r: &mut Xml<'_>, depth: u32) -> Option<CellMarginSpec> {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return None;
    }
    let mut margins = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblPrExChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_tblprex_alternate_content(r, &mut margins, depth + 1);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                overlay_declared_cell_margins(
                    &mut margins,
                    read_cell_margins(r, b"tblCellMar", depth + 1),
                );
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                overlay_declared_cell_margins(&mut margins, CellMarginSpec::default());
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"tblPrEx" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    margins
}

pub(super) fn overlay_declared_cell_margins(
    margins: &mut Option<CellMarginSpec>,
    declaration: CellMarginSpec,
) {
    if let Some(current) = margins {
        current.overlay(declaration);
    } else {
        *margins = Some(declaration);
    }
}

pub(super) fn read_tblprex_alternate_content(
    r: &mut Xml<'_>,
    margins: &mut Option<CellMarginSpec>,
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
                        read_tblprex_alternate_content_branch(r, margins, name, depth + 1);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn read_tblprex_alternate_content_branch(
    r: &mut Xml<'_>,
    margins: &mut Option<CellMarginSpec>,
    branch: &[u8],
    depth: u32,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblPrExChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_tblprex_alternate_content(r, margins, depth + 1);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                overlay_declared_cell_margins(
                    margins,
                    read_cell_margins(r, b"tblCellMar", depth + 1),
                );
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                overlay_declared_cell_margins(margins, CellMarginSpec::default());
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn read_row_style_regions(e: &BytesStart<'_>) -> Option<TableRowStyleRegions> {
    let has_named_attributes = e.attributes().flatten().any(|attribute| {
        matches!(
            local(attribute.key.as_ref()),
            b"firstRow"
                | b"lastRow"
                | b"firstColumn"
                | b"lastColumn"
                | b"oddVBand"
                | b"evenVBand"
                | b"oddHBand"
                | b"evenHBand"
                | b"firstRowLastColumn"
                | b"firstRowFirstColumn"
                | b"lastRowLastColumn"
                | b"lastRowFirstColumn"
        )
    });
    if has_named_attributes {
        return Some(TableRowStyleRegions {
            first_row: attr_local(e, b"firstRow").is_some_and(|value| toggle_on(Some(value))),
            last_row: attr_local(e, b"lastRow").is_some_and(|value| toggle_on(Some(value))),
            first_column: attr_local(e, b"firstColumn").is_some_and(|value| toggle_on(Some(value))),
            last_column: attr_local(e, b"lastColumn").is_some_and(|value| toggle_on(Some(value))),
            band1_vertical: attr_local(e, b"oddVBand").is_some_and(|value| toggle_on(Some(value))),
            band2_vertical: attr_local(e, b"evenVBand").is_some_and(|value| toggle_on(Some(value))),
            band1_horizontal: attr_local(e, b"oddHBand")
                .is_some_and(|value| toggle_on(Some(value))),
            band2_horizontal: attr_local(e, b"evenHBand")
                .is_some_and(|value| toggle_on(Some(value))),
            north_west: attr_local(e, b"firstRowFirstColumn")
                .is_some_and(|value| toggle_on(Some(value))),
            north_east: attr_local(e, b"firstRowLastColumn")
                .is_some_and(|value| toggle_on(Some(value))),
            south_west: attr_local(e, b"lastRowFirstColumn")
                .is_some_and(|value| toggle_on(Some(value))),
            south_east: attr_local(e, b"lastRowLastColumn")
                .is_some_and(|value| toggle_on(Some(value))),
        });
    }

    // ISO/IEC 29500-4 14.3.1.1 serializes all twelve flags in order.
    let value = attr_local_trimmed(e, b"val")?;
    let mask = value.as_bytes();
    if mask.len() != 12 || mask.iter().any(|bit| !matches!(bit, b'0' | b'1')) {
        return None;
    }
    Some(TableRowStyleRegions {
        first_row: mask[0] == b'1',
        last_row: mask[1] == b'1',
        first_column: mask[2] == b'1',
        last_column: mask[3] == b'1',
        band1_vertical: mask[4] == b'1',
        band2_vertical: mask[5] == b'1',
        band1_horizontal: mask[6] == b'1',
        band2_horizontal: mask[7] == b'1',
        north_east: mask[8] == b'1',
        north_west: mask[9] == b'1',
        south_east: mask[10] == b'1',
        south_west: mask[11] == b'1',
    })
}

pub(super) fn read_cell_style_regions(e: &BytesStart<'_>) -> Option<CellStyleRegionSpec> {
    let has_named_attributes = e.attributes().flatten().any(|attribute| {
        matches!(
            local(attribute.key.as_ref()),
            b"firstRow"
                | b"lastRow"
                | b"firstColumn"
                | b"lastColumn"
                | b"oddVBand"
                | b"evenVBand"
                | b"oddHBand"
                | b"evenHBand"
                | b"firstRowLastColumn"
                | b"firstRowFirstColumn"
                | b"lastRowLastColumn"
                | b"lastRowFirstColumn"
        )
    });
    if has_named_attributes {
        let enabled = |name: &[u8]| attr_local(e, name).is_some_and(|value| toggle_on(Some(value)));
        return Some(CellStyleRegionSpec::Named(NamedCellStyleRegions {
            regions: TableCellStyleRegions {
                first_row: enabled(b"firstRow"),
                last_row: enabled(b"lastRow"),
                first_column: enabled(b"firstColumn"),
                last_column: enabled(b"lastColumn"),
                band1_vertical: enabled(b"oddVBand"),
                band2_vertical: enabled(b"evenVBand"),
                band1_horizontal: enabled(b"oddHBand"),
                band2_horizontal: enabled(b"evenHBand"),
                ..TableCellStyleRegions::default()
            },
            first_row_last_column: enabled(b"firstRowLastColumn"),
            first_row_first_column: enabled(b"firstRowFirstColumn"),
            last_row_last_column: enabled(b"lastRowLastColumn"),
            last_row_first_column: enabled(b"lastRowFirstColumn"),
        }));
    }

    // ISO/IEC 29500-4 14.4.10 stores the four corner flags as physical
    // NE/NW/SE/SW bits after the eight row, column, and band flags.
    let value = attr_local_trimmed(e, b"val")?;
    let mask = value.as_bytes();
    if mask.len() != 12 || mask.iter().any(|bit| !matches!(bit, b'0' | b'1')) {
        return None;
    }
    Some(CellStyleRegionSpec::Transitional(TableCellStyleRegions {
        first_row: mask[0] == b'1',
        last_row: mask[1] == b'1',
        first_column: mask[2] == b'1',
        last_column: mask[3] == b'1',
        band1_vertical: mask[4] == b'1',
        band2_vertical: mask[5] == b'1',
        band1_horizontal: mask[6] == b'1',
        band2_horizontal: mask[7] == b'1',
        north_east: mask[8] == b'1',
        north_west: mask[9] == b'1',
        south_east: mask[10] == b'1',
        south_west: mask[11] == b'1',
    }))
}

/// Read direct `<w:trPr>` pagination properties.
pub(super) fn read_trpr(r: &mut Xml<'_>) -> RowProps {
    let mut props = RowProps::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"trPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_trpr_alternate_content(r) {
                    props.merge(value);
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"tblHeader" =>
            {
                props.header = Some(toggle_on(attr_local(&e, b"val")));
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"cantSplit" =>
            {
                props.cant_split = Some(toggle_on(attr_local(&e, b"val")));
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"trHeight" =>
            {
                if let Some(height) = crate::docx::styles::parse_tr_height(&e) {
                    props.height = Some(height);
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"cnfStyle" =>
            {
                if let Some(regions) = read_row_style_regions(&e) {
                    props.style_regions = Some(regions);
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"trPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

pub(super) fn read_trpr_alternate_content(r: &mut Xml<'_>) -> Option<RowProps> {
    let mut took = false;
    let mut props = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        props = Some(read_trpr_alternate_content_branch(r, name));
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

pub(super) fn read_trpr_alternate_content_branch(r: &mut Xml<'_>, branch: &[u8]) -> RowProps {
    let mut props = RowProps::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"trPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_trpr_alternate_content(r) {
                    props.merge(value);
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"tblHeader" =>
            {
                props.header = Some(toggle_on(attr_local(&e, b"val")));
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"cantSplit" =>
            {
                props.cant_split = Some(toggle_on(attr_local(&e, b"val")));
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"trHeight" =>
            {
                if let Some(height) = crate::docx::styles::parse_tr_height(&e) {
                    props.height = Some(height);
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"cnfStyle" =>
            {
                if let Some(regions) = read_row_style_regions(&e) {
                    props.style_regions = Some(regions);
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

/// Read a `<w:tc>` → its block content + `gridSpan`/`vMerge`.
pub(super) fn read_cell(r: &mut Xml<'_>, ctx: &Ctx<'_>, depth: u32) -> CellRaw {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return CellRaw {
            blocks: Vec::new(),
            pagination: Vec::new(),
            line_spacing: Vec::new(),
            nested_tables: Vec::new(),
            tab_stops: Vec::new(),
            column_break_offsets: Vec::new(),
            blank_paragraphs: Vec::new(),
            col_span: 1,
            vmerge: VMerge::None,
            shading: None,
            shading_declared: false,
            valign: VCell::Top,
            valign_declared: false,
            width_pct: None,
            width_pct_declared: false,
            margins: CellMarginSpec::default(),
            style_regions: None,
            leading_keep_next: false,
        };
    }
    let mut batch = BlockBatch::default();
    let mut tc: Option<TcPr> = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"tcPr" => tc = Some(read_tcpr(r)),
                b"p" => read_paragraph_into_batch(&mut batch, r, ctx, depth + 1, true),
                b"tbl" => {
                    if let Some((table, pagination)) = read_table_block(r, ctx, depth + 1, true) {
                        batch.push_table(table, pagination, true);
                    }
                }
                b"sdt" | b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo" => {
                    batch.extend(read_blocks_with_pagination(r, ctx, depth + 1));
                }
                b"AlternateContent" => {
                    batch.extend(read_cell_alternate_content(r, ctx, depth + 1, &mut tc));
                }
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"p" => {
                batch.push_empty_paragraph();
            }
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let tc = tc.unwrap_or(TcPr {
        gs: 1,
        vm: VMerge::None,
        shading: None,
        shading_declared: false,
        valign: VCell::Top,
        valign_declared: false,
        width_pct: None,
        width_pct_declared: false,
        margins: CellMarginSpec::default(),
        style_regions: None,
    });
    CellRaw {
        blocks: batch.blocks,
        pagination: batch.pagination,
        line_spacing: batch.line_spacing,
        nested_tables: batch.nested_tables,
        tab_stops: batch.tab_stops,
        column_break_offsets: batch.column_break_offsets,
        blank_paragraphs: batch.blank_paragraphs,
        col_span: tc.gs,
        vmerge: tc.vm,
        shading: tc.shading,
        shading_declared: tc.shading_declared,
        valign: tc.valign,
        valign_declared: tc.valign_declared,
        width_pct: tc.width_pct,
        width_pct_declared: tc.width_pct_declared,
        margins: tc.margins,
        style_regions: tc.style_regions,
        leading_keep_next: batch.leading_keep_next.unwrap_or(false),
    }
}

pub(super) fn read_cell_alternate_content(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    tc: &mut Option<TcPr>,
) -> BlockBatch {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return BlockBatch::default();
    }
    let mut batch = BlockBatch::default();
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        batch.extend(read_cell_alternate_content_branch(
                            r,
                            ctx,
                            depth + 1,
                            name,
                            tc,
                        ));
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    batch
}

pub(super) fn read_cell_alternate_content_branch(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    depth: u32,
    branch: &[u8],
    tc: &mut Option<TcPr>,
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
                b"tcPr" => *tc = Some(read_tcpr(r)),
                b"p" => read_paragraph_into_batch(&mut batch, r, ctx, depth + 1, true),
                b"tbl" => {
                    if let Some((table, pagination)) = read_table_block(r, ctx, depth + 1, true) {
                        batch.push_table(table, pagination, true);
                    }
                }
                b"sdt" => {
                    batch.extend(read_content_control_blocks_with_mode(
                        r,
                        ctx,
                        depth + 1,
                        true,
                    ));
                }
                b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo" => {
                    batch.extend(read_blocks_with_pagination(r, ctx, depth + 1));
                }
                b"AlternateContent" => {
                    batch.extend(read_cell_alternate_content(r, ctx, depth + 1, tc));
                }
                _ => skip_subtree(r),
            },
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    batch
}

/// Collected `<w:tcPr>` properties.
pub(super) struct TcPr {
    gs: u16,
    vm: VMerge,
    shading: Option<Color>,
    shading_declared: bool,
    valign: VCell,
    valign_declared: bool,
    width_pct: Option<f32>,
    width_pct_declared: bool,
    margins: CellMarginSpec,
    style_regions: Option<CellStyleRegionSpec>,
}

/// Read `<w:tcPr>` → gridSpan / vMerge / shading / vAlign / width.
pub(super) fn read_tcpr(r: &mut Xml<'_>) -> TcPr {
    let mut t = TcPr {
        gs: 1,
        vm: VMerge::None,
        shading: None,
        shading_declared: false,
        valign: VCell::Top,
        valign_declared: false,
        width_pct: None,
        width_pct_declared: false,
        margins: CellMarginSpec::default(),
        style_regions: None,
    };
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tcPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_tcpr_alternate_content(r, &mut t, 0);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tcMar" => {
                t.margins.overlay(read_cell_margins(r, b"tcMar", 0));
            }
            Ok(Event::Start(e)) => {
                apply_tcpr_child(&mut t, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => apply_tcpr_child(&mut t, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"tcPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    t
}

pub(super) fn read_tcpr_alternate_content(r: &mut Xml<'_>, t: &mut TcPr, depth: u32) {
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
                        read_tcpr_alternate_content_branch(r, t, name, depth + 1);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn read_tcpr_alternate_content_branch(
    r: &mut Xml<'_>,
    t: &mut TcPr,
    branch: &[u8],
    depth: u32,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tcPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tcMar" => {
                t.margins.overlay(read_cell_margins(r, b"tcMar", depth + 1));
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_tcpr_alternate_content(r, t, depth + 1);
            }
            Ok(Event::Start(e)) => {
                apply_tcpr_child(t, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => apply_tcpr_child(t, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn apply_tcpr_child(t: &mut TcPr, e: &BytesStart<'_>) {
    match local(e.name().as_ref()) {
        b"gridSpan" => {
            if let Some(v) = attr_u16(e, b"val") {
                t.gs = v.max(1);
            }
        }
        b"vMerge" => {
            t.vm = match attr_local_cow(e, b"val").as_deref().map(str::trim) {
                Some("restart") => VMerge::Restart,
                _ => VMerge::Continue, // present with "continue"/no val
            };
        }
        b"shd" => {
            t.shading_declared = true;
            let mut val = None;
            let mut fill = None;
            for attr in e.attributes().with_checks(false).flatten() {
                let key = local(attr.key.as_ref());
                match key {
                    b"val" if val.is_none() => {
                        val = attr
                            .decoded_and_normalized_value(
                                quick_xml::XmlVersion::Implicit1_0,
                                e.decoder(),
                            )
                            .ok();
                    }
                    b"fill" if fill.is_none() => {
                        fill = attr
                            .decoded_and_normalized_value(
                                quick_xml::XmlVersion::Implicit1_0,
                                e.decoder(),
                            )
                            .ok();
                    }
                    _ => {}
                }
            }
            let suppresses_fill = val.as_deref().map(str::trim) == Some("nil")
                || fill.as_deref().map(str::trim) == Some("auto");
            t.shading = (!suppresses_fill)
                .then(|| fill.as_deref().and_then(parse_rgb_hex_color))
                .flatten();
        }
        b"vAlign" => {
            t.valign_declared = true;
            t.valign = match attr_local_cow(e, b"val").as_deref().map(str::trim) {
                Some("center") => VCell::Center,
                Some("bottom") => VCell::Bottom,
                _ => VCell::Top,
            };
        }
        // `type="pct"` w:w is in fiftieths of a percent (5000 = 100%).
        // Other, malformed, or unbounded declarations suppress inherited
        // percentages but remain outside the model's percentage-only field.
        b"tcW" => {
            t.width_pct_declared = true;
            let mut ty = None;
            let mut w = None;
            for attr in e.attributes().with_checks(false).flatten() {
                let key = local(attr.key.as_ref());
                match key {
                    b"type" if ty.is_none() => {
                        ty = attr
                            .decoded_and_normalized_value(
                                quick_xml::XmlVersion::Implicit1_0,
                                e.decoder(),
                            )
                            .ok();
                    }
                    b"w" if w.is_none() => {
                        w = attr
                            .decoded_and_normalized_value(
                                quick_xml::XmlVersion::Implicit1_0,
                                e.decoder(),
                            )
                            .ok();
                    }
                    _ => {}
                }
            }
            t.width_pct = if ty.as_deref().map(str::trim) == Some("pct") {
                w.as_deref()
                    .and_then(|v| v.trim().parse::<f32>().ok())
                    .filter(|value| value.is_finite() && (0.0..=5000.0).contains(value))
                    .map(|value| value / 5000.0)
            } else {
                None
            };
        }
        b"cnfStyle" => {
            if let Some(regions) = read_cell_style_regions(e) {
                t.style_regions = Some(regions);
            }
        }
        _ => {}
    }
}

pub(crate) fn read_cell_margins(r: &mut Xml<'_>, end: &[u8], depth: u32) -> CellMarginSpec {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return CellMarginSpec::default();
    }
    let mut margins = ParsedCellMargins::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_cell_margins_alternate_content(r, &mut margins, depth + 1);
            }
            Ok(Event::Start(e)) => {
                apply_cell_margin_side(&mut margins, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => apply_cell_margin_side(&mut margins, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    margins.finish()
}

pub(super) fn read_cell_margins_alternate_content(
    r: &mut Xml<'_>,
    margins: &mut ParsedCellMargins,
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
                        read_cell_margins_alternate_content_branch(r, margins, name, depth + 1);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn read_cell_margins_alternate_content_branch(
    r: &mut Xml<'_>,
    margins: &mut ParsedCellMargins,
    branch: &[u8],
    depth: u32,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_cell_margins_alternate_content(r, margins, depth + 1);
            }
            Ok(Event::Start(e)) => {
                apply_cell_margin_side(margins, &e);
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => apply_cell_margin_side(margins, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn cell_margin_value(e: &BytesStart<'_>) -> Option<u32> {
    let mut ty = None;
    let mut w = None;
    for attr in e.attributes().with_checks(false).flatten() {
        let key = local(attr.key.as_ref());
        match key {
            b"type" if ty.is_none() => {
                ty = attr
                    .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
                    .ok();
            }
            b"w" if w.is_none() => {
                w = attr
                    .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
                    .ok();
            }
            _ => {}
        }
    }
    match ty.as_deref().map(str::trim) {
        None | Some("dxa") => w.as_deref()?.trim().parse().ok(),
        Some("nil") => Some(0),
        Some(_) => None,
    }
}

pub(super) fn apply_cell_margin_side(margins: &mut ParsedCellMargins, e: &BytesStart<'_>) {
    let name = e.name();
    let side = local(name.as_ref());
    if !matches!(
        side,
        b"top" | b"right" | b"end" | b"bottom" | b"left" | b"start"
    ) {
        return;
    }
    let value = cell_margin_value(e);
    match side {
        b"top" if value.is_some() => margins.top = value,
        b"right" if value.is_some() => margins.legacy_trailing = value,
        b"end" => margins.trailing.record(value),
        b"bottom" if value.is_some() => margins.bottom = value,
        b"left" if value.is_some() => margins.legacy_leading = value,
        b"start" => margins.leading.record(value),
        _ => {}
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn effective_cell_style_regions(
    explicit: Option<CellStyleRegionSpec>,
    table_look: TableLook,
    row_regions: TableRowStyleRegions,
    row_index: usize,
    row_count: usize,
    col: usize,
    col_span: u16,
    col_count: usize,
    col_band_size: u8,
    bidi_visual: bool,
) -> TableCellStyleRegions {
    explicit.map_or_else(
        || {
            table_look.cell_regions(
                row_regions,
                row_index,
                row_count,
                col,
                col_span,
                col_count,
                col_band_size,
                bidi_visual,
            )
        },
        |regions| regions.resolve(bidi_visual),
    )
}

/// Place cells over a running column index and resolve vertical merges
/// (`vMerge="restart"` opens a span, a later `vMerge` continuation at the same
/// starting column grows the owner's `row_span` and is dropped) — the OOXML
/// analogue of `table.rs` Phase B.
pub(super) fn build_table(
    raw_rows: Vec<RowRaw>,
    props: TableProps,
    grid_widths: Vec<u32>,
    style_cell_props: TableStyleCellProps,
    row_regions: Vec<TableRowStyleRegions>,
    table_look: TableLook,
    col_band_size: u8,
) -> (
    Table,
    TableCellPaginationHints,
    TableCellLineSpacingHints,
    TableCellColumnBreakHints,
    TableCellBlankParagraphHints,
    TableCellNestedPaginationHints,
    TableCellTabStopHints,
) {
    let header_rows = raw_rows
        .iter()
        .take_while(|row| row.props.header.unwrap_or(false))
        .count();

    struct Placed {
        blocks: Vec<Block>,
        pagination: Vec<Option<PaginationHint>>,
        line_spacing: Vec<Option<LineSpacingHint>>,
        column_break_offsets: Vec<Vec<usize>>,
        blank_paragraphs: Vec<BlankParagraphWriteHint>,
        nested_tables: Vec<Option<TablePaginationHints>>,
        tab_stops: Vec<Vec<TabStop>>,
        col: usize,
        col_span: u16,
        row_span: u16,
        is_header: bool,
        vmerge: VMerge,
        dropped: bool,
        shading: Option<Color>,
        shading_declared: bool,
        valign: VCell,
        valign_declared: bool,
        width_pct: Option<f32>,
        width_pct_declared: bool,
        row_cell_margins: Option<CellMarginSpec>,
        margins: CellMarginSpec,
        style_regions: Option<CellStyleRegionSpec>,
    }

    let mut grid: Vec<Vec<Placed>> = Vec::with_capacity(raw_rows.len());
    let mut model_grid_cols = 0usize;
    for raw_row in raw_rows {
        let header = raw_row.props.header.unwrap_or(false);
        let row_cell_margins = raw_row.props.cell_margins;
        let mut col = 0usize;
        let mut row = Vec::with_capacity(raw_row.cells.len());
        for c in raw_row.cells {
            let cs = c.col_span.max(1);
            row.push(Placed {
                blocks: c.blocks,
                pagination: c.pagination,
                line_spacing: c.line_spacing,
                column_break_offsets: c.column_break_offsets,
                blank_paragraphs: c.blank_paragraphs,
                nested_tables: c.nested_tables,
                tab_stops: c.tab_stops,
                col,
                col_span: cs,
                row_span: 1,
                is_header: header,
                vmerge: c.vmerge,
                dropped: false,
                shading: c.shading,
                shading_declared: c.shading_declared,
                valign: c.valign,
                valign_declared: c.valign_declared,
                width_pct: c.width_pct,
                width_pct_declared: c.width_pct_declared,
                row_cell_margins,
                margins: c.margins,
                style_regions: c.style_regions,
            });
            col = col.saturating_add(cs as usize);
        }
        model_grid_cols = model_grid_cols.max(col);
        grid.push(row);
    }

    let mut open: HashMap<usize, (usize, usize)> = HashMap::new();
    for r in 0..grid.len() {
        for o in 0..grid[r].len() {
            let col = grid[r][o].col;
            match grid[r][o].vmerge {
                VMerge::Restart => {
                    open.insert(col, (r, o));
                }
                VMerge::Continue => {
                    if let Some(&(rr, oo)) = open.get(&col) {
                        grid[rr][oo].row_span = grid[rr][oo].row_span.saturating_add(1);
                        grid[r][o].dropped = true;
                    } else {
                        // Continuation with no open restart → recover as its own
                        // cell that a following continuation may merge into.
                        open.insert(col, (r, o));
                    }
                }
                VMerge::None => {
                    open.remove(&col);
                }
            }
        }
    }

    let row_count = grid.len();
    let mut any_line_spacing = false;
    let mut any_column_breaks = false;
    let mut any_blank_paragraphs = false;
    let mut any_nested = false;
    let mut any_tab_stops = false;
    for row in &grid {
        for p in row.iter().filter(|p| !p.dropped) {
            any_line_spacing |= !p.line_spacing.is_empty();
            any_column_breaks |= !p.column_break_offsets.is_empty();
            any_blank_paragraphs |= !p.blank_paragraphs.is_empty();
            any_nested |= !p.nested_tables.is_empty();
            any_tab_stops |= !p.tab_stops.is_empty();
        }
    }

    let mut rows = Vec::with_capacity(row_count);
    let mut table_cell_pagination = Vec::with_capacity(row_count);
    let mut table_cell_line_spacing = if any_line_spacing {
        Vec::with_capacity(row_count)
    } else {
        Vec::new()
    };
    let mut table_cell_column_breaks = if any_column_breaks {
        Vec::with_capacity(row_count)
    } else {
        Vec::new()
    };
    let mut table_cell_blank_paragraphs = if any_blank_paragraphs {
        Vec::with_capacity(row_count)
    } else {
        Vec::new()
    };
    let mut table_nested_pagination = if any_nested {
        Vec::with_capacity(row_count)
    } else {
        Vec::new()
    };
    let mut table_cell_tab_stops = if any_tab_stops {
        Vec::with_capacity(row_count)
    } else {
        Vec::new()
    };
    for (row_index, row) in grid.into_iter().enumerate() {
        let row_regions = row_regions.get(row_index).copied().unwrap_or_default();
        let surviving = row.iter().filter(|p| !p.dropped).count();
        let mut cells = Vec::with_capacity(surviving);
        let mut cell_pagination = Vec::with_capacity(surviving);
        let mut cell_line_spacing = if any_line_spacing {
            Vec::with_capacity(surviving)
        } else {
            Vec::new()
        };
        let mut cell_column_breaks = if any_column_breaks {
            Vec::with_capacity(surviving)
        } else {
            Vec::new()
        };
        let mut cell_blank_paragraphs = if any_blank_paragraphs {
            Vec::with_capacity(surviving)
        } else {
            Vec::new()
        };
        let mut cell_nested_pagination = if any_nested {
            Vec::with_capacity(surviving)
        } else {
            Vec::new()
        };
        let mut cell_tab_stops = if any_tab_stops {
            Vec::with_capacity(surviving)
        } else {
            Vec::new()
        };
        for mut p in row.into_iter().filter(|p| !p.dropped) {
            let regions = effective_cell_style_regions(
                p.style_regions,
                table_look,
                row_regions,
                row_index,
                row_count,
                p.col,
                p.col_span,
                model_grid_cols,
                col_band_size,
                props.bidi_visual,
            );
            let style_presentation = style_cell_props.presentation_for_regions(regions);
            let block_len = p.blocks.len();
            cell_pagination.push(p.pagination);
            if any_line_spacing {
                if p.line_spacing.len() < block_len {
                    p.line_spacing.resize(block_len, None);
                }
                cell_line_spacing.push(p.line_spacing);
            }
            if any_column_breaks {
                if p.column_break_offsets.len() < block_len {
                    p.column_break_offsets.resize_with(block_len, Vec::new);
                }
                cell_column_breaks.push(p.column_break_offsets);
            }
            if any_blank_paragraphs {
                cell_blank_paragraphs.push(p.blank_paragraphs);
            }
            if any_nested {
                while p.nested_tables.len() < block_len {
                    p.nested_tables.push(None);
                }
                cell_nested_pagination.push(p.nested_tables);
            }
            if any_tab_stops {
                if p.tab_stops.len() < block_len {
                    p.tab_stops.resize_with(block_len, Vec::new);
                }
                cell_tab_stops.push(p.tab_stops);
            }
            cells.push(Cell {
                blocks: p.blocks,
                col_span: p.col_span,
                row_span: p.row_span,
                is_header: p.is_header,
                // The restart row's resolved style presentation fills only
                // properties the surviving cell left undeclared.
                shading: if p.shading_declared {
                    p.shading
                } else {
                    style_presentation.defaults.shading()
                },
                valign: if p.valign_declared {
                    p.valign
                } else {
                    style_presentation.defaults.valign().unwrap_or(p.valign)
                },
                width_pct: if p.width_pct_declared {
                    p.width_pct
                } else {
                    style_presentation.defaults.width_pct()
                },
                margins: Some(resolve_cell_margins(
                    style_presentation.margins,
                    p.row_cell_margins.unwrap_or(props.cell_margins),
                    p.margins,
                    props.bidi_visual,
                )),
            });
        }
        rows.push(Row { cells });
        table_cell_pagination.push(cell_pagination);
        if any_line_spacing {
            table_cell_line_spacing.push(cell_line_spacing);
        }
        if any_column_breaks {
            table_cell_column_breaks.push(cell_column_breaks);
        }
        if any_blank_paragraphs {
            table_cell_blank_paragraphs.push(cell_blank_paragraphs);
        }
        if any_nested {
            table_nested_pagination.push(cell_nested_pagination);
        }
        if any_tab_stops {
            table_cell_tab_stops.push(cell_tab_stops);
        }
    }
    (
        Table {
            rows,
            header_rows,
            col_widths_pct: normalize_table_grid_widths(&grid_widths, model_grid_cols),
            bidi_visual: props.bidi_visual,
            fixed_layout: props.fixed_layout,
            indent_twips: props.indent_twips,
            align: props.align,
            width_pct: props.width_pct,
            border_color: props.border_color,
            border_colors: props.border_colors,
            border_size_eighths: props.border_size_eighths,
            border_sizes: props.border_sizes,
            border_style: props.border_style,
            border_styles: props.border_styles,
        },
        table_cell_pagination,
        table_cell_line_spacing,
        table_cell_column_breaks,
        table_cell_blank_paragraphs,
        table_nested_pagination,
        table_cell_tab_stops,
    )
}

pub(super) fn normalize_table_grid_widths(widths: &[u32], model_grid_cols: usize) -> Vec<f32> {
    if widths.len() != model_grid_cols || widths.is_empty() {
        return Vec::new();
    }
    let sum = widths.iter().map(|width| u64::from(*width)).sum::<u64>();
    if sum == 0 {
        return Vec::new();
    }
    widths
        .iter()
        .map(|width| (*width as f64 / sum as f64) as f32)
        .collect()
}
