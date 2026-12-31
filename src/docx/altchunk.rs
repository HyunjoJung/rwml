//! `<w:altChunk>` embedded content resolution for `.docx` stories.
//!
//! WordprocessingML `<w:altChunk r:id="..."/>` embeds external-format parts
//! (HTML/XHTML, plain text, nested `.docx`, RTF, etc.) into a story. This module
//! decodes supported formats into [`Block`]s while enforcing shared `DocumentLimits`
//! decompression/part/text/media budgets, path-traversal defense, cycle checks,
//! and a bounded nesting depth. Unsupported formats emit an explicit
//! [`ContentWarning::UnreadablePart`] instead of failing silently.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use quick_xml::events::Event;
use quick_xml::Reader;

use super::pictures::PictureStore;
use super::xml_text::{skip_alternate_content_branch, skip_subtree, AlternateContentBranchState};
use super::{
    attr_local_trimmed, entry_index_ci, local, open_with_limits_inner, part_bytes_bounded_exact,
    Rels,
};
use crate::error::{Error, Result};
use crate::limits::{DecompressionBudget, DocumentLimits, TextBudget};
use crate::model::{
    Block, Cell, CharProps, FieldRole, ParaProps, Paragraph, Row, Run, Table, MAX_MODEL_TABLE_DEPTH,
};
use crate::report::ContentWarning;

/// Maximum recursive nesting depth for `.docx` embedded via `<w:altChunk>`.
pub(crate) const MAX_ALTCHUNK_NESTING_DEPTH: u8 = 4;

/// Maximum HTML element nesting tracked during `<w:altChunk>` HTML parsing.
const MAX_HTML_DEPTH: usize = 128;

/// Maximum number of unique `<w:altChunk>` relationship IDs resolved per story.
const MAX_ALTCHUNKS_PER_STORY: usize = 256;

/// Bounded chunk size for streaming HTML text decoding so hostile text nodes
/// fail `TextBudget` before decoding or allocating the full string.
const HTML_TEXT_CHUNK_BYTES: usize = 4096;

/// Maximum entity body length (`&...;`) scanned by `decode_html_entities`.
const MAX_HTML_ENTITY_NAME_LEN: usize = 16;

/// Lightweight content-type lookup parsed from `[Content_Types].xml`.
#[derive(Default)]
pub(crate) struct PackageContentTypes {
    defaults: HashMap<String, String>,
    overrides: HashMap<String, String>,
}

