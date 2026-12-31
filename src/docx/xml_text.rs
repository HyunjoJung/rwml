//! Shared XML text helpers for `.docx` parts.

use std::collections::HashSet;
use std::ops::Range;

use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::Reader;

use super::{
    attr_local, attr_local_trimmed, field_char_type, is_page_break_type, local, markup_warnings,
};
use crate::report::ContentWarning;

#[derive(Default)]
pub(crate) struct AlternateContentBranchState {
    took_branch: bool,
}

/// Conservative bitflags of Word field families observed in a story part.
///
/// Any unknown token (including direct bookmark references), split/truncated
/// prefix, unclosed field, or nested field inside another field's instruction
/// sets conservative fallback flags so no context pre-pass is ever wrongly
/// skipped.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct FieldKindFlags {
    pub(crate) may_need_ref_targets: bool,
    pub(crate) may_need_ref_pos_num: bool,
    pub(crate) may_need_note_ref: bool,
    pub(crate) may_need_page: bool,
    pub(crate) may_need_section: bool,
    pub(crate) may_need_style_ref: bool,
    pub(crate) may_need_legacy_form: bool,
    pub(crate) may_need_formula: bool,
    pub(crate) may_need_seq: bool,
    pub(crate) may_need_toc: bool,
}

impl FieldKindFlags {
    pub(crate) const ALL: Self = Self {
        may_need_ref_targets: true,
        may_need_ref_pos_num: true,
        may_need_note_ref: true,
        may_need_page: true,
        may_need_section: true,
        may_need_style_ref: true,
        may_need_legacy_form: true,
        may_need_formula: true,
        may_need_seq: true,
        may_need_toc: true,
    };

    pub(crate) fn classify_instruction(&mut self, instruction: &str) {
        let trimmed = instruction.trim_start();
        if trimmed.is_empty() {
            *self = Self::ALL;
            return;
        }
        if trimmed.starts_with('=') {
            self.may_need_formula = true;
            self.may_need_ref_targets = true;
            self.may_need_note_ref = true;
            self.may_need_section = true;
            self.may_need_legacy_form = true;
            return;
        }
        let token = trimmed
            .split(|c: char| c.is_whitespace() || c == '\\' || c == '"' || c == '=')
            .next()
            .unwrap_or("");
        if token.is_empty() {
            *self = Self::ALL;
            return;
        }
        if token.eq_ignore_ascii_case("PAGEREF")
            || token.eq_ignore_ascii_case("PAGE")
            || token.eq_ignore_ascii_case("NUMPAGES")
        {
            self.may_need_page = true;
            self.may_need_ref_targets = true;
        } else if token.eq_ignore_ascii_case("TOC") {
            self.may_need_toc = true;
            self.may_need_ref_targets = true;
            self.may_need_seq = true;
            self.may_need_note_ref = true;
            self.may_need_section = true;
            self.may_need_legacy_form = true;
        } else if token.eq_ignore_ascii_case("TC") {
            self.may_need_toc = true;
        } else if token.eq_ignore_ascii_case("REF") {
            self.may_need_ref_targets = true;
            self.may_need_ref_pos_num = true;
            self.may_need_note_ref = true;
            self.may_need_legacy_form = true;
        } else if token.eq_ignore_ascii_case("NOTEREF") {
            self.may_need_note_ref = true;
            self.may_need_ref_targets = true;
            self.may_need_legacy_form = true;
        } else if token.eq_ignore_ascii_case("SECTION")
            || token.eq_ignore_ascii_case("SECTIONPAGES")
        {
            self.may_need_section = true;
            self.may_need_ref_targets = true;
            self.may_need_legacy_form = true;
        } else if token.eq_ignore_ascii_case("STYLEREF") {
            self.may_need_style_ref = true;
            self.may_need_ref_targets = true;
            self.may_need_note_ref = true;
            self.may_need_section = true;
            self.may_need_legacy_form = true;
        } else if token.eq_ignore_ascii_case("FORMTEXT")
            || token.eq_ignore_ascii_case("FORMCHECKBOX")
            || token.eq_ignore_ascii_case("FORMDROPDOWN")
        {
            self.may_need_legacy_form = true;
        } else if token.eq_ignore_ascii_case("SEQ") {
            self.may_need_seq = true;
        } else if token.eq_ignore_ascii_case("IF")
            || token.eq_ignore_ascii_case("COMPARE")
            || token.eq_ignore_ascii_case("NEXTIF")
            || token.eq_ignore_ascii_case("SKIPIF")
            || token.eq_ignore_ascii_case("NEXT")
            || token.eq_ignore_ascii_case("SET")
            || token.eq_ignore_ascii_case("ASK")
            || token.eq_ignore_ascii_case("QUOTE")
        {
            self.may_need_ref_targets = true;
            self.may_need_legacy_form = true;
        } else if is_known_self_contained_field_token(token) {
            // Known field family that does not require cross-story pre-scans.
        } else {
            // Unknown token — could be a direct bookmark reference (`{ MyBookmark }`)
            // or a split/non-standard field instruction; fall back conservatively.
            self.may_need_ref_targets = true;
            self.may_need_ref_pos_num = true;
            self.may_need_note_ref = true;
            self.may_need_legacy_form = true;
        }
    }
}

