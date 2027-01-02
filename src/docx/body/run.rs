//! Run (`w:r`), drawing, hyperlink, and simple-field reading.

use super::*;

/// Read a `<w:r>`: its `w:rPr` formatting plus text / breaks / drawings. Returns
/// a (possibly empty) text run followed by any inline image runs.
/// Push an extracted drawing's image and/or text-box text as plain runs so they
/// surface in the body / exporters / renderer.
pub(super) fn push_drawing_runs(images: &mut Vec<Run>, img: Option<Image>, txbx: String) {
    if let Some(img) = img {
        images.push(Run {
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
    if !txbx.trim().is_empty() {
        images.push(Run {
            text: txbx,
            props: CharProps::default(),
            field: FieldRole::None,
            field_dirty: false,
            field_unsupported_reason: None,
            image: None,
            comment: None,
            revision: None,
            content_control: None,
            bookmark: None,
            note: None,
        });
    }
}

const RPR_CACHE_CAP: usize = 16;

#[derive(Clone, Default)]
pub(super) struct RprCacheEntry {
    pstyle: Option<String>,
    raw: Vec<u8>,
    props: CharProps,
}

#[derive(Clone, Default)]
pub(in crate::docx) struct RprCache {
    entries: Vec<RprCacheEntry>,
}

impl RprCache {
    pub(super) fn get(&mut self, pstyle: Option<&str>, raw: &[u8]) -> Option<CharProps> {
        let idx = self
            .entries
            .iter()
            .position(|e| e.raw.as_slice() == raw && e.pstyle.as_deref() == pstyle)?;
        if idx > 0 {
            self.entries[..=idx].rotate_right(1);
        }
        Some(self.entries[0].props.clone())
    }

    pub(super) fn insert(&mut self, pstyle: Option<&str>, raw: &[u8], props: CharProps) {
        if self.entries.len() < RPR_CACHE_CAP {
            self.entries.insert(
                0,
                RprCacheEntry {
                    pstyle: pstyle.map(str::to_owned),
                    raw: raw.to_vec(),
                    props,
                },
            );
        } else if let Some(mut recycled) = self.entries.pop() {
            match (recycled.pstyle.as_mut(), pstyle) {
                (Some(dst), Some(src)) => {
                    dst.clear();
                    dst.push_str(src);
                }
                (None, Some(src)) => recycled.pstyle = Some(src.to_owned()),
                (_, None) => recycled.pstyle = None,
            }
            recycled.raw.clear();
            recycled.raw.extend_from_slice(raw);
            recycled.props = props;
            self.entries.insert(0, recycled);
        }
    }
}

enum DeferredRpr<'a> {
    None,
    RawSlice(&'a [u8]),
    Parsed(CharProps),
}

#[inline]
pub(super) fn read_run_into<'a>(
    r: &mut Xml<'a>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    link: Option<&str>,
    depth: u32,
    mut complex_field: Option<&mut ComplexFieldTracker>,
    runs: &mut Vec<Run>,
) {
    // A run can recurse back into block content through a drawing's text box
    // (drawing → txbxContent → paragraph → run → drawing …); `depth` threads the
    // structural recursion budget across that boundary so MAX_DEPTH bounds it.
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return;
    }
    let base_index = runs.len();
    let well_formed = ctx.well_formed_xml.get();
    let mut deferred_rpr: DeferredRpr<'a> = DeferredRpr::None;
    let mut text = String::new();
    let mut text_is_field_result = false;
    let mut has_field_markup = false;
    let mut images: Vec<Run> = Vec::new();
    let mut image_result_runs = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"rPr" => {
                    if well_formed {
                        let rest = *r.get_ref();
                        if let Some((close_start, _close_end)) =
                            crate::docx::xml_text::find_matching_end_tag(rest, 0, b"rPr")
                        {
                            deferred_rpr = DeferredRpr::RawSlice(&rest[..close_start]);
                            *r.get_mut() = &rest[close_start..];
                            let _ = r.read_event();
                            continue;
                        }
                    }
                    deferred_rpr =
                        DeferredRpr::Parsed(read_rpr_resolved(r, ctx.styles, paragraph_style_id));
                }
                b"fldChar" => {
                    has_field_markup = true;
                    ctx.mark_inline_note_ref_ineligible();
                    apply_complex_field_char(&e, ctx, complex_field.as_deref_mut(), base_index);
                    skip_subtree(r);
                }
                b"instrText" => {
                    has_field_markup = true;
                    ctx.mark_inline_note_ref_ineligible();
                    let instruction = read_text(r);
                    if let Some(tracker) = complex_field.as_deref_mut() {
                        tracker.push_instruction(&instruction);
                    }
                }
                b"t" => {
                    let in_result = complex_field
                        .as_deref()
                        .map(ComplexFieldTracker::in_result)
                        .unwrap_or(false);
                    if in_result {
                        text_is_field_result = true;
                    }
                    read_text_into(r, &mut text);
                }
                b"sym" => {
                    if append_run_symbol(&mut text, &e) {
                        let in_result = complex_field
                            .as_deref()
                            .map(ComplexFieldTracker::in_result)
                            .unwrap_or(false);
                        if in_result {
                            text_is_field_result = true;
                        }
                    }
                    skip_subtree(r);
                }
                b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" => {
                    append_run_inline_marker(
                        &mut text,
                        &e,
                        complex_field.as_deref(),
                        &mut text_is_field_result,
                    );
                    skip_subtree(r);
                }
                b"drawing" | b"pict" | b"object" => {
                    ctx.mark_inline_note_ref_ineligible();
                    let start = images.len();
                    let (img, txbx) = read_drawing(r, ctx, depth);
                    push_drawing_runs(&mut images, img, txbx);
                    if complex_field
                        .as_deref()
                        .is_some_and(ComplexFieldTracker::in_result)
                    {
                        image_result_runs.extend(start..images.len());
                    }
                }
                // AlternateContent can wrap either ordinary run children or the
                // DrawingML/VML forms of the same shape; materialize one branch.
                b"AlternateContent" => {
                    ctx.mark_inline_note_ref_ineligible();
                    append_run_alternate_content(
                        r,
                        ctx,
                        paragraph_style_id,
                        depth + 1,
                        complex_field.as_deref_mut(),
                        base_index,
                        &mut RunSink {
                            text: &mut text,
                            text_is_field_result: &mut text_is_field_result,
                            images: &mut images,
                            image_result_runs: &mut image_result_runs,
                        },
                    );
                }
                b"footnoteReference" | b"endnoteReference" => {
                    ctx.record_inline_note_ref(
                        local(e.name().as_ref()) == b"endnoteReference",
                        &e,
                        text.chars().count(),
                    );
                    #[cfg(feature = "render")]
                    {
                        append_render_note_marker(&mut text, &e, ctx);
                        mark_complex_field_result_text(
                            complex_field.as_deref(),
                            &mut text_is_field_result,
                        );
                    }
                    skip_subtree(r);
                }
                #[cfg(feature = "render")]
                b"footnoteRef" | b"endnoteRef" => {
                    append_render_note_marker(&mut text, &e, ctx);
                    mark_complex_field_result_text(
                        complex_field.as_deref(),
                        &mut text_is_field_result,
                    );
                    skip_subtree(r);
                }
                _ => {
                    if !matches!(
                        local(e.name().as_ref()),
                        b"del"
                            | b"moveFrom"
                            | b"footnoteRef"
                            | b"endnoteRef"
                            | b"commentReference"
                            | b"lastRenderedPageBreak"
                            | b"proofErr"
                    ) {
                        ctx.mark_inline_note_ref_ineligible();
                    }
                    skip_subtree(r);
                }
            },
            Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"fldChar" => {
                    has_field_markup = true;
                    ctx.mark_inline_note_ref_ineligible();
                    apply_complex_field_char(&e, ctx, complex_field.as_deref_mut(), base_index)
                }
                b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" => {
                    append_run_inline_marker(
                        &mut text,
                        &e,
                        complex_field.as_deref(),
                        &mut text_is_field_result,
                    );
                }
                b"sym" if append_run_symbol(&mut text, &e) => {
                    let in_result = complex_field
                        .as_deref()
                        .map(ComplexFieldTracker::in_result)
                        .unwrap_or(false);
                    if in_result {
                        text_is_field_result = true;
                    }
                }
                b"footnoteReference" | b"endnoteReference" => {
                    ctx.record_inline_note_ref(
                        local(e.name().as_ref()) == b"endnoteReference",
                        &e,
                        text.chars().count(),
                    );
                    #[cfg(feature = "render")]
                    {
                        append_render_note_marker(&mut text, &e, ctx);
                        mark_complex_field_result_text(
                            complex_field.as_deref(),
                            &mut text_is_field_result,
                        );
                    }
                }
                #[cfg(feature = "render")]
                b"footnoteRef" | b"endnoteRef" => {
                    append_render_note_marker(&mut text, &e, ctx);
                    mark_complex_field_result_text(
                        complex_field.as_deref(),
                        &mut text_is_field_result,
                    );
                }
                _ => {}
            },
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let preserve_empty_run = text.is_empty()
        && images.is_empty()
        && !has_field_markup
        && complex_field
            .as_deref()
            .is_some_and(|tracker| tracker.preserve_empty_runs && tracker.phase.is_none());
    if !text.is_empty() || preserve_empty_run {
        let props = match deferred_rpr {
            DeferredRpr::Parsed(props) => props,
            DeferredRpr::None => resolve_cached_rpr(ctx, paragraph_style_id, &[]),
            DeferredRpr::RawSlice(raw) => resolve_cached_rpr(ctx, paragraph_style_id, raw),
        };
        if !props.hidden && !text.is_empty() && !text_is_field_result {
            let _ = ctx.charge_text(&text);
        }
        if !text.is_empty() {
            ctx.add_inline_note_ref_chars(text.chars().count());
        }
        if text_is_field_result {
            if let Some(tracker) = complex_field.as_deref_mut() {
                tracker.push_result_run(runs.len(), &text, link.is_some());
            }
        }
        if runs.is_empty() && runs.capacity() == 0 {
            runs.reserve_exact(1);
        }
        runs.push(Run {
            text,
            props,
            field: link
                .map(|u| FieldRole::Hyperlink { url: u.to_string() })
                .unwrap_or(FieldRole::None),
            field_dirty: false,
            field_unsupported_reason: None,
            image: None,
            comment: None,
            revision: None,
            content_control: None,
            bookmark: None,
            note: None,
        });
    }
    if let Some(tracker) = complex_field {
        let image_start = runs.len();
        for image_index in image_result_runs {
            let Some(run) = images.get(image_index) else {
                continue;
            };
            if !run.text.is_empty() {
                tracker.push_result_run(image_start + image_index, &run.text, false);
            }
        }
    }
    if let Some(url) = link {
        for run in &mut images {
            run.field = FieldRole::Hyperlink {
                url: url.to_string(),
            };
        }
    }
    if !images.is_empty() {
        runs.extend(images);
    }
}