impl PackageContentTypes {
    /// Parse `<Default>` and `<Override>` entries leniently from `[Content_Types].xml`.
    pub(crate) fn parse(xml: &str) -> Self {
        let mut out = Self::default();
        let mut reader = Reader::from_str(xml);
        let mut records = 0usize;
        loop {
            if records >= 65_536 {
                break;
            }
            match reader.read_event() {
                Ok(Event::Start(e)) | Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                    b"Default" => {
                        if let (Some(ext), Some(ct)) = (
                            attr_local_trimmed(&e, b"Extension"),
                            attr_local_trimmed(&e, b"ContentType"),
                        ) {
                            out.defaults
                                .insert(ext.to_ascii_lowercase(), ct.to_ascii_lowercase());
                            records += 1;
                        }
                    }
                    b"Override" => {
                        if let (Some(part), Some(ct)) = (
                            attr_local_trimmed(&e, b"PartName"),
                            attr_local_trimmed(&e, b"ContentType"),
                        ) {
                            let key = part.trim_start_matches('/').to_ascii_lowercase();
                            out.overrides.insert(key, ct.to_ascii_lowercase());
                            records += 1;
                        }
                    }
                    _ => {}
                },
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        out
    }

    /// Resolve a part's MIME content type (lowercase, without parameters).
    pub(crate) fn content_type_for(&self, part: &str) -> Option<&str> {
        let normalized = part.trim_start_matches('/').to_ascii_lowercase();
        let raw = self.overrides.get(&normalized).or_else(|| {
            normalized
                .rsplit_once('.')
                .and_then(|(_, ext)| self.defaults.get(ext))
        })?;
        Some(raw.split(';').next().unwrap_or(raw).trim())
    }
}

/// Scan accepted-current `<w:altChunk r:id="..."/>` relationship IDs in source order.
pub(crate) fn scan_altchunk_rids(xml: &str) -> Vec<String> {
    let mut r = Reader::from_str(xml);
    let mut rids = Vec::new();
    let mut alternate_content_stack = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) =>
            {
                skip_subtree(&mut r);
            }
            Ok(Event::Empty(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) => {}
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"AlternateContent" => {
                    alternate_content_stack.push(AlternateContentBranchState::default());
                }
                b"del" | b"moveFrom" => skip_subtree(&mut r),
                b"altChunk" => {
                    if let Some(id) = attr_local_trimmed(&e, b"id") {
                        rids.push(id);
                    }
                    skip_subtree(&mut r);
                }
                _ => {}
            },
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"altChunk" => {
                if let Some(id) = attr_local_trimmed(&e, b"id") {
                    rids.push(id);
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                alternate_content_stack.pop();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    rids
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AltChunkKind {
    Html,
    PlainText,
    Docx,
    Rtf,
    Unsupported,
}

fn classify_altchunk(content_type: Option<&str>, part: &str, bytes: &[u8]) -> AltChunkKind {
    if let Some(ct) = content_type {
        if ct == "text/html" || ct == "application/xhtml+xml" {
            return AltChunkKind::Html;
        }
        if ct == "text/plain" {
            return AltChunkKind::PlainText;
        }
        if ct == "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
            || ct == "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"
            || ct == "application/vnd.ms-word.document.macroenabled.12"
            || ct == "application/vnd.openxmlformats-officedocument.wordprocessingml.template"
        {
            return AltChunkKind::Docx;
        }
        if ct == "application/rtf" || ct == "text/rtf" {
            return AltChunkKind::Rtf;
        }
        if ct == "message/rfc822" || ct == "multipart/related" || ct == "application/x-mimearchive"
        {
            return AltChunkKind::Unsupported;
        }
    }
    if super::is_zip(bytes) {
        return AltChunkKind::Docx;
    }
    if crate::rtf::is_rtf(bytes) {
        return AltChunkKind::Rtf;
    }
    let ext = part
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "htm" | "html" | "xhtml" => AltChunkKind::Html,
        "txt" | "text" => AltChunkKind::PlainText,
        "docx" | "docm" | "dotx" => AltChunkKind::Docx,
        "rtf" => AltChunkKind::Rtf,
        "mht" | "mhtml" => AltChunkKind::Unsupported,
        _ => AltChunkKind::Unsupported,
    }
}

/// Shared context for resolving `<w:altChunk>` parts inside one story.
pub(crate) struct AltChunkReadContext<'a> {
    pub source_part: &'a str,
    pub rels: &'a Rels,
    pub ctypes: &'a PackageContentTypes,
    pub text_budget: &'a TextBudget,
    pub limits: &'a DocumentLimits,
    pub nesting_depth: u8,
}

/// Resolve all `<w:altChunk>` parts referenced by `story_xml` under shared caller budgets.
pub(crate) fn read_alt_chunks(
    zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
    story_xml: &str,
    ctx: &AltChunkReadContext<'_>,
    decomp: &mut DecompressionBudget,
    store: &mut PictureStore,
    warnings: &mut Vec<ContentWarning>,
) -> Result<HashMap<String, Vec<Block>>> {
    let AltChunkReadContext {
        source_part,
        rels,
        ctypes,
        text_budget,
        limits,
        nesting_depth,
    } = *ctx;
    let mut rids = scan_altchunk_rids(story_xml);
    if rids.is_empty() {
        return Ok(HashMap::new());
    }
    let mut unique_rids = Vec::new();
    let mut seen_rids = HashSet::new();
    let mut truncated_altchunks = false;
    for rid in rids.drain(..) {
        if seen_rids.insert(rid.clone()) {
            if unique_rids.len() >= MAX_ALTCHUNKS_PER_STORY {
                truncated_altchunks = true;
                break;
            }
            unique_rids.push(rid);
        }
    }
    if truncated_altchunks {
        warnings.push(ContentWarning::UnreadablePart {
            part: source_part.to_string(),
            reason: format!(
                "story references more than {MAX_ALTCHUNKS_PER_STORY} altChunk parts; remaining altChunks were skipped"
            ),
        });
    }

    let mut resolved: HashMap<String, Vec<Block>> = HashMap::new();
    let mut by_path: HashMap<String, Vec<Block>> = HashMap::new();
    let mut warned_parts: HashSet<String> = HashSet::new();

    let mut warn_once = |warnings: &mut Vec<ContentWarning>, part: String, reason: String| {
        if warned_parts.insert(part.to_ascii_lowercase()) {
            warnings.push(ContentWarning::UnreadablePart { part, reason });
        }
    };

    for rid in unique_rids {
        decomp.ensure_within_limit()?;
        text_budget.ensure_within_limit()?;

        let Some((target, external)) = rels.get(&rid) else {
            warn_once(
                warnings,
                format!("{source_part}#altChunk:{rid}"),
                "altChunk relationship is missing".to_string(),
            );
            continue;
        };
        if *external {
            warn_once(
                warnings,
                target.clone(),
                "external altChunk targets are not fetched".to_string(),
            );
            continue;
        }
        let Some(target_path) = crate::opc::resolve_rel_target_checked(source_part, target) else {
            warn_once(
                warnings,
                target.clone(),
                "altChunk target path escapes package root or is invalid".to_string(),
            );
            continue;
        };
        if target_path.eq_ignore_ascii_case(source_part) {
            warn_once(
                warnings,
                target_path,
                "altChunk circularly references its own story part".to_string(),
            );
            continue;
        }
        let path_key = target_path.to_ascii_lowercase();
        if let Some(existing) = by_path.get(&path_key) {
            // Charge budgets BEFORE cloning so multiple distinct rIds pointing at
            // the same target cannot pre-allocate unbounded copies before limit rejection.
            charge_blocks_text(existing, text_budget);
            text_budget.ensure_within_limit()?;
            resolved.insert(rid, existing.clone());
            continue;
        }
        let Some(index) = entry_index_ci(zip, &target_path) else {
            warn_once(
                warnings,
                target_path,
                "altChunk part is missing from the package".to_string(),
            );
            continue;
        };
        let bytes = match part_bytes_bounded_exact(zip, index, &target_path, decomp) {
            Ok(bytes) => bytes,
            Err(err) => {
                if err.is_limit_exceeded() {
                    return Err(err);
                }
                warn_once(warnings, target_path, err.to_string());
                continue;
            }
        };
        decomp.ensure_within_limit()?;

        let content_type = ctypes.content_type_for(&target_path);
        let blocks = match classify_altchunk(content_type, &target_path, &bytes) {
            AltChunkKind::Html => {
                let decoded = decode_text_bytes(&bytes);
                parse_html_blocks(&decoded, text_budget)
            }
            AltChunkKind::PlainText => {
                let decoded = decode_text_bytes(&bytes);
                parse_plain_text_blocks(&decoded, text_budget)
            }
            AltChunkKind::Docx => {
                if nesting_depth >= MAX_ALTCHUNK_NESTING_DEPTH {
                    warn_once(
                        warnings,
                        target_path,
                        format!(
                            "nested altChunk .docx exceeds maximum nesting depth ({MAX_ALTCHUNK_NESTING_DEPTH})"
                        ),
                    );
                    continue;
                }
                // Share the parent's DecompressionBudget and TextBudget directly so
                // sibling and multi-level nested .docx archives cannot bypass limits.
                match open_with_limits_inner(&bytes, limits, nesting_depth + 1, decomp, text_budget)
                {
                    Ok(mut nested) => {
                        for warning in nested.part_warnings {
                            if !warnings.contains(&warning) {
                                warnings.push(warning);
                            }
                        }
                        // Absorb already-placed nested Image/Chart payloads into the
                        // parent's PictureStore so the parent's PicturePlacer restores
                        // them intact and enforces repeat budgets on repeated altChunks.
                        store.absorb_resolved_blocks(&mut nested.model.blocks);
                        nested.model.blocks
                    }
                    Err(err) if err.is_limit_exceeded() => return Err(err),
                    Err(err) => {
                        warn_once(
                            warnings,
                            target_path,
                            format!("failed to read nested altChunk .docx: {err}"),
                        );
                        continue;
                    }
                }
            }
            AltChunkKind::Rtf => {
                let nested_limits = DocumentLimits {
                    max_text_bytes: text_budget.remaining_bytes(),
                    ..limits.clone()
                };
                match crate::rtf::open_with_limits(&bytes, &nested_limits) {
                    Ok(mut nested) => {
                        for warning in nested.content_warnings {
                            if !warnings.contains(&warning) {
                                warnings.push(warning);
                            }
                        }
                        charge_blocks_text(&nested.model.blocks, text_budget);
                        text_budget.ensure_within_limit()?;
                        store.absorb_resolved_blocks(&mut nested.model.blocks);
                        nested.model.blocks
                    }
                    Err(err) if err.is_limit_exceeded() => {
                        return Err(Error::Docx(format!(
                            "extracted text exceeds limit ({} bytes)",
                            limits.max_text_bytes
                        )));
                    }
                    Err(err) => {
                        warn_once(
                            warnings,
                            target_path,
                            format!("failed to read altChunk RTF: {err}"),
                        );
                        continue;
                    }
                }
            }
            AltChunkKind::Unsupported => {
                let detail = content_type
                    .map(|ct| format!("unsupported altChunk content type ({ct})"))
                    .unwrap_or_else(|| "unsupported altChunk format".to_string());
                warn_once(warnings, target_path, detail);
                continue;
            }
        };

        decomp.ensure_within_limit()?;
        text_budget.ensure_within_limit()?;
        by_path.insert(path_key, blocks.clone());
        resolved.insert(rid, blocks);
    }

    Ok(resolved)
}

pub(crate) fn charge_blocks_text(blocks: &[Block], budget: &TextBudget) {
    for block in blocks {
        if budget.is_exceeded() {
            return;
        }
        match block {
            Block::Paragraph(p) => {
                if !budget.charge_raw_bytes(32) {
                    return;
                }
                for run in &p.runs {
                    if !budget.charge_str(&run.text) {
                        return;
                    }
                    if let FieldRole::Hyperlink { url } = &run.field {
                        if !budget.charge_raw_bytes(url.len()) {
                            return;
                        }
                    }
                    if run.image.is_some() && !budget.charge_raw_bytes(64) {
                        return;
                    }
                }
            }
            Block::Table(t) => {
                if !budget.charge_raw_bytes(64) {
                    return;
                }
                for row in &t.rows {
                    if !budget.charge_raw_bytes(32) {
                        return;
                    }
                    for cell in &row.cells {
                        if !budget.charge_raw_bytes(64) {
                            return;
                        }
                        charge_blocks_text(&cell.blocks, budget);
                        if budget.is_exceeded() {
                            return;
                        }
                    }
                }
            }
            Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {
                if !budget.charge_raw_bytes(64) {
                    return;
                }
            }
        }
    }
}

fn decode_text_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return match std::str::from_utf8(rest) {
            Ok(s) => s.to_string(),
            Err(_) => encoding_rs::UTF_8
                .decode_without_bom_handling(rest)
                .0
                .into_owned(),
        };
    }
    if bytes.starts_with(&[0xFF, 0xFE]) {
        return encoding_rs::UTF_16LE
            .decode_without_bom_handling(&bytes[2..])
            .0
            .into_owned();
    }
    if bytes.starts_with(&[0xFE, 0xFF]) {
        return encoding_rs::UTF_16BE
            .decode_without_bom_handling(&bytes[2..])
            .0
            .into_owned();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    }
}

