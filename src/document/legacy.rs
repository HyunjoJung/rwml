//! Legacy `.doc` comment/note/text-box/header-footer extraction from
//! [`DocState`] and from the assembled model.

use super::*;

#[cfg(feature = "docx")]
pub(super) fn note_kind_text(notes: &[Note], kind: NoteKind) -> String {
    let mut raw = String::new();
    for note in notes.iter().filter(|note| note.kind == kind) {
        raw.push_str(&note.text);
        raw.push('\n');
    }
    text::finalize(&raw)
}

#[cfg(feature = "docx")]
pub(super) fn comment_records_text(comments: &[Comment]) -> String {
    let mut raw = String::new();
    for comment in comments {
        if !comment.text.trim().is_empty() {
            raw.push_str(&comment.text);
            raw.push('\n');
        }
    }
    text::finalize(&raw)
}

#[cfg(feature = "docx")]
pub(super) fn text_box_records_text(text_boxes: &[TextBox]) -> String {
    let mut raw = String::new();
    for text_box in text_boxes {
        raw.push_str(&text_box.text);
        raw.push('\n');
    }
    text::finalize(&raw)
}

pub(super) fn legacy_doc_comments_from_state(state: &DocState) -> Vec<Comment> {
    let model = doc_model_from_doc_state(state);
    legacy_doc_comments_from_model_with_metadata(
        &model,
        &state.annotation_metadata,
        &state.annotation_owners,
    )
}

pub(super) fn legacy_doc_comments_from_model_with_metadata(
    model: &DocModel,
    metadata: &[annotation::LegacyDocCommentMetadata],
    owners: &[String],
) -> Vec<Comment> {
    let mut comments = legacy_doc_comments_from_model_regions(model);
    if comments.len() < metadata.len() {
        comments = legacy_doc_comments_from_annotation_blocks(model, metadata.len());
    }
    for (comment, meta) in comments.iter_mut().zip(metadata) {
        comment.initials = meta
            .initials
            .clone()
            .filter(|initials| !initials.is_empty());
        comment.author = meta
            .owner_index
            .and_then(|index| owners.get(index))
            .filter(|owner| !owner.is_empty())
            .cloned();
    }
    comments
}

pub(super) fn legacy_doc_comments_from_model_regions(model: &DocModel) -> Vec<Comment> {
    let mut comments = Vec::new();
    for region in model.source_regions(SourceRegionKind::Annotation) {
        let text = model.source_region_text(region);
        if text.is_empty() {
            continue;
        }
        let index = comments.len();
        comments.push(Comment {
            id: format!("legacy-doc-annotation-{index}"),
            anchor: Some(legacy_doc_region_anchor(
                "legacy-doc-annotation",
                index,
                region,
                &text,
            )),
            text,
            ..Comment::default()
        });
    }
    comments
}

pub(super) fn legacy_doc_comments_from_annotation_blocks(
    model: &DocModel,
    target_count: usize,
) -> Vec<Comment> {
    let mut comments = Vec::new();
    for region in model.source_regions(SourceRegionKind::Annotation) {
        for block in model.source_region_blocks(region) {
            let text = legacy_doc_block_text(block);
            if text.is_empty() {
                continue;
            }
            let index = comments.len();
            comments.push(Comment {
                id: format!("legacy-doc-annotation-{index}"),
                anchor: Some(legacy_doc_region_anchor(
                    "legacy-doc-annotation",
                    index,
                    region,
                    &text,
                )),
                text,
                ..Comment::default()
            });
            if comments.len() == target_count {
                return comments;
            }
        }
    }
    comments
}

pub(crate) fn legacy_doc_block_text(block: &Block) -> String {
    match block {
        Block::Paragraph(paragraph) => paragraph.text(),
        Block::Table(table) => table
            .rows
            .iter()
            .flat_map(|row| row.cells.iter())
            .map(|cell| cell.text())
            .collect::<Vec<_>>()
            .join(""),
        Block::PageBreak => "\n".to_string(),
        Block::Image(_) | Block::Chart(_) | Block::SectionBreak(_) => String::new(),
    }
}

pub(super) fn legacy_doc_notes_from_model(model: &DocModel) -> Vec<Note> {
    let mut notes = Vec::new();
    push_legacy_doc_notes(
        model,
        SourceRegionKind::Footnote,
        NoteKind::Footnote,
        "legacy-doc-footnote",
        &mut notes,
    );
    push_legacy_doc_notes(
        model,
        SourceRegionKind::Endnote,
        NoteKind::Endnote,
        "legacy-doc-endnote",
        &mut notes,
    );
    notes
}

pub(super) fn legacy_doc_notes_from_state(state: &DocState) -> Vec<Note> {
    let model = doc_model_from_doc_state(state);
    let footnote_ref_cps = legacy_doc_note_reference_cps_from_state(state, FIB_FCLCB_PLCFFND_REF);
    let endnote_ref_cps = legacy_doc_note_reference_cps_from_state(state, FIB_FCLCB_PLCFEND_REF);
    if footnote_ref_cps.is_empty() && endnote_ref_cps.is_empty() {
        let mut notes = legacy_doc_notes_from_model(&model);
        attach_legacy_doc_footnote_marker_anchors(&mut notes, state);
        attach_legacy_doc_endnote_marker_anchors(&mut notes, state);
        return notes;
    }
    let mut notes = Vec::new();
    let footnote_exact = push_legacy_doc_notes_with_reference_anchors(
        &model,
        SourceRegionKind::Footnote,
        NoteKind::Footnote,
        "legacy-doc-footnote",
        &footnote_ref_cps,
        state,
        &mut notes,
    );
    let endnote_exact = push_legacy_doc_notes_with_reference_anchors(
        &model,
        SourceRegionKind::Endnote,
        NoteKind::Endnote,
        "legacy-doc-endnote",
        &endnote_ref_cps,
        state,
        &mut notes,
    );
    if !footnote_exact {
        attach_legacy_doc_footnote_marker_anchors(&mut notes, state);
    }
    if !endnote_exact {
        attach_legacy_doc_endnote_marker_anchors(&mut notes, state);
    }
    notes
}