#[cfg(feature = "render")]
pub(super) fn append_render_note_marker(
    text: &mut String,
    element: &BytesStart<'_>,
    ctx: &Ctx<'_>,
) {
    let Some(notes) = ctx.render_notes else {
        return;
    };
    let name = element.name();
    let name = local(name.as_ref());
    let label = if matches!(name, b"footnoteReference" | b"endnoteReference") {
        notes.reference_label(element)
    } else {
        ctx.render_note_entry
            .borrow()
            .as_ref()
            .and_then(|(endnote, id)| {
                (*endnote == (name == b"endnoteRef"))
                    .then(|| notes.render_label(*endnote, id))
                    .flatten()
            })
    };
    if let Some(label) = label {
        text.push_str(label);
    }
}

pub(super) fn append_run_inline_marker(
    text: &mut String,
    e: &BytesStart<'_>,
    complex_field: Option<&ComplexFieldTracker>,
    text_is_field_result: &mut bool,
) -> bool {
    let marker = match local(e.name().as_ref()) {
        b"tab" => Some('\t'),
        b"br" => Some(if is_page_break_type(e) {
            PAGE_BREAK_MARKER
        } else if is_column_break_type(e) {
            COLUMN_BREAK_MARKER
        } else {
            '\n'
        }),
        b"cr" => Some('\n'),
        b"noBreakHyphen" => Some('-'),
        b"softHyphen" => Some('\u{00ad}'),
        _ => None,
    };
    if let Some(marker) = marker {
        mark_complex_field_result_text(complex_field, text_is_field_result);
        text.push(marker);
        true
    } else {
        false
    }
}

pub(super) fn mark_complex_field_result_text(
    complex_field: Option<&ComplexFieldTracker>,
    text_is_field_result: &mut bool,
) {
    if complex_field.is_some_and(ComplexFieldTracker::in_result) {
        *text_is_field_result = true;
    }
}

pub(super) fn append_run_symbol(text: &mut String, e: &BytesStart<'_>) -> bool {
    let Some(value) = attr_local_trimmed(e, b"char") else {
        return false;
    };
    let font = attr_local_trimmed(e, b"font");
    let Some(ch) = computed_run_symbol_char(font.as_deref(), &value) else {
        return false;
    };
    text.push(ch);
    true
}

/// Run-accumulation sink threaded through the run readers: the flattened text
/// plus the image runs materialized alongside it, and which of those are field
/// results. Bundled so the recursive `AlternateContent` readers pass one borrow
/// instead of four.
pub(super) struct RunSink<'a> {
    text: &'a mut String,
    text_is_field_result: &'a mut bool,
    images: &'a mut Vec<Run>,
    image_result_runs: &'a mut Vec<usize>,
}