fn parse_plain_text_blocks(input: &str, budget: &TextBudget) -> Vec<Block> {
    let mut blocks = Vec::new();
    for line in input.lines() {
        if budget.is_exceeded() {
            break;
        }
        let line = line.strip_suffix('\r').unwrap_or(line);
        if !budget.charge_str(line) {
            break;
        }
        if line.trim().is_empty() {
            let _ = budget.charge_raw_bytes(1);
            continue;
        }
        if !budget.charge_raw_bytes(32) {
            break;
        }
        blocks.push(Block::Paragraph(Paragraph {
            runs: vec![Run {
                text: line.to_string(),
                ..Run::default()
            }],
            ..Paragraph::default()
        }));
    }
    blocks
}

#[derive(Clone, Default)]
struct InlineStyle {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    href: Option<String>,
}

struct TableBuilderState {
    rows: Vec<Row>,
    current_row: Option<Vec<Cell>>,
    current_cell_blocks: Option<Vec<Block>>,
}

impl TableBuilderState {
    fn new() -> Self {
        Self {
            rows: Vec::new(),
            current_row: None,
            current_cell_blocks: None,
        }
    }

    fn finish_cell(&mut self) {
        if let Some(blocks) = self.current_cell_blocks.take() {
            self.current_row.get_or_insert_with(Vec::new).push(Cell {
                blocks,
                ..Cell::default()
            });
        }
    }

