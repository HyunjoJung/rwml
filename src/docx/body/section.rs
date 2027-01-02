//! Section properties (`w:sectPr`), page setup, columns, page numbering,
//! and header/footer reference scanning.

use super::*;

/// A header/footer reference declared by a body `sectPr`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HeaderFooterRef {
    /// Relationship id from `r:id`.
    pub rel_id: String,
    /// WordprocessingML reference type: `default`, `first`, or `even`.
    pub type_name: String,
}

/// Header/footer references declared by one body `sectPr`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct HeaderFooterRefs {
    pub headers: Vec<HeaderFooterRef>,
    pub footers: Vec<HeaderFooterRef>,
    pub header_distance_twips: Option<u32>,
    pub footer_distance_twips: Option<u32>,
    pub title_page: bool,
}

/// Scan `word/document.xml` for every `<w:headerReference>` / `<w:footerReference>`
/// relationship id and reference type (in document order, across all `w:sectPr`).
/// Returns `(header refs, footer refs)`; the caller resolves and de-duplicates
/// them.
#[cfg(test)]
pub(crate) fn scan_hf_refs(xml: &str) -> (Vec<HeaderFooterRef>, Vec<HeaderFooterRef>) {
    let sections = scan_hf_ref_sections(xml);
    let mut headers = Vec::new();
    let mut footers = Vec::new();
    for section in sections {
        headers.extend(section.headers);
        footers.extend(section.footers);
    }
    (headers, footers)
}

/// Scan `word/document.xml` for header/footer references grouped by each
/// `sectPr` in document order. Paragraph-level groups correspond to emitted
/// `Block::SectionBreak` nodes; the trailing body-level group describes the
/// final document setup.
pub(crate) fn scan_hf_ref_sections(xml: &str) -> Vec<HeaderFooterRefs> {
    scan_hf_ref_sections_with_view(xml, HeaderFooterRevisionView::Accepted)
}

pub(crate) fn scan_hf_ref_sections_for_revision_reject(xml: &str) -> Vec<HeaderFooterRefs> {
    scan_hf_ref_sections_with_view(xml, HeaderFooterRevisionView::Rejected)
}

#[derive(Clone, Copy)]
pub(super) enum HeaderFooterRevisionView {
    Accepted,
    Rejected,
}

pub(super) fn scan_hf_ref_sections_with_view(
    xml: &str,
    view: HeaderFooterRevisionView,
) -> Vec<HeaderFooterRefs> {
    let mut r = Reader::from_str(xml);
    let mut sections = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if skip_header_footer_revision_subtree(&e, view) => {
                skip_subtree(&mut r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPr" => {
                sections.push(read_hf_ref_section(&mut r));
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sectPr" => {
                sections.push(HeaderFooterRefs::default());
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    sections
}

pub(super) fn skip_header_footer_revision_subtree(
    e: &BytesStart<'_>,
    view: HeaderFooterRevisionView,
) -> bool {
    let qname = e.name();
    let name = local(qname.as_ref());
    let hidden_content = match view {
        HeaderFooterRevisionView::Accepted => matches!(name, b"del" | b"moveFrom"),
        HeaderFooterRevisionView::Rejected => matches!(name, b"ins" | b"moveTo"),
    };
    hidden_content
        || matches!(
            name,
            b"pPrChange"
                | b"rPrChange"
                | b"tblPrChange"
                | b"trPrChange"
                | b"tcPrChange"
                | b"sectPrChange"
        )
}

pub(super) fn read_hf_ref_section(r: &mut Xml<'_>) -> HeaderFooterRefs {
    let mut refs = HeaderFooterRefs::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_hf_ref_alternate_content(r, &mut refs);
            }
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"headerReference" | b"footerReference" => {
                    record_header_footer_ref(&mut refs, &e);
                    skip_subtree(r);
                }
                b"pgMar" => {
                    record_header_footer_distances(&mut refs, &e);
                    skip_subtree(r);
                }
                b"titlePg" => {
                    refs.title_page = attr_toggle(&e, b"val");
                    skip_subtree(r);
                }
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"headerReference" | b"footerReference" => record_header_footer_ref(&mut refs, &e),
                b"pgMar" => record_header_footer_distances(&mut refs, &e),
                b"titlePg" => refs.title_page = attr_toggle(&e, b"val"),
                _ => {}
            },
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sectPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    refs
}