pub(super) fn append_run_alternate_content(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    depth: u32,
    mut complex_field: Option<&mut ComplexFieldTracker>,
    base_index: usize,
    sink: &mut RunSink<'_>,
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
                    append_run_alternate_content_branch(
                        r,
                        ctx,
                        paragraph_style_id,
                        depth + 1,
                        complex_field.as_deref_mut(),
                        base_index,
                        sink,
                    );
                }
                _ => skip_subtree(r),
            },
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn append_run_alternate_content_branch(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    depth: u32,
    mut complex_field: Option<&mut ComplexFieldTracker>,
    base_index: usize,
    sink: &mut RunSink<'_>,
) {
    if depth > MAX_DEPTH {
        skip_over_depth_subtree(r, ctx);
        return;
    }
    let text = &mut *sink.text;
    let text_is_field_result = &mut *sink.text_is_field_result;
    let images = &mut *sink.images;
    let image_result_runs = &mut *sink.image_result_runs;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"r" => {
                    let start = images.len();
                    let mut nested_complex_field = ComplexFieldTracker::default();
                    read_run_into(
                        r,
                        ctx,
                        paragraph_style_id,
                        None,
                        depth + 1,
                        Some(&mut nested_complex_field),
                        images,
                    );
                    nested_complex_field.apply_pending(images);
                    if complex_field
                        .as_deref()
                        .is_some_and(ComplexFieldTracker::in_result)
                    {
                        image_result_runs.extend(start..images.len());
                    }
                }
                b"fldChar" => {
                    apply_complex_field_char(&e, ctx, complex_field.as_deref_mut(), base_index);
                    skip_subtree(r);
                }
                b"instrText" => {
                    let instruction = read_text(r);
                    if let Some(tracker) = complex_field.as_deref_mut() {
                        tracker.push_instruction(&instruction);
                    }
                }
                b"t" => {
                    let in_result = complex_field
                        .as_deref()
                        .map(ComplexFieldTracker::in_result)
                        .unwrap_or(false);
                    if in_result {
                        *text_is_field_result = true;
                    }
                    read_text_into(r, text);
                }
                b"sym" => {
                    if append_run_symbol(text, &e) {
                        let in_result = complex_field
                            .as_deref()
                            .map(ComplexFieldTracker::in_result)
                            .unwrap_or(false);
                        if in_result {
                            *text_is_field_result = true;
                        }
                    }
                    skip_subtree(r);
                }
                b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" => {
                    append_run_inline_marker(
                        text,
                        &e,
                        complex_field.as_deref(),
                        text_is_field_result,
                    );
                    skip_subtree(r);
                }
                b"drawing" | b"pict" | b"object" => {
                    let start = images.len();
                    let (img, txbx) = read_drawing(r, ctx, depth);
                    push_drawing_runs(images, img, txbx);
                    if complex_field
                        .as_deref()
                        .is_some_and(ComplexFieldTracker::in_result)
                    {
                        image_result_runs.extend(start..images.len());
                    }
                }
                b"fldSimple" => {
                    let start = images.len();
                    images.extend(read_fldsimple(r, &e, ctx, paragraph_style_id, depth));
                    if complex_field
                        .as_deref()
                        .is_some_and(ComplexFieldTracker::in_result)
                    {
                        image_result_runs.extend(start..images.len());
                    }
                }
                b"hyperlink" => {
                    let start = images.len();
                    read_hyperlink_into(r, &e, ctx, paragraph_style_id, depth, images);
                    if complex_field
                        .as_deref()
                        .is_some_and(ComplexFieldTracker::in_result)
                    {
                        image_result_runs.extend(start..images.len());
                    }
                }
                b"sdt" => {
                    let start = images.len();
                    let mut nested_complex_field = ComplexFieldTracker::default();
                    append_content_control_runs_with_complex(
                        r,
                        ctx,
                        paragraph_style_id,
                        None,
                        depth + 1,
                        images,
                        &mut nested_complex_field,
                    );
                    if complex_field
                        .as_deref()
                        .is_some_and(ComplexFieldTracker::in_result)
                    {
                        image_result_runs.extend(start..images.len());
                    }
                }
                b"customXml" | b"ins" | b"moveTo" | b"smartTag" | b"sdtContent" | b"bdo"
                | b"dir" => {
                    let start = images.len();
                    let mut nested_complex_field = ComplexFieldTracker::default();
                    append_runs_container_with_complex(
                        r,
                        ctx,
                        paragraph_style_id,
                        None,
                        depth + 1,
                        images,
                        &mut nested_complex_field,
                    );
                    if complex_field
                        .as_deref()
                        .is_some_and(ComplexFieldTracker::in_result)
                    {
                        image_result_runs.extend(start..images.len());
                    }
                }
                b"AlternateContent" => append_run_alternate_content(
                    r,
                    ctx,
                    paragraph_style_id,
                    depth + 1,
                    complex_field.as_deref_mut(),
                    base_index,
                    &mut RunSink {
                        text: &mut *text,
                        text_is_field_result: &mut *text_is_field_result,
                        images: &mut *images,
                        image_result_runs: &mut *image_result_runs,
                    },
                ),
                #[cfg(feature = "render")]
                b"footnoteReference" | b"endnoteReference" | b"footnoteRef" | b"endnoteRef" => {
                    append_render_note_marker(text, &e, ctx);
                    mark_complex_field_result_text(complex_field.as_deref(), text_is_field_result);
                    skip_subtree(r);
                }
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"fldChar" => {
                    apply_complex_field_char(&e, ctx, complex_field.as_deref_mut(), base_index)
                }
                b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" => {
                    append_run_inline_marker(
                        text,
                        &e,
                        complex_field.as_deref(),
                        text_is_field_result,
                    );
                }
                b"sym" if append_run_symbol(text, &e) => {
                    let in_result = complex_field
                        .as_deref()
                        .map(ComplexFieldTracker::in_result)
                        .unwrap_or(false);
                    if in_result {
                        *text_is_field_result = true;
                    }
                }
                #[cfg(feature = "render")]
                b"footnoteReference" | b"endnoteReference" | b"footnoteRef" | b"endnoteRef" => {
                    append_render_note_marker(text, &e, ctx);
                    mark_complex_field_result_text(complex_field.as_deref(), text_is_field_result);
                }
                _ => {}
            },
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn apply_complex_field_char(
    e: &BytesStart<'_>,
    ctx: &Ctx<'_>,
    tracker: Option<&mut ComplexFieldTracker>,
    index: usize,
) {
    let Some(tracker) = tracker else {
        return;
    };
    match field_char_type(e).as_deref() {
        Some("begin") => tracker.begin(),
        Some("separate") => tracker.separate(index),
        Some("end") => tracker.end(ctx, index),
        _ => {}
    }
}

fn resolve_cached_rpr(ctx: &Ctx<'_>, paragraph_style_id: Option<&str>, raw: &[u8]) -> CharProps {
    if let Ok(mut cache) = ctx.rpr_cache.try_borrow_mut() {
        if let Some(hit) = cache.get(paragraph_style_id, raw) {
            return hit;
        }
    }
    let props = if raw.is_empty() {
        let mut props = CharProps::default();
        let p = ctx.styles.resolved_run_props_ref(paragraph_style_id);
        Styles::apply_resolved_run_props_with_p_and_c(
            p,
            None,
            DirectRunPropsValues::default(),
            &mut props,
        );
        props
    } else {
        let mut sub_reader = crate::docx::xml_text::xml_reader_bytes(raw, true);
        read_rpr_resolved(&mut sub_reader, ctx.styles, paragraph_style_id)
    };
    if let Ok(mut cache) = ctx.rpr_cache.try_borrow_mut() {
        cache.insert(paragraph_style_id, raw, props.clone());
    }
    props
}

/// Read `<w:rPr>` formatting overrides and resolve directly against `styles`
/// without allocating a `String` for `<w:rStyle>`.
fn read_rpr_resolved(
    r: &mut Xml<'_>,
    styles: &Styles,
    paragraph_style_id: Option<&str>,
) -> CharProps {
    let mut direct = DirectRunPropsValues::default();
    let mut char_style: Option<&crate::docx::styles::RunProps> = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"rPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_rpr_alternate_content_resolved(r, styles, &mut char_style, &mut direct);
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                apply_rpr_child_resolved(styles, &mut char_style, &mut direct, &e);
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"rPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    let mut props = CharProps::default();
    let p = styles.resolved_run_props_ref(paragraph_style_id);
    Styles::apply_resolved_run_props_with_p_and_c(p, char_style, direct, &mut props);
    props
}