    fn finish_row(&mut self) {
        self.finish_cell();
        if let Some(cells) = self.current_row.take() {
            if !cells.is_empty() {
                self.rows.push(Row { cells });
            }
        }
    }

    fn into_table(mut self) -> Option<Table> {
        self.finish_row();
        (!self.rows.is_empty()).then_some(Table {
            rows: self.rows,
            ..Table::default()
        })
    }
}

struct HtmlBlockBuilder<'a> {
    budget: &'a TextBudget,
    blocks: Vec<Block>,
    tables: Vec<TableBuilderState>,
    current_runs: Vec<Run>,
    current_heading: Option<u8>,
    style_stack: Vec<InlineStyle>,
    tag_stack: Vec<String>,
    /// Stack of open non-rawtext skipped containers (`head`, `noscript`, `template`),
    /// matched by tag name so foreign closing tags cannot leak content.
    skip_stack: Vec<String>,
    pre_depth: usize,
}

impl<'a> HtmlBlockBuilder<'a> {
    fn new(budget: &'a TextBudget) -> Self {
        Self {
            budget,
            blocks: Vec::new(),
            tables: Vec::new(),
            current_runs: Vec::new(),
            current_heading: None,
            style_stack: vec![InlineStyle::default()],
            tag_stack: Vec::new(),
            skip_stack: Vec::new(),
            pre_depth: 0,
        }
    }

    fn emit_block(&mut self, block: Block) {
        if let Some(table) = self.tables.last_mut() {
            if let Some(cell_blocks) = table.current_cell_blocks.as_mut() {
                cell_blocks.push(block);
                return;
            }
        }
        self.blocks.push(block);
    }

    fn flush_paragraph(&mut self) {
        let mut runs = std::mem::take(&mut self.current_runs);
        let heading = self.current_heading.take();
        if self.pre_depth == 0 {
            trim_runs_edges(&mut runs);
        }
        let has_content = runs.iter().any(|r| !r.text.trim().is_empty());
        if !has_content {
            return;
        }
        if !self.budget.charge_raw_bytes(32) {
            return;
        }
        let props = ParaProps {
            heading_level: heading,
            ..ParaProps::default()
        };
        self.emit_block(Block::Paragraph(Paragraph { props, runs }));
    }