pub(super) fn read_hf_ref_alternate_content(r: &mut Xml<'_>, refs: &mut HeaderFooterRefs) {
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        read_hf_ref_alternate_content_branch(r, refs, name);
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

pub(super) fn read_hf_ref_alternate_content_branch(
    r: &mut Xml<'_>,
    refs: &mut HeaderFooterRefs,
    branch: &[u8],
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_hf_ref_alternate_content(r, refs);
            }
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"headerReference" | b"footerReference" => {
                    record_header_footer_ref(refs, &e);
                    skip_subtree(r);
                }
                b"pgMar" => {
                    record_header_footer_distances(refs, &e);
                    skip_subtree(r);
                }
                b"titlePg" => {
                    refs.title_page = attr_toggle(&e, b"val");
                    skip_subtree(r);
                }
                _ => skip_subtree(r),
            },
            Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"headerReference" | b"footerReference" => record_header_footer_ref(refs, &e),
                b"pgMar" => record_header_footer_distances(refs, &e),
                b"titlePg" => refs.title_page = attr_toggle(&e, b"val"),
                _ => {}
            },
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn record_header_footer_ref(refs: &mut HeaderFooterRefs, e: &BytesStart<'_>) {
    let Some(reference) = header_footer_ref(e) else {
        return;
    };
    match local(e.name().as_ref()) {
        b"headerReference" => refs.headers.push(reference),
        b"footerReference" => refs.footers.push(reference),
        _ => {}
    }
}

pub(super) fn record_header_footer_distances(refs: &mut HeaderFooterRefs, e: &BytesStart<'_>) {
    if let Some(value) = attr_u32(e, b"header") {
        refs.header_distance_twips = Some(value);
    }
    if let Some(value) = attr_u32(e, b"footer") {
        refs.footer_distance_twips = Some(value);
    }
}

pub(super) fn header_footer_ref(e: &BytesStart<'_>) -> Option<HeaderFooterRef> {
    attr_local_trimmed(e, b"id").map(|rel_id| HeaderFooterRef {
        rel_id,
        type_name: attr_local_trimmed(e, b"type").unwrap_or_else(|| "default".to_string()),
    })
}

/// All section-level properties extracted from `word/document.xml`'s `<w:sectPr>`
/// elements in one consolidated pass (replacing 9 separate full-document XML scans).
pub(crate) struct SectPrBundle {
    pub(crate) hf_ref_sections: Vec<HeaderFooterRefs>,
    pub(crate) page: PageSetup,
    pub(crate) page_number_start: Option<u32>,
    pub(crate) page_number_format: Option<PageNumberFormat>,
    pub(crate) columns: Option<u16>,
    pub(crate) text_direction: Option<TextDirection>,
    pub(crate) doc_grid: Option<DocGrid>,
    pub(crate) title_page: bool,
    pub(crate) final_section_columns: FinalSectionColumnHints,
}