fn is_known_self_contained_field_token(token: &str) -> bool {
    const KNOWN: &[&str] = &[
        "ADVANCE",
        "AUTHOR",
        "AUTONUM",
        "AUTONUMLGL",
        "AUTONUMOUT",
        "BIBLIOGRAPHY",
        "CITATION",
        "COMMENTS",
        "CREATEDATE",
        "DATE",
        "DOCPROPERTY",
        "DOCVARIABLE",
        "EDITTIME",
        "EQ",
        "FILENAME",
        "FILESIZE",
        "FILLIN",
        "GOTOBUTTON",
        "HYPERLINK",
        "INCLUDETEXT",
        "INDEX",
        "INFO",
        "KEYWORDS",
        "LASTSAVEDBY",
        "LISTNUM",
        "MACROBUTTON",
        "MERGEFIELD",
        "NUMCHARS",
        "NUMWORDS",
        "PRINT",
        "PRINTDATE",
        "PRIVATE",
        "RD",
        "REVNUM",
        "SAVEDATE",
        "SUBJECT",
        "SYMBOL",
        "TA",
        "TEMPLATE",
        "TIME",
        "TITLE",
        "TOA",
        "USERADDRESS",
        "USERINITIALS",
        "USERNAME",
        "XE",
    ];
    KNOWN.iter().any(|k| token.eq_ignore_ascii_case(k))
}

/// Tag presence flags collected during the single preflight XML pass over a WML story.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct XmlFeatureFlags {
    pub(crate) has_fld_char: bool,
    pub(crate) has_fld_simple: bool,
    pub(crate) has_bookmark: bool,
    pub(crate) has_footnote_ref: bool,
    pub(crate) has_endnote_ref: bool,
    pub(crate) has_revision: bool,
    pub(crate) has_comment_range: bool,
    pub(crate) has_wp_anchor: bool,
    pub(crate) has_txbx_content: bool,
    pub(crate) has_tbl: bool,
    pub(crate) has_alt_chunk: bool,
    pub(crate) has_chart: bool,
    pub(crate) has_pg_setup_outside_sect_pr: bool,
    pub(crate) field_kinds: FieldKindFlags,
}

impl XmlFeatureFlags {
    pub(crate) fn has_fields(&self) -> bool {
        self.has_fld_char || self.has_fld_simple
    }

    pub(crate) fn all_conservative() -> Self {
        Self {
            has_fld_char: true,
            has_fld_simple: true,
            has_bookmark: true,
            has_footnote_ref: true,
            has_endnote_ref: true,
            has_revision: true,
            has_comment_range: true,
            has_wp_anchor: true,
            has_txbx_content: true,
            has_tbl: true,
            has_alt_chunk: true,
            has_chart: true,
            has_pg_setup_outside_sect_pr: true,
            field_kinds: FieldKindFlags::ALL,
        }
    }
}

/// Byte span of an outermost `<w:sectPr>` captured during preflight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CapturedSectPr {
    /// `Some(start..end)` for `<w:sectPr ...>...</w:sectPr>`, `None` for `<w:sectPr/>`.
    pub(crate) range: Option<Range<usize>>,
    /// `true` when inside a revision/property-change subtree ignored by `scan_hf_ref_sections`.
    pub(crate) in_hf_revision_skip: bool,
}

/// Result of the single-pass preflight over a WordprocessingML content part.
#[derive(Debug, Clone)]
pub(crate) struct WmlPreflight {
    pub(crate) warnings: Vec<ContentWarning>,
    pub(crate) features: XmlFeatureFlags,
    pub(crate) bookmark_names: HashSet<String>,
    pub(crate) sect_prs: Vec<CapturedSectPr>,
    pub(crate) max_depth: usize,
    pub(crate) well_formed: bool,
}

impl WmlPreflight {
    pub(crate) fn conservative_fallback(
        warnings: Vec<ContentWarning>,
        bookmark_names: HashSet<String>,
    ) -> Self {
        Self {
            warnings,
            features: XmlFeatureFlags::all_conservative(),
            bookmark_names,
            sect_prs: Vec::new(),
            max_depth: MAX_WML_XML_DEPTH,
            well_formed: false,
        }
    }
}

const PREFLIGHT_INSTR_PREFIX_CAP: usize = 64;
const PREFLIGHT_FIELD_STACK_CAP: usize = 64;

struct PreflightField {
    in_instr: bool,
    buf: String,
    truncated: bool,
}

impl PreflightField {
    fn new() -> Self {
        Self {
            in_instr: true,
            buf: String::new(),
            truncated: false,
        }
    }

    fn push_str(&mut self, text: &str) {
        if self.truncated {
            return;
        }
        let s = if self.buf.is_empty() {
            text.trim_start()
        } else {
            text
        };
        if s.is_empty() {
            return;
        }
        let remaining = PREFLIGHT_INSTR_PREFIX_CAP.saturating_sub(self.buf.len());
        if remaining == 0 {
            // Once we already have a complete first token (followed by a delimiter),
            // trailing instruction characters do not change token classification.
            if !self.has_complete_first_token() {
                self.truncated = true;
            }
            return;
        }
        if s.len() <= remaining {
            self.buf.push_str(s);
        } else {
            // Take up to `remaining` bytes on a UTF-8 char boundary.
            let mut end = remaining;
            while end > 0 && !s.is_char_boundary(end) {
                end -= 1;
            }
            self.buf.push_str(&s[..end]);
            if !self.has_complete_first_token() {
                self.truncated = true;
            }
        }
    }

    fn has_complete_first_token(&self) -> bool {
        self.buf.starts_with('=')
            || self
                .buf
                .contains(|c: char| c.is_whitespace() || c == '\\' || c == '"' || c == '=')
    }