    fn push_text(&mut self, raw: &str) {
        if !self.skip_stack.is_empty() || self.budget.is_exceeded() || raw.is_empty() {
            return;
        }
        // Stream in bounded chunks so huge hostile text nodes (e.g., `&` repeated
        // hundreds of thousands of times under a tight `max_text_bytes`) abort on
        // the very first chunk without allocating or decoding the entire string.
        let mut offset = 0usize;
        while offset < raw.len() && !self.budget.is_exceeded() {
            let chunk_end = next_html_text_chunk_end(raw, offset);
            let chunk = &raw[offset..chunk_end];
            offset = chunk_end;

            let decoded = decode_html_entities(chunk);
            let text = if self.pre_depth > 0 {
                decoded
            } else {
                collapse_html_whitespace(&decoded)
            };
            if text.is_empty() {
                continue;
            }
            if !self.budget.charge_str(&text) {
                return;
            }
            if self.pre_depth == 0 && self.current_runs.is_empty() && text == " " {
                continue;
            }
            if self.pre_depth == 0 && text.starts_with(' ') {
                if let Some(last) = self.current_runs.last() {
                    if last.text.ends_with(' ') || last.text.ends_with('\n') {
                        let trimmed = text.trim_start_matches(' ');
                        if trimmed.is_empty() {
                            continue;
                        }
                        self.push_styled_run(trimmed);
                        continue;
                    }
                }
            }
            self.push_styled_run(&text);
        }
    }

    fn push_styled_run(&mut self, text: &str) {
        let style = self.style_stack.last().cloned().unwrap_or_default();
        let props = CharProps {
            bold: style.bold,
            italic: style.italic,
            underline: style.underline,
            strike: style.strike,
            ..CharProps::default()
        };
        let field = match style.href {
            Some(url) => FieldRole::Hyperlink { url },
            None => FieldRole::None,
        };
        if let Some(last) = self.current_runs.last_mut() {
            if last.props == props && last.field == field {
                last.text.push_str(text);
                return;
            }
        }
        if let FieldRole::Hyperlink { url } = &field {
            if !self.budget.charge_raw_bytes(url.len()) {
                return;
            }
        }
        self.current_runs.push(Run {
            text: text.to_string(),
            props,
            field,
            ..Run::default()
        });
    }

    fn start_tag(&mut self, tag: &str, attrs: &str, self_closing: bool) {
        if self.budget.is_exceeded() {
            return;
        }
        if !self.skip_stack.is_empty() {
            if !self_closing
                && is_nested_skip_container(tag)
                && self.skip_stack.len() < MAX_HTML_DEPTH
            {
                self.skip_stack.push(tag.to_string());
            }
            return;
        }
        if is_nested_skip_container(tag) {
            if !self_closing {
                self.skip_stack.push(tag.to_string());
            }
            return;
        }
        let void = self_closing || is_void_html_tag(tag);
        if !void && self.tag_stack.len() < MAX_HTML_DEPTH {
            self.tag_stack.push(tag.to_string());
        }
        match tag {
            "br" if !self.current_runs.is_empty() => {
                let _ = self.budget.charge_raw_bytes(1);
                self.push_styled_run("\n");
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                self.flush_paragraph();
                self.current_heading = tag.as_bytes().get(1).map(|b| b.saturating_sub(b'0'));
            }
            "p" | "div" | "blockquote" | "li" | "dt" | "dd" | "section" | "article" | "header"
            | "footer" | "aside" | "main" | "nav" | "caption" | "figcaption" | "hr" => {
                self.flush_paragraph();
            }
            "pre" => {
                self.flush_paragraph();
                if !void {
                    self.pre_depth = self.pre_depth.saturating_add(1);
                }
            }
            "table" => {
                self.flush_paragraph();
                if !self.budget.charge_raw_bytes(64) {
                    return;
                }
                if !void && self.tables.len() < MAX_MODEL_TABLE_DEPTH {
                    self.tables.push(TableBuilderState::new());
                }
            }
            "tr" => {
                self.flush_paragraph();
                if !self.budget.charge_raw_bytes(32) {
                    return;
                }
                if let Some(table) = self.tables.last_mut() {
                    table.finish_row();
                    table.current_row = Some(Vec::new());
                }
            }
            "td" | "th" => {
                self.flush_paragraph();
                if !self.budget.charge_raw_bytes(64) {
                    return;
                }
                if let Some(table) = self.tables.last_mut() {
                    table.finish_cell();
                    table.current_cell_blocks = Some(Vec::new());
                }
            }
            "b" | "strong" | "i" | "em" | "u" | "s" | "strike" | "del" | "a"
                if !void && self.style_stack.len() < MAX_HTML_DEPTH =>
            {
                let mut next = self.style_stack.last().cloned().unwrap_or_default();
                match tag {
                    "b" | "strong" => next.bold = true,
                    "i" | "em" => next.italic = true,
                    "u" => next.underline = true,
                    "s" | "strike" | "del" => next.strike = true,
                    "a" => {
                        if let Some(href) = extract_html_attr(attrs, "href") {
                            if !self.budget.charge_raw_bytes(href.len()) {
                                return;
                            }
                            let href = decode_html_entities(&href);
                            let trimmed = href.trim();
                            if !trimmed.is_empty() {
                                next.href = Some(trimmed.to_string());
                            }
                        }
                    }
                    _ => {}
                }
                self.style_stack.push(next);
            }
            _ => {}
        }
    }