/// Extract [`SectPrBundle`] using `<w:sectPr>` byte spans captured during
/// [`WmlPreflight`], falling back to full-document scans only for malformed XML
/// or page-setup elements appearing outside `<w:sectPr>`.
#[inline]
pub(crate) fn parse_sect_pr_bundle(xml: &str, preflight: &WmlPreflight) -> SectPrBundle {
    if !preflight.well_formed {
        return SectPrBundle {
            hf_ref_sections: scan_hf_ref_sections(xml),
            page: scan_page_setup(xml),
            page_number_start: scan_page_number_start(xml),
            page_number_format: scan_page_number_format(xml),
            columns: scan_section_columns(xml),
            text_direction: scan_section_text_direction(xml),
            doc_grid: scan_section_doc_grid(xml),
            title_page: scan_section_title_page(xml),
            final_section_columns: scan_final_section_column_hints(xml),
        };
    }

    let mut hf_ref_sections = Vec::with_capacity(preflight.sect_prs.len());
    for captured in &preflight.sect_prs {
        if captured.in_hf_revision_skip {
            continue;
        }
        match &captured.range {
            Some(range) => hf_ref_sections.extend(scan_hf_ref_sections(&xml[range.clone()])),
            None => hf_ref_sections.push(HeaderFooterRefs::default()),
        }
    }

    let page = if preflight.features.has_pg_setup_outside_sect_pr {
        scan_page_setup(xml)
    } else if preflight.sect_prs.is_empty() {
        PageSetup::default()
    } else {
        let mut page = PageSetup::default();
        let mut found = false;
        for captured in &preflight.sect_prs {
            if let Some(range) = &captured.range {
                scan_page_setup_into(&xml[range.clone()], &mut page, &mut found);
            }
        }
        if found {
            page
        } else {
            PageSetup::default()
        }
    };

    let last_slice = preflight
        .sect_prs
        .last()
        .and_then(|captured| captured.range.as_ref())
        .map(|range| &xml[range.clone()]);

    match last_slice {
        Some(slice) => SectPrBundle {
            hf_ref_sections,
            page,
            page_number_start: scan_page_number_start(slice),
            page_number_format: scan_page_number_format(slice),
            columns: scan_section_columns(slice),
            text_direction: scan_section_text_direction(slice),
            doc_grid: scan_section_doc_grid(slice),
            title_page: scan_section_title_page(slice),
            final_section_columns: scan_final_section_column_hints(slice),
        },
        None => SectPrBundle {
            hf_ref_sections,
            page,
            page_number_start: None,
            page_number_format: None,
            columns: None,
            text_direction: None,
            doc_grid: None,
            title_page: false,
            final_section_columns: FinalSectionColumnHints::default(),
        },
    }
}

/// Scan the body's section properties for page geometry (`<w:pgSz>` size +
/// orientation, `<w:pgMar>` left margin) → [`crate::model::PageSetup`]. Uses the
/// last `sectPr` (the final/primary section). Falls back to the A4 default when
/// absent. Twips (1/20 pt) → points.
pub(crate) fn scan_page_setup(xml: &str) -> PageSetup {
    let mut page = PageSetup::default();
    let mut found = false;
    scan_page_setup_into(xml, &mut page, &mut found);
    if found {
        page
    } else {
        PageSetup::default()
    }
}

