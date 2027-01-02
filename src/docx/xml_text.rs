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
    /// True when the story may contain any field that can emit TOC entries (`TC`/`SEQ`)
    /// or mutate TOC-source field counters/bookmarks (`SET`/`ASK`/`AUTONUM`/`LISTNUM`/`REF`/etc.).
    /// False when every field is `PAGEREF`/`PAGE`/`NUMPAGES`/`TOC`/`HYPERLINK`.
    pub(crate) may_need_toc_inline_source: bool,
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
        may_need_toc_inline_source: true,
    };

    pub(crate) fn classify_instruction(&mut self, instruction: &str) {
        let trimmed = instruction.trim_start();
        if trimmed.is_empty() {
            // An empty or whitespace-only field instruction evaluates to nothing
            // and never queries any cross-story field context.
            return;
        }
        if trimmed.starts_with('=') {
            self.may_need_formula = true;
            self.may_need_ref_targets = true;
            self.may_need_toc_inline_source = true;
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
        // Each field family sets only the contexts it directly queries. Because
        // `preflight_wml` classifies every field in the story (and saturates to
        // `FieldKindFlags::ALL` on nested-in-instruction, unclosed, truncated, or
        // skipped-subtree fields), any secondary field embedded inside a heading or
        // bookmark sets its own flags independently.
        if token.eq_ignore_ascii_case("PAGEREF")
            || token.eq_ignore_ascii_case("PAGE")
            || token.eq_ignore_ascii_case("NUMPAGES")
        {
            self.may_need_page = true;
        } else if token.eq_ignore_ascii_case("TOC") {
            self.may_need_toc = true;
        } else if token.eq_ignore_ascii_case("TC") {
            self.may_need_toc = true;
            self.may_need_toc_inline_source = true;
        } else if token.eq_ignore_ascii_case("REF") {
            self.may_need_ref_targets = true;
            self.may_need_ref_pos_num = true;
            self.may_need_note_ref = true;
            self.may_need_toc_inline_source = true;
        } else if token.eq_ignore_ascii_case("NOTEREF") {
            self.may_need_note_ref = true;
            self.may_need_toc_inline_source = true;
        } else if token.eq_ignore_ascii_case("SECTION")
            || token.eq_ignore_ascii_case("SECTIONPAGES")
        {
            self.may_need_section = true;
            self.may_need_toc_inline_source = true;
        } else if token.eq_ignore_ascii_case("STYLEREF") {
            self.may_need_style_ref = true;
        } else if token.eq_ignore_ascii_case("FORMTEXT")
            || token.eq_ignore_ascii_case("FORMCHECKBOX")
            || token.eq_ignore_ascii_case("FORMDROPDOWN")
        {
            self.may_need_legacy_form = true;
            self.may_need_toc_inline_source = true;
        } else if token.eq_ignore_ascii_case("SEQ") {
            self.may_need_seq = true;
            self.may_need_toc_inline_source = true;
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
            self.may_need_toc_inline_source = true;
        } else if token.eq_ignore_ascii_case("HYPERLINK") {
            // HYPERLINK never mutates TOC source counters or emits TOC entries.
        } else if is_known_self_contained_field_token(token) {
            // Known field family that does not require cross-story pre-scans,
            // though some (`AUTONUM`, `LISTNUM`, `FILLIN`, `DOCPROPERTY`, ...)
            // can still mutate or contribute to TOC-source text.
            self.may_need_toc_inline_source = true;
        } else {
            // Unknown token — could be a direct bookmark reference (`{ MyBookmark }`)
            // or a split/non-standard field instruction; fall back conservatively.
            self.may_need_ref_targets = true;
            self.may_need_ref_pos_num = true;
            self.may_need_note_ref = true;
            self.may_need_toc_inline_source = true;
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
    /// `true` when an accepted-current `<w:footnoteReference>` with a non-separator
    /// `w:id` (neither `"-1"` nor `"0"`) was observed. Kept `false` on conservative
    /// fallback so malformed documents without footnotes do not false-positive.
    pub(crate) has_non_separator_footnote_ref: bool,
    /// `true` when an accepted-current `<w:endnoteReference>` with a non-separator
    /// `w:id` (neither `"-1"` nor `"0"`) was observed.
    pub(crate) has_non_separator_endnote_ref: bool,
    pub(crate) has_revision: bool,
    pub(crate) has_comment_range: bool,
    pub(crate) has_wp_anchor: bool,
    pub(crate) has_txbx_content: bool,
    pub(crate) has_tbl: bool,
    pub(crate) has_alt_chunk: bool,
    pub(crate) has_chart: bool,
    pub(crate) has_pg_setup_outside_sect_pr: bool,
    pub(crate) has_page_break: bool,
    pub(crate) has_sect_pr: bool,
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
            has_non_separator_footnote_ref: false,
            has_non_separator_endnote_ref: false,
            has_revision: true,
            has_comment_range: true,
            has_wp_anchor: true,
            has_txbx_content: true,
            has_tbl: true,
            has_alt_chunk: true,
            has_chart: true,
            has_pg_setup_outside_sect_pr: true,
            has_page_break: true,
            has_sect_pr: true,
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
    /// `true` when inside `<w:pPr>` (an explicit paragraph section break).
    pub(crate) in_ppr: bool,
}

/// Byte span of a top-level `<w:body>` block (`<w:p>` or `<w:tbl>`) captured during preflight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CapturedBodyBlock {
    /// 0-based source body block index matching the scanner's numbering.
    pub(crate) block_index: usize,
    /// Byte range covering `<w:p ...>...</w:p>` or `<w:tbl ...>...</w:tbl>`.
    pub(crate) range: Range<usize>,
}

/// Result of the single-pass preflight over a WordprocessingML content part.
#[derive(Debug, Clone)]
pub(crate) struct WmlPreflight {
    pub(crate) warnings: Vec<ContentWarning>,
    pub(crate) features: XmlFeatureFlags,
    pub(crate) bookmark_names: HashSet<String>,
    pub(crate) sect_prs: Vec<CapturedSectPr>,
    pub(crate) sect_pr_collected: bool,
    pub(crate) body_block_count: usize,
    pub(crate) body_block_spans_valid: bool,
    pub(crate) note_ref_blocks: Vec<CapturedBodyBlock>,
    pub(crate) anchor_blocks: Vec<CapturedBodyBlock>,
    pub(crate) has_anchor_outside_body_block: bool,
    pub(crate) field_blocks: Vec<Range<usize>>,
    pub(crate) field_spans_valid: bool,
    pub(crate) comment_range_blocks: Vec<Range<usize>>,
    pub(crate) comment_spans_valid: bool,
    pub(crate) toc_blocks: Vec<Range<usize>>,
    pub(crate) toc_spans_valid: bool,
    pub(crate) page_ref_blocks: Vec<Range<usize>>,
    pub(crate) page_ref_spans_valid: bool,
    pub(crate) txbx_spans: Vec<Range<usize>>,
    pub(crate) txbx_spans_valid: bool,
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
            sect_pr_collected: false,
            body_block_count: 0,
            body_block_spans_valid: false,
            note_ref_blocks: Vec::new(),
            anchor_blocks: Vec::new(),
            has_anchor_outside_body_block: true,
            field_blocks: Vec::new(),
            field_spans_valid: false,
            comment_range_blocks: Vec::new(),
            comment_spans_valid: false,
            toc_blocks: Vec::new(),
            toc_spans_valid: false,
            page_ref_blocks: Vec::new(),
            page_ref_spans_valid: false,
            txbx_spans: Vec::new(),
            txbx_spans_valid: false,
            max_depth: MAX_WML_XML_DEPTH,
            well_formed: false,
        }
    }
}

/// Construct a `quick_xml::Reader` over `xml`, disabling redundant end-tag name
/// verification when `preflight_wml` has already proved `xml` is well-formed.
#[inline]
pub(crate) fn xml_reader(xml: &str, well_formed: bool) -> Reader<&[u8]> {
    xml_reader_bytes(xml.as_bytes(), well_formed)
}