#[cfg(feature = "docx")]
pub(crate) fn legacy_project_promoted_running_surfaces(
    assembled: &mut assemble::LegacyBuildOutput,
) -> bool {
    if assembled.promoted_running_block_ranges.is_empty() {
        return true;
    }

    let block_count = assembled.model.blocks.len();
    let aligned = assembled.pagination_hints.len() == block_count
        && assembled.line_spacing_hints.len() == block_count
        && assembled.tab_stops.len() == block_count
        && assembled.note_reference_anchors.len() == block_count
        && assembled.column_break_offsets.len() == block_count
        && assembled.table_cell_column_break_offsets.len() == block_count
        && assembled.section_column_gap_pt.len() == block_count
        && assembled.section_column_layouts.len() == block_count
        && assembled.section_column_separators.len() == block_count
        && assembled.section_column_rtl.len() == block_count
        && assembled.table_row_pagination.len() == block_count
        && assembled.table_cell_pagination.len() == block_count
        && assembled.table_cell_line_spacing.len() == block_count
        && assembled.table_cell_tab_stops.len() == block_count;
    #[cfg(feature = "render")]
    let aligned = aligned
        && assembled.render_tab_stops.len() == block_count
        && assembled.render_table_cell_tab_stops.len() == block_count;
    if !aligned {
        return false;
    }

    let mut ranges = assembled.promoted_running_block_ranges.clone();
    ranges.sort_unstable();
    if ranges
        .iter()
        .any(|&(start, end)| start >= end || end > block_count)
        || ranges.windows(2).any(|pair| pair[0].1 > pair[1].0)
    {
        return false;
    }
    if ranges.iter().any(|&(start, end)| {
        !assembled.model.regions.iter().any(|region| {
            region.kind == SourceRegionKind::HeaderFooter
                && region.block_start == start
                && region.block_end == end
        })
    }) {
        return false;
    }
    let regions = &assembled.model.regions;
    if regions
        .iter()
        .any(|region| region.block_start > region.block_end || region.block_end > block_count)
        || regions.windows(2).any(|pair| {
            pair[0].block_end > pair[1].block_start
                || pair[0].text_start.saturating_add(pair[0].text_len) > pair[1].text_start
        })
    {
        return false;
    }

    let mut removed = vec![false; block_count];
    for &(start, end) in &ranges {
        let Some(slots) = removed.get_mut(start..end) else {
            return false;
        };
        if slots.iter().any(|slot| *slot) {
            return false;
        }
        slots.fill(true);
    }
    for region in &assembled.model.regions {
        let intersects = removed[region.block_start..region.block_end]
            .iter()
            .any(|slot| *slot);
        let selected = region.kind == SourceRegionKind::HeaderFooter
            && ranges
                .binary_search(&(region.block_start, region.block_end))
                .is_ok();
        if intersects != selected {
            return false;
        }
    }

    let mut removed_prefix = vec![0usize; block_count.saturating_add(1)];
    for (index, slot) in removed.iter().enumerate() {
        removed_prefix[index + 1] = removed_prefix[index] + usize::from(*slot);
    }
    let mut text_start = 0usize;
    let mut remapped_regions = Vec::with_capacity(assembled.model.regions.len());
    for region in &assembled.model.regions {
        if region.kind == SourceRegionKind::HeaderFooter
            && ranges
                .binary_search(&(region.block_start, region.block_end))
                .is_ok()
        {
            continue;
        }
        let mut region = region.clone();
        region.block_start -= removed_prefix[region.block_start];
        region.block_end -= removed_prefix[region.block_end];
        region.text_start = text_start;
        text_start = text_start.saturating_add(region.text_len);
        remapped_regions.push(region);
    }

    retain_legacy_conversion_slots(&mut assembled.model.blocks, &removed);
    retain_legacy_conversion_slots(&mut assembled.pagination_hints, &removed);
    retain_legacy_conversion_slots(&mut assembled.line_spacing_hints, &removed);
    retain_legacy_conversion_slots(&mut assembled.tab_stops, &removed);
    #[cfg(feature = "render")]
    retain_legacy_conversion_slots(&mut assembled.render_tab_stops, &removed);
    retain_legacy_conversion_slots(&mut assembled.note_reference_anchors, &removed);
    retain_legacy_conversion_slots(&mut assembled.column_break_offsets, &removed);
    retain_legacy_conversion_slots(&mut assembled.table_cell_column_break_offsets, &removed);
    retain_legacy_conversion_slots(&mut assembled.section_column_gap_pt, &removed);
    retain_legacy_conversion_slots(&mut assembled.section_column_layouts, &removed);
    retain_legacy_conversion_slots(&mut assembled.section_column_separators, &removed);
    retain_legacy_conversion_slots(&mut assembled.section_column_rtl, &removed);
    retain_legacy_conversion_slots(&mut assembled.table_row_pagination, &removed);
    retain_legacy_conversion_slots(&mut assembled.table_cell_pagination, &removed);
    retain_legacy_conversion_slots(&mut assembled.table_cell_line_spacing, &removed);
    retain_legacy_conversion_slots(&mut assembled.table_cell_tab_stops, &removed);
    #[cfg(feature = "render")]
    retain_legacy_conversion_slots(&mut assembled.render_table_cell_tab_stops, &removed);
    assembled.model.regions = remapped_regions;
    assembled.model.meta.stats = assemble::compute_stats(&assembled.model.blocks);
    assembled.promoted_running_block_ranges.clear();
    true
}