    fn classify_into(&self, flags: &mut FieldKindFlags) {
        if self.truncated {
            *flags = FieldKindFlags::ALL;
        } else {
            flags.classify_instruction(&self.buf);
        }
    }
}

/// Bounded, O(1)-per-event tracker for complex and simple field classification.
///
/// Once `FieldKindFlags::ALL` is reached (or nesting exceeds
/// `PREFLIGHT_FIELD_STACK_CAP`), the stack is cleared and all further field
/// classification short-circuits in O(1) time and O(1) memory.
#[derive(Default)]
struct PreflightFieldTracker {
    stack: Vec<PreflightField>,
    in_instr_count: usize,
}

impl PreflightFieldTracker {
    fn is_empty(&self) -> bool {
        self.stack.is_empty()
    }

    fn saturate_all(&mut self, field_kinds: &mut FieldKindFlags) {
        *field_kinds = FieldKindFlags::ALL;
        self.stack.clear();
        self.in_instr_count = 0;
    }

    fn on_fld_char(
        &mut self,
        e: &BytesStart<'_>,
        features: &mut XmlFeatureFlags,
        in_skipped_subtree: bool,
    ) {
        features.has_fld_char = true;
        if features.field_kinds == FieldKindFlags::ALL {
            return;
        }
        // Field markup inside `<w:del>`, `<w:moveFrom>`, or an unselected
        // `<mc:AlternateContent>` branch must neither mutate outer accepted field
        // state nor drop contexts needed when `revisions::parse` evaluates deleted
        // standalone fields. Fall back conservatively to `FieldKindFlags::ALL`.
        if in_skipped_subtree {
            self.saturate_all(&mut features.field_kinds);
            return;
        }
        match field_char_type(e).as_deref() {
            Some("begin") => {
                if self.in_instr_count > 0 || self.stack.len() >= PREFLIGHT_FIELD_STACK_CAP {
                    self.saturate_all(&mut features.field_kinds);
                    return;
                }
                self.stack.push(PreflightField::new());
                self.in_instr_count += 1;
            }
            Some("separate") => {
                if let Some(top) = self.stack.last_mut() {
                    if top.in_instr {
                        top.classify_into(&mut features.field_kinds);
                        top.in_instr = false;
                        self.in_instr_count = self.in_instr_count.saturating_sub(1);
                        if features.field_kinds == FieldKindFlags::ALL {
                            self.saturate_all(&mut features.field_kinds);
                        }
                    }
                }
            }
            Some("end") => {
                if let Some(top) = self.stack.pop() {
                    if top.in_instr {
                        self.in_instr_count = self.in_instr_count.saturating_sub(1);
                        top.classify_into(&mut features.field_kinds);
                        if features.field_kinds == FieldKindFlags::ALL {
                            self.saturate_all(&mut features.field_kinds);
                        }
                    }
                }
            }
            _ => {
                self.saturate_all(&mut features.field_kinds);
            }
        }
    }

    fn on_fld_simple(
        &mut self,
        e: &BytesStart<'_>,
        features: &mut XmlFeatureFlags,
        in_skipped_subtree: bool,
    ) {
        features.has_fld_simple = true;
        if features.field_kinds == FieldKindFlags::ALL {
            return;
        }
        if in_skipped_subtree || self.in_instr_count > 0 {
            self.saturate_all(&mut features.field_kinds);
            return;
        }
        if let Some(instr) = attr_local(e, b"instr") {
            features.field_kinds.classify_instruction(&instr);
            if features.field_kinds == FieldKindFlags::ALL {
                self.saturate_all(&mut features.field_kinds);
            }
        } else {
            self.saturate_all(&mut features.field_kinds);
        }
    }

    fn push_instr_str(&mut self, text: &str) {
        if let Some(top) = self.stack.last_mut() {
            if top.in_instr {
                top.push_str(text);
            }
        }
    }

    fn mark_instr_truncated(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            if top.in_instr {
                top.truncated = true;
            }
        }
    }
}

struct PreflightBookmarkAlt {
    branch_depth: usize,
    took_branch: bool,
}

fn is_hf_revision_skip_tag(name: &[u8]) -> bool {
    matches!(
        name,
        b"del"
            | b"moveFrom"
            | b"pPrChange"
            | b"rPrChange"
            | b"tblPrChange"
            | b"trPrChange"
            | b"tcPrChange"
            | b"sectPrChange"
    )
}