/// Construct a `quick_xml::Reader` over raw UTF-8 `bytes`.
#[inline]
pub(crate) fn xml_reader_bytes(bytes: &[u8], well_formed: bool) -> Reader<&[u8]> {
    let mut r = Reader::from_reader(bytes);
    if well_formed {
        r.config_mut().check_end_names = false;
    }
    r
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

    fn clear(&mut self) {
        self.stack.clear();
        self.in_instr_count = 0;
    }

    fn saturate_all(&mut self, field_kinds: &mut FieldKindFlags) {
        *field_kinds = FieldKindFlags::ALL;
        self.clear();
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

/// Single-pass preflight for WordprocessingML content parts.
///
/// Enforces [`MAX_WML_XML_DEPTH`] and collects [`ContentWarning`]s, tag presence
/// [`XmlFeatureFlags`], active `bookmarkStart` names, and (when `collect_sect_pr`
/// is set) byte spans of outermost `<w:sectPr>` elements in one `quick-xml` scan.
/// If any XML syntax error is encountered, falls back to the exact original
/// `check_xml_depth` + `markup_warnings` + conservative feature flags so error
/// recovery and warning offsets stay byte-identical.
struct ActiveBodyBlock {
    depth: usize,
    note_ref_index: usize,
    anchor_index: usize,
    start_byte: usize,
    has_note_ref: bool,
    has_anchor: bool,
    has_field: bool,
    has_comment: bool,
    has_toc_signal: bool,
    has_page_ref_signal: bool,
    has_confirmed_visible_content: bool,
    has_maybe_visible_content: bool,
}

fn record_comment_range_event(
    name: &[u8],
    e: &BytesStart<'_>,
    in_skipped_subtree: bool,
    active_body_block: &mut Option<ActiveBodyBlock>,
    open_comment_ids: &mut Vec<String>,
    comment_spans_valid: &mut bool,
) {
    if !*comment_spans_valid || !matches!(name, b"commentRangeStart" | b"commentRangeEnd") {
        return;
    }
    if in_skipped_subtree {
        *comment_spans_valid = false;
        return;
    }
    let Some(block) = active_body_block.as_mut() else {
        *comment_spans_valid = false;
        return;
    };
    block.has_comment = true;
    match name {
        b"commentRangeStart" => {
            if let Some(id) = attr_local_trimmed(e, b"id") {
                open_comment_ids.push(id);
            } else {
                *comment_spans_valid = false;
            }
        }
        b"commentRangeEnd" => {
            if let Some(id) = attr_local_trimmed(e, b"id") {
                if let Some(pos) = open_comment_ids.iter().rposition(|open| open == &id) {
                    open_comment_ids.remove(pos);
                } else {
                    *comment_spans_valid = false;
                }
            } else {
                *comment_spans_valid = false;
            }
        }
        _ => {}
    }
}

/// Fast byte-level verification and skip for standard leaf-only `<w:rPr>...</w:rPr>`
/// subtrees inside `preflight_wml`.
///
/// Only succeeds when every child inside `<w:rPr>` is a self-closing leaf formatting
/// tag from the explicit WordprocessingML allowlist, with valid ASCII tag names and
/// balanced quotes (no `<` inside attribute values), terminated by the exact matching
/// `</prefix:rPr>` closing tag. On any non-leaf tag (`<w:rPrChange>`,
/// `<mc:AlternateContent>`), comment, CDATA, unknown tag, or syntax anomaly, returns
/// `None` so the standard `quick-xml` loop validates the subtree identically.
fn try_fast_scan_leaf_rpr(bytes: &[u8], mut i: usize, open_qname: &[u8]) -> Option<(usize, bool)> {
    let len = bytes.len();
    let mut saw_child = false;
    loop {
        while i < len && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i >= len || bytes[i] != b'<' {
            return None;
        }
        let lt = i;
        i += 1;
        if i >= len {
            return None;
        }
        if bytes[i] == b'/' {
            i += 1;
            let end_name = i.checked_add(open_qname.len())?;
            if bytes.get(i..end_name) != Some(open_qname) {
                return None;
            }
            i = end_name;
            while i < len && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
                i += 1;
            }
            if bytes.get(i) != Some(&b'>') {
                return None;
            }
            return Some((lt, saw_child));
        }
        let name_start = i;
        let first = *bytes.get(i)?;
        if !first.is_ascii_alphabetic() && first != b'_' {
            return None;
        }
        i += 1;
        let mut local_start = name_start;
        while i < len {
            let b = bytes[i];
            if b == b':' {
                local_start = i + 1;
                i += 1;
            } else if b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.') {
                i += 1;
            } else {
                break;
            }
        }
        if local_start >= i || !is_safe_leaf_rpr_child(&bytes[local_start..i]) {
            return None;
        }
        if !matches!(bytes.get(i), Some(b' ' | b'\t' | b'\r' | b'\n' | b'/')) {
            return None;
        }
        // Scan attributes through the mandatory `/>` self-closing terminator.
        let mut quote: u8 = 0;
        let mut found_self_close = false;
        while i < len {
            let b = bytes[i];
            if quote != 0 {
                if b == quote {
                    quote = 0;
                } else if b == b'<' {
                    return None;
                }
                i += 1;
            } else {
                match b {
                    b'"' | b'\'' => {
                        quote = b;
                        i += 1;
                    }
                    b'<' => return None,
                    b'/' => {
                        if bytes.get(i + 1) == Some(&b'>') {
                            i += 2;
                            found_self_close = true;
                            break;
                        }
                        return None;
                    }
                    b'>' => return None,
                    _ => i += 1,
                }
            }
        }
        if !found_self_close {
            return None;
        }
        saw_child = true;
    }
}