    fn end_tag(&mut self, tag: &str) {
        if !self.skip_stack.is_empty() {
            if let Some(pos) = self.skip_stack.iter().rposition(|open| open == tag) {
                self.skip_stack.truncate(pos);
            }
            return;
        }
        if let Some(pos) = self.tag_stack.iter().rposition(|open| open == tag) {
            self.tag_stack.truncate(pos);
        }
        match tag {
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "p" | "div" | "blockquote" | "li" | "dt"
            | "dd" | "section" | "article" | "header" | "footer" | "aside" | "main" | "nav"
            | "caption" | "figcaption" => {
                self.flush_paragraph();
            }
            "pre" => {
                self.flush_paragraph();
                self.pre_depth = self.pre_depth.saturating_sub(1);
            }
            "td" | "th" => {
                self.flush_paragraph();
                if let Some(table) = self.tables.last_mut() {
                    table.finish_cell();
                }
            }
            "tr" => {
                self.flush_paragraph();
                if let Some(table) = self.tables.last_mut() {
                    table.finish_row();
                }
            }
            "table" => {
                self.flush_paragraph();
                if let Some(table) = self.tables.pop().and_then(TableBuilderState::into_table) {
                    self.emit_block(Block::Table(table));
                }
            }
            "b" | "strong" | "i" | "em" | "u" | "s" | "strike" | "del" | "a"
                if self.style_stack.len() > 1 =>
            {
                self.style_stack.pop();
            }
            _ => {}
        }
    }

    fn finish(mut self) -> Vec<Block> {
        self.flush_paragraph();
        while let Some(table) = self.tables.pop().and_then(TableBuilderState::into_table) {
            self.emit_block(Block::Table(table));
        }
        self.blocks
    }
}

fn is_rawtext_skip_tag(tag: &str) -> bool {
    matches!(tag, "script" | "style" | "title")
}

fn is_nested_skip_container(tag: &str) -> bool {
    matches!(tag, "head" | "noscript" | "template")
}

fn is_void_html_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

/// Choose a chunk end index at most `HTML_TEXT_CHUNK_BYTES` beyond `offset`,
/// aligned on a UTF-8 char boundary and avoiding splitting an `&...;` entity.
fn next_html_text_chunk_end(s: &str, offset: usize) -> usize {
    let remaining = s.len() - offset;
    if remaining <= HTML_TEXT_CHUNK_BYTES {
        return s.len();
    }
    let mut end = offset + HTML_TEXT_CHUNK_BYTES;
    while end > offset && !s.is_char_boundary(end) {
        end -= 1;
    }
    // If an `&` starts within the last `MAX_HTML_ENTITY_NAME_LEN + 1` bytes of
    // this chunk without a `;` before `end`, split just before that `&` so the
    // entity stays intact in the next chunk.
    let window_start = end.saturating_sub(MAX_HTML_ENTITY_NAME_LEN + 1).max(offset);
    let bytes = s.as_bytes();
    if let Some(rel_amp) = bytes[window_start..end].iter().rposition(|&b| b == b'&') {
        let amp = window_start + rel_amp;
        if amp > offset && !bytes[amp..end].contains(&b';') {
            end = amp;
        }
    }
    if end == offset {
        // Guaranteed forward progress even on a single long multi-byte char.
        end = offset + s[offset..].chars().next().map_or(1, char::len_utf8);
    }
    end
}

fn trim_runs_edges(runs: &mut Vec<Run>) {
    while let Some(first) = runs.first_mut() {
        let trimmed = first.text.trim_start_matches([' ', '\t', '\r', '\n']);
        if trimmed.is_empty() {
            runs.remove(0);
        } else {
            if trimmed.len() != first.text.len() {
                first.text = trimmed.to_string();
            }
            break;
        }
    }
    while let Some(last) = runs.last_mut() {
        let trimmed = last.text.trim_end_matches([' ', '\t', '\r', '\n']);
        if trimmed.is_empty() {
            runs.pop();
        } else {
            if trimmed.len() != last.text.len() {
                last.text = trimmed.to_string();
            }
            break;
        }
    }
}

