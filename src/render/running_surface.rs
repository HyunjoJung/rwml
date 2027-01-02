//! Running header/footer surfaces: drawing, per-page variants, section assignment and page-number lines.

use super::*;

pub(super) fn draw_running_surface_items(
    scene: &mut PageScene,
    items: Vec<RunningSurfaceItem>,
    placement: RunningSurfacePaintPlacement,
    cx: &mut TextCx<'_>,
) -> Result<f32> {
    let (mut y, limit_y) = placement.vertical_bounds;
    let geom = placement.geom;
    let page_context = placement.page_context;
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
                let mut x_shift = 0.0_f32;
                for run in line.runs {
                    let run_x0 = x0 + x_shift;
                    if let Some(url) = run.link.clone() {
                        let left = run_x0 + run.x;
                        scene.push_link_ltrb(
                            [left, y, left + run.width(), y + line.height],
                            url,
                            LinkClip::from_ltrb([0.0, y, geom.page_w, limit_y]),
                        )?;
                    }
                    x_shift += project_page_scene_run_with_page_context(
                        scene,
                        run,
                        run_x0,
                        baseline,
                        page_context,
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
                            page_context,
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

pub(super) trait RunningSurfaceSetup {
    fn header(&self) -> &[Block];
    fn first_header(&self) -> &[Block];
    fn even_header(&self) -> &[Block];
    fn footer(&self) -> &[Block];
    fn first_footer(&self) -> &[Block];
    fn even_footer(&self) -> &[Block];
    fn title_page(&self) -> bool;
}

#[derive(Clone, Copy)]
pub(super) enum RunningSurfaceVariant {
    Default,
    First,
    Even,
}

pub(super) fn running_surface_variants_for_page<T: RunningSurfaceSetup + ?Sized>(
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

pub(super) fn running_surface_line_spacing(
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

pub(super) fn running_surface_tab_stops(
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

pub(super) fn running_surface_table_cell_line_spacing(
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

pub(super) fn running_surface_table_cell_tab_stops(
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

pub(super) fn running_surface_table_rows(
    hints: &RunningSurfacePaginationHints,
    variant: RunningSurfaceVariant,
    header: bool,
) -> &[Vec<TableRowPaginationHint>] {
    match (header, variant) {
        (true, RunningSurfaceVariant::Default) => &hints.header.table_rows,
        (true, RunningSurfaceVariant::First) => &hints.first_header.table_rows,
        (true, RunningSurfaceVariant::Even) => &hints.even_header.table_rows,
        (false, RunningSurfaceVariant::Default) => &hints.footer.table_rows,
        (false, RunningSurfaceVariant::First) => &hints.first_footer.table_rows,
        (false, RunningSurfaceVariant::Even) => &hints.even_footer.table_rows,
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

pub(super) fn running_header_footer_blocks_for_page<T: RunningSurfaceSetup + ?Sized>(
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

pub(super) fn assign_section_to_render_pages(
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

pub(super) fn display_page_numbers(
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

pub(super) fn layout_page_number_line(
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