fn read_rpr_alternate_content_resolved<'s>(
    r: &mut Xml<'_>,
    styles: &'s Styles,
    char_style: &mut Option<&'s crate::docx::styles::RunProps>,
    direct: &mut DirectRunPropsValues,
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
                        read_rpr_alternate_content_branch_resolved(
                            r, styles, char_style, direct, name,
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

fn read_rpr_alternate_content_branch_resolved<'s>(
    r: &mut Xml<'_>,
    styles: &'s Styles,
    char_style: &mut Option<&'s crate::docx::styles::RunProps>,
    direct: &mut DirectRunPropsValues,
    branch: &[u8],
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"rPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_rpr_alternate_content_resolved(r, styles, char_style, direct);
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => {
                apply_rpr_child_resolved(styles, char_style, direct, &e);
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

#[inline]
fn apply_rpr_child_resolved<'s>(
    styles: &'s Styles,
    char_style: &mut Option<&'s crate::docx::styles::RunProps>,
    direct: &mut DirectRunPropsValues,
    e: &BytesStart<'_>,
) {
    match local(e.name().as_ref()) {
        b"rStyle" => {
            *char_style = attr_local_cow(e, b"val").and_then(|value| {
                let trimmed = value.trim();
                (!trimmed.is_empty())
                    .then(|| styles.character_run_props_ref(trimmed))
                    .flatten()
            });
        }
        _ => apply_direct_run_props_child(direct, e),
    }
}

/// Scan a `<w:drawing>`/`<w:pict>` subtree for the first image or modeled chart
/// relationship plus any text-box (`w:txbxContent`) text. Honors
/// `mc:AlternateContent` (descends a single branch) so duplicate DrawingML/VML
/// representations are not counted twice.
#[derive(Default)]
pub(super) struct DrawingReadState {
    image: Option<Image>,
    chart: Option<Chart>,
    text: String,
    anchor: DrawingAnchorOffset,
    extent: Option<DrawingExtent>,
    alt: Option<String>,
}

pub(super) fn read_drawing(r: &mut Xml<'_>, ctx: &Ctx<'_>, depth: u32) -> (Option<Image>, String) {
    let mut state = DrawingReadState::default();
    // Start from the caller's structural depth (not 0) so the recursion budget is
    // continuous across the drawing/text-box boundary.
    walk_drawing(r, ctx, &mut state, depth);
    if let Some(mut chart) = state.chart.take() {
        chart.alt = state.alt.take();
        if let Some(extent) = state.extent {
            chart.width_px = emu_to_px(extent.cx);
            chart.height_px = emu_to_px(extent.cy);
        }
        ctx.push_paragraph_chart(chart);
    }
    (state.image, state.text)
}

/// Recursively consume a drawing subtree through its `End`, collecting the first
/// blip image or modeled chart and all text-box text. `txbxContent` children hold
/// body-level content, parsed with [`read_blocks`] and flattened to text.
pub(super) fn walk_drawing(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    state: &mut DrawingReadState,
    depth: u32,
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"anchor" => {
                    let previous_anchor = state.anchor;
                    let had_image = state.image.is_some();
                    state.anchor = DrawingAnchorOffset {
                        active: true,
                        ..DrawingAnchorOffset::default()
                    };
                    if depth < MAX_DEPTH {
                        walk_drawing(r, ctx, state, depth + 1);
                    } else {
                        skip_over_depth_subtree(r, ctx);
                    }
                    if !had_image {
                        apply_floating_anchor_offset(&mut state.image, &state.anchor);
                    }
                    state.anchor = previous_anchor;
                }
                b"positionH" => {
                    state.anchor.horizontal_page_offset_emu = read_page_position_offset(r, &e);
                }
                b"positionV" => {
                    state.anchor.vertical_page_offset_emu = read_page_position_offset(r, &e);
                }
                b"txbxContent" => {
                    if depth < MAX_DEPTH {
                        ctx.suspend_block_captures();
                        let blocks = read_blocks(r, ctx, depth + 1);
                        ctx.resume_block_captures();
                        append_blocks_text(&mut state.text, &blocks);
                    } else {
                        skip_over_depth_subtree(r, ctx);
                    }
                }
                b"AlternateContent" => walk_alternate_content(r, ctx, state, depth + 1),
                _ => {
                    capture_drawing_alt(&e, &mut state.image, &mut state.alt);
                    capture_drawing_extent(&e, &mut state.extent);
                    if local(e.name().as_ref()) == b"xfrm" {
                        apply_image_rotation(&mut state.image, &e);
                    }
                    if state.image.is_none() {
                        state.image = blip_image(&e, ctx);
                        apply_drawing_alt(&mut state.image, &state.alt);
                        apply_floating_anchor_offset(&mut state.image, &state.anchor);
                    }
                    if state.chart.is_none() {
                        state.chart = drawing_chart(&e, ctx);
                    }
                    if depth < MAX_DEPTH {
                        walk_drawing(r, ctx, state, depth + 1);
                    } else {
                        skip_over_depth_subtree(r, ctx);
                    }
                }
            },
            Ok(Event::Empty(e)) => {
                capture_drawing_alt(&e, &mut state.image, &mut state.alt);
                capture_drawing_extent(&e, &mut state.extent);
                if local(e.name().as_ref()) == b"xfrm" {
                    apply_image_rotation(&mut state.image, &e);
                }
                if state.image.is_none() {
                    state.image = blip_image(&e, ctx);
                    apply_drawing_alt(&mut state.image, &state.alt);
                    apply_floating_anchor_offset(&mut state.image, &state.anchor);
                }
                if state.chart.is_none() {
                    state.chart = drawing_chart(&e, ctx);
                }
            }
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn capture_drawing_alt(
    e: &BytesStart<'_>,
    img: &mut Option<Image>,
    alt: &mut Option<String>,
) {
    if alt.is_some() || local(e.name().as_ref()) != b"docPr" {
        return;
    }
    if let Some(description) = attr_local_trimmed(e, b"descr") {
        *alt = Some(description);
        apply_drawing_alt(img, alt);
    }
}

pub(super) fn apply_drawing_alt(img: &mut Option<Image>, alt: &Option<String>) {
    if let (Some(image), Some(alt)) = (img.as_mut(), alt.as_ref()) {
        image.alt = Some(alt.clone());
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct DrawingAnchorOffset {
    active: bool,
    horizontal_page_offset_emu: Option<i64>,
    vertical_page_offset_emu: Option<i64>,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct DrawingExtent {
    cx: i64,
    cy: i64,
}

pub(super) fn capture_drawing_extent(e: &BytesStart<'_>, extent: &mut Option<DrawingExtent>) {
    if extent.is_some() || local(e.name().as_ref()) != b"extent" {
        return;
    }
    let Some(cx) = attr_i64(e, b"cx").filter(|value| *value > 0) else {
        return;
    };
    let Some(cy) = attr_i64(e, b"cy").filter(|value| *value > 0) else {
        return;
    };
    *extent = Some(DrawingExtent { cx, cy });
}

pub(super) fn emu_to_px(value: i64) -> Option<u32> {
    u32::try_from(value.saturating_add(4_762) / 9_525).ok()
}

pub(super) fn drawing_chart(e: &BytesStart<'_>, ctx: &Ctx<'_>) -> Option<Chart> {
    if local(e.name().as_ref()) != b"chart" {
        return None;
    }
    let id = attr_local_trimmed(e, b"id")?;
    ctx.charts.get(&id).cloned()
}

pub(super) fn read_page_position_offset(r: &mut Xml<'_>, start: &BytesStart<'_>) -> Option<i64> {
    let page_relative =
        attr_local_trimmed(start, b"relativeFrom").is_some_and(|value| value == "page");
    let mut offset = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"posOffset" => {
                if page_relative {
                    offset = read_i64_text(r);
                } else {
                    skip_subtree(r);
                }
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e))
                if matches!(local(e.name().as_ref()), b"positionH" | b"positionV") =>
            {
                break;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    offset
}

pub(super) fn apply_floating_anchor_offset(img: &mut Option<Image>, anchor: &DrawingAnchorOffset) {
    if !anchor.active {
        return;
    }
    if let (Some(image), Some(x), Some(y)) = (
        img.as_mut(),
        anchor.horizontal_page_offset_emu,
        anchor.vertical_page_offset_emu,
    ) {
        image.floating_offset_emu = Some((x, y));
    }
}

pub(super) fn apply_image_rotation(img: &mut Option<Image>, e: &BytesStart<'_>) {
    let Some(image) = img.as_mut() else {
        return;
    };
    let Some(rot) = attr_i64(e, b"rot") else {
        return;
    };
    let units = rot.rem_euclid(21_600_000);
    image.rotation_degrees = Some(((units + 30_000) / 60_000) as i32 % 360);
}

/// `mc:AlternateContent` wraps the SAME box as a `Choice` (DrawingML) and a
/// `Fallback` (VML); descend the first branch only so its text isn't doubled.
pub(super) fn walk_alternate_content(
    r: &mut Xml<'_>,
    ctx: &Ctx<'_>,
    state: &mut DrawingReadState,
    depth: u32,
) {
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"Choice" | b"Fallback" if !took => {
                    took = true;
                    if depth < MAX_DEPTH {
                        walk_drawing(r, ctx, state, depth + 1);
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

/// Append the flattened text of block-level nodes (a text box's paragraphs/tables)
/// to `out`, newline-separated.
pub(super) fn blocks_text(blocks: &[Block]) -> String {
    let mut text = String::new();
    append_blocks_text(&mut text, blocks);
    text
}

pub(super) fn append_blocks_text(out: &mut String, blocks: &[Block]) {
    for b in blocks {
        let chunk = match b {
            Block::Paragraph(p) => p.text(),
            Block::Table(t) => t
                .rows
                .iter()
                .flat_map(|row| row.cells.iter().map(|c| c.text()))
                .filter(|c| !c.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {
                String::new()
            }
        };
        if !chunk.is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&chunk);
        }
    }
}

/// `<a:blip r:embed>` (DrawingML) or `<v:imagedata r:id>` (VML) → the extracted
/// image for that relationship id, if it is one we extracted. When opening a document it
/// carries a key instead of its bytes; see [`super::pictures`].
pub(super) fn blip_image(e: &BytesStart<'_>, ctx: &Ctx<'_>) -> Option<Image> {
    let id = match local(e.name().as_ref()) {
        b"blip" => attr_local(e, b"embed")?,
        b"imagedata" => attr_local(e, b"id")?,
        _ => return None,
    };
    let trimmed = id.trim();
    if !trimmed.is_empty() {
        ctx.seen_image_rids.borrow_mut().insert(trimmed.to_owned());
    }
    ctx.media.get(trimmed).cloned()
}

/// Read `<w:hyperlink>`: resolve its target (external `r:id` rel, or `#anchor`)
/// and append its tagged runs directly into `runs`.
pub(super) fn read_hyperlink_into(
    r: &mut Xml<'_>,
    start: &BytesStart<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    depth: u32,
    runs: &mut Vec<Run>,
) {
    let url = hyperlink_url(start, ctx);
    let mut complex_field = ComplexFieldTracker::default();
    append_runs_container_with_complex(
        r,
        ctx,
        paragraph_style_id,
        url.as_deref(),
        depth + 1,
        runs,
        &mut complex_field,
    );
}

pub(super) fn hyperlink_url(start: &BytesStart<'_>, ctx: &Ctx<'_>) -> Option<String> {
    if let Some(id) = attr_local_trimmed(start, b"id") {
        if let Some((target, _external)) = ctx.rels.get(&id) {
            return Some(target.clone());
        }
    }
    attr_local_trimmed(start, b"anchor").map(|a| format!("#{a}"))
}

/// Read `<w:fldSimple>`: hyperlinks keep link semantics; other simple fields
/// keep normalized instructions, including formatted empty marker results.
pub(super) fn read_fldsimple(
    r: &mut Xml<'_>,
    start: &BytesStart<'_>,
    ctx: &Ctx<'_>,
    paragraph_style_id: Option<&str>,
    depth: u32,
) -> Vec<Run> {
    ctx.last_formula_field_used_table_context.set(false);
    let source_instruction = attr_local(start, b"instr").unwrap_or_default();
    let url = hyperlink_instr_url(&source_instruction);
    let instruction = normalized_field_instruction(&source_instruction);
    let preserve_instruction = url.is_none()
        && !instruction.is_empty()
        && preserves_computed_field_instruction(&instruction, ctx);
    let mut runs = read_runs_container_with_complex(
        r,
        ctx,
        paragraph_style_id,
        url.as_deref(),
        depth + 1,
        preserve_instruction,
    );
    if url.is_none() && !instruction.is_empty() {
        let current_result = runs.iter().map(|run| run.text.as_str()).collect::<String>();
        let computed = computed_simple_field_result(&instruction, ctx, &current_result);
        let preserve_result_instruction =
            computed.is_some() && preserves_computed_field_instruction(&instruction, ctx);
        if runs.is_empty() {
            if let Some(text) = computed {
                runs.push(computed_simple_field_run(
                    instruction.clone(),
                    text,
                    preserve_result_instruction,
                ));
            } else {
                runs.push(empty_simple_field_run(
                    instruction.clone(),
                    unsupported_simple_field_reason_hint(&instruction, ctx),
                ));
            }
            return runs;
        }
        let collapse_dynamic_page =
            computed.is_none() && runs.len() > 1 && is_dynamic_page_field_instruction(&instruction);
        let unsupported_reason = computed
            .is_none()
            .then(|| unsupported_simple_field_reason_hint(&instruction, ctx))
            .flatten();
        for (index, run) in runs.iter_mut().enumerate() {
            if let Some(text) = computed.as_deref() {
                run.field = if index == 0 && preserve_result_instruction {
                    FieldRole::Simple {
                        instruction: instruction.clone(),
                    }
                } else {
                    FieldRole::Other
                };
                run.field_unsupported_reason = None;
                run.text = if index == 0 {
                    text.to_string()
                } else {
                    String::new()
                };
            } else if collapse_dynamic_page {
                if index == 0 {
                    run.field = FieldRole::Simple {
                        instruction: instruction.clone(),
                    };
                    run.field_unsupported_reason = unsupported_reason;
                    run.text = current_result.clone();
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
                    instruction: instruction.clone(),
                };
                run.field_unsupported_reason = unsupported_reason;
            }
        }
    }
    runs
}

pub(super) fn read_empty_fldsimple(start: &BytesStart<'_>, ctx: &Ctx<'_>) -> Option<Run> {
    let instruction =
        normalized_field_instruction(&attr_local(start, b"instr").unwrap_or_default());
    if instruction.is_empty() {
        return None;
    }
    let computed = computed_simple_field_result(&instruction, ctx, "");
    let preserve_instruction =
        computed.is_some() && preserves_computed_field_instruction(&instruction, ctx);
    computed
        .map(|text| computed_simple_field_run(instruction.clone(), text, preserve_instruction))
        .or_else(|| {
            Some(empty_simple_field_run(
                instruction.clone(),
                unsupported_simple_field_reason_hint(&instruction, ctx),
            ))
        })
}

pub(super) fn push_empty_fldsimple_run(runs: &mut Vec<Run>, start: &BytesStart<'_>, ctx: &Ctx<'_>) {
    if let Some(run) = read_empty_fldsimple(start, ctx) {
        runs.push(run);
    }
}

pub(super) fn unsupported_simple_field_reason_hint(
    instruction: &str,
    ctx: &Ctx<'_>,
) -> Option<FieldUnsupportedReason> {
    match FieldKind::from_instruction(instruction) {
        FieldKind::Ref => unsupported_ref_reason_hint(instruction, ctx),
        FieldKind::PageRef => unsupported_page_ref_reason_hint(instruction, ctx),
        FieldKind::NoteRef => unsupported_note_ref_reason_hint(instruction, ctx),
        FieldKind::Toc => unsupported_toc_reason_hint(instruction, ctx),
        FieldKind::TocEntry => unsupported_toc_entry_reason_hint(instruction),
        FieldKind::Page => unsupported_page_reason_hint(instruction, ctx),
        FieldKind::ReferenceIndex(_) => unsupported_reference_index_reason_hint(instruction),
        FieldKind::DocumentStructure(_) => unsupported_document_structure_reason_hint(instruction),
        FieldKind::Dynamic(_) => unsupported_dynamic_reason_hint(instruction),
        FieldKind::Compatibility(_) => unsupported_compatibility_reason_hint(instruction),
        FieldKind::InsertedContent(_) => unsupported_inserted_content_reason_hint(instruction),
        FieldKind::MailMerge(_) => unsupported_mail_merge_reason_hint(instruction),
        FieldKind::Barcode(_) => unsupported_barcode_reason_hint(instruction),
        FieldKind::FormField(_) => unsupported_form_field_reason_hint(instruction),
        FieldKind::Display(_) => unsupported_display_reason_hint(instruction),
        FieldKind::Action(_) => unsupported_action_reason_hint(instruction),
        FieldKind::Sequence => unsupported_sequence_reason_hint(instruction),
        FieldKind::Numbering(_) => unsupported_numbering_reason_hint(instruction),
        FieldKind::DocumentInfo(_) => unsupported_document_info_reason_hint(instruction),
        FieldKind::Filename => unsupported_filename_reason_hint(instruction),
        FieldKind::Hyperlink => unsupported_hyperlink_reason_hint(instruction),
        FieldKind::MergeField => unsupported_merge_field_reason_hint(instruction),
        FieldKind::Unknown(_) => unsupported_ref_reason_hint(instruction, ctx)
            .or_else(|| unsupported_dynamic_reason_hint(instruction)),
    }
}

pub(super) fn unsupported_ref_reason_hint(
    instruction: &str,
    ctx: &Ctx<'_>,
) -> Option<FieldUnsupportedReason> {
    let field_bookmarks = ctx.field_bookmarks.borrow();
    let syntax = if FieldKind::from_instruction(instruction) == FieldKind::Ref {
        let Some(syntax) = ref_field_syntax(instruction) else {
            return Some(FieldUnsupportedReason::UnsupportedSwitch);
        };
        syntax
    } else {
        let syntax = direct_ref_field_syntax(instruction)?;
        if !ctx.bookmark_names.contains(&syntax.target)
            && !field_bookmarks.contains_key(&syntax.target)
        {
            return None;
        }
        syntax
    };
    if ctx.bookmark_names.contains(&syntax.target) || field_bookmarks.contains_key(&syntax.target) {
        Some(FieldUnsupportedReason::NoComputedResult)
    } else {
        Some(FieldUnsupportedReason::UnresolvedBookmark)
    }
}

pub(super) fn unsupported_page_ref_reason_hint(
    instruction: &str,
    ctx: &Ctx<'_>,
) -> Option<FieldUnsupportedReason> {
    if FieldKind::from_instruction(instruction) != FieldKind::PageRef {
        return None;
    }
    let Some(syntax) = page_ref_field_syntax(instruction) else {
        return Some(FieldUnsupportedReason::UnsupportedSwitch);
    };
    if ctx
        .page_ref_context
        .target_uses_unsupported_display_format(&syntax.target)
    {
        return Some(FieldUnsupportedReason::UnsupportedSwitch);
    }
    if ctx.bookmark_names.contains(&syntax.target) {
        Some(FieldUnsupportedReason::NoComputedResult)
    } else {
        Some(FieldUnsupportedReason::UnresolvedBookmark)
    }
}

pub(super) fn unsupported_note_ref_reason_hint(
    instruction: &str,
    ctx: &Ctx<'_>,
) -> Option<FieldUnsupportedReason> {
    if FieldKind::from_instruction(instruction) != FieldKind::NoteRef {
        return None;
    }
    let Some(syntax) = note_ref_field_syntax(instruction) else {
        return Some(FieldUnsupportedReason::UnsupportedSwitch);
    };
    if ctx.note_ref_context.target_is_note_marker(&syntax.target)
        || ctx.bookmark_names.contains(&syntax.target)
    {
        Some(FieldUnsupportedReason::NoComputedResult)
    } else {
        Some(FieldUnsupportedReason::UnresolvedBookmark)
    }
}

pub(super) fn unsupported_toc_reason_hint(
    instruction: &str,
    ctx: &Ctx<'_>,
) -> Option<FieldUnsupportedReason> {
    if FieldKind::from_instruction(instruction) != FieldKind::Toc {
        return None;
    }
    let Some(syntax) = toc_field_syntax(instruction) else {
        return Some(FieldUnsupportedReason::UnsupportedSwitch);
    };
    match syntax.bookmark {
        Some(target) if ctx.bookmark_names.contains(&target) => {
            Some(FieldUnsupportedReason::NoComputedResult)
        }
        Some(_) => Some(FieldUnsupportedReason::UnresolvedBookmark),
        None => Some(FieldUnsupportedReason::NoComputedResult),
    }
}

pub(super) fn unsupported_toc_entry_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if FieldKind::from_instruction(instruction) != FieldKind::TocEntry {
        return None;
    }
    Some(unsupported_syntax_field_reason_hint(
        crate::docx::fields::supports_toc_entry_field_syntax(instruction),
    ))
}

pub(super) fn unsupported_page_reason_hint(
    instruction: &str,
    ctx: &Ctx<'_>,
) -> Option<FieldUnsupportedReason> {
    if FieldKind::from_instruction(instruction) != FieldKind::Page {
        return None;
    }
    if !crate::docx::fields::supports_page_field_syntax(instruction) {
        return Some(FieldUnsupportedReason::UnsupportedSwitch);
    }
    if ctx
        .last_page_field_unsupported_display_format
        .borrow()
        .unwrap_or(false)
    {
        Some(FieldUnsupportedReason::UnsupportedSwitch)
    } else {
        Some(FieldUnsupportedReason::NoComputedResult)
    }
}

pub(super) fn unsupported_reference_index_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    let FieldKind::ReferenceIndex(kind) = FieldKind::from_instruction(instruction) else {
        return None;
    };
    if is_generated_reference_index_kind(&kind) {
        return Some(unsupported_opaque_field_reason_hint(
            instruction,
            is_generated_reference_index_kind,
        ));
    }
    if is_reference_index_marker_kind(&kind) {
        return Some(FieldUnsupportedReason::UnsupportedSwitch);
    }
    None
}

pub(super) fn is_generated_reference_index_kind(kind: &str) -> bool {
    matches!(
        kind.to_ascii_uppercase().as_str(),
        "BIBLIOGRAPHY" | "CITATION" | "INDEX" | "TOA"
    )
}

pub(super) fn is_reference_index_marker_kind(kind: &str) -> bool {
    matches!(kind.to_ascii_uppercase().as_str(), "RD" | "TA" | "XE")
}

pub(super) fn unsupported_document_structure_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    let FieldKind::DocumentStructure(kind) = FieldKind::from_instruction(instruction) else {
        return None;
    };
    if kind.eq_ignore_ascii_case("REVNUM") {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::supports_revision_number_field_syntax(instruction),
        ));
    }
    if kind.eq_ignore_ascii_case("SECTION") || kind.eq_ignore_ascii_case("SECTIONPAGES") {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::is_section_field_instruction(instruction),
        ));
    }
    if kind.eq_ignore_ascii_case("STYLEREF") {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::supports_style_ref_field_syntax(instruction),
        ));
    }
    Some(FieldUnsupportedReason::NoComputedResult)
}