#[cfg(feature = "docx")]
pub(super) fn retain_legacy_conversion_slots<T>(values: &mut Vec<T>, removed: &[bool]) {
    let mut slots = removed.iter();
    values.retain(|_| slots.next().is_some_and(|removed| !removed));
}

#[cfg(feature = "docx")]
pub(super) fn legacy_promote_exact_notes_for_fresh_conversion(
    state: &DocState,
    assembled: &mut assemble::LegacyBuildOutput,
) -> Vec<Vec<Option<crate::model::NoteWritePayload>>> {
    let Some((model, body_block_end, payloads)) =
        legacy_model_with_exact_promoted_notes(state, assembled)
    else {
        return Vec::new();
    };

    assembled.model = model;
    assembled.pagination_hints.truncate(body_block_end);
    assembled.line_spacing_hints.truncate(body_block_end);
    assembled.tab_stops.truncate(body_block_end);
    #[cfg(feature = "render")]
    assembled.render_tab_stops.truncate(body_block_end);
    assembled.note_reference_anchors.truncate(body_block_end);
    assembled.column_break_offsets.truncate(body_block_end);
    assembled
        .table_cell_column_break_offsets
        .truncate(body_block_end);
    assembled.section_column_gap_pt.truncate(body_block_end);
    assembled.section_column_layouts.truncate(body_block_end);
    assembled.section_column_separators.truncate(body_block_end);
    assembled.section_column_rtl.truncate(body_block_end);
    assembled.table_row_pagination.truncate(body_block_end);
    assembled.table_cell_pagination.truncate(body_block_end);
    assembled.table_cell_line_spacing.truncate(body_block_end);
    assembled.table_cell_tab_stops.truncate(body_block_end);
    #[cfg(feature = "render")]
    assembled
        .render_table_cell_tab_stops
        .truncate(body_block_end);
    payloads
}

#[cfg(feature = "docx")]
type PromotedLegacyNotes = (
    DocModel,
    usize,
    Vec<Vec<Option<crate::model::NoteWritePayload>>>,
);

#[cfg(feature = "docx")]
pub(super) fn legacy_model_with_exact_promoted_notes(
    state: &DocState,
    assembled: &assemble::LegacyBuildOutput,
) -> Option<PromotedLegacyNotes> {
    if [
        SourceRegionKind::Annotation,
        SourceRegionKind::TextBox,
        SourceRegionKind::HeaderFooter,
    ]
    .into_iter()
    .any(|kind| legacy_region_kind_has_blocks(&assembled.model, kind))
    {
        return None;
    }

    let footnote_refs = legacy_doc_note_reference_cps_from_state(state, FIB_FCLCB_PLCFFND_REF);
    let endnote_refs = legacy_doc_note_reference_cps_from_state(state, FIB_FCLCB_PLCFEND_REF);
    if footnote_refs.is_empty() && endnote_refs.is_empty() {
        return None;
    }

    let mut expected = legacy_exact_note_family(
        assembled,
        SourceRegionKind::Footnote,
        NoteKind::Footnote,
        &footnote_refs,
    )?;
    expected.extend(legacy_exact_note_family(
        assembled,
        SourceRegionKind::Endnote,
        NoteKind::Endnote,
        &endnote_refs,
    )?);
    if expected.is_empty() {
        return None;
    }
    expected.sort_by_key(|(source_cp, _, _)| *source_cp);
    if expected.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
        return None;
    }

    let body_block_end = assembled
        .model
        .source_regions(SourceRegionKind::Main)
        .map(|region| region.block_end)
        .max()?
        .min(assembled.model.blocks.len());
    if body_block_end == 0 || assembled.note_reference_anchors.len() != assembled.model.blocks.len()
    {
        return None;
    }

    let mut captured = assembled
        .note_reference_anchors
        .iter()
        .enumerate()
        .flat_map(|(block_index, anchors)| {
            anchors
                .iter()
                .map(move |anchor| (anchor.source_cp, block_index, anchor.text_offset))
        })
        .collect::<Vec<_>>();
    captured.sort_by_key(|(source_cp, _, _)| *source_cp);
    if captured.len() != expected.len() || captured.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
        return None;
    }

    let mut notes_by_block = (0..body_block_end)
        .map(|_| Vec::<(usize, AuthoredNote, Option<crate::model::NoteWritePayload>)>::new())
        .collect::<Vec<_>>();
    for ((expected_cp, note, payload), (captured_cp, block_index, text_offset)) in
        expected.into_iter().zip(captured)
    {
        if expected_cp != captured_cp || block_index >= body_block_end {
            return None;
        }
        notes_by_block[block_index].push((text_offset, note, payload));
    }

    let mut model = assembled.model.clone();
    let mut payloads = Vec::with_capacity(body_block_end);
    for (block_index, mut notes) in notes_by_block.into_iter().enumerate() {
        if notes.is_empty() {
            payloads.push(match &model.blocks[block_index] {
                Block::Paragraph(paragraph) => vec![None; paragraph.runs.len()],
                _ => Vec::new(),
            });
            continue;
        }
        notes.sort_by_key(|(offset, _, _)| *offset);
        let Some(Block::Paragraph(paragraph)) = model.blocks.get_mut(block_index) else {
            return None;
        };
        let authored = notes
            .iter()
            .map(|(offset, note, _)| (*offset, note.clone()))
            .collect::<Vec<_>>();
        if !attach_authored_notes_to_paragraph(paragraph, authored) {
            return None;
        }
        let mut expected_notes = notes.into_iter();
        let mut run_payloads = Vec::with_capacity(paragraph.runs.len());
        for run in &paragraph.runs {
            let Some(attached) = &run.note else {
                run_payloads.push(None);
                continue;
            };
            let (_, expected_note, payload) = expected_notes.next()?;
            if attached != &expected_note {
                return None;
            }
            run_payloads.push(payload);
        }
        if expected_notes.next().is_some() {
            return None;
        }
        payloads.push(run_payloads);
    }

    model.blocks.truncate(body_block_end);
    model.regions.retain(|region| {
        region.kind == SourceRegionKind::Main && region.block_end <= body_block_end
    });
    model.meta.stats = assemble::compute_stats(&model.blocks);
    Some((model, body_block_end, payloads))
}