fn collapse_html_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_ws = false;
    for ch in input.chars() {
        if matches!(ch, ' ' | '\t' | '\n' | '\r' | '\u{000C}') {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out
}

/// Scan forward linearly from `start` past the matching closing tag `</tag...>`
/// (ASCII case-insensitive), returning the index immediately after `>` (or
/// `bytes.len()` if unclosed). Used for HTML rawtext/RCDATA elements (`script`,
/// `style`, `title`) so embedded `<`, quotes, or foreign closing tags like
/// `</style>` inside `<script>` neither leak script/CSS text nor swallow the
/// following document body.
fn skip_rawtext_element(bytes: &[u8], mut pos: usize, tag: &[u8]) -> usize {
    let len = bytes.len();
    while pos + 2 + tag.len() < len {
        if bytes[pos] == b'<' && bytes[pos + 1] == b'/' {
            let name_start = pos + 2;
            let name_end = name_start + tag.len();
            if bytes[name_start..name_end].eq_ignore_ascii_case(tag) {
                let next = bytes[name_end];
                if next == b'>' || next.is_ascii_whitespace() || next == b'/' {
                    // Advance to closing `>` of the matching end tag.
                    let mut gt = name_end;
                    while gt < len && bytes[gt] != b'>' {
                        gt += 1;
                    }
                    return if gt < len { gt + 1 } else { len };
                }
            }
        }
        pos += 1;
    }
    len
}

/// Parse HTML/XHTML bytes into [`Block`]s linearly without unbounded recursion.
pub(crate) fn parse_html_blocks(html: &str, budget: &TextBudget) -> Vec<Block> {
    let mut builder = HtmlBlockBuilder::new(budget);
    let bytes = html.as_bytes();
    let mut i = 0usize;
    let len = bytes.len();

    while i < len && !budget.is_exceeded() {
        if bytes[i] != b'<' {
            let start = i;
            while i < len && bytes[i] != b'<' {
                i += 1;
            }
            builder.push_text(&html[start..i]);
            continue;
        }
        // Comment: <!-- ... -->
        if html[i..].starts_with("<!--") {
            match html[i + 4..].find("-->") {
                Some(end) => i = i + 4 + end + 3,
                None => break,
            }
            continue;
        }
        // CDATA: <![CDATA[ ... ]]>
        if html[i..].starts_with("<![CDATA[") {
            match html[i + 9..].find("]]>") {
                Some(end) => {
                    builder.push_text(&html[i + 9..i + 9 + end]);
                    i = i + 9 + end + 3;
                }
                None => break,
            }
            continue;
        }
        // Declaration or processing instruction: <!...> or <?...>
        if matches!(bytes.get(i + 1), Some(b'!' | b'?')) {
            match html[i + 2..].find('>') {
                Some(end) => i = i + 2 + end + 1,
                None => break,
            }
            continue;
        }
        // Tag: scan until closing '>' respecting quoted attribute values.
        let tag_end = find_tag_end(bytes, i + 1);
        let Some(gt) = tag_end else {
            builder.push_text(&html[i..]);
            break;
        };
        let inside = html[i + 1..gt].trim();
        i = gt + 1;
        if inside.is_empty() {
            continue;
        }
        if let Some(rest) = inside.strip_prefix('/') {
            let name = rest
                .split(|c: char| c.is_ascii_whitespace() || c == '/')
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if !name.is_empty() {
                builder.end_tag(&name);
            }
        } else {
            let (body, self_closing) = match inside.strip_suffix('/') {
                Some(stripped) => (stripped.trim_end(), true),
                None => (inside, false),
            };
            let split = body
                .find(|c: char| c.is_ascii_whitespace())
                .unwrap_or(body.len());
            let name = body[..split].to_ascii_lowercase();
            let attrs = body[split..].trim();
            if !name.is_empty() {
                if is_rawtext_skip_tag(&name) {
                    if !self_closing {
                        i = skip_rawtext_element(bytes, i, name.as_bytes());
                    }
                    continue;
                }
                builder.start_tag(&name, attrs, self_closing);
            }
        }
    }
    builder.finish()
}

fn find_tag_end(bytes: &[u8], mut pos: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    while pos < bytes.len() {
        let b = bytes[pos];
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => match b {
                b'"' | b'\'' => quote = Some(b),
                b'>' => return Some(pos),
                _ => {}
            },
        }
        pos += 1;
    }
    None
}

fn extract_html_attr(attrs: &str, name: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let mut i = 0usize;
    let len = bytes.len();
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        let key_start = i;
        while i < len && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' {
            i += 1;
        }
        let key = &attrs[key_start..i];
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < len && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= len {
            break;
        }
        let val = if bytes[i] == b'"' || bytes[i] == b'\'' {
            let q = bytes[i];
            i += 1;
            let val_start = i;
            while i < len && bytes[i] != q {
                i += 1;
            }
            let slice = &attrs[val_start..i];
            if i < len {
                i += 1;
            }
            slice
        } else {
            let val_start = i;
            while i < len && !bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            &attrs[val_start..i]
        };
        if key.eq_ignore_ascii_case(name) {
            return Some(val.to_string());
        }
    }
    None
}