pub(super) fn unsupported_dynamic_reason_hint(instruction: &str) -> Option<FieldUnsupportedReason> {
    let FieldKind::Dynamic(kind) = FieldKind::from_instruction(instruction) else {
        return None;
    };
    if kind == "=" {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::supports_formula_field_syntax(instruction),
        ));
    }
    if kind.eq_ignore_ascii_case("COMPARE") {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::supports_compare_field_syntax(instruction),
        ));
    }
    if kind.eq_ignore_ascii_case("IF") {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::supports_if_field_syntax(instruction),
        ));
    }
    if kind.eq_ignore_ascii_case("QUOTE") {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::supports_quote_field_syntax(instruction),
        ));
    }
    if kind.eq_ignore_ascii_case("FILLIN") || kind.eq_ignore_ascii_case("ASK") {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::supports_prompt_field_syntax(instruction),
        ));
    }
    if kind.eq_ignore_ascii_case("SET") {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::supports_set_field_syntax(instruction),
        ));
    }
    if kind.eq_ignore_ascii_case("NEXT")
        || kind.eq_ignore_ascii_case("NEXTIF")
        || kind.eq_ignore_ascii_case("SKIPIF")
    {
        return Some(unsupported_syntax_field_reason_hint(
            crate::docx::fields::supports_merge_control_field_syntax(instruction),
        ));
    }
    Some(FieldUnsupportedReason::NoComputedResult)
}