/// Single-pass preflight for WordprocessingML content parts.
///
/// Enforces [`MAX_WML_XML_DEPTH`] and collects [`ContentWarning`]s, tag presence
/// [`XmlFeatureFlags`], active `bookmarkStart` names, and (when `collect_sect_pr`
/// is set) byte spans of outermost `<w:sectPr>` elements in one `quick-xml` scan.
/// If any XML syntax error is encountered, falls back to the exact original
/// `check_xml_depth` + `markup_warnings` + conservative feature flags so error
/// recovery and warning offsets stay byte-identical.
pub(crate) fn preflight_wml(
    part: &str,
    xml: &str,
    collect_sect_pr: bool,
) -> std::result::Result<WmlPreflight, String> {
    let mut reader = Reader::from_str(xml);
    let mut depth = 0usize;
    let mut max_depth = 0usize;
    let mut root_seen = false;
    let mut root_closed = false;
    let mut features = XmlFeatureFlags::default();
    let mut bookmark_names = HashSet::new();
    let mut sect_prs = Vec::new();

    // Exact tracking matching `fields::bookmark_names` without calling `skip_subtree`
    // (because depth/well-formedness checks must still visit skipped subtrees).
    let mut bm_skip_depth: Option<usize> = None;
    let mut bm_alt_stack: Vec<PreflightBookmarkAlt> = Vec::new();
    // Independent nesting depth of `<mc:AlternateContent>` (including inside `<w:del>`/`<w:moveFrom>`)
    // so `<w:sectPr>` inside any `AlternateContent` falls back to `scan_page_setup`.
    let mut alt_content_depth = 0usize;

    // Exact tracking matching `body::scan_hf_ref_sections` revision-skip subtrees.
    let mut hf_rev_skip_depth: Option<usize> = None;
    // Outermost active `<w:sectPr>`: (depth_of_sectPr_element, start_byte_offset, in_hf_rev_skip).
    let mut active_sect_pr: Option<(usize, usize, bool)> = None;

    // Conservative complex-field instruction classification.
    let mut fld_tracker = PreflightFieldTracker::default();
    let mut instr_text_depth: Option<usize> = None;

    loop {
        let event_start = usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if depth >= MAX_WML_XML_DEPTH {
                    return Err(xml_depth_reason());
                }
                let qname = e.name();
                let name = local(qname.as_ref());
                root_seen = true;
                let parent_depth = depth;
                depth += 1;
                if depth > max_depth {
                    max_depth = depth;
                }

                if name == b"AlternateContent" {
                    alt_content_depth += 1;
                }

                // Track bookmark-name visibility (mirrors `fields::bookmark_names`).
                if bm_skip_depth.is_none() {
                    let skip_alt = matches!(name, b"Choice" | b"Fallback")
                        && bm_alt_stack
                            .last_mut()
                            .filter(|state| state.branch_depth == parent_depth)
                            .is_some_and(|state| {
                                if state.took_branch {
                                    true
                                } else {
                                    state.took_branch = true;
                                    false
                                }
                            });
                    if skip_alt || matches!(name, b"del" | b"moveFrom") {
                        bm_skip_depth = Some(depth);
                        if instr_text_depth.is_some() && !fld_tracker.is_empty() {
                            fld_tracker.saturate_all(&mut features.field_kinds);
                        }
                    } else if name == b"AlternateContent" {
                        bm_alt_stack.push(PreflightBookmarkAlt {
                            branch_depth: depth,
                            took_branch: false,
                        });
                    } else if name == b"bookmarkStart" {
                        if let Some(bm) = attr_local_trimmed(&e, b"name") {
                            bookmark_names.insert(bm);
                        }
                    }
                }

                // Track revision-skip subtrees for `scan_hf_ref_sections`.
                if hf_rev_skip_depth.is_none() && is_hf_revision_skip_tag(name) {
                    hf_rev_skip_depth = Some(depth);
                }

                // Capture outermost `<w:sectPr>` byte spans when requested.
                if collect_sect_pr {
                    if active_sect_pr.is_none() && name == b"sectPr" {
                        if alt_content_depth > 0 {
                            features.has_pg_setup_outside_sect_pr = true;
                        }
                        let valid_start = xml.as_bytes().get(event_start) == Some(&b'<');
                        if valid_start {
                            active_sect_pr =
                                Some((depth, event_start, hf_rev_skip_depth.is_some()));
                        } else {
                            return preflight_fallback(part, xml);
                        }
                    } else if active_sect_pr.is_none() && matches!(name, b"pgSz" | b"pgMar") {
                        features.has_pg_setup_outside_sect_pr = true;
                    }
                }

                record_preflight_tag(
                    &mut features,
                    name,
                    &e,
                    &mut fld_tracker,
                    bm_skip_depth.is_some(),
                );
                if name == b"instrText" {
                    if bm_skip_depth.is_some() {
                        if !fld_tracker.is_empty() {
                            fld_tracker.saturate_all(&mut features.field_kinds);
                        }
                    } else if instr_text_depth.is_none() && !fld_tracker.is_empty() {
                        instr_text_depth = Some(depth);
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if depth >= MAX_WML_XML_DEPTH {
                    return Err(xml_depth_reason());
                }
                let qname = e.name();
                let name = local(qname.as_ref());
                if !root_seen {
                    root_seen = true;
                    root_closed = true;
                }
                if depth + 1 > max_depth {
                    max_depth = depth + 1;
                }

                if bm_skip_depth.is_none() {
                    let skip_alt = matches!(name, b"Choice" | b"Fallback")
                        && bm_alt_stack
                            .last_mut()
                            .filter(|state| state.branch_depth == depth)
                            .is_some_and(|state| {
                                if state.took_branch {
                                    true
                                } else {
                                    state.took_branch = true;
                                    false
                                }
                            });
                    if !skip_alt && name == b"bookmarkStart" {
                        if let Some(bm) = attr_local_trimmed(&e, b"name") {
                            bookmark_names.insert(bm);
                        }
                    }
                }

                if collect_sect_pr {
                    if active_sect_pr.is_none() && name == b"sectPr" {
                        if alt_content_depth > 0 {
                            features.has_pg_setup_outside_sect_pr = true;
                        }
                        sect_prs.push(CapturedSectPr {
                            range: None,
                            in_hf_revision_skip: hf_rev_skip_depth.is_some(),
                        });
                    } else if active_sect_pr.is_none() && matches!(name, b"pgSz" | b"pgMar") {
                        features.has_pg_setup_outside_sect_pr = true;
                    }
                }

                record_preflight_tag(
                    &mut features,
                    name,
                    &e,
                    &mut fld_tracker,
                    bm_skip_depth.is_some(),
                );
            }
            Ok(Event::Text(t)) => {
                if instr_text_depth.is_some() && bm_skip_depth.is_none() {
                    match t.decode() {
                        Ok(s) => fld_tracker.push_instr_str(&s),
                        Err(_) => fld_tracker
                            .push_instr_str(&String::from_utf8_lossy(t.into_inner().as_ref())),
                    }
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if instr_text_depth.is_some() && bm_skip_depth.is_none() {
                    if let Some(val) = resolve_reference(&reference) {
                        fld_tracker.push_instr_str(&val);
                    } else {
                        fld_tracker.mark_instr_truncated();
                    }
                }
            }
            Ok(Event::CData(t)) => {
                if instr_text_depth.is_some() && bm_skip_depth.is_none() {
                    fld_tracker.push_instr_str(&String::from_utf8_lossy(t.into_inner().as_ref()));
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                let closing_depth = depth;
                if instr_text_depth == Some(closing_depth) {
                    instr_text_depth = None;
                }
                if let Some((sect_depth, start_byte, in_hf_rev_skip)) = active_sect_pr {
                    if closing_depth == sect_depth {
                        let end_byte =
                            usize::try_from(reader.buffer_position()).unwrap_or(usize::MAX);
                        if start_byte < end_byte
                            && end_byte <= xml.len()
                            && xml.is_char_boundary(start_byte)
                            && xml.is_char_boundary(end_byte)
                        {
                            sect_prs.push(CapturedSectPr {
                                range: Some(start_byte..end_byte),
                                in_hf_revision_skip: in_hf_rev_skip,
                            });
                            active_sect_pr = None;
                        } else {
                            return preflight_fallback(part, xml);
                        }
                    }
                }
                if hf_rev_skip_depth == Some(closing_depth) {
                    hf_rev_skip_depth = None;
                }
                if bm_skip_depth == Some(closing_depth) {
                    bm_skip_depth = None;
                } else if bm_skip_depth.is_none()
                    && name == b"AlternateContent"
                    && bm_alt_stack
                        .last()
                        .is_some_and(|state| state.branch_depth == closing_depth)
                {
                    bm_alt_stack.pop();
                }
                if name == b"AlternateContent" {
                    alt_content_depth = alt_content_depth.saturating_sub(1);
                }

                depth = depth.saturating_sub(1);
                if depth == 0 || (depth == 1 && name == b"body") {
                    root_closed = true;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return preflight_fallback(part, xml),
        }
    }

    if !fld_tracker.is_empty() {
        features.field_kinds = FieldKindFlags::ALL;
    }

    let mut warnings = Vec::new();
    if !root_closed {
        warnings.push(ContentWarning::TruncatedPart {
            part: part.to_string(),
            byte_offset: xml.len(),
        });
    }

    Ok(WmlPreflight {
        warnings,
        features,
        bookmark_names,
        sect_prs,
        max_depth,
        well_formed: true,
    })
}

fn preflight_fallback(part: &str, xml: &str) -> std::result::Result<WmlPreflight, String> {
    check_xml_depth(xml)?;
    let warnings = markup_warnings(part, xml);
    let bookmark_names = super::fields::bookmark_names(xml);
    Ok(WmlPreflight::conservative_fallback(
        warnings,
        bookmark_names,
    ))
}

fn record_preflight_tag(
    features: &mut XmlFeatureFlags,
    name: &[u8],
    e: &BytesStart<'_>,
    fld_tracker: &mut PreflightFieldTracker,
    in_skipped_subtree: bool,
) {
    match name {
        b"fldChar" => fld_tracker.on_fld_char(e, features, in_skipped_subtree),
        b"fldSimple" => fld_tracker.on_fld_simple(e, features, in_skipped_subtree),
        b"bookmarkStart" | b"bookmarkEnd" => features.has_bookmark = true,
        b"footnoteReference" => features.has_footnote_ref = true,
        b"endnoteReference" => features.has_endnote_ref = true,
        b"ins" | b"del" | b"moveFrom" | b"moveTo" => features.has_revision = true,
        b"commentRangeStart" | b"commentRangeEnd" | b"commentReference" => {
            features.has_comment_range = true;
        }
        b"anchor" => features.has_wp_anchor = true,
        b"txbxContent" => features.has_txbx_content = true,
        b"tbl" => features.has_tbl = true,
        b"altChunk" => features.has_alt_chunk = true,
        b"chart" => features.has_chart = true,
        _ => {}
    }
}

pub(crate) fn skip_alternate_content_branch(
    stack: &mut [AlternateContentBranchState],
    name: &[u8],
) -> bool {
    if !matches!(name, b"Choice" | b"Fallback") {
        return false;
    }
    let Some(state) = stack.last_mut() else {
        return false;
    };
    if state.took_branch {
        true
    } else {
        state.took_branch = true;
        false
    }
}

/// Maximum element nesting accepted in a WordprocessingML part before any reader
/// runs. Several readers recurse once per XML level (field results, table formulas,
/// `mc:AlternateContent` property branches, style run properties), so this one
/// linear preflight bounds the native stack for all of them. Documents produced by
/// Word stay far below it; it leaves room for deep-but-harmless property markup that
/// the structural readers already skip.
pub(crate) const MAX_WML_XML_DEPTH: usize = 512;

/// Reject XML whose element nesting exceeds [`MAX_WML_XML_DEPTH`], giving the reason.
///
/// End-tag mismatches are recoverable for the readers, which leave one level on an
/// error, so the scan keeps going after them instead of trusting the first error.
pub(crate) fn check_xml_depth(xml: &str) -> std::result::Result<(), String> {
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    let mut depth = 0usize;
    let mut last_error_position = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(_)) if depth < MAX_WML_XML_DEPTH => depth += 1,
            Ok(Event::Start(_)) => return Err(xml_depth_reason()),
            Ok(Event::Empty(_)) if depth >= MAX_WML_XML_DEPTH => {
                return Err(xml_depth_reason());
            }
            Ok(Event::End(_)) => depth = depth.saturating_sub(1),
            Ok(Event::Eof) => return Ok(()),
            Err(_) => {
                let position = r.buffer_position();
                if last_error_position.replace(position) == Some(position) {
                    return Ok(());
                }
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
}

fn xml_depth_reason() -> String {
    format!("XML nesting exceeds {MAX_WML_XML_DEPTH} elements")
}

pub(crate) fn skip_subtree(r: &mut Reader<&[u8]>) {
    let mut depth = 1usize;
    loop {
        match r.read_event() {
            Ok(Event::Start(_)) => depth += 1,
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    break;
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

/// Append text content through the current element's end directly into `s`.
///
/// Resolves numeric and standard XML entities without allocating intermediate
/// `String`s for borrowed text chunks or known entities. Unknown/custom entities
/// are preserved verbatim rather than dropped or externally resolved.
pub(crate) fn read_text_into(r: &mut Reader<&[u8]>, s: &mut String) {
    loop {
        match r.read_event() {
            Ok(Event::Text(t)) => match t.decode() {
                Ok(c) => s.push_str(&c),
                Err(_) => s.push_str(&String::from_utf8_lossy(t.into_inner().as_ref())),
            },
            Ok(Event::GeneralRef(reference)) if !push_resolved_reference(&reference, s) => {
                // Preserve unknown general entities exactly as the pre-0.41 text
                // unescape fallback did; never attempt external entity resolution.
                s.push('&');
                s.push_str(&String::from_utf8_lossy(reference.as_ref()));
                s.push(';');
            }
            Ok(Event::CData(t)) => s.push_str(&String::from_utf8_lossy(t.into_inner().as_ref())),
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

/// Read text content through the current element's end.
///
/// `unescape` resolves standard XML entities but errors on unknown/custom
/// entities. In that case keep the raw text verbatim rather than dropping the
/// node or resolving external entities.
pub(crate) fn read_text(r: &mut Reader<&[u8]>) -> String {
    let mut s = String::new();
    read_text_into(r, &mut s);
    s
}

/// Push a numeric or predefined XML entity reference directly into `out`, returning
/// `false` for unknown general entities.
pub(crate) fn push_resolved_reference(reference: &BytesRef<'_>, out: &mut String) -> bool {
    if let Ok(Some(character)) = reference.resolve_char_ref() {
        out.push(character);
        return true;
    }
    if let Ok(name) = reference.decode() {
        if let Some(entity) = quick_xml::escape::resolve_predefined_entity(&name) {
            out.push_str(entity);
            return true;
        }
    }
    false
}

/// Resolve numeric and the five predefined XML entity references. Unknown general
/// entities intentionally remain unresolved: OOXML does not define a DTD resolver.
pub(crate) fn resolve_reference(reference: &BytesRef<'_>) -> Option<String> {
    if let Some(character) = reference.resolve_char_ref().ok()? {
        return Some(character.to_string());
    }
    let name = reference.decode().ok()?;
    quick_xml::escape::resolve_predefined_entity(&name).map(str::to_owned)
}

pub(crate) fn read_i64_text(r: &mut Reader<&[u8]>) -> Option<i64> {
    read_text(r).trim().parse().ok()
}

pub(crate) fn inline_marker_text(e: &BytesStart<'_>) -> Option<&'static str> {
    match local(e.name().as_ref()) {
        b"tab" => Some("\t"),
        b"br" => {
            if is_page_break_type(e) {
                Some("\u{000C}")
            } else {
                Some("\n")
            }
        }
        b"cr" => Some("\n"),
        b"noBreakHyphen" => Some("-"),
        b"softHyphen" => Some("\u{00ad}"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{preflight_wml, read_i64_text, read_text, FieldKindFlags};
    use crate::docx::body;
    use crate::docx::fields;
    use quick_xml::events::Event;
    use quick_xml::Reader;

    #[test]
    fn read_text_unescapes_cdata_and_keeps_unknown_entities_raw() {
        let mut r = Reader::from_str("<w:t>A &amp; B<![CDATA[ <C> ]]>&unknown;</w:t>");
        assert!(matches!(r.read_event(), Ok(Event::Start(_))));

        assert_eq!(read_text(&mut r), "A & B <C> &unknown;");
    }

    #[test]
    fn read_i64_text_trims_ooxml_text() {
        let mut r = Reader::from_str("<wp:posOffset> 91440 </wp:posOffset>");
        assert!(matches!(r.read_event(), Ok(Event::Start(_))));

        assert_eq!(read_i64_text(&mut r), Some(91_440));
    }

    #[test]
    fn preflight_sect_pr_bundle_matches_individual_scanners_across_sections_and_prefixes() {
        let xml = r#"<ns:document xmlns:ns="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:rel="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
            <ns:body>
                <ns:p><ns:pPr><ns:sectPr>
                    <ns:headerReference ns:type="default" rel:id="rId10"/>
                    <ns:pgSz ns:w="12240" ns:h="15840"/>
                    <ns:pgMar ns:top="1440" ns:right="1440" ns:bottom="1440" ns:left="1440" ns:header="720" ns:footer="360"/>
                </ns:sectPr></ns:pPr><ns:r><ns:t>Section 1</ns:t></ns:r></ns:p>
                <ns:del ns:id="1"><ns:p><ns:pPr><ns:sectPr>
                    <ns:headerReference ns:type="default" rel:id="rIdIgnored"/>
                </ns:sectPr></ns:pPr></ns:p></ns:del>
                <ns:p><ns:pPr><ns:sectPr/></ns:pPr></ns:p>
                <ns:sectPr>
                    <ns:footerReference ns:type="first" rel:id="rId11"/>
                    <ns:pgSz ns:w="15840" ns:h="12240" ns:orient="landscape"/>
                    <ns:pgNumType ns:start="3" ns:fmt="lowerRoman"/>
                    <ns:cols ns:num="2" ns:space="720" ns:sep="1"/>
                    <ns:textDirection ns:val="tbRl"/>
                    <ns:docGrid ns:type="lines" ns:linePitch="360"/>
                    <ns:titlePg/>
                    <ns:bidi/>
                </ns:sectPr>
            </ns:body>
        </ns:document>"#;

        let preflight = preflight_wml("word/document.xml", xml, true).unwrap();
        assert!(preflight.well_formed);
        assert!(preflight.warnings.is_empty());
        assert!(preflight.features.has_revision);
        assert!(!preflight.features.has_fields());

        let bundle = body::parse_sect_pr_bundle(xml, &preflight);
        assert_eq!(bundle.hf_ref_sections, body::scan_hf_ref_sections(xml));
        assert_eq!(bundle.page, body::scan_page_setup(xml));
        assert_eq!(bundle.page_number_start, body::scan_page_number_start(xml));
        assert_eq!(
            bundle.page_number_format,
            body::scan_page_number_format(xml)
        );
        assert_eq!(bundle.columns, body::scan_section_columns(xml));
        assert_eq!(
            bundle.text_direction,
            body::scan_section_text_direction(xml)
        );
        assert_eq!(bundle.doc_grid, body::scan_section_doc_grid(xml));
        assert_eq!(bundle.title_page, body::scan_section_title_page(xml));
        let expected_final = body::scan_final_section_column_hints(xml);
        assert_eq!(bundle.final_section_columns.gap_pt, expected_final.gap_pt);
        assert_eq!(bundle.final_section_columns.layout, expected_final.layout);
        assert_eq!(
            bundle.final_section_columns.separator,
            expected_final.separator
        );
        assert_eq!(bundle.final_section_columns.rtl, expected_final.rtl);
    }

    #[test]
    fn preflight_bookmark_names_and_feature_flags_honor_revisions_and_alternate_content() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
            <w:body>
                <w:p>
                    <w:bookmarkStart w:id="1" w:name="VisibleBm"/>
                    <w:del w:id="2"><w:bookmarkStart w:id="3" w:name="DeletedBm"/></w:del>
                    <mc:AlternateContent>
                        <mc:Choice Requires="w14"><w:bookmarkStart w:id="4" w:name="ChoiceBm"/></mc:Choice>
                        <mc:Fallback><w:bookmarkStart w:id="5" w:name="FallbackBm"/></mc:Fallback>
                    </mc:AlternateContent>
                    <w:r><w:t>body</w:t></w:r>
                </w:p>
            </w:body>
        </w:document>"#;

        let preflight = preflight_wml("word/document.xml", xml, true).unwrap();
        assert_eq!(preflight.bookmark_names, fields::bookmark_names(xml));
        assert!(preflight.bookmark_names.contains("VisibleBm"));
        assert!(preflight.bookmark_names.contains("ChoiceBm"));
        assert!(!preflight.bookmark_names.contains("DeletedBm"));
        assert!(!preflight.bookmark_names.contains("FallbackBm"));
        assert!(preflight.features.has_bookmark);
        assert!(preflight.features.has_revision);
        assert!(!preflight.features.has_wp_anchor);
        assert!(!preflight.features.has_txbx_content);
        assert!(!preflight.features.has_comment_range);
    }

    #[test]
    fn preflight_field_kind_flags_handle_split_instr_nested_and_unknown_conservatively() {
        // Split instrText across runs for PAGEREF + TOC containing nested PAGEREF in result.
        let split_and_toc = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText xml:space="preserve">  TO</w:instrText></w:r>
            <w:r><w:instrText>C \o "1-3" </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>  PA</w:instrText></w:r>
            <w:r><w:instrText>GEREF _Toc1 \h </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:t>1</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
        </w:p></w:body></w:document>"#;
        let pf = preflight_wml("word/document.xml", split_and_toc, false).unwrap();
        assert!(pf.features.has_fields());
        assert!(pf.features.field_kinds.may_need_toc);
        assert!(pf.features.field_kinds.may_need_page);
        assert!(pf.features.field_kinds.may_need_ref_targets);
        // Unrelated heavy families stay off when nested field is only in result phase.
        assert!(!pf.features.field_kinds.may_need_style_ref);
        assert!(!pf.features.field_kinds.may_need_formula);
        assert!(!pf.features.field_kinds.may_need_ref_pos_num);

        // Nested field inside another field's INSTRUCTION phase must fall back to ALL.
        let nested_in_instr = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>IF </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>PAGE</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:instrText> = 1 "yes" "no"</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
        </w:p></w:body></w:document>"#;
        let pf_nested = preflight_wml("word/document.xml", nested_in_instr, false).unwrap();
        assert_eq!(pf_nested.features.field_kinds, FieldKindFlags::ALL);

        // Direct bookmark reference `{ MyBookmark }` must conservatively enable ref/note flags.
        let direct_bm = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:fldSimple w:instr=" MyBookmark "/>
        </w:p></w:body></w:document>"#;
        let pf_bm = preflight_wml("word/document.xml", direct_bm, false).unwrap();
        assert!(pf_bm.features.field_kinds.may_need_ref_targets);
        assert!(pf_bm.features.field_kinds.may_need_ref_pos_num);
        assert!(pf_bm.features.field_kinds.may_need_note_ref);

        // Unclosed complex field must fall back to ALL.
        let unclosed = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText>TITLE</w:instrText></w:r>
        </w:p></w:body></w:document>"#;
        let pf_unclosed = preflight_wml("word/document.xml", unclosed, false).unwrap();
        assert_eq!(pf_unclosed.features.field_kinds, FieldKindFlags::ALL);

        // Malformed XML must fall back cleanly to conservative flags + markup warnings.
        let malformed = "<w:document><w:body><w:p></w:r></w:body></w:document>";
        let pf_bad = preflight_wml("word/document.xml", malformed, true).unwrap();
        assert!(!pf_bad.well_formed);
        assert!(!pf_bad.warnings.is_empty());
        assert_eq!(pf_bad.features.field_kinds, FieldKindFlags::ALL);
    }

    #[test]
    fn preflight_isolates_field_state_from_deleted_and_fallback_subtrees() {
        // Deleted instrText inside an open complex field must fall back to ALL.
        let del_instr = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:del w:id="1"><w:r><w:instrText>TITLE </w:instrText></w:r></w:del>
            <w:r><w:instrText>REF BmSecret</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:t>cached</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
        </w:p></w:body></w:document>"#;
        let pf_del = preflight_wml("word/document.xml", del_instr, false).unwrap();
        assert!(pf_del.features.has_fld_char);
        assert_eq!(pf_del.features.field_kinds, FieldKindFlags::ALL);

        // Unselected mc:Fallback instrText inside an open complex field must fall back to ALL.
        let fallback_instr = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><w:p>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <mc:AlternateContent>
                <mc:Choice Requires="w14"/>
                <mc:Fallback><w:r><w:instrText>TITLE </w:instrText></w:r></mc:Fallback>
            </mc:AlternateContent>
            <w:r><w:instrText>REF BmAlt</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:t>cached</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
        </w:p></w:body></w:document>"#;
        let pf_fb = preflight_wml("word/document.xml", fallback_instr, false).unwrap();
        assert!(pf_fb.features.has_fld_char);
        assert_eq!(pf_fb.features.field_kinds, FieldKindFlags::ALL);

        // Deleted fldChar separate inside an open complex field must fall back to ALL.
        let del_sep = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:del w:id="1"><w:r><w:instrText>TITLE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r></w:del>
            <w:r><w:instrText>REF BmSep</w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:t>cached</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
        </w:p></w:body></w:document>"#;
        let pf_sep = preflight_wml("word/document.xml", del_sep, false).unwrap();
        assert!(pf_sep.features.has_fld_char);
        assert_eq!(pf_sep.features.field_kinds, FieldKindFlags::ALL);

        // Standalone field inside `<w:del>` must also set has_fld_char and ALL so
        // revision extraction still has full field resolution contexts.
        let del_standalone = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:del w:id="1">
                <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                <w:r><w:instrText>REF BmDel</w:instrText></w:r>
                <w:r><w:fldChar w:fldCharType="separate"/></w:r>
                <w:r><w:t>cached</w:t></w:r>
                <w:r><w:fldChar w:fldCharType="end"/></w:r>
            </w:del>
        </w:p></w:body></w:document>"#;
        let pf_standalone = preflight_wml("word/document.xml", del_standalone, false).unwrap();
        assert!(pf_standalone.features.has_fld_char);
        assert_eq!(pf_standalone.features.field_kinds, FieldKindFlags::ALL);
    }

    #[test]
    fn preflight_tracks_alternate_content_sect_pr_inside_revisions() {
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
            <w:del w:id="1">
                <mc:AlternateContent>
                    <mc:Choice Requires="w14"><w:p><w:pPr><w:sectPr><w:pgSz w:w="10000" w:h="10000"/></w:sectPr></w:pPr></w:p></mc:Choice>
                    <mc:Fallback><w:p><w:pPr><w:sectPr><w:pgSz w:w="20000" w:h="20000"/></w:sectPr></w:pPr></w:p></mc:Fallback>
                </mc:AlternateContent>
            </w:del>
            <w:p><w:r><w:t>ok</w:t></w:r></w:p>
        </w:body></w:document>"#;

        let pf = preflight_wml("word/document.xml", xml, true).unwrap();
        assert!(pf.features.has_pg_setup_outside_sect_pr);
        let bundle = body::parse_sect_pr_bundle(xml, &pf);
        assert_eq!(bundle.page, body::scan_page_setup(xml));
    }

    #[test]
    fn preflight_bounds_repeated_unclosed_field_pairs_linearly() {
        let mut xml = String::from(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>"#,
        );
        for _ in 0..4_000 {
            xml.push_str(
                r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
            );
        }
        xml.push_str("</w:p></w:body></w:document>");

        let pf = preflight_wml("word/document.xml", &xml, false).unwrap();
        assert!(pf.well_formed);
        assert!(pf.features.has_fld_char);
        assert_eq!(pf.features.field_kinds, FieldKindFlags::ALL);
    }
}