#[inline]
fn is_safe_leaf_rpr_child(local_name: &[u8]) -> bool {
    matches!(
        local_name,
        b"rStyle"
            | b"rFonts"
            | b"rtl"
            | b"cs"
            | b"noProof"
            | b"lang"
            | b"webHidden"
            | b"sz"
            | b"szCs"
            | b"b"
            | b"bCs"
            | b"i"
            | b"iCs"
            | b"u"
            | b"color"
            | b"shd"
            | b"spacing"
            | b"kern"
            | b"w"
            | b"position"
            | b"highlight"
            | b"vertAlign"
            | b"caps"
            | b"smallCaps"
            | b"vanish"
            | b"specVanish"
            | b"strike"
            | b"dstrike"
            | b"snapToGrid"
            | b"eastAsianLayout"
            | b"em"
            | b"oMath"
            | b"bdr"
            | b"effect"
            | b"fitText"
            | b"imprint"
            | b"outline"
            | b"shadow"
            | b"emboss"
            | b"ligatures"
            | b"numForm"
            | b"numSpacing"
            | b"stylisticSets"
            | b"cntxtAlts"
    )
}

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
    let mut note_ref_blocks = Vec::new();
    let mut anchor_blocks = Vec::new();
    let mut field_blocks: Vec<Range<usize>> = Vec::new();
    let mut comment_range_blocks: Vec<Range<usize>> = Vec::new();
    let mut toc_blocks: Vec<Range<usize>> = Vec::new();
    let mut page_ref_blocks: Vec<Range<usize>> = Vec::new();
    let mut txbx_spans = Vec::new();

    // Exact tracking matching `fields::bookmark_names` without calling `skip_subtree`
    // (because depth/well-formedness checks must still visit skipped subtrees).
    let mut bm_skip_depth: Option<usize> = None;
    let mut bm_skip_is_del = false;
    let mut bm_alt_stack: Vec<PreflightBookmarkAlt> = Vec::new();
    // Independent nesting depth of `<mc:AlternateContent>` (including inside `<w:del>`/`<w:moveFrom>`)
    // so `<w:sectPr>` inside any `AlternateContent` falls back to `scan_page_setup`.
    let mut alt_content_depth = 0usize;

    // Track whether we are inside `<w:pPr>` (for `CapturedSectPr::in_ppr`).
    let mut ppr_depth = 0usize;
    // Exact tracking matching `body::scan_hf_ref_sections` revision-skip subtrees.
    let mut hf_rev_skip_depth: Option<usize> = None;
    // Outermost active `<w:sectPr>`: (depth_of_sectPr_element, start_byte_offset, in_hf_rev_skip, in_ppr).
    let mut active_sect_pr: Option<(usize, usize, bool, bool)> = None;

    // Top-level `<w:body>` block span tracking (used when `collect_sect_pr` is set to
    // jump straight to the blocks containing note references, floating shapes, fields, or comments).
    let mut body_count = 0usize;
    let mut in_body = false;
    let mut body_depth = 0usize;
    let mut body_block_candidate_depths: Vec<usize> = Vec::new();
    let mut note_ref_block_count = 0usize;
    let mut anchor_block_count = 0usize;
    let mut body_block_spans_valid = collect_sect_pr;
    let mut has_anchor_outside_body_block = false;
    let mut active_body_block: Option<ActiveBodyBlock> = None;
    let mut field_spans_valid = collect_sect_pr;
    let mut field_span_open_depth = 0usize;
    let mut active_field_span_start: Option<usize> = None;
    let mut comment_spans_valid = collect_sect_pr;
    let mut open_comment_ids: Vec<String> = Vec::new();
    let mut active_comment_span_start: Option<usize> = None;
    let mut toc_spans_valid = collect_sect_pr;
    let mut page_ref_spans_valid = collect_sect_pr;
    let mut need_next_visible_block_for_page_ref = true;
    let mut visible_t_depth: Option<usize> = None;
    // Outermost drawing/pict/object/AlternateContent/txbxContent span for text-box fast path.
    // (element_depth, start_byte, has_txbx_content)
    let mut active_txbx_root: Option<(usize, usize, bool)> = None;
    let mut txbx_spans_valid = collect_sect_pr;

    // Conservative complex-field instruction classification.
    let mut fld_tracker = PreflightFieldTracker::default();
    let mut instr_text_depth: Option<usize> = None;
    // Independent tracker for self-contained deleted fields inside `<w:del>`/`<w:moveFrom>`
    // (outside `<mc:AlternateContent>`), so e.g. deleted HYPERLINK fields do not force
    // `FieldKindFlags::ALL`. Any field crossing a `<w:del>` boundary saturates `ALL`.
    let mut del_fld_tracker = PreflightFieldTracker::default();
    let mut del_instr_text_depth: Option<usize> = None;

    loop {
        let event_start = xml.len().saturating_sub(reader.get_ref().len());
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if depth >= MAX_WML_XML_DEPTH {
                    return Err(xml_depth_reason());
                }
                let qname = e.name();
                let qname_bytes = qname.as_ref();
                let name = local(qname_bytes);
                root_seen = true;
                let parent_depth = depth;
                depth += 1;
                if depth > max_depth {
                    max_depth = depth;
                }

                // Fast path for standard leaf-only `<w:rPr>...</w:rPr>` blocks
                // (33–43% of large documents' XML volume): verifies leaf children,
                // balanced quotes, depth cap, and exact matching closing tag, then
                // jumps to `</prefix:rPr>` and lets `quick-xml` consume it in place
                // (zero `Reader` re-allocation, full native end-tag validation).
                if name == b"rPr"
                    && depth < MAX_WML_XML_DEPTH
                    && active_sect_pr.is_none()
                    && instr_text_depth.is_none()
                    && del_instr_text_depth.is_none()
                {
                    let rest = *reader.get_ref();
                    if let Some((close_start, saw_child)) =
                        try_fast_scan_leaf_rpr(rest, 0, qname_bytes)
                    {
                        if saw_child && depth + 1 > max_depth {
                            max_depth = depth + 1;
                        }
                        *reader.get_mut() = &rest[close_start..];
                        match reader.read_event() {
                            Ok(Event::End(_)) => {
                                depth -= 1;
                                continue;
                            }
                            _ => return preflight_fallback(part, xml),
                        }
                    }
                }

                // Fast-path single dispatch over all tags of interest. High-frequency
                // structural/formatting tags (`r`, `t`, `tc`, `tcPr`, `tcBorders`,
                // `tr`, `sz`, `rFonts`, `ind`, `jc`, ...) hit `_ => {}` immediately.
                match name {
                    b"AlternateContent" => {
                        alt_content_depth += 1;
                        if !del_fld_tracker.is_empty() {
                            del_fld_tracker.saturate_all(&mut features.field_kinds);
                        }
                        if bm_skip_depth.is_none() {
                            bm_alt_stack.push(PreflightBookmarkAlt {
                                branch_depth: depth,
                                took_branch: false,
                            });
                        }
                        if collect_sect_pr {
                            if active_txbx_root.is_none() {
                                if xml.as_bytes().get(event_start) == Some(&b'<') {
                                    active_txbx_root = Some((depth, event_start, false));
                                } else {
                                    txbx_spans_valid = false;
                                }
                            }
                            if in_body
                                && active_body_block.is_none()
                                && body_block_candidate_depths.last() == Some(&body_depth)
                            {
                                body_block_spans_valid = false;
                            }
                        }
                    }
                    b"Choice" | b"Fallback" => {
                        if bm_skip_depth.is_none() {
                            let skip_alt = bm_alt_stack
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
                            if skip_alt {
                                bm_skip_depth = Some(depth);
                                bm_skip_is_del = false;
                                if instr_text_depth.is_some() && !fld_tracker.is_empty() {
                                    fld_tracker.saturate_all(&mut features.field_kinds);
                                }
                            }
                        }
                        if collect_sect_pr
                            && in_body
                            && active_body_block.is_none()
                            && body_block_candidate_depths.last() == Some(&body_depth)
                        {
                            body_block_spans_valid = false;
                        }
                    }
                    b"pPr" => {
                        ppr_depth += 1;
                    }
                    b"pStyle" | b"outlineLvl" if collect_sect_pr && bm_skip_depth.is_none() => {
                        if let Some(block) = active_body_block.as_mut() {
                            block.has_toc_signal = true;
                        } else {
                            toc_spans_valid = false;
                        }
                    }
                    b"t" if collect_sect_pr
                        && page_ref_spans_valid
                        && need_next_visible_block_for_page_ref
                        && bm_skip_depth.is_none()
                        && ppr_depth == 0
                        && active_body_block.is_some()
                        && visible_t_depth.is_none() =>
                    {
                        visible_t_depth = Some(depth);
                    }
                    b"del" | b"moveFrom" => {
                        features.has_revision = true;
                        if bm_skip_depth.is_none() {
                            bm_skip_depth = Some(depth);
                            bm_skip_is_del = true;
                            if instr_text_depth.is_some() && !fld_tracker.is_empty() {
                                fld_tracker.saturate_all(&mut features.field_kinds);
                            }
                        }
                        if hf_rev_skip_depth.is_none() {
                            hf_rev_skip_depth = Some(depth);
                        }
                        if collect_sect_pr
                            && in_body
                            && active_body_block.is_none()
                            && body_block_candidate_depths.last() == Some(&body_depth)
                        {
                            body_block_spans_valid = false;
                        }
                    }
                    b"pPrChange" | b"rPrChange" | b"tblPrChange" | b"trPrChange"
                    | b"tcPrChange" | b"sectPrChange"
                        if hf_rev_skip_depth.is_none() =>
                    {
                        hf_rev_skip_depth = Some(depth);
                    }
                    b"bookmarkStart" => {
                        features.has_bookmark = true;
                        if bm_skip_depth.is_none() {
                            if let Some(bm) = attr_local_trimmed(&e, b"name") {
                                bookmark_names.insert(bm);
                            }
                            if collect_sect_pr {
                                if let Some(block) = active_body_block.as_mut() {
                                    block.has_toc_signal = true;
                                    block.has_page_ref_signal = true;
                                } else {
                                    toc_spans_valid = false;
                                    page_ref_spans_valid = false;
                                }
                            }
                        }
                    }
                    b"bookmarkEnd" => {
                        features.has_bookmark = true;
                        if collect_sect_pr && bm_skip_depth.is_none() {
                            if let Some(block) = active_body_block.as_mut() {
                                block.has_toc_signal = true;
                            } else {
                                toc_spans_valid = false;
                            }
                        }
                    }
                    b"sectPr" => {
                        features.has_sect_pr = true;
                        if collect_sect_pr {
                            if let Some(block) = active_body_block.as_mut() {
                                block.has_page_ref_signal = true;
                            }
                            if active_sect_pr.is_none() {
                                if alt_content_depth > 0 {
                                    features.has_pg_setup_outside_sect_pr = true;
                                }
                                if xml.as_bytes().get(event_start) == Some(&b'<') {
                                    active_sect_pr = Some((
                                        depth,
                                        event_start,
                                        hf_rev_skip_depth.is_some(),
                                        ppr_depth > 0,
                                    ));
                                } else {
                                    return preflight_fallback(part, xml);
                                }
                            }
                        }
                    }
                    b"pageBreakBefore" | b"lastRenderedPageBreak" => {
                        features.has_page_break = true;
                        if collect_sect_pr && bm_skip_depth.is_none() {
                            if let Some(block) = active_body_block.as_mut() {
                                block.has_page_ref_signal = true;
                            } else {
                                page_ref_spans_valid = false;
                            }
                        }
                    }
                    b"br" => {
                        if is_page_break_type(&e) {
                            features.has_page_break = true;
                            if collect_sect_pr && bm_skip_depth.is_none() {
                                if let Some(block) = active_body_block.as_mut() {
                                    block.has_page_ref_signal = true;
                                } else {
                                    page_ref_spans_valid = false;
                                }
                            }
                        } else if collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none()
                            && ppr_depth == 0
                        {
                            if let Some(block) = active_body_block.as_mut() {
                                if alt_content_depth == 0 {
                                    block.has_confirmed_visible_content = true;
                                } else {
                                    block.has_maybe_visible_content = true;
                                }
                            }
                        }
                    }
                    b"tab"
                        if collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none() =>
                    {
                        if let Some(block) = active_body_block.as_mut() {
                            if alt_content_depth == 0 && hf_rev_skip_depth.is_none() {
                                block.has_confirmed_visible_content = true;
                            } else {
                                block.has_maybe_visible_content = true;
                            }
                        }
                    }
                    b"cr" | b"noBreakHyphen" | b"softHyphen"
                        if collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none()
                            && ppr_depth == 0 =>
                    {
                        if let Some(block) = active_body_block.as_mut() {
                            if alt_content_depth == 0 && hf_rev_skip_depth.is_none() {
                                block.has_confirmed_visible_content = true;
                            } else {
                                block.has_maybe_visible_content = true;
                            }
                        }
                    }
                    b"sym"
                        if collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none()
                            && ppr_depth == 0 =>
                    {
                        if let Some(block) = active_body_block.as_mut() {
                            block.has_maybe_visible_content = true;
                        }
                    }
                    b"pgSz" | b"pgMar" if collect_sect_pr && active_sect_pr.is_none() => {
                        features.has_pg_setup_outside_sect_pr = true;
                    }
                    b"drawing" | b"pict" | b"object" if collect_sect_pr => {
                        if page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none()
                            && ppr_depth == 0
                        {
                            if let Some(block) = active_body_block.as_mut() {
                                if alt_content_depth == 0 {
                                    block.has_confirmed_visible_content = true;
                                } else {
                                    block.has_maybe_visible_content = true;
                                }
                            }
                        }
                        if active_txbx_root.is_none() {
                            if xml.as_bytes().get(event_start) == Some(&b'<') {
                                active_txbx_root = Some((depth, event_start, false));
                            } else {
                                txbx_spans_valid = false;
                            }
                        }
                    }
                    b"txbxContent" => {
                        features.has_txbx_content = true;
                        if collect_sect_pr {
                            if let Some((_, _, has_txbx)) = active_txbx_root.as_mut() {
                                *has_txbx = true;
                            } else if xml.as_bytes().get(event_start) == Some(&b'<') {
                                active_txbx_root = Some((depth, event_start, true));
                            } else {
                                txbx_spans_valid = false;
                            }
                        }
                    }
                    b"body" if collect_sect_pr => {
                        body_count += 1;
                        if body_count > 1 {
                            body_block_spans_valid = false;
                        }
                        in_body = true;
                        body_depth = 0;
                        body_block_candidate_depths.clear();
                        body_block_candidate_depths.push(0);
                        active_body_block = None;
                        note_ref_block_count = 0;
                        anchor_block_count = 0;
                        // Skip the trailing `body_depth += 1` below since `body` itself is depth 0.
                        continue;
                    }
                    b"p" if collect_sect_pr
                        && in_body
                        && active_body_block.is_none()
                        && body_block_candidate_depths.last() == Some(&body_depth) =>
                    {
                        if xml.as_bytes().get(event_start) == Some(&b'<') {
                            active_body_block = Some(ActiveBodyBlock {
                                depth,
                                note_ref_index: note_ref_block_count,
                                anchor_index: anchor_block_count,
                                start_byte: event_start,
                                has_note_ref: false,
                                has_anchor: false,
                                has_field: false,
                                has_comment: false,
                                has_toc_signal: false,
                                has_page_ref_signal: field_span_open_depth > 0,
                                has_confirmed_visible_content: false,
                                has_maybe_visible_content: false,
                            });
                            note_ref_block_count = note_ref_block_count.saturating_add(1);
                            anchor_block_count = anchor_block_count.saturating_add(1);
                        } else {
                            body_block_spans_valid = false;
                        }
                    }
                    b"tbl" => {
                        features.has_tbl = true;
                        if collect_sect_pr
                            && in_body
                            && active_body_block.is_none()
                            && body_block_candidate_depths.last() == Some(&body_depth)
                        {
                            if xml.as_bytes().get(event_start) == Some(&b'<') {
                                active_body_block = Some(ActiveBodyBlock {
                                    depth,
                                    note_ref_index: note_ref_block_count,
                                    anchor_index: anchor_block_count,
                                    start_byte: event_start,
                                    has_note_ref: false,
                                    has_anchor: false,
                                    has_field: false,
                                    has_comment: false,
                                    has_toc_signal: false,
                                    has_page_ref_signal: field_span_open_depth > 0,
                                    has_confirmed_visible_content: false,
                                    has_maybe_visible_content: false,
                                });
                                note_ref_block_count = note_ref_block_count.saturating_add(1);
                                anchor_block_count = anchor_block_count.saturating_add(1);
                            } else {
                                body_block_spans_valid = false;
                            }
                        }
                    }
                    b"sdt" | b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo" => {
                        if matches!(name, b"ins" | b"moveTo") {
                            features.has_revision = true;
                        }
                        if collect_sect_pr
                            && in_body
                            && active_body_block.is_none()
                            && body_block_candidate_depths.last() == Some(&body_depth)
                        {
                            body_block_candidate_depths.push(body_depth + 1);
                        }
                    }
                    b"footnoteReference" => {
                        features.has_footnote_ref = true;
                        if bm_skip_depth.is_none() && is_non_separator_note_ref(&e) {
                            features.has_non_separator_footnote_ref = true;
                        }
                        if let Some(block) = active_body_block.as_mut() {
                            block.has_note_ref = true;
                            if need_next_visible_block_for_page_ref
                                && bm_skip_depth.is_none()
                                && ppr_depth == 0
                            {
                                if alt_content_depth == 0 {
                                    block.has_confirmed_visible_content = true;
                                } else {
                                    block.has_maybe_visible_content = true;
                                }
                            }
                        }
                    }
                    b"endnoteReference" => {
                        features.has_endnote_ref = true;
                        if bm_skip_depth.is_none() && is_non_separator_note_ref(&e) {
                            features.has_non_separator_endnote_ref = true;
                        }
                        if let Some(block) = active_body_block.as_mut() {
                            block.has_note_ref = true;
                            if need_next_visible_block_for_page_ref
                                && bm_skip_depth.is_none()
                                && ppr_depth == 0
                            {
                                if alt_content_depth == 0 {
                                    block.has_confirmed_visible_content = true;
                                } else {
                                    block.has_maybe_visible_content = true;
                                }
                            }
                        }
                    }
                    b"anchor" => {
                        features.has_wp_anchor = true;
                        if collect_sect_pr {
                            if let Some(block) = active_body_block.as_mut() {
                                block.has_anchor = true;
                            } else {
                                has_anchor_outside_body_block = true;
                            }
                        }
                    }
                    b"fldChar" => {
                        if bm_skip_depth.is_none() {
                            fld_tracker.on_fld_char(&e, &mut features, false);
                            if collect_sect_pr {
                                if ppr_depth > 0 {
                                    field_spans_valid = false;
                                } else if let Some(block) = active_body_block.as_mut() {
                                    block.has_field = true;
                                    block.has_page_ref_signal = true;
                                } else {
                                    field_spans_valid = false;
                                }
                                if field_spans_valid {
                                    match field_char_type(&e).as_deref() {
                                        Some("begin") => field_span_open_depth += 1,
                                        Some("end") => {
                                            if field_span_open_depth == 0 {
                                                field_spans_valid = false;
                                            } else {
                                                field_span_open_depth -= 1;
                                            }
                                        }
                                        Some("separate") => {}
                                        _ => field_spans_valid = false,
                                    }
                                }
                            }
                        } else if bm_skip_is_del && alt_content_depth == 0 && fld_tracker.is_empty()
                        {
                            del_fld_tracker.on_fld_char(&e, &mut features, false);
                        } else {
                            fld_tracker.on_fld_char(&e, &mut features, true);
                        }
                    }
                    b"fldSimple" => {
                        if bm_skip_depth.is_none() {
                            fld_tracker.on_fld_simple(&e, &mut features, false);
                            if collect_sect_pr {
                                if ppr_depth > 0 {
                                    field_spans_valid = false;
                                } else if let Some(block) = active_body_block.as_mut() {
                                    block.has_field = true;
                                    block.has_page_ref_signal = true;
                                } else {
                                    field_spans_valid = false;
                                }
                            }
                        } else if bm_skip_is_del && alt_content_depth == 0 && fld_tracker.is_empty()
                        {
                            del_fld_tracker.on_fld_simple(&e, &mut features, false);
                        } else {
                            fld_tracker.on_fld_simple(&e, &mut features, true);
                        }
                    }
                    b"instrText" => {
                        if bm_skip_depth.is_none() {
                            if instr_text_depth.is_none() && !fld_tracker.is_empty() {
                                instr_text_depth = Some(depth);
                            }
                        } else if bm_skip_is_del && alt_content_depth == 0 && fld_tracker.is_empty()
                        {
                            if del_instr_text_depth.is_none() && !del_fld_tracker.is_empty() {
                                del_instr_text_depth = Some(depth);
                            }
                        } else if !fld_tracker.is_empty() || !del_fld_tracker.is_empty() {
                            fld_tracker.saturate_all(&mut features.field_kinds);
                            del_fld_tracker.clear();
                        }
                    }
                    b"commentRangeStart" | b"commentRangeEnd" | b"commentReference" => {
                        features.has_comment_range = true;
                        if name == b"commentReference"
                            && collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none()
                            && ppr_depth == 0
                        {
                            if let Some(block) = active_body_block.as_mut() {
                                if alt_content_depth == 0 {
                                    block.has_confirmed_visible_content = true;
                                } else {
                                    block.has_maybe_visible_content = true;
                                }
                            }
                        }
                        if collect_sect_pr {
                            record_comment_range_event(
                                name,
                                &e,
                                bm_skip_depth.is_some(),
                                &mut active_body_block,
                                &mut open_comment_ids,
                                &mut comment_spans_valid,
                            );
                        }
                    }
                    b"altChunk" => {
                        features.has_alt_chunk = true;
                    }
                    b"chart" => {
                        features.has_chart = true;
                    }
                    _ => {}
                }

                if in_body {
                    body_depth += 1;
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

                match name {
                    b"Choice" | b"Fallback" if bm_skip_depth.is_none() => {
                        let _ = bm_alt_stack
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
                    }
                    b"pStyle" | b"outlineLvl" if collect_sect_pr && bm_skip_depth.is_none() => {
                        if let Some(block) = active_body_block.as_mut() {
                            block.has_toc_signal = true;
                        } else {
                            toc_spans_valid = false;
                        }
                    }
                    b"bookmarkStart" => {
                        features.has_bookmark = true;
                        if bm_skip_depth.is_none() {
                            if let Some(bm) = attr_local_trimmed(&e, b"name") {
                                bookmark_names.insert(bm);
                            }
                            if collect_sect_pr {
                                if let Some(block) = active_body_block.as_mut() {
                                    block.has_toc_signal = true;
                                    block.has_page_ref_signal = true;
                                } else {
                                    let end_byte = xml.len().saturating_sub(reader.get_ref().len());
                                    if event_start < end_byte
                                        && end_byte <= xml.len()
                                        && xml.is_char_boundary(event_start)
                                        && xml.is_char_boundary(end_byte)
                                    {
                                        if toc_spans_valid {
                                            toc_blocks.push(event_start..end_byte);
                                        }
                                        if page_ref_spans_valid {
                                            page_ref_blocks.push(event_start..end_byte);
                                        }
                                    } else {
                                        toc_spans_valid = false;
                                        page_ref_spans_valid = false;
                                    }
                                }
                            }
                        }
                    }
                    b"bookmarkEnd" => {
                        features.has_bookmark = true;
                        if collect_sect_pr && bm_skip_depth.is_none() {
                            if let Some(block) = active_body_block.as_mut() {
                                block.has_toc_signal = true;
                            } else {
                                let end_byte = xml.len().saturating_sub(reader.get_ref().len());
                                if event_start < end_byte
                                    && end_byte <= xml.len()
                                    && xml.is_char_boundary(event_start)
                                    && xml.is_char_boundary(end_byte)
                                {
                                    if toc_spans_valid {
                                        toc_blocks.push(event_start..end_byte);
                                    }
                                } else {
                                    toc_spans_valid = false;
                                }
                            }
                        }
                    }
                    b"sectPr" => {
                        features.has_sect_pr = true;
                        if collect_sect_pr {
                            if let Some(block) = active_body_block.as_mut() {
                                block.has_page_ref_signal = true;
                            }
                            if active_sect_pr.is_none() {
                                if alt_content_depth > 0 {
                                    features.has_pg_setup_outside_sect_pr = true;
                                }
                                sect_prs.push(CapturedSectPr {
                                    range: None,
                                    in_hf_revision_skip: hf_rev_skip_depth.is_some(),
                                    in_ppr: ppr_depth > 0,
                                });
                            }
                        }
                    }
                    b"pageBreakBefore" | b"lastRenderedPageBreak" => {
                        features.has_page_break = true;
                        if collect_sect_pr && bm_skip_depth.is_none() {
                            if let Some(block) = active_body_block.as_mut() {
                                block.has_page_ref_signal = true;
                            } else {
                                page_ref_spans_valid = false;
                            }
                        }
                    }
                    b"br" => {
                        if is_page_break_type(&e) {
                            features.has_page_break = true;
                            if collect_sect_pr && bm_skip_depth.is_none() {
                                if let Some(block) = active_body_block.as_mut() {
                                    block.has_page_ref_signal = true;
                                } else {
                                    page_ref_spans_valid = false;
                                }
                            }
                        } else if collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none()
                            && ppr_depth == 0
                        {
                            if let Some(block) = active_body_block.as_mut() {
                                if alt_content_depth == 0 {
                                    block.has_confirmed_visible_content = true;
                                } else {
                                    block.has_maybe_visible_content = true;
                                }
                            }
                        }
                    }
                    b"tab"
                        if collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none() =>
                    {
                        if let Some(block) = active_body_block.as_mut() {
                            if alt_content_depth == 0 && hf_rev_skip_depth.is_none() {
                                block.has_confirmed_visible_content = true;
                            } else {
                                block.has_maybe_visible_content = true;
                            }
                        }
                    }
                    b"cr" | b"noBreakHyphen" | b"softHyphen" | b"drawing" | b"pict" | b"object"
                        if collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none()
                            && ppr_depth == 0 =>
                    {
                        if let Some(block) = active_body_block.as_mut() {
                            if alt_content_depth == 0 && hf_rev_skip_depth.is_none() {
                                block.has_confirmed_visible_content = true;
                            } else {
                                block.has_maybe_visible_content = true;
                            }
                        }
                    }
                    b"sym"
                        if collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none()
                            && ppr_depth == 0 =>
                    {
                        if let Some(block) = active_body_block.as_mut() {
                            block.has_maybe_visible_content = true;
                        }
                    }
                    b"pgSz" | b"pgMar" if collect_sect_pr && active_sect_pr.is_none() => {
                        features.has_pg_setup_outside_sect_pr = true;
                    }
                    b"p" if collect_sect_pr
                        && in_body
                        && active_body_block.is_none()
                        && body_block_candidate_depths.last() == Some(&body_depth) =>
                    {
                        anchor_block_count = anchor_block_count.saturating_add(1);
                    }
                    b"tbl" => {
                        features.has_tbl = true;
                        if collect_sect_pr
                            && in_body
                            && active_body_block.is_none()
                            && body_block_candidate_depths.last() == Some(&body_depth)
                        {
                            anchor_block_count = anchor_block_count.saturating_add(1);
                        }
                    }
                    b"footnoteReference" => {
                        features.has_footnote_ref = true;
                        if bm_skip_depth.is_none() && is_non_separator_note_ref(&e) {
                            features.has_non_separator_footnote_ref = true;
                        }
                        if let Some(block) = active_body_block.as_mut() {
                            block.has_note_ref = true;
                            if need_next_visible_block_for_page_ref
                                && bm_skip_depth.is_none()
                                && ppr_depth == 0
                            {
                                if alt_content_depth == 0 {
                                    block.has_confirmed_visible_content = true;
                                } else {
                                    block.has_maybe_visible_content = true;
                                }
                            }
                        }
                    }
                    b"endnoteReference" => {
                        features.has_endnote_ref = true;
                        if bm_skip_depth.is_none() && is_non_separator_note_ref(&e) {
                            features.has_non_separator_endnote_ref = true;
                        }
                        if let Some(block) = active_body_block.as_mut() {
                            block.has_note_ref = true;
                            if need_next_visible_block_for_page_ref
                                && bm_skip_depth.is_none()
                                && ppr_depth == 0
                            {
                                if alt_content_depth == 0 {
                                    block.has_confirmed_visible_content = true;
                                } else {
                                    block.has_maybe_visible_content = true;
                                }
                            }
                        }
                    }
                    b"anchor" => {
                        features.has_wp_anchor = true;
                        if collect_sect_pr {
                            if let Some(block) = active_body_block.as_mut() {
                                block.has_anchor = true;
                            } else {
                                has_anchor_outside_body_block = true;
                            }
                        }
                    }
                    b"fldChar" => {
                        if bm_skip_depth.is_none() {
                            fld_tracker.on_fld_char(&e, &mut features, false);
                            if collect_sect_pr {
                                if ppr_depth > 0 {
                                    field_spans_valid = false;
                                } else if let Some(block) = active_body_block.as_mut() {
                                    block.has_field = true;
                                    block.has_page_ref_signal = true;
                                } else {
                                    field_spans_valid = false;
                                }
                                if field_spans_valid {
                                    match field_char_type(&e).as_deref() {
                                        Some("begin") => field_span_open_depth += 1,
                                        Some("end") => {
                                            if field_span_open_depth == 0 {
                                                field_spans_valid = false;
                                            } else {
                                                field_span_open_depth -= 1;
                                            }
                                        }
                                        Some("separate") => {}
                                        _ => field_spans_valid = false,
                                    }
                                }
                            }
                        } else if bm_skip_is_del && alt_content_depth == 0 && fld_tracker.is_empty()
                        {
                            del_fld_tracker.on_fld_char(&e, &mut features, false);
                        } else {
                            fld_tracker.on_fld_char(&e, &mut features, true);
                        }
                    }
                    b"fldSimple" => {
                        if bm_skip_depth.is_none() {
                            fld_tracker.on_fld_simple(&e, &mut features, false);
                            if collect_sect_pr {
                                if ppr_depth > 0 {
                                    field_spans_valid = false;
                                } else if let Some(block) = active_body_block.as_mut() {
                                    block.has_field = true;
                                    block.has_page_ref_signal = true;
                                } else {
                                    field_spans_valid = false;
                                }
                            }
                        } else if bm_skip_is_del && alt_content_depth == 0 && fld_tracker.is_empty()
                        {
                            del_fld_tracker.on_fld_simple(&e, &mut features, false);
                        } else {
                            fld_tracker.on_fld_simple(&e, &mut features, true);
                        }
                    }
                    b"ins" | b"del" | b"moveFrom" | b"moveTo" => {
                        features.has_revision = true;
                    }
                    b"commentRangeStart" | b"commentRangeEnd" | b"commentReference" => {
                        features.has_comment_range = true;
                        if name == b"commentReference"
                            && collect_sect_pr
                            && page_ref_spans_valid
                            && need_next_visible_block_for_page_ref
                            && bm_skip_depth.is_none()
                            && ppr_depth == 0
                        {
                            if let Some(block) = active_body_block.as_mut() {
                                if alt_content_depth == 0 {
                                    block.has_confirmed_visible_content = true;
                                } else {
                                    block.has_maybe_visible_content = true;
                                }
                            }
                        }
                        if collect_sect_pr {
                            record_comment_range_event(
                                name,
                                &e,
                                bm_skip_depth.is_some(),
                                &mut active_body_block,
                                &mut open_comment_ids,
                                &mut comment_spans_valid,
                            );
                        }
                    }
                    b"txbxContent" => {
                        features.has_txbx_content = true;
                    }
                    b"altChunk" => {
                        features.has_alt_chunk = true;
                    }
                    b"chart" => {
                        features.has_chart = true;
                    }
                    _ => {}
                }
            }
            Ok(Event::Text(t)) => {
                if visible_t_depth.is_some() && !t.is_empty() {
                    if let Some(block) = active_body_block.as_mut() {
                        if alt_content_depth == 0 {
                            block.has_confirmed_visible_content = true;
                        } else {
                            block.has_maybe_visible_content = true;
                        }
                    }
                }
                if instr_text_depth.is_some() && bm_skip_depth.is_none() {
                    match t.decode() {
                        Ok(s) => fld_tracker.push_instr_str(&s),
                        Err(_) => fld_tracker
                            .push_instr_str(&String::from_utf8_lossy(t.into_inner().as_ref())),
                    }
                } else if del_instr_text_depth.is_some() {
                    match t.decode() {
                        Ok(s) => del_fld_tracker.push_instr_str(&s),
                        Err(_) => del_fld_tracker
                            .push_instr_str(&String::from_utf8_lossy(t.into_inner().as_ref())),
                    }
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                if visible_t_depth.is_some() {
                    if let Some(block) = active_body_block.as_mut() {
                        if alt_content_depth == 0 {
                            block.has_confirmed_visible_content = true;
                        } else {
                            block.has_maybe_visible_content = true;
                        }
                    }
                }
                if instr_text_depth.is_some() && bm_skip_depth.is_none() {
                    if let Some(val) = resolve_reference(&reference) {
                        fld_tracker.push_instr_str(&val);
                    } else {
                        fld_tracker.mark_instr_truncated();
                    }
                } else if del_instr_text_depth.is_some() {
                    if let Some(val) = resolve_reference(&reference) {
                        del_fld_tracker.push_instr_str(&val);
                    } else {
                        del_fld_tracker.mark_instr_truncated();
                    }
                }
            }
            Ok(Event::CData(t)) => {
                if visible_t_depth.is_some() && !t.is_empty() {
                    if let Some(block) = active_body_block.as_mut() {
                        if alt_content_depth == 0 {
                            block.has_confirmed_visible_content = true;
                        } else {
                            block.has_maybe_visible_content = true;
                        }
                    }
                }
                if instr_text_depth.is_some() && bm_skip_depth.is_none() {
                    fld_tracker.push_instr_str(&String::from_utf8_lossy(t.into_inner().as_ref()));
                } else if del_instr_text_depth.is_some() {
                    del_fld_tracker
                        .push_instr_str(&String::from_utf8_lossy(t.into_inner().as_ref()));
                }
            }
            Ok(Event::End(e)) => {
                let closing_depth = depth;
                if visible_t_depth == Some(closing_depth) {
                    visible_t_depth = None;
                }
                if instr_text_depth == Some(closing_depth) {
                    instr_text_depth = None;
                }
                if del_instr_text_depth == Some(closing_depth) {
                    del_instr_text_depth = None;
                }
                if let Some((sect_depth, start_byte, in_hf_rev_skip, in_ppr)) = active_sect_pr {
                    if closing_depth == sect_depth {
                        let end_byte = xml.len().saturating_sub(reader.get_ref().len());
                        if start_byte < end_byte
                            && end_byte <= xml.len()
                            && xml.is_char_boundary(start_byte)
                            && xml.is_char_boundary(end_byte)
                        {
                            sect_prs.push(CapturedSectPr {
                                range: Some(start_byte..end_byte),
                                in_hf_revision_skip: in_hf_rev_skip,
                                in_ppr,
                            });
                            active_sect_pr = None;
                        } else {
                            return preflight_fallback(part, xml);
                        }
                    }
                }
                if collect_sect_pr {
                    if let Some((root_depth, start_byte, has_txbx)) = active_txbx_root {
                        if closing_depth == root_depth {
                            if has_txbx {
                                let end_byte = xml.len().saturating_sub(reader.get_ref().len());
                                if start_byte < end_byte
                                    && end_byte <= xml.len()
                                    && xml.is_char_boundary(start_byte)
                                    && xml.is_char_boundary(end_byte)
                                {
                                    txbx_spans.push(start_byte..end_byte);
                                } else {
                                    txbx_spans_valid = false;
                                }
                            }
                            active_txbx_root = None;
                        }
                    }
                    if in_body && body_depth == 0 {
                        if local(e.name().as_ref()) == b"body" {
                            in_body = false;
                            active_body_block = None;
                            body_block_candidate_depths.clear();
                            if active_field_span_start.is_some() || field_span_open_depth > 0 {
                                field_spans_valid = false;
                            }
                            if active_comment_span_start.is_some() || !open_comment_ids.is_empty() {
                                comment_spans_valid = false;
                            }
                        }
                    } else if in_body {
                        if let Some(block) = active_body_block.as_ref() {
                            if closing_depth == block.depth {
                                let need_page_ref_block = page_ref_spans_valid
                                    && (block.has_page_ref_signal
                                        || field_span_open_depth > 0
                                        || (need_next_visible_block_for_page_ref
                                            && (block.has_confirmed_visible_content
                                                || block.has_maybe_visible_content)));
                                let need_end = block.has_note_ref
                                    || block.has_anchor
                                    || (field_spans_valid
                                        && (block.has_field || active_field_span_start.is_some()))
                                    || (comment_spans_valid
                                        && (block.has_comment
                                            || active_comment_span_start.is_some()))
                                    || (toc_spans_valid && block.has_toc_signal)
                                    || need_page_ref_block;
                                if need_end {
                                    let end_byte = xml.len().saturating_sub(reader.get_ref().len());
                                    if block.start_byte < end_byte
                                        && end_byte <= xml.len()
                                        && xml.is_char_boundary(block.start_byte)
                                        && xml.is_char_boundary(end_byte)
                                    {
                                        if block.has_note_ref {
                                            note_ref_blocks.push(CapturedBodyBlock {
                                                block_index: block.note_ref_index,
                                                range: block.start_byte..end_byte,
                                            });
                                        }
                                        if block.has_anchor {
                                            anchor_blocks.push(CapturedBodyBlock {
                                                block_index: block.anchor_index,
                                                range: block.start_byte..end_byte,
                                            });
                                        }
                                        if field_spans_valid
                                            && (block.has_field
                                                || active_field_span_start.is_some())
                                        {
                                            let span_start =
                                                active_field_span_start.unwrap_or(block.start_byte);
                                            if field_span_open_depth == 0 {
                                                field_blocks.push(span_start..end_byte);
                                                active_field_span_start = None;
                                            } else if body_block_candidate_depths.len() == 1 {
                                                active_field_span_start = Some(span_start);
                                            } else {
                                                // Multi-block field crossing a wrapper (`<w:sdt>`, `<w:ins>`, ...).
                                                field_spans_valid = false;
                                                active_field_span_start = None;
                                            }
                                        }
                                        if comment_spans_valid
                                            && (block.has_comment
                                                || active_comment_span_start.is_some())
                                        {
                                            let span_start = active_comment_span_start
                                                .unwrap_or(block.start_byte);
                                            if open_comment_ids.is_empty() {
                                                comment_range_blocks.push(span_start..end_byte);
                                                active_comment_span_start = None;
                                            } else if body_block_candidate_depths.len() == 1 {
                                                active_comment_span_start = Some(span_start);
                                            } else {
                                                comment_spans_valid = false;
                                                active_comment_span_start = None;
                                            }
                                        }
                                        if toc_spans_valid && block.has_toc_signal {
                                            toc_blocks.push(block.start_byte..end_byte);
                                        }
                                        if need_page_ref_block {
                                            page_ref_blocks.push(block.start_byte..end_byte);
                                            if block.has_page_ref_signal
                                                || field_span_open_depth > 0
                                            {
                                                need_next_visible_block_for_page_ref = true;
                                            } else if block.has_confirmed_visible_content {
                                                need_next_visible_block_for_page_ref = false;
                                            }
                                        }
                                    } else {
                                        body_block_spans_valid = false;
                                        field_spans_valid = false;
                                        comment_spans_valid = false;
                                        toc_spans_valid = false;
                                        page_ref_spans_valid = false;
                                    }
                                }
                                active_body_block = None;
                            }
                        }
                        if body_block_candidate_depths.last().copied() == Some(body_depth) {
                            body_block_candidate_depths.pop();
                            if active_field_span_start.is_some() {
                                field_spans_valid = false;
                                active_field_span_start = None;
                            }
                            if active_comment_span_start.is_some() {
                                comment_spans_valid = false;
                                active_comment_span_start = None;
                            }
                        }
                        body_depth = body_depth.saturating_sub(1);
                    }
                }
                if hf_rev_skip_depth == Some(closing_depth) {
                    hf_rev_skip_depth = None;
                }
                if bm_skip_depth == Some(closing_depth) {
                    bm_skip_depth = None;
                    if bm_skip_is_del {
                        if !del_fld_tracker.is_empty() {
                            del_fld_tracker.saturate_all(&mut features.field_kinds);
                        }
                        del_fld_tracker.clear();
                        del_instr_text_depth = None;
                        bm_skip_is_del = false;
                    }
                }
                // Only decode end-tag name when a tracked construct might be closing.
                if ppr_depth > 0 || alt_content_depth > 0 || closing_depth <= 2 {
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if name == b"pPr" {
                        ppr_depth = ppr_depth.saturating_sub(1);
                    } else if name == b"AlternateContent" {
                        if bm_skip_depth.is_none()
                            && bm_alt_stack
                                .last()
                                .is_some_and(|state| state.branch_depth == closing_depth)
                        {
                            bm_alt_stack.pop();
                        }
                        alt_content_depth = alt_content_depth.saturating_sub(1);
                    } else if closing_depth == 2 && name == b"body" {
                        root_closed = true;
                    }
                }

                depth = depth.saturating_sub(1);
                if depth == 0 {
                    root_closed = true;
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(_) => return preflight_fallback(part, xml),
        }
    }

    if depth != 0 {
        return preflight_fallback(part, xml);
    }

    if !fld_tracker.is_empty() || !del_fld_tracker.is_empty() {
        features.field_kinds = FieldKindFlags::ALL;
    }

    let mut warnings = Vec::new();
    if !root_closed {
        warnings.push(ContentWarning::TruncatedPart {
            part: part.to_string(),
            byte_offset: xml.len(),
        });
    }

    let spans_ok = body_block_spans_valid && body_count == 1;
    Ok(WmlPreflight {
        warnings,
        features,
        bookmark_names,
        sect_prs,
        sect_pr_collected: collect_sect_pr,
        body_block_count: note_ref_block_count,
        body_block_spans_valid: spans_ok,
        note_ref_blocks,
        anchor_blocks,
        has_anchor_outside_body_block,
        field_blocks,
        field_spans_valid: spans_ok
            && field_spans_valid
            && active_field_span_start.is_none()
            && field_span_open_depth == 0,
        comment_range_blocks,
        comment_spans_valid: spans_ok
            && comment_spans_valid
            && active_comment_span_start.is_none()
            && open_comment_ids.is_empty(),
        toc_blocks,
        toc_spans_valid: spans_ok && toc_spans_valid,
        page_ref_blocks,
        page_ref_spans_valid: spans_ok
            && field_spans_valid
            && active_field_span_start.is_none()
            && field_span_open_depth == 0
            && page_ref_spans_valid,
        txbx_spans,
        txbx_spans_valid,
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

fn is_non_separator_note_ref(e: &BytesStart<'_>) -> bool {
    attr_local_trimmed(e, b"id").is_some_and(|id| !id.is_empty() && id != "-1" && id != "0")
}

/// Fallback scan for accepted-current non-separator `<w:footnoteReference>` or
/// `<w:endnoteReference>` elements when `preflight_wml` fell back on a
/// malformed or truncated main document part.
pub(crate) fn has_non_separator_note_ref(xml: &str, tag: &[u8]) -> bool {
    let mut reader = Reader::from_str(xml);
    let mut alternate_content_stack = Vec::new();
    loop {
        match reader.read_event() {
            Ok(Event::Start(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) =>
            {
                skip_subtree(&mut reader);
            }
            Ok(Event::Empty(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) => {}
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if name == b"AlternateContent" {
                    alternate_content_stack.push(AlternateContentBranchState::default());
                } else if matches!(name, b"del" | b"moveFrom") {
                    skip_subtree(&mut reader);
                } else if name == tag && is_non_separator_note_ref(&e) {
                    return true;
                }
            }
            Ok(Event::Empty(e))
                if local(e.name().as_ref()) == tag && is_non_separator_note_ref(&e) =>
            {
                return true;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                alternate_content_stack.pop();
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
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

/// Scan from just after an opening tag's name to its closing `>`, respecting
/// single/double quotes inside attributes. Returns `(gt_pos, is_self_closing)`.
#[inline]
fn find_tag_end(bytes: &[u8], mut i: usize) -> Option<(usize, bool)> {
    let len = bytes.len();
    let mut quote: u8 = 0;
    let mut prev: u8 = 0;
    while i < len {
        let b = bytes[i];
        if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = b,
                b'>' => return Some((i, prev == b'/')),
                b'<' => return None,
                _ => {}
            }
        }
        prev = b;
        i += 1;
    }
    None
}

/// Find the byte span `(close_start, close_end)` of the closing tag matching an
/// already-opened element whose local name is `local_name`, starting at `start_pos`
/// (the byte offset immediately after the opening tag's `>`).
///
/// `close_start` points to `<` of `</prefix:local_name>` and `close_end` points
/// immediately after `>`. Tracks nested same-local-name elements (e.g.
/// `<w:rPrChange><w:rPr>...</w:rPr></w:rPrChange>`) and respects quoted attribute
/// values. Returns `None` on XML comments/CDATA/PIs (`<!`/`<?`) or malformed markup
/// so callers fall back safely to standard `quick-xml` traversal.
pub(crate) fn find_matching_end_tag(
    bytes: &[u8],
    start_pos: usize,
    local_name: &[u8],
) -> Option<(usize, usize)> {
    let len = bytes.len();
    let mut i = start_pos;
    let mut depth = 1usize;
    while i < len {
        let rel = bytes[i..].iter().position(|&b| b == b'<')?;
        let lt = i + rel;
        let next = *bytes.get(lt + 1)?;
        if next == b'!' || next == b'?' {
            return None;
        }
        if next == b'/' {
            let name_start = lt + 2;
            let mut j = name_start;
            while j < len && !matches!(bytes[j], b'>' | b' ' | b'\t' | b'\r' | b'\n') {
                j += 1;
            }
            let tag_local = local(&bytes[name_start..j]);
            while j < len && matches!(bytes[j], b' ' | b'\t' | b'\r' | b'\n') {
                j += 1;
            }
            if bytes.get(j) != Some(&b'>') {
                return None;
            }
            if tag_local == local_name {
                depth -= 1;
                if depth == 0 {
                    return Some((lt, j + 1));
                }
            }
            i = j + 1;
        } else {
            let name_start = lt + 1;
            let mut j = name_start;
            while j < len && !matches!(bytes[j], b'>' | b'/' | b' ' | b'\t' | b'\r' | b'\n') {
                j += 1;
            }
            let tag_local = local(&bytes[name_start..j]);
            let (gt, self_closing) = find_tag_end(bytes, j)?;
            if !self_closing && tag_local == local_name {
                depth = depth.saturating_add(1);
            }
            i = gt + 1;
        }
    }
    None
}

/// Skip the remainder of an already-opened subtree on verified well-formed XML,
/// jumping in place to the matching closing tag via `r.get_mut()` and letting
/// `quick-xml` consume that end tag cleanly (zero `Reader` allocations, exact
/// internal stack balance). Falls back to [`skip_subtree`] whenever `well_formed`
/// is false or the fast byte scan encounters comments/CDATA/anomalies.
#[inline]
pub(crate) fn skip_well_formed_subtree(
    r: &mut Reader<&[u8]>,
    well_formed: bool,
    local_name: &[u8],
) {
    if well_formed {
        let rest = *r.get_ref();
        if let Some((close_start, _close_end)) = find_matching_end_tag(rest, 0, local_name) {
            *r.get_mut() = &rest[close_start..];
            let _ = r.read_event();
            return;
        }
    }
    skip_subtree(r);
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

/// Consume text content through the current element's end and return whether
/// any non-empty text, entity reference, or CDATA chunk was seen, without
/// allocating a `String`.
pub(crate) fn read_text_has_content(r: &mut Reader<&[u8]>) -> bool {
    let mut non_empty = false;
    loop {
        match r.read_event() {
            Ok(Event::Text(t)) if !t.is_empty() => {
                non_empty = true;
            }
            Ok(Event::GeneralRef(_)) => {
                non_empty = true;
            }
            Ok(Event::CData(t)) if !t.is_empty() => {
                non_empty = true;
            }
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    non_empty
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
        // Unrelated heavy families stay off when only TOC + PAGEREF are present.
        assert!(!pf.features.field_kinds.may_need_ref_targets);
        assert!(!pf.features.field_kinds.may_need_style_ref);
        assert!(!pf.features.field_kinds.may_need_formula);
        assert!(!pf.features.field_kinds.may_need_ref_pos_num);
        assert!(!pf.features.field_kinds.may_need_section);
        assert!(!pf.features.field_kinds.may_need_legacy_form);
        assert!(!pf.features.field_kinds.may_need_seq);
        assert!(!pf.features.field_kinds.may_need_note_ref);

        // Empty-instruction complex fields (`begin`/`separate`/`end` with no instrText)
        // must NOT saturate to `ALL`.
        let empty_fld = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:instrText> HYPERLINK "https://example.com" </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:t>Example</w:t></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
        </w:p></w:body></w:document>"#;
        let pf_empty = preflight_wml("word/document.xml", empty_fld, false).unwrap();
        assert!(pf_empty.features.has_fld_char);
        assert_eq!(pf_empty.features.field_kinds, FieldKindFlags::default());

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

        // Standalone field inside `<w:del>` must set has_fld_char and classify its
        // instruction precisely so revision extraction gets every required context
        // without forcing unrelated context pre-scans (e.g. deleted HYPERLINK).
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
        assert!(pf_standalone.features.field_kinds.may_need_ref_targets);
        assert!(pf_standalone.features.field_kinds.may_need_ref_pos_num);
        assert!(pf_standalone.features.field_kinds.may_need_note_ref);
        assert!(!pf_standalone.features.field_kinds.may_need_toc);
        assert!(!pf_standalone.features.field_kinds.may_need_page);

        // Self-contained deleted HYPERLINK using `<w:delInstrText>` needs no context pre-scans.
        let del_hyperlink = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:del w:id="2">
                <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                <w:r><w:delInstrText> HYPERLINK "https://example.com" </w:delInstrText></w:r>
                <w:r><w:fldChar w:fldCharType="separate"/></w:r>
                <w:r><w:delText>link</w:delText></w:r>
                <w:r><w:fldChar w:fldCharType="end"/></w:r>
            </w:del>
        </w:p></w:body></w:document>"#;
        let pf_del_link = preflight_wml("word/document.xml", del_hyperlink, false).unwrap();
        assert!(pf_del_link.features.has_fld_char);
        assert_eq!(pf_del_link.features.field_kinds, FieldKindFlags::default());

        // Unclosed field crossing a `<w:del>` boundary must still fall back to ALL.
        let del_unclosed = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:del w:id="3">
                <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                <w:r><w:delInstrText> HYPERLINK "https://example.com" </w:delInstrText></w:r>
            </w:del>
        </w:p></w:body></w:document>"#;
        let pf_del_unclosed = preflight_wml("word/document.xml", del_unclosed, false).unwrap();
        assert!(pf_del_unclosed.features.has_fld_char);
        assert_eq!(pf_del_unclosed.features.field_kinds, FieldKindFlags::ALL);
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

    #[test]
    fn preflight_field_blocks_cover_single_multi_block_and_fallback_hazards() {
        // 1. Single-paragraph field + multi-paragraph TOC spanning 3 paragraphs.
        let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:r><w:t>intro</w:t></w:r></w:p>
            <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> HYPERLINK "https://example.com" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>link</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
            <w:p><w:r><w:t>plain</w:t></w:r></w:p>
            <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> TOC \o "1-3" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>H1</w:t></w:r></w:p>
            <w:p><w:r><w:t>H2</w:t></w:r></w:p>
            <w:p><w:r><w:t>H3</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
            <w:p><w:r><w:t>tail</w:t></w:r></w:p>
        </w:body></w:document>"#;
        let pf = preflight_wml("word/document.xml", xml, true).unwrap();
        assert!(pf.well_formed);
        assert!(pf.field_spans_valid);
        assert_eq!(pf.field_blocks.len(), 2);
        assert!(xml[pf.field_blocks[0].clone()].contains("HYPERLINK"));
        assert!(xml[pf.field_blocks[1].clone()].contains("TOC"));
        assert!(xml[pf.field_blocks[1].clone()].contains("H3"));

        // 2. Complex field crossing an `<w:sdt>` wrapper boundary must disable fast-path spans.
        let cross_sdt = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:sdt><w:sdtContent>
                <w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r></w:p>
            </w:sdtContent></w:sdt>
            <w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>
        </w:body></w:document>"#;
        let pf_sdt = preflight_wml("word/document.xml", cross_sdt, true).unwrap();
        assert!(!pf_sdt.field_spans_valid);

        // 3. Adversarial `<w:fldChar>` inside `<w:pPr>` must disable fast-path spans.
        let fld_in_ppr = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:fldChar w:fldCharType="begin"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p>
        </w:body></w:document>"#;
        let pf_ppr = preflight_wml("word/document.xml", fld_in_ppr, true).unwrap();
        assert!(!pf_ppr.field_spans_valid);

        // 4. Deleted field inside `<mc:AlternateContent>` must fall back to ALL.
        let del_alt = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><w:p>
            <w:del w:id="1"><mc:AlternateContent><mc:Choice Requires="w14">
                <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                <w:r><w:delInstrText> HYPERLINK "https://example.com" </w:delInstrText></w:r>
                <w:r><w:fldChar w:fldCharType="end"/></w:r>
            </mc:Choice></mc:AlternateContent></w:del>
        </w:p></w:body></w:document>"#;
        let pf_del_alt = preflight_wml("word/document.xml", del_alt, false).unwrap();
        assert_eq!(pf_del_alt.features.field_kinds, FieldKindFlags::ALL);

        // 5. `<w:delInstrText>HYPERLINK</w:delInstrText>` before `<w:instrText>REF</w:instrText>`
        // inside `<w:del>` must not mask the `<w:instrText>REF` read by `revisions::parse` (B3).
        let del_disguised_ref = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>
            <w:del w:id="1">
                <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                <w:r><w:delInstrText> HYPERLINK "https://example.com" </w:delInstrText></w:r>
                <w:r><w:instrText> REF BigBm </w:instrText></w:r>
                <w:r><w:fldChar w:fldCharType="separate"/></w:r>
                <w:r><w:delText>stale</w:delText></w:r>
                <w:r><w:fldChar w:fldCharType="end"/></w:r>
            </w:del>
        </w:p></w:body></w:document>"#;
        let pf_disguised = preflight_wml("word/document.xml", del_disguised_ref, false).unwrap();
        assert!(pf_disguised.features.field_kinds.may_need_ref_targets);
        assert!(pf_disguised.features.field_kinds.may_need_ref_pos_num);
        assert!(pf_disguised.features.field_kinds.may_need_note_ref);

        // 6. `<w:del>` with `<w:fldChar begin/>` followed by `<mc:AlternateContent><mc:Choice><w:instrText>REF`
        // must saturate ALL (B4).
        let del_open_then_alt = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><w:p>
            <w:del w:id="1">
                <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                <mc:AlternateContent><mc:Choice Requires="w14">
                    <w:r><w:instrText> REF BmSecret </w:instrText></w:r>
                </mc:Choice></mc:AlternateContent>
                <w:r><w:fldChar w:fldCharType="separate"/></w:r>
                <w:r><w:delText>stale</w:delText></w:r>
                <w:r><w:fldChar w:fldCharType="end"/></w:r>
            </w:del>
        </w:p></w:body></w:document>"#;
        let pf_open_alt = preflight_wml("word/document.xml", del_open_then_alt, false).unwrap();
        assert_eq!(pf_open_alt.features.field_kinds, FieldKindFlags::ALL);

        // 7. `<w:fldSimple>` inside `<w:pPr>` must also disable fast-path field_blocks (B1).
        let fld_simple_in_ppr = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:pPr><w:r><w:t>x</w:t></w:r></w:p>
        </w:body></w:document>"#;
        let pf_simple_ppr = preflight_wml("word/document.xml", fld_simple_in_ppr, true).unwrap();
        assert!(!pf_simple_ppr.field_spans_valid);
    }
}