pub(super) fn unsupported_compatibility_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if !matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Compatibility(_)
    ) {
        return None;
    }
    Some(unsupported_opaque_field_reason_hint(
        instruction,
        is_compatibility_kind,
    ))
}

pub(super) fn is_compatibility_kind(kind: &str) -> bool {
    matches!(
        kind.to_ascii_uppercase().as_str(),
        "ADDIN" | "DATA" | "GLOSSARY" | "HTMLACTIVEX" | "PRIVATE"
    )
}

pub(super) fn unsupported_inserted_content_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if !matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::InsertedContent(_)
    ) {
        return None;
    }
    Some(unsupported_opaque_field_reason_hint(
        instruction,
        is_inserted_content_kind,
    ))
}

pub(super) fn is_inserted_content_kind(kind: &str) -> bool {
    matches!(
        kind.to_ascii_uppercase().as_str(),
        "AUTOTEXT"
            | "AUTOTEXTLIST"
            | "DATABASE"
            | "DDE"
            | "DDEAUTO"
            | "EMBED"
            | "IMPORT"
            | "INCLUDE"
            | "INCLUDEPICTURE"
            | "INCLUDETEXT"
            | "LINK"
    )
}

pub(super) fn unsupported_mail_merge_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if !matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::MailMerge(_)
    ) {
        return None;
    }
    Some(unsupported_opaque_field_reason_hint(
        instruction,
        is_mail_merge_kind,
    ))
}

