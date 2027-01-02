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
            vmerge_span_height: None,
        }],
        min_height: 0.0,
        cant_split: true,
        clip_to_height: false,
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
            vmerge_span_height: None,
        }],
        min_height: 0.0,
        cant_split: false,
        clip_to_height: false,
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
    let mut table = TableContinuationCursor::new(vec![row(1, 1, 10.0), row(2, 5, 15.0)], 1, geom);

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
    let vector = paginate_with_column_gap(items(), geom, &final_section, Some(5.0), None, false);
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
            vmerge_span_height: None,
        }],
        min_height: 0.0,
        cant_split,
        clip_to_height: false,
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
            vmerge_span_height: None,
        }],
        min_height: 0.0,
        cant_split: true,
        clip_to_height: false,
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
    for (page_height, top, bottom) in [(15840, 2563, 1134), (16838, 1417, 1134), (12240, 1021, 737)]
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
        page_context: None,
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
        page_context: None,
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
        page_context: None,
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
        page_context: None,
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
        page_context: None,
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
        page_context: None,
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
        page_context: None,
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
        page_context: None,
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