/// Strictly O(N) HTML entity decoder: only inspects at most
/// `MAX_HTML_ENTITY_NAME_LEN + 1` bytes after each `&` so input lacking `;`
/// (e.g. `"&".repeat(200_000)`) never degrades to O(N²).
fn decode_html_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        rest = &rest[amp + 1..];
        let search_len = rest.len().min(MAX_HTML_ENTITY_NAME_LEN + 1);
        if let Some(semi) = rest.as_bytes()[..search_len]
            .iter()
            .position(|&b| b == b';')
        {
            let entity = &rest[..semi];
            if let Some(decoded) = resolve_html_entity(entity) {
                out.push_str(&decoded);
                rest = &rest[semi + 1..];
                continue;
            }
        }
        out.push('&');
    }
    out.push_str(rest);
    out
}

fn resolve_html_entity(entity: &str) -> Option<String> {
    if let Some(num) = entity.strip_prefix('#') {
        let code = if let Some(hex) = num.strip_prefix('x').or_else(|| num.strip_prefix('X')) {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            num.parse::<u32>().ok()?
        };
        let ch = char::from_u32(code)?;
        return Some(ch.to_string());
    }
    let ch = match entity {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => '\u{00A0}',
        "ndash" => '\u{2013}',
        "mdash" => '\u{2014}',
        "lsquo" => '\u{2018}',
        "rsquo" => '\u{2019}',
        "ldquo" => '\u{201C}',
        "rdquo" => '\u{201D}',
        "hellip" => '\u{2026}',
        "bull" => '\u{2022}',
        "middot" => '\u{00B7}',
        "copy" => '\u{00A9}',
        "reg" => '\u{00AE}',
        "trade" => '\u{2122}',
        "euro" => '\u{20AC}',
        "pound" => '\u{00A3}',
        "yen" => '\u{00A5}',
        "sect" => '\u{00A7}',
        "deg" => '\u{00B0}',
        "plusmn" => '\u{00B1}',
        "times" => '\u{00D7}',
        "divide" => '\u{00F7}',
        "frac14" => '\u{00BC}',
        "frac12" => '\u{00BD}',
        "frac34" => '\u{00BE}',
        "laquo" => '\u{00AB}',
        "raquo" => '\u{00BB}',
        "shy" => '\u{00AD}',
        "Agrave" => '\u{00C0}',
        "Aacute" => '\u{00C1}',
        "Acirc" => '\u{00C2}',
        "Atilde" => '\u{00C3}',
        "Auml" => '\u{00C4}',
        "Aring" => '\u{00C5}',
        "AElig" => '\u{00C6}',
        "Ccedil" => '\u{00C7}',
        "Egrave" => '\u{00C8}',
        "Eacute" => '\u{00C9}',
        "Ecirc" => '\u{00CA}',
        "Euml" => '\u{00CB}',
        "Igrave" => '\u{00CC}',
        "Iacute" => '\u{00CD}',
        "Icirc" => '\u{00CE}',
        "Iuml" => '\u{00CF}',
        "ETH" => '\u{00D0}',
        "Ntilde" => '\u{00D1}',
        "Ograve" => '\u{00D2}',
        "Oacute" => '\u{00D3}',
        "Ocirc" => '\u{00D4}',
        "Otilde" => '\u{00D5}',
        "Ouml" => '\u{00D6}',
        "Oslash" => '\u{00D8}',
        "Ugrave" => '\u{00D9}',
        "Uacute" => '\u{00DA}',
        "Ucirc" => '\u{00DB}',
        "Uuml" => '\u{00DC}',
        "Yacute" => '\u{00DD}',
        "THORN" => '\u{00DE}',
        "szlig" => '\u{00DF}',
        "agrave" => '\u{00E0}',
        "aacute" => '\u{00E1}',
        "acirc" => '\u{00E2}',
        "atilde" => '\u{00E3}',
        "auml" => '\u{00E4}',
        "aring" => '\u{00E5}',
        "aelig" => '\u{00E6}',
        "ccedil" => '\u{00E7}',
        "egrave" => '\u{00E8}',
        "eacute" => '\u{00E9}',
        "ecirc" => '\u{00EA}',
        "euml" => '\u{00EB}',
        "igrave" => '\u{00EC}',
        "iacute" => '\u{00ED}',
        "icirc" => '\u{00EE}',
        "iuml" => '\u{00EF}',
        "eth" => '\u{00F0}',
        "ntilde" => '\u{00F1}',
        "ograve" => '\u{00F2}',
        "oacute" => '\u{00F3}',
        "ocirc" => '\u{00F4}',
        "otilde" => '\u{00F5}',
        "ouml" => '\u{00F6}',
        "oslash" => '\u{00F8}',
        "ugrave" => '\u{00F9}',
        "uacute" => '\u{00FA}',
        "ucirc" => '\u{00FB}',
        "uuml" => '\u{00FC}',
        "yacute" => '\u{00FD}',
        "thorn" => '\u{00FE}',
        "yuml" => '\u{00FF}',
        _ => return None,
    };
    Some(ch.to_string())
}