pub(super) fn unsupported_opaque_field_reason_hint(
    instruction: &str,
    is_kind: fn(&str) -> bool,
) -> FieldUnsupportedReason {
    if opaque_field_syntax(instruction, is_kind) {
        FieldUnsupportedReason::NoComputedResult
    } else {
        FieldUnsupportedReason::UnsupportedSwitch
    }
}

pub(super) fn is_mail_merge_kind(kind: &str) -> bool {
    matches!(
        kind.to_ascii_uppercase().as_str(),
        "ADDRESSBLOCK" | "GREETINGLINE" | "MERGEREC" | "MERGESEQ"
    )
}

pub(super) fn unsupported_barcode_reason_hint(instruction: &str) -> Option<FieldUnsupportedReason> {
    if !matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Barcode(_)
    ) {
        return None;
    }
    Some(unsupported_syntax_field_reason_hint(barcode_field_syntax(
        instruction,
    )))
}

pub(super) fn unsupported_form_field_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if !matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::FormField(_)
    ) {
        return None;
    }
    Some(unsupported_syntax_field_reason_hint(
        legacy_form_field_syntax(instruction).is_some(),
    ))
}

pub(super) fn unsupported_syntax_field_reason_hint(valid_syntax: bool) -> FieldUnsupportedReason {
    if valid_syntax {
        FieldUnsupportedReason::NoComputedResult
    } else {
        FieldUnsupportedReason::UnsupportedSwitch
    }
}

pub(super) fn unsupported_display_reason_hint(instruction: &str) -> Option<FieldUnsupportedReason> {
    if !matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Display(_)
    ) {
        return None;
    }
    Some(unsupported_syntax_field_reason_hint(
        crate::docx::fields::supports_display_field_syntax(instruction),
    ))
}

pub(super) fn unsupported_action_reason_hint(instruction: &str) -> Option<FieldUnsupportedReason> {
    if !matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Action(_)
    ) {
        return None;
    }
    Some(unsupported_syntax_field_reason_hint(
        crate::docx::fields::supports_action_field_syntax(instruction),
    ))
}

pub(super) fn unsupported_sequence_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if FieldKind::from_instruction(instruction) != FieldKind::Sequence {
        return None;
    }
    Some(unsupported_syntax_field_reason_hint(
        crate::docx::fields::supports_sequence_field_syntax(instruction),
    ))
}

pub(super) fn unsupported_numbering_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if !matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Numbering(_)
    ) {
        return None;
    }
    Some(unsupported_syntax_field_reason_hint(
        crate::docx::fields::supports_numbering_field_syntax(instruction),
    ))
}

pub(super) fn unsupported_document_info_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if !matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::DocumentInfo(_)
    ) {
        return None;
    }
    (!crate::docx::fields::supports_document_info_field_syntax(instruction))
        .then_some(FieldUnsupportedReason::UnsupportedSwitch)
}

pub(super) fn unsupported_filename_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if FieldKind::from_instruction(instruction) != FieldKind::Filename {
        return None;
    }
    (!crate::docx::fields::supports_filename_field_syntax(instruction))
        .then_some(FieldUnsupportedReason::UnsupportedSwitch)
}

pub(super) fn unsupported_hyperlink_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if FieldKind::from_instruction(instruction) != FieldKind::Hyperlink {
        return None;
    }
    hyperlink_instr_url(instruction)
        .is_none()
        .then_some(FieldUnsupportedReason::UnsupportedSwitch)
}

pub(super) fn unsupported_merge_field_reason_hint(
    instruction: &str,
) -> Option<FieldUnsupportedReason> {
    if FieldKind::from_instruction(instruction) != FieldKind::MergeField {
        return None;
    }
    (!merge_field_syntax(instruction)).then_some(FieldUnsupportedReason::UnsupportedSwitch)
}