#[cfg(feature = "docx")]
fn legacy_note_write_payload(
    assembled: &assemble::LegacyBuildOutput,
    kind: NoteKind,
    text: &str,
    range: std::ops::Range<usize>,
) -> Option<crate::model::NoteWritePayload> {
    if range.is_empty() {
        return None;
    }
    let blocks = assembled.model.blocks.get(range.clone())?.to_vec();
    let mut table_pagination = Vec::with_capacity(blocks.len());
    for (local_index, block) in blocks.iter().enumerate() {
        match block {
            Block::Paragraph(_) | Block::PageBreak | Block::Image(_) | Block::Chart(_) => {
                table_pagination.push(None);
            }
            Block::Table(_) => {
                let index = range.start.checked_add(local_index)?;
                table_pagination.push(Some(crate::model::TablePaginationHints {
                    rows: assembled.table_row_pagination.get(index)?.clone(),
                    cells: assembled.table_cell_pagination.get(index)?.clone(),
                    cell_line_spacing: assembled.table_cell_line_spacing.get(index)?.clone(),
                    cell_column_breaks: assembled
                        .table_cell_column_break_offsets
                        .get(index)?
                        .clone(),
                    cell_blank_paragraphs: Vec::new(),
                    nested: Vec::new(),
                    cell_tabs: assembled.table_cell_tab_stops.get(index)?.clone(),
                    after_blank: false,
                }));
            }
            Block::SectionBreak(_) => return None,
        }
    }
    Some(crate::model::NoteWritePayload {
        kind,
        text: text.to_string(),
        blocks,
        pagination: assembled.pagination_hints.get(range.clone())?.to_vec(),
        line_spacing: assembled.line_spacing_hints.get(range.clone())?.to_vec(),
        tab_stops: assembled.tab_stops.get(range.clone())?.to_vec(),
        column_break_offsets: assembled.column_break_offsets.get(range)?.to_vec(),
        table_pagination,
        blank_paragraphs: Vec::new(),
    })
}

#[cfg(feature = "docx")]
fn legacy_note_block_ranges_for_reference_count(
    model: &DocModel,
    region_kind: SourceRegionKind,
    reference_count: usize,
) -> Option<Vec<std::ops::Range<usize>>> {
    if reference_count == 0 {
        return None;
    }
    let regions: Vec<&SourceRegion> = model.source_regions(region_kind).collect();
    // When PlcffndTxt / PlcfendTxt split the subdocument into per-note regions,
    // use their exact block ranges directly (including empty footnotes).
    if !regions.is_empty()
        && regions
            .iter()
            .all(|region| region.source_story_index.is_some())
    {
        if regions.len() != reference_count {
            return None;
        }
        return Some(
            regions
                .into_iter()
                .map(|region| region.block_start..region.block_end)
                .collect(),
        );
    }
    if reference_count == 1 {
        let nonempty: Vec<std::ops::Range<usize>> = regions
            .into_iter()
            .filter(|region| {
                region.block_start < region.block_end
                    && (!model.source_region_text(region).is_empty()
                        || legacy_blocks_have_media(model.source_region_blocks(region)))
            })
            .map(|region| region.block_start..region.block_end)
            .collect();
        return (nonempty.len() == 1).then_some(nonempty);
    }
    let mut ranges = Vec::new();
    for region in regions {
        for (offset, block) in model.source_region_blocks(region).iter().enumerate() {
            if legacy_doc_block_text(block).is_empty() && !legacy_block_has_media(block) {
                continue;
            }
            let index = region.block_start + offset;
            ranges.push(index..index + 1);
        }
    }
    (ranges.len() == reference_count).then_some(ranges)
}

#[cfg(feature = "docx")]
fn legacy_blocks_have_media(blocks: &[Block]) -> bool {
    blocks.iter().any(legacy_block_has_media)
}

#[cfg(feature = "docx")]
fn legacy_block_has_media(block: &Block) -> bool {
    match block {
        Block::Image(_) | Block::Chart(_) => true,
        Block::Paragraph(p) => p.runs.iter().any(|run| run.image.is_some()),
        Block::Table(t) => t
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .any(|cell| legacy_blocks_have_media(&cell.blocks)),
        Block::PageBreak | Block::SectionBreak(_) => false,
    }
}