pub(super) fn scan_page_setup_into(xml: &str, page: &mut PageSetup, found: &mut bool) {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                scan_page_setup_alternate_content(&mut r, page, found);
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if apply_page_setup_child(page, &e) => {
                *found = true;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn scan_page_setup_alternate_content(
    r: &mut Xml<'_>,
    page: &mut PageSetup,
    found: &mut bool,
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
                        scan_page_setup_alternate_content_branch(r, page, found, name);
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

pub(super) fn scan_page_setup_alternate_content_branch(
    r: &mut Xml<'_>,
    page: &mut PageSetup,
    found: &mut bool,
    branch: &[u8],
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                scan_page_setup_alternate_content(r, page, found);
            }
            Ok(Event::Start(e)) => {
                if apply_page_setup_child(page, &e) {
                    *found = true;
                } else {
                    skip_subtree(r);
                }
            }
            Ok(Event::Empty(e)) if apply_page_setup_child(page, &e) => {
                *found = true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn apply_page_setup_child(page: &mut PageSetup, e: &BytesStart<'_>) -> bool {
    match local(e.name().as_ref()) {
        b"pgSz" => {
            if let Some(size) = section_page_size(e) {
                apply_section_page_size(page, size);
                true
            } else {
                false
            }
        }
        b"pgMar" => {
            let margins = section_page_margins(e);
            if section_page_margins_present(margins) {
                apply_section_page_margins(page, margins);
                true
            } else {
                false
            }
        }
        _ => false,
    }
}

pub(super) fn section_page_size(e: &BytesStart<'_>) -> Option<(f32, f32, bool)> {
    let width = attr_local(e, b"w").and_then(|value| twips_to_pt(&value))?;
    let height = attr_local(e, b"h").and_then(|value| twips_to_pt(&value))?;
    let landscape = attr_local(e, b"orient").is_some_and(|value| value.trim() == "landscape");
    Some((width, height, landscape))
}

pub(super) fn apply_section_page_size(
    page: &mut PageSetup,
    (width, height, landscape): (f32, f32, bool),
) {
    page.width_pt = width;
    page.height_pt = height;
    page.landscape = landscape;
}

pub(super) fn section_page_margins(
    e: &BytesStart<'_>,
) -> (Option<f32>, Option<f32>, Option<f32>, Option<f32>) {
    (
        attr_local(e, b"left").and_then(|value| twips_to_pt(&value)),
        attr_local(e, b"right").and_then(|value| twips_to_pt(&value)),
        attr_local(e, b"top").and_then(|value| twips_to_pt(&value)),
        attr_local(e, b"bottom").and_then(|value| twips_to_pt(&value)),
    )
}

pub(super) fn section_page_margins_present(
    (left, right, top, bottom): (Option<f32>, Option<f32>, Option<f32>, Option<f32>),
) -> bool {
    left.or(right).or(top).or(bottom).is_some()
}

pub(super) fn apply_section_page_margins(
    page: &mut PageSetup,
    (left, right, top, bottom): (Option<f32>, Option<f32>, Option<f32>, Option<f32>),
) {
    if let Some(left) = left {
        page.margin_pt = left;
    }
    page.margin_left_pt = left;
    page.margin_right_pt = right;
    page.margin_top_pt = top;
    page.margin_bottom_pt = bottom;
}

#[derive(Default)]
pub(crate) struct FinalSectionColumnHints {
    pub(crate) gap_pt: Option<f32>,
    pub(crate) layout: Option<SectionColumnLayoutHints>,
    pub(crate) separator: bool,
    pub(crate) rtl: bool,
}

pub(crate) fn scan_final_section_column_hints(xml: &str) -> FinalSectionColumnHints {
    let mut r = Reader::from_str(xml);
    let mut hints = FinalSectionColumnHints::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPr" => {
                let section = read_sect_pr(&mut r, 0);
                hints = FinalSectionColumnHints {
                    gap_pt: section.column_gap_pt,
                    layout: section.column_layout,
                    separator: section.column_separator,
                    rtl: section.column_rtl,
                };
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sectPr" => {
                hints = FinalSectionColumnHints::default();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    hints
}

/// Scan the final/body section properties for text column count.
pub(crate) fn scan_section_columns(xml: &str) -> Option<u16> {
    let mut r = Reader::from_str(xml);
    let mut columns = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPr" => {
                columns = read_section_columns(&mut r);
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sectPr" => {
                columns = None;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    columns
}

/// Scan the final/body section properties for text flow direction.
pub(crate) fn scan_section_text_direction(xml: &str) -> Option<TextDirection> {
    let mut r = Reader::from_str(xml);
    let mut text_direction = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPr" => {
                text_direction = read_section_text_direction(&mut r);
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sectPr" => {
                text_direction = None;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    text_direction
}

/// Scan the final/body section properties for document grid settings.
pub(crate) fn scan_section_doc_grid(xml: &str) -> Option<DocGrid> {
    let mut r = Reader::from_str(xml);
    let mut doc_grid = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPr" => {
                doc_grid = read_section_doc_grid(&mut r);
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sectPr" => {
                doc_grid = None;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    doc_grid
}

/// Scan the final/body section properties for explicit first-page section behavior.
pub(crate) fn scan_section_title_page(xml: &str) -> bool {
    let mut r = Reader::from_str(xml);
    let mut title_page = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPr" => {
                title_page = read_section_title_page(&mut r);
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sectPr" => {
                title_page = false;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    title_page
}

/// Scan the final/body section properties for a displayed page-number restart.
pub(crate) fn scan_page_number_start(xml: &str) -> Option<u32> {
    let mut r = Reader::from_str(xml);
    let mut page_number_start = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPr" => {
                page_number_start = read_section_page_number_start(&mut r);
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sectPr" => {
                page_number_start = None;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    page_number_start
}

/// Scan the final/body section properties for a displayed page-number format.
pub(crate) fn scan_page_number_format(xml: &str) -> Option<PageNumberFormat> {
    let mut r = Reader::from_str(xml);
    let mut page_number_format = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"sectPr" => {
                page_number_format = read_section_page_number_format(&mut r);
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"sectPr" => {
                page_number_format = None;
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    page_number_format
}

pub(super) fn read_section_columns(r: &mut Xml<'_>) -> Option<u16> {
    read_section_column_properties(r).count
}

#[derive(Default)]
pub(super) struct ParsedSectionColumns {
    pub(super) count: Option<u16>,
    pub(super) gap_pt: Option<f32>,
    pub(super) layout: Option<SectionColumnLayoutHints>,
    pub(super) separator: bool,
}

pub(super) fn read_section_column_properties(r: &mut Xml<'_>) -> ParsedSectionColumns {
    let mut columns = ParsedSectionColumns::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                let alternate = read_section_setup_alternate_content(r);
                if let Some(value) = alternate.columns {
                    columns.count = value;
                }
                if let Some(value) = alternate.column_gap_pt {
                    columns.gap_pt = value;
                }
                if let Some(value) = alternate.column_layout {
                    columns.layout = value;
                }
                if let Some(value) = alternate.column_separator {
                    columns.separator = value;
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"cols" => {
                columns = read_section_columns_element(r, &e);
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"cols" => {
                columns = section_columns_from_attrs(&e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sectPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    columns
}

pub(super) fn section_columns_from_attrs(e: &BytesStart<'_>) -> ParsedSectionColumns {
    let separator = section_column_separator(e);
    if explicitly_unequal_columns(e) {
        return ParsedSectionColumns {
            separator,
            ..ParsedSectionColumns::default()
        };
    }
    ParsedSectionColumns {
        count: section_columns(e),
        gap_pt: section_column_gap_pt(e),
        layout: None,
        separator,
    }
}

pub(super) fn section_column_separator(e: &BytesStart<'_>) -> bool {
    attr_local(e, b"sep").is_some_and(|value| toggle_on(Some(value)))
}

pub(super) fn explicitly_unequal_columns(e: &BytesStart<'_>) -> bool {
    attr_local_trimmed(e, b"equalWidth").is_some_and(|value| !toggle_on(Some(value)))
}

pub(super) fn read_section_columns_element(
    r: &mut Xml<'_>,
    e: &BytesStart<'_>,
) -> ParsedSectionColumns {
    if !explicitly_unequal_columns(e) {
        let columns = section_columns_from_attrs(e);
        skip_subtree(r);
        return columns;
    }

    let separator = section_column_separator(e);
    let mut values = Vec::new();
    let mut valid = true;
    loop {
        match r.read_event() {
            Ok(Event::Start(child)) if local(child.name().as_ref()) == b"col" => {
                if let Some(column) = section_column_hint(&child) {
                    if values.len() < MAX_UNEQUAL_SECTION_COLUMNS {
                        values.push(column);
                    } else {
                        valid = false;
                    }
                } else {
                    valid = false;
                }
                skip_subtree(r);
            }
            Ok(Event::Empty(child)) if local(child.name().as_ref()) == b"col" => {
                if let Some(column) = section_column_hint(&child) {
                    if values.len() < MAX_UNEQUAL_SECTION_COLUMNS {
                        values.push(column);
                    } else {
                        valid = false;
                    }
                } else {
                    valid = false;
                }
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(end)) if local(end.name().as_ref()) == b"cols" => break,
            Ok(Event::Eof) | Err(_) => {
                valid = false;
                break;
            }
            _ => {}
        }
    }
    if !valid || values.is_empty() {
        return ParsedSectionColumns {
            separator,
            ..ParsedSectionColumns::default()
        };
    }
    ParsedSectionColumns {
        count: u16::try_from(values.len()).ok(),
        gap_pt: None,
        layout: Some(SectionColumnLayoutHints { columns: values }),
        separator,
    }
}

pub(super) fn section_column_hint(e: &BytesStart<'_>) -> Option<SectionColumnHint> {
    let width_twips = attr_u32(e, b"w")?;
    if width_twips == 0 || width_twips > MAX_SECTION_COLUMN_TWIPS {
        return None;
    }
    let space_twips = match attr_local_trimmed(e, b"space") {
        Some(_) => attr_u32(e, b"space")?,
        None => 0,
    };
    if space_twips > MAX_SECTION_COLUMN_TWIPS {
        return None;
    }
    Some(SectionColumnHint {
        width_pt: width_twips as f32 / 20.0,
        space_after_pt: space_twips as f32 / 20.0,
    })
}

pub(super) fn section_columns(e: &BytesStart<'_>) -> Option<u16> {
    attr_u16(e, b"num").map(|value| value.max(1))
}

pub(super) fn section_column_gap_pt(e: &BytesStart<'_>) -> Option<f32> {
    if !toggle_on(attr_local(e, b"equalWidth")) || section_columns(e)? < 2 {
        return None;
    }
    attr_local(e, b"space")
        .and_then(|value| twips_to_pt(&value))
        .filter(|value| *value >= 0.0)
}

pub(super) fn read_section_text_direction(r: &mut Xml<'_>) -> Option<TextDirection> {
    let mut text_direction = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_section_setup_alternate_content(r).text_direction {
                    text_direction = value;
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"textDirection" =>
            {
                text_direction = section_text_direction(&e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sectPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    text_direction
}

pub(super) fn section_text_direction(e: &BytesStart<'_>) -> Option<TextDirection> {
    attr_local(e, b"val").and_then(|value| TextDirection::from_wml_value(&value))
}

pub(super) fn doc_grid_from_attrs(e: &BytesStart<'_>) -> Option<DocGrid> {
    let grid_type = attr_local(e, b"type")
        .and_then(|value| DocGridType::from_wml_value(&value))
        .unwrap_or(DocGridType::Default);
    let line_pitch = attr_u32(e, b"linePitch");
    let character_space = attr_u32(e, b"charSpace");
    Some(DocGrid {
        grid_type,
        line_pitch,
        character_space,
    })
}

pub(super) fn read_section_doc_grid(r: &mut Xml<'_>) -> Option<DocGrid> {
    let mut doc_grid = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_section_setup_alternate_content(r).doc_grid {
                    doc_grid = value;
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"docGrid" => {
                doc_grid = doc_grid_from_attrs(&e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sectPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    doc_grid
}

// The AlternateContent arm keeps its nested `if` deliberately: collapsing the
// `read_section_setup_alternate_content(r).title_page` check into the arm guard
// would let a non-title-page AlternateContent fall through to the later
// `Ok(Event::Start(_)) => skip_subtree(r)` arm, double-consuming the reader.
pub(super) fn read_section_title_page(r: &mut Xml<'_>) -> bool {
    let mut title_page = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_section_setup_alternate_content(r).title_page {
                    title_page = value;
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"titlePg" => {
                title_page = toggle_on(attr_local(&e, b"val"));
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sectPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    title_page
}

#[derive(Default)]
pub(super) struct SectionSetupScan {
    columns: Option<Option<u16>>,
    column_gap_pt: Option<Option<f32>>,
    column_layout: Option<Option<SectionColumnLayoutHints>>,
    column_separator: Option<bool>,
    column_rtl: Option<bool>,
    text_direction: Option<Option<TextDirection>>,
    doc_grid: Option<Option<DocGrid>>,
    title_page: Option<bool>,
}

pub(super) fn read_section_setup_alternate_content(r: &mut Xml<'_>) -> SectionSetupScan {
    let mut setup = SectionSetupScan::default();
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        setup = read_section_setup_alternate_content_branch(r, name);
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
    setup
}

pub(super) fn read_section_setup_alternate_content_branch(
    r: &mut Xml<'_>,
    branch: &[u8],
) -> SectionSetupScan {
    let mut setup = SectionSetupScan::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                merge_section_setup_scan(&mut setup, read_section_setup_alternate_content(r));
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"cols" => {
                record_section_columns_scan(&mut setup, read_section_columns_element(r, &e));
            }
            Ok(Event::Start(e)) if !record_section_setup_child(&mut setup, &e) => {
                skip_subtree(r);
            }
            Ok(Event::Empty(e)) => {
                record_section_setup_child(&mut setup, &e);
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    setup
}

pub(super) fn merge_section_setup_scan(target: &mut SectionSetupScan, source: SectionSetupScan) {
    if source.columns.is_some() {
        target.columns = source.columns;
    }
    if source.column_gap_pt.is_some() {
        target.column_gap_pt = source.column_gap_pt;
    }
    if source.column_layout.is_some() {
        target.column_layout = source.column_layout;
    }
    if source.column_separator.is_some() {
        target.column_separator = source.column_separator;
    }
    if source.column_rtl.is_some() {
        target.column_rtl = source.column_rtl;
    }
    if source.text_direction.is_some() {
        target.text_direction = source.text_direction;
    }
    if source.doc_grid.is_some() {
        target.doc_grid = source.doc_grid;
    }
    if source.title_page.is_some() {
        target.title_page = source.title_page;
    }
}

pub(super) fn record_section_setup_child(setup: &mut SectionSetupScan, e: &BytesStart<'_>) -> bool {
    match local(e.name().as_ref()) {
        b"cols" => {
            record_section_columns_scan(setup, section_columns_from_attrs(e));
            true
        }
        b"textDirection" => {
            setup.text_direction = Some(section_text_direction(e));
            true
        }
        b"bidi" => {
            setup.column_rtl = Some(toggle_on(attr_local(e, b"val")));
            true
        }
        b"docGrid" => {
            setup.doc_grid = Some(doc_grid_from_attrs(e));
            true
        }
        b"titlePg" => {
            setup.title_page = Some(toggle_on(attr_local(e, b"val")));
            true
        }
        _ => false,
    }
}

pub(super) fn record_section_columns_scan(
    setup: &mut SectionSetupScan,
    columns: ParsedSectionColumns,
) {
    setup.columns = Some(columns.count);
    setup.column_gap_pt = Some(columns.gap_pt);
    setup.column_layout = Some(columns.layout);
    setup.column_separator = Some(columns.separator);
}

pub(super) fn read_section_page_number_start(r: &mut Xml<'_>) -> Option<u32> {
    let mut page_number_start = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                page_number_start = read_section_page_number_start_alternate_content(r);
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"pgNumType" =>
            {
                page_number_start = section_page_number_start(&e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sectPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    page_number_start
}

pub(super) fn read_section_page_number_start_alternate_content(r: &mut Xml<'_>) -> Option<u32> {
    let mut page_number_start = None;
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        page_number_start =
                            read_section_page_number_start_alternate_content_branch(r, name);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    page_number_start
}

pub(super) fn read_section_page_number_start_alternate_content_branch(
    r: &mut Xml<'_>,
    branch: &[u8],
) -> Option<u32> {
    let mut page_number_start = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                page_number_start = read_section_page_number_start_alternate_content(r);
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"pgNumType" =>
            {
                page_number_start = section_page_number_start(&e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    page_number_start
}

pub(super) fn read_section_page_number_format(r: &mut Xml<'_>) -> Option<PageNumberFormat> {
    let mut page_number_format = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                page_number_format = read_section_page_number_format_alternate_content(r);
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"pgNumType" =>
            {
                page_number_format = section_page_number_format(&e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"sectPr" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    page_number_format
}

pub(super) fn read_section_page_number_format_alternate_content(
    r: &mut Xml<'_>,
) -> Option<PageNumberFormat> {
    let mut page_number_format = None;
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        page_number_format =
                            read_section_page_number_format_alternate_content_branch(r, name);
                    }
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    page_number_format
}

pub(super) fn read_section_page_number_format_alternate_content_branch(
    r: &mut Xml<'_>,
    branch: &[u8],
) -> Option<PageNumberFormat> {
    let mut page_number_format = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                page_number_format = read_section_page_number_format_alternate_content(r);
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"pgNumType" =>
            {
                page_number_format = section_page_number_format(&e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    page_number_format
}

pub(super) fn section_page_number_start(e: &BytesStart<'_>) -> Option<u32> {
    attr_u32(e, b"start").map(|value| value.max(1))
}

pub(super) fn section_page_number_format(e: &BytesStart<'_>) -> Option<PageNumberFormat> {
    attr_local(e, b"fmt").and_then(|value| PageNumberFormat::from_wml_value(&value))
}