pub(super) fn computed_simple_field_result(
    instruction: &str,
    ctx: &Ctx<'_>,
    current_result: &str,
) -> Option<String> {
    if ctx.text_budget_exceeded() {
        return None;
    }
    let result = computed_simple_field_result_inner(instruction, ctx, current_result);
    if let Some(text) = result.as_deref() {
        if !ctx.charge_text(text) {
            return None;
        }
    }
    result
}

pub(super) fn computed_simple_field_result_inner(
    instruction: &str,
    ctx: &Ctx<'_>,
    current_result: &str,
) -> Option<String> {
    ctx.last_formula_field_used_table_context.set(false);
    match FieldKind::from_instruction(instruction) {
        FieldKind::Ref => {
            let (ref_position, note_ref_position) = ref_field_positions(instruction, ctx);
            let field_bookmarks = ctx.field_bookmarks.borrow();
            let ref_ctx = crate::docx::fields::RefResultContext {
                bookmarks: ctx.ref_targets,
                ref_positions: ctx.ref_position_context,
                ref_numbers: ctx.ref_number_context,
                note_refs: ctx.note_ref_context,
                field_bookmarks: &field_bookmarks,
            };
            crate::docx::fields::computed_ref_result(
                instruction,
                &ref_ctx,
                ref_position,
                note_ref_position,
            )
        }
        FieldKind::Page => {
            let index = {
                let mut cursor = ctx.page_field_cursor.borrow_mut();
                let index = *cursor;
                *cursor += 1;
                index
            };
            ctx.last_page_field_unsupported_display_format.replace(Some(
                ctx.page_ref_context
                    .page_field_uses_unsupported_display_format(index),
            ));
            let position = ctx.page_ref_context.page_field_position(index);
            crate::docx::fields::computed_page_result(instruction, position)
        }
        FieldKind::PageRef => {
            let index = {
                let mut cursor = ctx.page_ref_field_cursor.borrow_mut();
                let index = *cursor;
                *cursor += 1;
                index
            };
            let position = ctx.page_ref_context.field_position(index);
            let order = ctx.page_ref_context.field_order(index);
            crate::docx::fields::computed_page_ref_result(
                instruction,
                ctx.page_ref_context,
                position,
                order,
            )
        }
        FieldKind::NoteRef => {
            let index = {
                let mut cursor = ctx.note_ref_field_cursor.borrow_mut();
                let index = *cursor;
                *cursor += 1;
                index
            };
            let position = ctx.note_ref_context.field_position(index);
            crate::docx::fields::computed_note_ref_result(
                instruction,
                ctx.note_ref_context,
                position,
            )
        }
        FieldKind::Sequence => {
            let heading_scope = *ctx.sequence_heading_counts.borrow();
            let mut counters = ctx.sequence_counters.borrow_mut();
            let mut heading_scopes = ctx.sequence_heading_scopes.borrow_mut();
            crate::docx::fields::computed_sequence_result_with_heading_scope(
                instruction,
                &mut counters,
                Some(heading_scope),
                &mut heading_scopes,
            )
        }
        FieldKind::TocEntry => crate::docx::fields::computed_toc_entry_result(instruction),
        FieldKind::Toc => crate::docx::fields::computed_toc_result(
            instruction,
            ctx.toc_entries,
            ctx.bookmark_names,
        ),
        FieldKind::Numbering(kind) => match kind.as_str() {
            "AUTONUM" | "AUTONUMLGL" | "AUTONUMOUT" | "BIDIOUTLINE" => {
                let mut counter = ctx.autonum_counter.borrow_mut();
                crate::docx::fields::computed_numbering_result(instruction, &mut counter)
            }
            "LISTNUM" => {
                let mut counter = ctx.listnum_counter.borrow_mut();
                crate::docx::fields::computed_listnum_result(instruction, &mut counter)
            }
            _ => None,
        },
        FieldKind::DocumentStructure(kind) => match kind.as_str() {
            "SECTION" | "SECTIONPAGES"
                if crate::docx::fields::is_section_field_instruction(instruction) =>
            {
                let index = {
                    let mut cursor = ctx.section_field_cursor.borrow_mut();
                    let index = *cursor;
                    *cursor += 1;
                    index
                };
                let position = ctx.section_context.field_position(index);
                crate::docx::fields::computed_section_result(instruction, position)
            }
            "REVNUM" => crate::docx::fields::computed_revision_number_result(
                instruction,
                ctx.core_properties,
            ),
            "STYLEREF" if crate::docx::fields::is_style_ref_field_instruction(instruction) => {
                let index = {
                    let mut cursor = ctx.style_ref_field_cursor.borrow_mut();
                    let index = *cursor;
                    *cursor += 1;
                    index
                };
                let position = ctx.style_ref_context.field_position(index);
                crate::docx::fields::computed_style_ref_result(
                    instruction,
                    ctx.style_ref_context,
                    position,
                )
            }
            _ => None,
        },
        FieldKind::Dynamic(kind) => match kind.as_str() {
            "ASK" => {
                let mut field_bookmarks = ctx.field_bookmarks.borrow_mut();
                crate::docx::fields::computed_ask_result(instruction, &mut field_bookmarks)
            }
            "SET" => {
                let mut field_bookmarks = ctx.field_bookmarks.borrow_mut();
                crate::docx::fields::computed_set_result(instruction, &mut field_bookmarks)
            }
            _ => computed_dynamic_field_result(instruction, ctx),
        },
        FieldKind::DocumentInfo(_) => crate::docx::fields::computed_document_info_result(
            instruction,
            ctx.core_properties,
            ctx.custom_properties,
            ctx.document_variables,
            ctx.extended_properties,
            ctx.file_size_bytes,
        ),
        FieldKind::ReferenceIndex(_) => {
            crate::docx::fields::computed_reference_index_result(instruction)
        }
        FieldKind::Display(_) => crate::docx::fields::computed_display_result(instruction),
        FieldKind::Action(_) => crate::docx::fields::computed_action_result(instruction),
        FieldKind::FormField(_) => {
            let index = {
                let mut cursor = ctx.form_field_cursor.borrow_mut();
                let index = *cursor;
                *cursor += 1;
                index
            };
            crate::docx::fields::computed_legacy_form_result(
                instruction,
                current_result,
                ctx.legacy_form_context,
                index,
            )
        }
        FieldKind::Hyperlink
        | FieldKind::Filename
        | FieldKind::MergeField
        | FieldKind::InsertedContent(_)
        | FieldKind::MailMerge(_)
        | FieldKind::Compatibility(_)
        | FieldKind::Barcode(_) => None,
        FieldKind::Unknown(token) => {
            if token.starts_with('=') {
                let field_bookmarks = ctx.field_bookmarks.borrow();
                return crate::docx::fields::computed_formula_result_with_bookmarks(
                    instruction,
                    Some(&field_bookmarks),
                );
            }
            let (position, note_ref_position) =
                if crate::docx::fields::is_direct_bookmark_ref_field_instruction(instruction) {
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
                } else {
                    (None, None)
                };
            let field_bookmarks = ctx.field_bookmarks.borrow();
            let ref_ctx = crate::docx::fields::RefResultContext {
                bookmarks: ctx.ref_targets,
                ref_positions: ctx.ref_position_context,
                ref_numbers: ctx.ref_number_context,
                note_refs: ctx.note_ref_context,
                field_bookmarks: &field_bookmarks,
            };
            crate::docx::fields::computed_direct_bookmark_ref_result(
                instruction,
                &ref_ctx,
                position,
                note_ref_position,
            )
        }
    }
}