#[cfg(feature = "docx")]
pub(super) fn legacy_exact_note_family(
    assembled: &assemble::LegacyBuildOutput,
    region_kind: SourceRegionKind,
    note_kind: NoteKind,
    reference_cps: &[usize],
) -> Option<Vec<(usize, AuthoredNote, Option<crate::model::NoteWritePayload>)>> {
    let model = &assembled.model;
    let has_note_content = legacy_region_kind_has_blocks(model, region_kind);
    let has_story_regions = model
        .source_regions(region_kind)
        .any(|region| region.source_story_index.is_some());
    if reference_cps.is_empty() {
        return (!has_note_content).then(Vec::new);
    }
    if !has_note_content && !has_story_regions {
        return None;
    }
    let ranges =
        legacy_note_block_ranges_for_reference_count(model, region_kind, reference_cps.len())?;
    if ranges.len() != reference_cps.len() {
        return None;
    }
    let mut out = Vec::with_capacity(reference_cps.len());
    for (&source_cp, range) in reference_cps.iter().zip(ranges) {
        let blocks = model.blocks.get(range.clone())?;
        let text = docx::blocks_text(blocks);
        if text.is_empty() && !has_story_regions && !legacy_blocks_have_media(blocks) {
            return None;
        }
        let payload = legacy_note_write_payload(assembled, note_kind, &text, range);
        out.push((
            source_cp,
            AuthoredNote {
                kind: note_kind,
                text,
            },
            payload,
        ));
    }
    Some(out)
}

#[cfg(feature = "docx")]
pub(super) fn legacy_region_kind_has_blocks(model: &DocModel, kind: SourceRegionKind) -> bool {
    model
        .source_regions(kind)
        .any(|region| region.block_start < region.block_end)
}

#[cfg(feature = "docx")]
pub(crate) fn attach_authored_notes_to_paragraph(
    paragraph: &mut Paragraph,
    mut notes: Vec<(usize, AuthoredNote)>,
) -> bool {
    if notes.is_empty() {
        return true;
    }
    notes.sort_by_key(|(offset, _)| *offset);
    if notes.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
        return false;
    }

    let mut out_runs = Vec::with_capacity(paragraph.runs.len().saturating_add(notes.len()));
    let mut char_start = 0usize;
    let mut note_iter = notes.into_iter().peekable();
    let mut has_non_empty_run = false;

    for run in &paragraph.runs {
        let run_chars = if run.text.is_ascii() {
            run.text.len()
        } else {
            run.text.chars().count()
        };
        let char_end = char_start.saturating_add(run_chars);
        if run_chars == 0 {
            out_runs.push(run.clone());
            continue;
        }
        let first_non_empty = !has_non_empty_run;
        has_non_empty_run = true;

        let mut run_notes: Vec<(usize, AuthoredNote)> = Vec::new();
        while let Some(&(offset, _)) = note_iter.peek() {
            let matches_run = if offset == 0 {
                first_non_empty && char_start == 0
            } else {
                offset > char_start && offset <= char_end
            };
            if !matches_run {
                break;
            }
            if let Some((offset, note)) = note_iter.next() {
                run_notes.push((offset - char_start, note));
            }
        }

        if run_notes.is_empty() {
            out_runs.push(run.clone());
            char_start = char_end;
            continue;
        }

        let touches_end = run_notes
            .last()
            .is_some_and(|(local_offset, _)| *local_offset == run_chars);
        if run.image.is_some()
            || !matches!(run.field, FieldRole::None)
            || run.comment.is_some()
            || run.revision.is_some()
            || run.content_control.is_some()
            || run.bookmark.is_some()
            || (touches_end && run.note.is_some())
        {
            return false;
        }

        let mut char_indices = run.text.char_indices().enumerate().peekable();
        let mut prev_byte = 0usize;
        for (local_offset, note) in run_notes {
            let split_byte = if local_offset == run_chars {
                run.text.len()
            } else {
                let mut found = None;
                while let Some(&(idx, (byte, _))) = char_indices.peek() {
                    if idx == local_offset {
                        found = Some(byte);
                        break;
                    }
                    char_indices.next();
                }
                let Some(byte) = found else {
                    return false;
                };
                byte
            };
            let mut piece = run.clone();
            piece.text = run.text[prev_byte..split_byte].to_string();
            piece.note = Some(note);
            out_runs.push(piece);
            prev_byte = split_byte;
        }
        if prev_byte < run.text.len() {
            let mut tail = run.clone();
            tail.text = run.text[prev_byte..].to_string();
            out_runs.push(tail);
        }
        char_start = char_end;
    }

    if note_iter.peek().is_some() {
        return false;
    }
    paragraph.runs = out_runs;
    true
}

pub(super) fn legacy_doc_text_boxes_from_model(model: &DocModel) -> Vec<TextBox> {
    model
        .source_regions(SourceRegionKind::TextBox)
        .enumerate()
        .filter_map(|(index, region)| {
            let text = model.source_region_text(region);
            (!text.is_empty()).then(|| TextBox {
                id: format!("legacy-doc-text-box-{index}"),
                anchor: Some(legacy_doc_region_anchor(
                    "legacy-doc-text-box",
                    index,
                    region,
                    &text,
                )),
                text,
            })
        })
        .collect()
}

pub(super) fn legacy_doc_text_boxes_from_state(state: &DocState) -> Vec<TextBox> {
    let model = doc_model_from_doc_state(state);
    let shape_anchor_cps = legacy_doc_shape_anchor_cps_from_state(state);
    if !shape_anchor_cps.is_empty() {
        let anchors = legacy_doc_body_cp_anchors(state, &shape_anchor_cps);
        if anchors.len() == shape_anchor_cps.len() {
            if let Some(mut text_boxes) =
                legacy_doc_text_boxes_for_anchor_count(&model, anchors.len())
            {
                for (text_box, anchor) in text_boxes.iter_mut().zip(anchors) {
                    text_box.anchor = Some(TextAnchor {
                        id: format!("{}@body-cp{}", text_box.id, anchor.source_cp),
                        text: anchor.text,
                    });
                }
                return text_boxes;
            }
        }
    }
    legacy_doc_text_boxes_from_model(&model)
}

