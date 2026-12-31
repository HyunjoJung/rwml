//! Authored chart drawing: pie/radar/waterfall/treemap/sunburst/box-whisker/funnel and the shared chart frame, ticks and legend.

use super::*;

#[derive(Clone, Copy)]
pub(super) struct ChartTextBox {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) width: f32,
}

pub(super) fn draw_chart_text(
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

pub(super) fn chart_series_color(index: usize) -> rgb::Color {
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

pub(super) fn chart_value_range(chart: &Chart) -> (f64, f64) {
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

pub(super) fn stacked_chart_max(chart: &Chart, category_count: usize) -> f64 {
    let mut max = 0.0;
    for category_index in 0..category_count {
        let total = stacked_category_total(chart, category_index);
        if total > max {
            max = total;
        }
    }
    max.max(1.0)
}

pub(super) fn stacked_category_total(chart: &Chart, category_index: usize) -> f64 {
    chart
        .series
        .iter()
        .filter_map(|series| series.values.get(category_index).copied())
        .filter(|value| value.is_finite() && *value > 0.0)
        .sum()
}

pub(super) fn chart_bubble_size_range(chart: &Chart) -> (f64, f64) {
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

pub(super) fn format_chart_tick(value: f64) -> String {
    if !value.is_finite() {
        return "0".to_string();
    }
    if (value.fract()).abs() < 0.001 {
        format!("{}", value.round() as i64)
    } else {
        format!("{value:.1}")
    }
}

pub(super) fn fill_line_segment(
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

pub(super) fn fill_area_shape(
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
pub(super) struct ChartRect {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
}

#[derive(Clone, Copy)]
pub(super) struct PieSlice {
    pub(super) cx: f32,
    pub(super) cy: f32,
    pub(super) radius: f32,
    pub(super) start_angle: f32,
    pub(super) sweep: f32,
}

pub(super) fn fill_pie_slice(
    scene: &mut PageScene,
    slice: PieSlice,
    color: rgb::Color,
) -> Result<()> {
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
pub(super) struct RingSlice {
    pub(super) cx: f32,
    pub(super) cy: f32,
    pub(super) inner_radius: f32,
    pub(super) outer_radius: f32,
    pub(super) start_angle: f32,
    pub(super) sweep: f32,
}

pub(super) fn fill_ring_slice(
    scene: &mut PageScene,
    ring: RingSlice,
    color: rgb::Color,
) -> Result<()> {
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

pub(super) fn draw_pie_chart(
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

pub(super) fn draw_radar_chart(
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

pub(super) fn draw_waterfall_chart(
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

pub(super) fn draw_treemap_chart(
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

pub(super) fn draw_sunburst_chart(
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

pub(super) fn draw_box_whisker_chart(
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

pub(super) fn percentile(sorted: &[f64], frac: f64) -> f64 {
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

pub(super) fn draw_funnel_chart(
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

pub(super) fn project_chart_frame(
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

pub(super) fn draw_authored_chart(
    scene: &mut PageScene,
    chart: &Chart,
    rect: ChartRect,
    tcx: &mut TextCx<'_>,
) -> Result<()> {
    project_chart_frame(scene, rect.x, rect.y, rect.w, rect.h)?;
    draw_authored_chart_contents(scene, chart, rect, tcx)
}

/// Paint a chart's title, plot, and labels without its opaque frame.
pub(super) fn draw_authored_chart_contents(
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