pub(super) fn legacy_doc_text_boxes_for_anchor_count(
    model: &DocModel,
    anchor_count: usize,
) -> Option<Vec<TextBox>> {
    if anchor_count == 0 {
        return None;
    }
    if anchor_count == 1 {
        let text_boxes = legacy_doc_text_boxes_from_model(model);
        return (text_boxes.len() == 1).then_some(text_boxes);
    }

    let mut text_boxes = Vec::new();
    for region in model.source_regions(SourceRegionKind::TextBox) {
        for block in model.source_region_blocks(region) {
            let text = legacy_doc_block_text(block);
            if text.is_empty() {
                continue;
            }
            let index = text_boxes.len();
            text_boxes.push(TextBox {
                id: format!("legacy-doc-text-box-{index}"),
                anchor: Some(legacy_doc_region_anchor(
                    "legacy-doc-text-box",
                    index,
                    region,
                    &text,
                )),
                text,
            });
        }
    }
    (text_boxes.len() == anchor_count).then_some(text_boxes)
}

pub(super) fn legacy_doc_header_footers_from_model(model: &DocModel) -> Vec<HeaderFooter> {
    let mut records = Vec::new();
    for region in model.source_regions(SourceRegionKind::HeaderFooter) {
        let text = model.source_region_text(region);
        if text.is_empty() {
            continue;
        }
        records.push(HeaderFooter {
            id: format!("legacy-doc-header-footer-{}", records.len()),
            kind: legacy_doc_header_footer_kind(region.source_story_index),
            section: legacy_doc_header_footer_section(region.source_story_index),
            text,
        });
    }
    records
}

pub(super) fn legacy_doc_header_footer_section(story_index: Option<usize>) -> Option<usize> {
    story_index?.checked_sub(6).map(|index| index / 6)
}

pub(super) fn legacy_doc_header_footer_kind(story_index: Option<usize>) -> HeaderFooterKind {
    let Some(story_index) = story_index else {
        return HeaderFooterKind::Unknown;
    };
    let Some(position) = story_index.checked_sub(6).map(|index| index % 6) else {
        return HeaderFooterKind::Unknown;
    };
    match position {
        0 => HeaderFooterKind::EvenPageHeader,
        1 => HeaderFooterKind::OddPageHeader,
        2 => HeaderFooterKind::EvenPageFooter,
        3 => HeaderFooterKind::OddPageFooter,
        4 => HeaderFooterKind::FirstPageHeader,
        _ => HeaderFooterKind::FirstPageFooter,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct LegacyDocBodyCpAnchor {
    source_cp: usize,
    text: String,
}

pub(super) const FIB_FCLCB_PLCFFND_REF: usize = 2;
pub(super) const FIB_FCLCB_PLCSPA_MOM: usize = 40;
pub(super) const FIB_FCLCB_PLCFEND_REF: usize = 46;

pub(super) fn legacy_doc_note_reference_cps_from_state(
    state: &DocState,
    fclcb_index: usize,
) -> Vec<usize> {
    let Some((fc, lcb)) = fib::fc_lcb_pair(&state.word, fclcb_index) else {
        return Vec::new();
    };
    let max_notes = state
        .limits
        .max_text_bytes
        .min(annotation::MAX_LEGACY_DOC_NOTE_RANGES);
    annotation::legacy_doc_note_reference_cps(&state.table, fc, lcb, state.fib.ccp_text, max_notes)
}

pub(super) fn legacy_doc_shape_anchor_cps_from_state(state: &DocState) -> Vec<usize> {
    let Some((fc, lcb)) = fib::fc_lcb_pair(&state.word, FIB_FCLCB_PLCSPA_MOM) else {
        return Vec::new();
    };
    annotation::legacy_doc_shape_anchor_cps(&state.table, fc, lcb, state.fib.ccp_text)
}

pub(super) fn push_legacy_doc_notes_with_reference_anchors(
    model: &DocModel,
    region_kind: SourceRegionKind,
    note_kind: NoteKind,
    id_prefix: &str,
    reference_cps: &[usize],
    state: &DocState,
    out: &mut Vec<Note>,
) -> bool {
    if !reference_cps.is_empty() {
        let anchors = legacy_doc_body_cp_anchors(state, reference_cps);
        if anchors.len() == reference_cps.len() {
            if let Some(mut notes) = legacy_doc_note_records_for_reference_count(
                model,
                region_kind,
                note_kind,
                id_prefix,
                anchors.len(),
            ) {
                for (note, anchor) in notes.iter_mut().zip(anchors) {
                    note.anchor = Some(TextAnchor {
                        id: format!("{}@body-cp{}", note.id, anchor.source_cp),
                        text: anchor.text,
                    });
                }
                out.extend(notes);
                return true;
            }
        }
    }
    push_legacy_doc_notes(model, region_kind, note_kind, id_prefix, out);
    false
}

pub(super) fn legacy_doc_note_records_for_reference_count(
    model: &DocModel,
    region_kind: SourceRegionKind,
    note_kind: NoteKind,
    id_prefix: &str,
    reference_count: usize,
) -> Option<Vec<Note>> {
    if reference_count == 0 {
        return None;
    }
    let regions: Vec<&SourceRegion> = model.source_regions(region_kind).collect();
    if !regions.is_empty()
        && regions
            .iter()
            .all(|region| region.source_story_index.is_some())
    {
        if regions.len() != reference_count {
            return None;
        }
        return Some(
            regions
                .into_iter()
                .enumerate()
                .map(|(index, region)| {
                    let text = model.source_region_text(region);
                    Note {
                        id: format!("{id_prefix}-{index}"),
                        kind: note_kind,
                        anchor: Some(legacy_doc_region_anchor(id_prefix, index, region, &text)),
                        text,
                    }
                })
                .collect(),
        );
    }
    if reference_count == 1 {
        let mut notes = Vec::new();
        push_legacy_doc_notes(model, region_kind, note_kind, id_prefix, &mut notes);
        return (notes.len() == 1).then_some(notes);
    }

    let mut notes = Vec::new();
    for region in regions {
        for block in model.source_region_blocks(region) {
            let text = legacy_doc_block_text(block);
            if text.is_empty() {
                continue;
            }
            let index = notes.len();
            notes.push(Note {
                id: format!("{id_prefix}-{index}"),
                kind: note_kind,
                anchor: Some(legacy_doc_region_anchor(id_prefix, index, region, &text)),
                text,
            });
        }
    }
    (notes.len() == reference_count).then_some(notes)
}

pub(super) fn legacy_doc_body_cp_anchors(
    state: &DocState,
    source_cps: &[usize],
) -> Vec<LegacyDocBodyCpAnchor> {
    if source_cps.is_empty() {
        return Vec::new();
    }
    let decoded = legacy_doc_decoded_text(state);
    let main_len = (state.fib.ccp_text as usize).min(decoded.units().len());
    let boundaries = legacy_doc_body_boundaries(decoded.units(), main_len);
    let mut span_cache: std::collections::HashMap<(usize, usize), Option<String>> =
        std::collections::HashMap::new();
    let mut anchors = Vec::with_capacity(source_cps.len());
    for &source_cp in source_cps {
        if source_cp >= main_len {
            return Vec::new();
        }
        let span = legacy_doc_body_span_for_cp(&boundaries, main_len, source_cp);
        let text = span_cache
            .entry(span)
            .or_insert_with(|| {
                let text = text::finalize(&decoded.text(span.0, span.1));
                (!text.is_empty()).then_some(text)
            })
            .clone();
        let Some(text) = text else {
            return Vec::new();
        };
        anchors.push(LegacyDocBodyCpAnchor { source_cp, text });
    }
    anchors
}

pub(super) fn attach_legacy_doc_footnote_marker_anchors(notes: &mut [Note], state: &DocState) {
    if notes.iter().any(|note| note.kind == NoteKind::Endnote) {
        return;
    }
    let mut footnotes: Vec<_> = notes
        .iter_mut()
        .filter(|note| note.kind == NoteKind::Footnote)
        .collect();
    attach_legacy_doc_body_marker_anchors_to_notes(&mut footnotes, state, 0x0002);
}

pub(super) fn attach_legacy_doc_endnote_marker_anchors(notes: &mut [Note], state: &DocState) {
    if notes.iter().any(|note| note.kind == NoteKind::Footnote) {
        return;
    }
    let mut endnotes: Vec<_> = notes
        .iter_mut()
        .filter(|note| note.kind == NoteKind::Endnote)
        .collect();
    attach_legacy_doc_body_marker_anchors_to_notes(&mut endnotes, state, 0x0002);
}

pub(super) fn attach_legacy_doc_body_marker_anchors_to_notes(
    notes: &mut [&mut Note],
    state: &DocState,
    marker: u16,
) {
    if notes.is_empty() {
        return;
    }
    let anchors = legacy_doc_body_marker_anchors(state, marker);
    if anchors.len() != notes.len() {
        return;
    }
    for (note, anchor) in notes.iter_mut().zip(anchors) {
        note.anchor = Some(TextAnchor {
            id: format!("{}@body-cp{}", note.id, anchor.source_cp),
            text: anchor.text,
        });
    }
}

pub(super) fn legacy_doc_body_marker_anchors(
    state: &DocState,
    marker: u16,
) -> Vec<LegacyDocBodyCpAnchor> {
    let decoded = legacy_doc_decoded_text(state);
    let main_len = (state.fib.ccp_text as usize).min(decoded.units().len());
    let units = &decoded.units()[..main_len];
    let boundaries = legacy_doc_body_boundaries(units, main_len);
    let mut span_cache: std::collections::HashMap<(usize, usize), Option<String>> =
        std::collections::HashMap::new();
    units
        .iter()
        .enumerate()
        .filter_map(|(source_cp, unit)| {
            if *unit != marker {
                return None;
            }
            let span = legacy_doc_body_span_for_cp(&boundaries, main_len, source_cp);
            let text = span_cache
                .entry(span)
                .or_insert_with(|| {
                    let text = text::finalize(&decoded.text(span.0, span.1));
                    (!text.is_empty()).then_some(text)
                })
                .clone()?;
            Some(LegacyDocBodyCpAnchor { source_cp, text })
        })
        .collect()
}

fn legacy_doc_body_boundaries(units: &[u16], main_len: usize) -> Vec<usize> {
    units[..main_len]
        .iter()
        .enumerate()
        .filter_map(|(index, &unit)| legacy_doc_body_marker_context_boundary(unit).then_some(index))
        .collect()
}

fn legacy_doc_body_span_for_cp(
    boundaries: &[usize],
    main_len: usize,
    source_cp: usize,
) -> (usize, usize) {
    let before = boundaries.partition_point(|&boundary| boundary < source_cp);
    let start = if before == 0 {
        0
    } else {
        boundaries[before - 1] + 1
    };
    let after = boundaries.partition_point(|&boundary| boundary <= source_cp);
    let end = boundaries.get(after).copied().unwrap_or(main_len);
    (start, end)
}

pub(super) fn legacy_doc_decoded_text(state: &DocState) -> assemble::LegacyText {
    assemble::decode_with_symbols(
        &state.word,
        &state.pieces,
        state.enc,
        &assemble::LegacySymbols {
            chpx: &state.chpx,
            prm1_patches: &state.prm1_patches,
            fonts: &state.fonts,
        },
    )
}

pub(super) fn legacy_doc_body_marker_context_boundary(unit: u16) -> bool {
    matches!(unit, 0x0007 | 0x000D)
}

pub(super) fn push_legacy_doc_notes(
    model: &DocModel,
    region_kind: SourceRegionKind,
    note_kind: NoteKind,
    id_prefix: &str,
    out: &mut Vec<Note>,
) {
    let mut index = 0usize;
    for region in model.source_regions(region_kind) {
        let text = model.source_region_text(region);
        if text.is_empty() {
            continue;
        }
        out.push(Note {
            id: format!("{id_prefix}-{index}"),
            kind: note_kind,
            anchor: Some(legacy_doc_region_anchor(id_prefix, index, region, &text)),
            text,
        });
        index += 1;
    }
}

pub(super) fn legacy_doc_region_anchor(
    id_prefix: &str,
    index: usize,
    region: &SourceRegion,
    text: &str,
) -> TextAnchor {
    TextAnchor {
        id: format!(
            "{id_prefix}-{index}@cp{}+{}",
            region.source_start_cp, region.source_len_cp
        ),
        text: text.to_string(),
    }
}

impl DocState {
    /// Open and decode a Word 97–2003 `.doc` from an already-opened OLE2 container.
    pub(super) fn open_from_container(
        mut container: ole::Container,
        word: Vec<u8>,
        limits: &DocumentLimits,
    ) -> Result<Self> {
        let fib = Fib::parse(&word)?;

        // Refuse encrypted/obfuscated docs (catdoc/POI behaviour) rather than
        // indexing scrambled bytes.
        if fib.encrypted {
            return Err(Error::Encrypted {
                obfuscated: fib.obfuscated,
            });
        }
        // Pre-Word-97 (Word 6/95) has an all-8-bit text model and a different
        // FIB/piece-table layout; route those to a fallback extractor.
        if fib.nfib < 0x00C1 {
            return Err(Error::UnsupportedVersion(fib.nfib));
        }

        // Prefer the table stream the FIB selects; fall back to the other since
        // some writers emit only one.
        let table = container
            .stream(fib.table_stream())?
            .or(container.stream(if fib.which_table_stream_one {
                "0Table"
            } else {
                "1Table"
            })?)
            .ok_or(Error::MissingStream("0Table/1Table"))?;

        let end = fib.fc_clx.saturating_add(fib.lcb_clx).min(table.len());
        let clx = table
            .get(fib.fc_clx..end)
            .ok_or_else(|| Error::PieceTable("CLX out of table bounds".into()))?;

        let clx::ParsedClx { pieces, prcs } = clx::parse(clx)?;
        if pieces.is_empty() {
            return Err(Error::PieceTable("empty piece table".into()));
        }
        let prm1_patches = chpx::compile_pcd_prm1_patches(&prcs);

        // Paragraph properties (best-effort) for table reconstruction; an empty
        // table degrades gracefully to plain-paragraph rendering.
        let papx = papx::parse(&word, &table, fib.fc_plcf_bte_papx, fib.lcb_plcf_bte_papx);
        // Character properties (bold/italic/…) for the rich model; unused by text().
        let chpx = chpx::parse(&word, &table, fib.fc_plcf_bte_chpx, fib.lcb_plcf_bte_chpx);
        // Style sheet (heading levels, style names) for the rich model.
        let stylesheet = stsh::StyleSheet::parse(&table, fib.fc_stshf, fib.lcb_stshf);
        // Font-name table, for resolving CHPX font indices to family names.
        let fonts = ffn::parse(&table, fib.fc_sttbf_ffn, fib.lcb_sttbf_ffn);
        let annotation_owners = annotation::legacy_doc_comment_owners(&fib, &table);
        let annotation_metadata = annotation::legacy_doc_comment_metadata(&fib, &table);
        // The Data stream holds inline pictures and binary field operands.
        let data = container.stream("Data")?.unwrap_or_default();
        let damaged_stream = container.damaged_stream();
        // List tables for autonumber reconstruction.
        let mut lists = list::parse(
            &table,
            fib.fc_plf_lst,
            fib.lcb_plf_lst,
            fib.fc_plf_lfo,
            fib.lcb_plf_lfo,
        );
        lists.decode_bullets(&fonts);

        let enc = text::encoding_for_codepage(fib.ansi_codepage());
        let (decoded, exceeded) = {
            let mut numberer = list::Numberer::new(&lists);
            text::decode_pieces_with_limit(
                &word,
                &pieces,
                enc,
                &papx,
                &mut numberer,
                &assemble::LegacySymbols {
                    chpx: &chpx,
                    prm1_patches: &prm1_patches,
                    fonts: &fonts,
                },
                limits.max_text_bytes,
            )
        };
        if exceeded || text::finalize(&decoded.labeled).len() > limits.max_text_bytes {
            return Err(Error::PieceTable(format!(
                "extracted text exceeds limit ({} bytes)",
                limits.max_text_bytes
            )));
        }
        Ok(DocState {
            labeled: decoded.labeled,
            fib,
            word,
            table,
            pieces,
            papx,
            chpx,
            prm1_patches,
            stylesheet,
            lists,
            fonts,
            annotation_owners,
            annotation_metadata,
            data,
            enc,
            unmapped_symbols: std::sync::OnceLock::new(),
            omitted_header_sections: std::sync::OnceLock::new(),
            omitted_pictures: std::sync::OnceLock::new(),
            damaged_stream,
            limits: limits.clone(),
        })
    }
}

#[cfg(feature = "docx")]
pub(super) fn merge_field_name(instruction: &str) -> Option<String> {
    annotation::merge_field_name(instruction)
}
