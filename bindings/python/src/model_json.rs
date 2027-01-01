//! Streaming, depth-bounded, byte-bounded deterministic JSON serialization
//! for `DocModel` and `EditCapability`.
//!
//! Serializes directly into a single bounded `Vec<u8>` buffer without ever
//! constructing an intermediate `serde_json::Value` DOM, failing closed with
//! `limit_exceeded` on the first write that would exceed the byte budget.

#![deny(unsafe_code)]

use std::io::Write;

use serde_json::{Map, Value};

use crate::errors::{limit_exceeded_error, ClassifiedError};

/// Maximum nested table recursion depth emitted by `model_json()`.
pub(crate) const MAX_MODEL_JSON_DEPTH: usize = 64;

/// Maximum UTF-8 byte length emitted by `model_json()`.
pub(crate) const MAX_MODEL_JSON_BYTES: usize = rwml::DEFAULT_MAX_EXPORT_BYTES;

/// Schema version for `Document.model_json()`.
pub(crate) const MODEL_JSON_SCHEMA_VERSION: u32 = 1;

pub(crate) fn format_as_str(format: rwml::DocumentFormat) -> &'static str {
    match format {
        rwml::DocumentFormat::Doc => "doc",
        rwml::DocumentFormat::Docx => "docx",
        rwml::DocumentFormat::Rtf => "rtf",
        _ => "unknown",
    }
}

pub(crate) fn read_only_reason_as_str(reason: &rwml::EditReadOnlyReason) -> &'static str {
    match reason {
        rwml::EditReadOnlyReason::LegacyDoc => "legacy_doc",
        rwml::EditReadOnlyReason::Rtf => "rtf",
        rwml::EditReadOnlyReason::IncompletePackage => "incomplete_package",
        rwml::EditReadOnlyReason::LossyOpcMetadata => "lossy_opc_metadata",
        _ => "unknown",
    }
}

struct BoundedJsonWriter {
    buf: Vec<u8>,
    max: usize,
    exceeded: bool,
}

impl BoundedJsonWriter {
    fn new(max: usize) -> Self {
        Self {
            buf: Vec::with_capacity(max.min(8192)),
            max,
            exceeded: false,
        }
    }

    fn limit_err(&self) -> ClassifiedError {
        let mut details = Map::new();
        details.insert("location".to_owned(), Value::String("output".to_owned()));
        details.insert("limit".to_owned(), Value::from(self.max));
        limit_exceeded_error(
            format!("model_json output exceeds the {}-byte limit", self.max),
            details,
        )
    }

    fn write_bytes(&mut self, bytes: &[u8]) -> Result<(), ClassifiedError> {
        if self.exceeded
            || self
                .buf
                .len()
                .checked_add(bytes.len())
                .is_none_or(|n| n > self.max)
        {
            self.exceeded = true;
            return Err(self.limit_err());
        }
        self.buf.extend_from_slice(bytes);
        Ok(())
    }

    fn write_raw(&mut self, s: &str) -> Result<(), ClassifiedError> {
        self.write_bytes(s.as_bytes())
    }

    fn write_escaped_str_inner(&mut self, s: &str) -> Result<(), ClassifiedError> {
        let bytes = s.as_bytes();
        let mut start = 0usize;
        for (i, &b) in bytes.iter().enumerate() {
            let esc: Option<&[u8]> = match b {
                b'"' => Some(b"\\\""),
                b'\\' => Some(b"\\\\"),
                0x08 => Some(b"\\b"),
                0x0C => Some(b"\\f"),
                b'\n' => Some(b"\\n"),
                b'\r' => Some(b"\\r"),
                b'\t' => Some(b"\\t"),
                0x00..=0x1F => None,
                _ => continue,
            };
            if start < i {
                self.write_bytes(&bytes[start..i])?;
            }
            if let Some(seq) = esc {
                self.write_bytes(seq)?;
            } else {
                const HEX: &[u8; 16] = b"0123456789abcdef";
                let seq = [
                    b'\\',
                    b'u',
                    b'0',
                    b'0',
                    HEX[(b >> 4) as usize],
                    HEX[(b & 0x0F) as usize],
                ];
                self.write_bytes(&seq)?;
            }
            start = i + 1;
        }
        if start < bytes.len() {
            self.write_bytes(&bytes[start..])?;
        }
        Ok(())
    }

    fn write_str(&mut self, s: &str) -> Result<(), ClassifiedError> {
        self.write_bytes(b"\"")?;
        self.write_escaped_str_inner(s)?;
        self.write_bytes(b"\"")
    }

    fn write_opt_str(&mut self, s: Option<&str>) -> Result<(), ClassifiedError> {
        match s {
            Some(v) => self.write_str(v),
            None => self.write_raw("null"),
        }
    }

    fn write_bool(&mut self, v: bool) -> Result<(), ClassifiedError> {
        self.write_raw(if v { "true" } else { "false" })
    }

    fn write_opt_bool(&mut self, v: Option<bool>) -> Result<(), ClassifiedError> {
        match v {
            Some(b) => self.write_bool(b),
            None => self.write_raw("null"),
        }
    }

    fn write_u64(&mut self, v: u64) -> Result<(), ClassifiedError> {
        serde_json::to_writer(&mut *self, &v).map_err(|_| self.limit_err())
    }

    fn write_i64(&mut self, v: i64) -> Result<(), ClassifiedError> {
        serde_json::to_writer(&mut *self, &v).map_err(|_| self.limit_err())
    }

    fn write_opt_u64(&mut self, v: Option<u64>) -> Result<(), ClassifiedError> {
        match v {
            Some(n) => self.write_u64(n),
            None => self.write_raw("null"),
        }
    }

    fn write_opt_i64(&mut self, v: Option<i64>) -> Result<(), ClassifiedError> {
        match v {
            Some(n) => self.write_i64(n),
            None => self.write_raw("null"),
        }
    }

    fn write_f32(&mut self, v: f32) -> Result<(), ClassifiedError> {
        if v.is_finite() {
            serde_json::to_writer(&mut *self, &v).map_err(|_| self.limit_err())
        } else {
            self.write_raw("null")
        }
    }

    fn write_opt_f32(&mut self, v: Option<f32>) -> Result<(), ClassifiedError> {
        match v {
            Some(f) => self.write_f32(f),
            None => self.write_raw("null"),
        }
    }

    fn write_f64(&mut self, v: f64) -> Result<(), ClassifiedError> {
        if v.is_finite() {
            serde_json::to_writer(&mut *self, &v).map_err(|_| self.limit_err())
        } else {
            self.write_raw("null")
        }
    }

    fn write_field_key(&mut self, first: &mut bool, key: &str) -> Result<(), ClassifiedError> {
        if !*first {
            self.write_bytes(b",")?;
        }
        *first = false;
        self.write_str(key)?;
        self.write_bytes(b":")
    }

    fn finish(self) -> Result<String, ClassifiedError> {
        String::from_utf8(self.buf).map_err(|_| {
            let mut details = Map::new();
            details.insert("location".to_owned(), Value::String("output".to_owned()));
            limit_exceeded_error("model_json produced invalid UTF-8".to_owned(), details)
        })
    }
}

impl Write for BoundedJsonWriter {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        if self.exceeded
            || self
                .buf
                .len()
                .checked_add(data.len())
                .is_none_or(|n| n > self.max)
        {
            self.exceeded = true;
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                "model_json output limit exceeded",
            ));
        }
        self.buf.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn serialize_edit_capability(cap: &rwml::EditCapability) -> String {
    let mut w = BoundedJsonWriter::new(64 * 1024);
    let _ = w.write_raw("{\"package_preserving\":");
    let _ = w.write_bool(cap.package_preserving);
    let _ = w.write_raw(",\"read_only_reasons\":[");
    for (idx, reason) in cap.read_only_reasons.iter().enumerate() {
        if idx > 0 {
            let _ = w.write_bytes(b",");
        }
        let _ = w.write_str(read_only_reason_as_str(reason));
    }
    let _ = w.write_raw("]}");
    w.finish()
        .unwrap_or_else(|_| "{\"package_preserving\":false,\"read_only_reasons\":[]}".to_owned())
}

fn align_str(align: rwml::Align) -> &'static str {
    match align {
        rwml::Align::Left => "left",
        rwml::Align::Center => "center",
        rwml::Align::Right => "right",
        rwml::Align::Justify => "justify",
    }
}

fn vert_align_str(align: rwml::VertAlign) -> &'static str {
    match align {
        rwml::VertAlign::Baseline => "baseline",
        rwml::VertAlign::Super => "super",
        rwml::VertAlign::Sub => "sub",
    }
}

fn vcell_str(vcell: rwml::VCell) -> &'static str {
    match vcell {
        rwml::VCell::Top => "top",
        rwml::VCell::Center => "center",
        rwml::VCell::Bottom => "bottom",
    }
}

fn write_color(
    w: &mut BoundedJsonWriter,
    color: Option<rwml::Color>,
) -> Result<(), ClassifiedError> {
    match color {
        Some(c) => {
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            let buf = [
                b'"',
                b'#',
                HEX[(c.r >> 4) as usize],
                HEX[(c.r & 0x0F) as usize],
                HEX[(c.g >> 4) as usize],
                HEX[(c.g & 0x0F) as usize],
                HEX[(c.b >> 4) as usize],
                HEX[(c.b & 0x0F) as usize],
                b'"',
            ];
            w.write_bytes(&buf)
        }
        None => w.write_raw("null"),
    }
}

fn write_image_meta(
    w: &mut BoundedJsonWriter,
    img: &rwml::Image,
    include_kind: bool,
) -> Result<(), ClassifiedError> {
    w.write_bytes(b"{")?;
    let mut first = true;
    if include_kind {
        w.write_field_key(&mut first, "kind")?;
        w.write_str("image")?;
    }
    w.write_field_key(&mut first, "alt")?;
    w.write_opt_str(img.alt.as_deref())?;
    w.write_field_key(&mut first, "mime")?;
    w.write_opt_str(img.mime.as_deref())?;
    w.write_field_key(&mut first, "width_px")?;
    w.write_opt_u64(img.width_px.map(u64::from))?;
    w.write_field_key(&mut first, "height_px")?;
    w.write_opt_u64(img.height_px.map(u64::from))?;
    w.write_field_key(&mut first, "has_bytes")?;
    w.write_bool(img.bytes.is_some())?;
    w.write_field_key(&mut first, "byte_length")?;
    w.write_u64(img.bytes.as_ref().map_or(0, Vec::len) as u64)?;
    w.write_field_key(&mut first, "rotation_degrees")?;
    w.write_opt_i64(img.rotation_degrees.map(i64::from))?;
    w.write_bytes(b"}")
}

fn write_field_role(
    w: &mut BoundedJsonWriter,
    role: &rwml::FieldRole,
) -> Result<(), ClassifiedError> {
    match role {
        rwml::FieldRole::None => w.write_raw("null"),
        rwml::FieldRole::Hyperlink { url } => {
            w.write_raw("{\"kind\":\"hyperlink\",\"url\":")?;
            w.write_str(url)?;
            w.write_bytes(b"}")
        }
        rwml::FieldRole::Simple { instruction } => {
            w.write_raw("{\"kind\":\"simple\",\"instruction\":")?;
            w.write_str(instruction)?;
            w.write_bytes(b"}")
        }
        rwml::FieldRole::Other => w.write_raw("{\"kind\":\"other\"}"),
    }
}

fn write_run(w: &mut BoundedJsonWriter, run: &rwml::Run) -> Result<(), ClassifiedError> {
    w.write_raw("{\"text\":")?;
    w.write_str(&run.text)?;
    w.write_raw(",\"props\":{\"bold\":")?;
    w.write_bool(run.props.bold)?;
    w.write_raw(",\"italic\":")?;
    w.write_bool(run.props.italic)?;
    w.write_raw(",\"underline\":")?;
    w.write_bool(run.props.underline)?;
    w.write_raw(",\"strike\":")?;
    w.write_bool(run.props.strike)?;
    w.write_raw(",\"hidden\":")?;
    w.write_bool(run.props.hidden)?;
    w.write_raw(",\"font\":")?;
    w.write_opt_str(run.props.font.as_deref())?;
    w.write_raw(",\"size_half_pt\":")?;
    w.write_opt_u64(run.props.size_half_pt.map(u64::from))?;
    w.write_raw(",\"color\":")?;
    write_color(w, run.props.color)?;
    w.write_raw(",\"highlight\":")?;
    w.write_opt_str(run.props.highlight.as_deref())?;
    w.write_raw(",\"vert_align\":")?;
    w.write_str(vert_align_str(run.props.vert_align))?;
    w.write_raw(",\"small_caps\":")?;
    w.write_bool(run.props.small_caps)?;
    w.write_raw(",\"caps\":")?;
    w.write_bool(run.props.caps)?;
    w.write_raw(",\"rtl\":")?;
    w.write_bool(run.props.rtl)?;
    w.write_raw("},\"field\":")?;
    write_field_role(w, &run.field)?;
    w.write_raw(",\"image\":")?;
    match &run.image {
        Some(img) => write_image_meta(w, img, false)?,
        None => w.write_raw("null")?,
    }
    w.write_bytes(b"}")
}

fn write_paragraph(w: &mut BoundedJsonWriter, p: &rwml::Paragraph) -> Result<(), ClassifiedError> {
    w.write_raw("{\"kind\":\"paragraph\",\"text\":\"")?;
    for run in &p.runs {
        w.write_escaped_str_inner(&run.text)?;
    }
    w.write_raw("\",\"props\":{\"style_id\":")?;
    w.write_opt_str(p.props.style_id.as_deref())?;
    w.write_raw(",\"style_name\":")?;
    w.write_opt_str(p.props.style_name.as_deref())?;
    w.write_raw(",\"heading_level\":")?;
    w.write_opt_u64(p.props.heading_level.map(u64::from))?;
    w.write_raw(",\"align\":")?;
    w.write_str(align_str(p.props.align))?;
    w.write_raw(",\"outline_level\":")?;
    w.write_opt_u64(p.props.outline_level.map(u64::from))?;
    w.write_raw(",\"list\":")?;
    match &p.props.list {
        Some(l) => {
            w.write_raw("{\"level\":")?;
            w.write_u64(u64::from(l.level))?;
            w.write_raw(",\"ordered\":")?;
            w.write_bool(l.ordered)?;
            w.write_raw(",\"label\":")?;
            w.write_str(&l.label)?;
            w.write_bytes(b"}")?;
        }
        None => w.write_raw("null")?,
    }
    w.write_raw(",\"spacing\":{\"before_pt\":")?;
    w.write_opt_f32(p.props.spacing.before_pt)?;
    w.write_raw(",\"after_pt\":")?;
    w.write_opt_f32(p.props.spacing.after_pt)?;
    w.write_raw(",\"line_pct\":")?;
    w.write_opt_f32(p.props.spacing.line_pct)?;
    w.write_raw("},\"indent\":{\"left_pt\":")?;
    w.write_opt_f32(p.props.indent.left_pt)?;
    w.write_raw(",\"right_pt\":")?;
    w.write_opt_f32(p.props.indent.right_pt)?;
    w.write_raw(",\"first_line_pt\":")?;
    w.write_opt_f32(p.props.indent.first_line_pt)?;
    w.write_raw(",\"hanging_pt\":")?;
    w.write_opt_f32(p.props.indent.hanging_pt)?;
    w.write_raw("},\"shading\":")?;
    write_color(w, p.props.shading)?;
    w.write_raw(",\"page_break_before\":")?;
    w.write_bool(p.props.page_break_before)?;
    w.write_raw(",\"bidi\":")?;
    w.write_bool(p.props.bidi)?;
    w.write_raw("},\"runs\":[")?;
    for (idx, run) in p.runs.iter().enumerate() {
        if idx > 0 {
            w.write_bytes(b",")?;
        }
        write_run(w, run)?;
    }
    w.write_raw("]}")
}

fn write_page_setup(
    w: &mut BoundedJsonWriter,
    page: &rwml::PageSetup,
) -> Result<(), ClassifiedError> {
    w.write_raw("{\"width_pt\":")?;
    w.write_f32(page.width_pt)?;
    w.write_raw(",\"height_pt\":")?;
    w.write_f32(page.height_pt)?;
    w.write_raw(",\"margin_pt\":")?;
    w.write_f32(page.margin_pt)?;
    w.write_raw(",\"margin_left_pt\":")?;
    w.write_opt_f32(page.margin_left_pt)?;
    w.write_raw(",\"margin_right_pt\":")?;
    w.write_opt_f32(page.margin_right_pt)?;
    w.write_raw(",\"margin_top_pt\":")?;
    w.write_opt_f32(page.margin_top_pt)?;
    w.write_raw(",\"margin_bottom_pt\":")?;
    w.write_opt_f32(page.margin_bottom_pt)?;
    w.write_raw(",\"landscape\":")?;
    w.write_bool(page.landscape)?;
    w.write_bytes(b"}")
}

fn write_blocks(
    w: &mut BoundedJsonWriter,
    blocks: &[rwml::Block],
    depth: usize,
) -> Result<(), ClassifiedError> {
    if depth > MAX_MODEL_JSON_DEPTH {
        let mut details = Map::new();
        details.insert("location".to_owned(), Value::String("output".to_owned()));
        details.insert("max_depth".to_owned(), Value::from(MAX_MODEL_JSON_DEPTH));
        return Err(limit_exceeded_error(
            format!("model_json exceeded maximum table nesting depth ({MAX_MODEL_JSON_DEPTH})"),
            details,
        ));
    }

    w.write_bytes(b"[")?;
    for (idx, block) in blocks.iter().enumerate() {
        if idx > 0 {
            w.write_bytes(b",")?;
        }
        match block {
            rwml::Block::Paragraph(p) => write_paragraph(w, p)?,
            rwml::Block::Table(t) => {
                w.write_raw("{\"kind\":\"table\",\"header_rows\":")?;
                w.write_u64(t.header_rows as u64)?;
                w.write_raw(",\"col_widths_pct\":[")?;
                for (cidx, &cw) in t.col_widths_pct.iter().enumerate() {
                    if cidx > 0 {
                        w.write_bytes(b",")?;
                    }
                    w.write_f32(cw)?;
                }
                w.write_raw("],\"width_pct\":")?;
                w.write_opt_f32(t.width_pct)?;
                w.write_raw(",\"fixed_layout\":")?;
                w.write_bool(t.fixed_layout)?;
                w.write_raw(",\"align\":")?;
                w.write_opt_str(t.align.map(align_str))?;
                w.write_raw(",\"bidi_visual\":")?;
                w.write_bool(t.bidi_visual)?;
                w.write_raw(",\"rows\":[")?;
                for (ridx, row) in t.rows.iter().enumerate() {
                    if ridx > 0 {
                        w.write_bytes(b",")?;
                    }
                    w.write_raw("{\"cells\":[")?;
                    for (cell_idx, cell) in row.cells.iter().enumerate() {
                        if cell_idx > 0 {
                            w.write_bytes(b",")?;
                        }
                        w.write_raw("{\"blocks\":")?;
                        write_blocks(w, &cell.blocks, depth + 1)?;
                        w.write_raw(",\"row_span\":")?;
                        w.write_u64(u64::from(cell.row_span))?;
                        w.write_raw(",\"col_span\":")?;
                        w.write_u64(u64::from(cell.col_span))?;
                        w.write_raw(",\"is_header\":")?;
                        w.write_bool(cell.is_header)?;
                        w.write_raw(",\"shading\":")?;
                        write_color(w, cell.shading)?;
                        w.write_raw(",\"valign\":")?;
                        w.write_str(vcell_str(cell.valign))?;
                        w.write_raw(",\"width_pct\":")?;
                        w.write_opt_f32(cell.width_pct)?;
                        w.write_bytes(b"}")?;
                    }
                    w.write_raw("]}")?;
                }
                w.write_raw("]}")?;
            }
            rwml::Block::Image(img) => write_image_meta(w, img, true)?,
            rwml::Block::Chart(c) => {
                w.write_raw("{\"kind\":\"chart\",\"chart_kind\":")?;
                w.write_str(&format!("{:?}", c.kind))?;
                w.write_raw(",\"title\":")?;
                w.write_opt_str(c.title.as_deref())?;
                w.write_raw(",\"categories\":[")?;
                for (cidx, cat) in c.categories.iter().enumerate() {
                    if cidx > 0 {
                        w.write_bytes(b",")?;
                    }
                    w.write_str(cat)?;
                }
                w.write_raw("],\"series\":[")?;
                for (sidx, s) in c.series.iter().enumerate() {
                    if sidx > 0 {
                        w.write_bytes(b",")?;
                    }
                    w.write_raw("{\"name\":")?;
                    w.write_str(&s.name)?;
                    w.write_raw(",\"values\":[")?;
                    for (vidx, &v) in s.values.iter().enumerate() {
                        if vidx > 0 {
                            w.write_bytes(b",")?;
                        }
                        w.write_f64(v)?;
                    }
                    w.write_raw("],\"bubble_sizes\":[")?;
                    for (bidx, &v) in s.bubble_sizes.iter().enumerate() {
                        if bidx > 0 {
                            w.write_bytes(b",")?;
                        }
                        w.write_f64(v)?;
                    }
                    w.write_raw("]}")?;
                }
                w.write_raw("],\"width_px\":")?;
                w.write_opt_u64(c.width_px.map(u64::from))?;
                w.write_raw(",\"height_px\":")?;
                w.write_opt_u64(c.height_px.map(u64::from))?;
                w.write_raw(",\"alt\":")?;
                w.write_opt_str(c.alt.as_deref())?;
                w.write_bytes(b"}")?;
            }
            rwml::Block::PageBreak => w.write_raw("{\"kind\":\"page_break\"}")?,
            rwml::Block::SectionBreak(s) => {
                w.write_raw("{\"kind\":\"section_break\",\"section_break\":")?;
                match s.section_break {
                    Some(k) => w.write_str(&format!("{k:?}"))?,
                    None => w.write_raw("null")?,
                }
                w.write_raw(",\"page\":")?;
                write_page_setup(w, &s.page)?;
                w.write_raw(",\"title_page\":")?;
                w.write_bool(s.title_page)?;
                w.write_raw(",\"page_numbers\":")?;
                w.write_bool(s.page_numbers)?;
                w.write_raw(",\"columns\":")?;
                w.write_opt_u64(s.columns.map(u64::from))?;
                w.write_bytes(b"}")?;
            }
        }
    }
    w.write_bytes(b"]")
}

fn write_anchor(
    w: &mut BoundedJsonWriter,
    anchor: &Option<rwml::TextAnchor>,
) -> Result<(), ClassifiedError> {
    match anchor {
        Some(a) => {
            w.write_raw("{\"id\":")?;
            w.write_str(&a.id)?;
            w.write_raw(",\"text\":")?;
            w.write_str(&a.text)?;
            w.write_bytes(b"}")
        }
        None => w.write_raw("null"),
    }
}

fn field_kind_str(kind: &rwml::FieldKind) -> &str {
    match kind {
        rwml::FieldKind::Hyperlink => "HYPERLINK",
        rwml::FieldKind::Page => "PAGE",
        rwml::FieldKind::Toc => "TOC",
        rwml::FieldKind::Filename => "FILENAME",
        rwml::FieldKind::MergeField => "MERGEFIELD",
        rwml::FieldKind::Ref => "REF",
        rwml::FieldKind::PageRef => "PAGEREF",
        rwml::FieldKind::NoteRef => "NOTEREF",
        rwml::FieldKind::TocEntry => "TC",
        rwml::FieldKind::Sequence => "SEQ",
        rwml::FieldKind::DocumentInfo(name)
        | rwml::FieldKind::Dynamic(name)
        | rwml::FieldKind::InsertedContent(name)
        | rwml::FieldKind::MailMerge(name)
        | rwml::FieldKind::ReferenceIndex(name)
        | rwml::FieldKind::Numbering(name)
        | rwml::FieldKind::DocumentStructure(name)
        | rwml::FieldKind::Display(name)
        | rwml::FieldKind::Action(name)
        | rwml::FieldKind::Compatibility(name)
        | rwml::FieldKind::Barcode(name)
        | rwml::FieldKind::FormField(name)
        | rwml::FieldKind::Unknown(name) => name.as_str(),
    }
}

fn note_kind_str(kind: rwml::NoteKind) -> &'static str {
    match kind {
        rwml::NoteKind::Footnote => "footnote",
        rwml::NoteKind::Endnote => "endnote",
    }
}

fn header_footer_kind_str(kind: rwml::HeaderFooterKind) -> &'static str {
    match kind {
        rwml::HeaderFooterKind::Header => "header",
        rwml::HeaderFooterKind::Footer => "footer",
        rwml::HeaderFooterKind::EvenPageHeader => "even_page_header",
        rwml::HeaderFooterKind::OddPageHeader => "odd_page_header",
        rwml::HeaderFooterKind::EvenPageFooter => "even_page_footer",
        rwml::HeaderFooterKind::OddPageFooter => "odd_page_footer",
        rwml::HeaderFooterKind::FirstPageHeader => "first_page_header",
        rwml::HeaderFooterKind::FirstPageFooter => "first_page_footer",
        rwml::HeaderFooterKind::Unknown => "unknown",
    }
}

fn write_core_properties(
    w: &mut BoundedJsonWriter,
    core: &rwml::CoreProperties,
) -> Result<(), ClassifiedError> {
    let entries: [(&str, Option<&str>); 13] = [
        ("title", core.title.as_deref()),
        ("subject", core.subject.as_deref()),
        ("creator", core.creator.as_deref()),
        ("description", core.description.as_deref()),
        ("keywords", core.keywords.as_deref()),
        ("category", core.category.as_deref()),
        ("content_status", core.content_status.as_deref()),
        ("last_modified_by", core.last_modified_by.as_deref()),
        ("created", core.created.as_deref()),
        ("modified", core.modified.as_deref()),
        ("last_printed", core.last_printed.as_deref()),
        ("revision", core.revision.as_deref()),
        ("version", core.version.as_deref()),
    ];
    w.write_bytes(b"{")?;
    let mut first = true;
    for (k, v) in entries {
        w.write_field_key(&mut first, k)?;
        w.write_opt_str(v)?;
    }
    w.write_bytes(b"}")
}

/// Serialize `DocModel` and document annotations into bounded, deterministic JSON.
pub(crate) fn serialize_document_model(doc: &rwml::Document) -> Result<String, ClassifiedError> {
    serialize_document_model_with_max_bytes(doc, MAX_MODEL_JSON_BYTES)
}

/// Serialize `DocModel` and document annotations with an explicit maximum UTF-8 byte ceiling.
pub(crate) fn serialize_document_model_with_max_bytes(
    doc: &rwml::Document,
    max_bytes: usize,
) -> Result<String, ClassifiedError> {
    let report = doc.report();
    let model = doc.model();
    let core = doc.core_properties();

    let mut w = BoundedJsonWriter::new(max_bytes);
    w.write_raw("{\"schema_version\":")?;
    w.write_u64(u64::from(MODEL_JSON_SCHEMA_VERSION))?;
    w.write_raw(",\"format\":")?;
    w.write_str(format_as_str(report.format))?;

    w.write_raw(",\"meta\":{\"codepage\":")?;
    w.write_u64(u64::from(model.meta.codepage))?;
    w.write_raw(",\"lid\":")?;
    w.write_u64(u64::from(model.meta.lid))?;
    w.write_raw(",\"stats\":{\"paragraphs\":")?;
    w.write_u64(u64::from(model.meta.stats.paragraphs))?;
    w.write_raw(",\"tables\":")?;
    w.write_u64(u64::from(model.meta.stats.tables))?;
    w.write_raw(",\"figures\":")?;
    w.write_u64(u64::from(model.meta.stats.figures))?;
    w.write_raw(",\"text_chars\":")?;
    w.write_u64(model.meta.stats.text_chars as u64)?;
    w.write_raw("}}")?;

    w.write_raw(",\"core_properties\":")?;
    write_core_properties(&mut w, &core)?;

    w.write_raw(",\"custom_properties\":{")?;
    for (idx, (k, v)) in model.custom_properties.iter().enumerate() {
        if idx > 0 {
            w.write_bytes(b",")?;
        }
        w.write_str(k)?;
        w.write_bytes(b":")?;
        w.write_str(v)?;
    }
    w.write_bytes(b"}")?;

    w.write_raw(",\"page_setup\":")?;
    write_page_setup(&mut w, &model.setup.page)?;

    w.write_raw(",\"blocks\":")?;
    write_blocks(&mut w, &model.blocks, 0)?;

    w.write_raw(",\"fields\":[")?;
    for (idx, f) in doc.fields().into_iter().enumerate() {
        if idx > 0 {
            w.write_bytes(b",")?;
        }
        w.write_raw("{\"kind\":")?;
        w.write_str(field_kind_str(&f.kind))?;
        w.write_raw(",\"instruction\":")?;
        w.write_str(&f.instruction)?;
        w.write_raw(",\"result\":")?;
        w.write_str(&f.result)?;
        w.write_raw(",\"computed_result\":")?;
        w.write_opt_str(f.computed_result.as_deref())?;
        w.write_bytes(b"}")?;
    }
    w.write_bytes(b"]")?;

    w.write_raw(",\"notes\":[")?;
    for (idx, n) in doc.notes().into_iter().enumerate() {
        if idx > 0 {
            w.write_bytes(b",")?;
        }
        w.write_raw("{\"id\":")?;
        w.write_str(&n.id)?;
        w.write_raw(",\"kind\":")?;
        w.write_str(note_kind_str(n.kind))?;
        w.write_raw(",\"text\":")?;
        w.write_str(&n.text)?;
        w.write_raw(",\"anchor\":")?;
        write_anchor(&mut w, &n.anchor)?;
        w.write_bytes(b"}")?;
    }
    w.write_bytes(b"]")?;

    w.write_raw(",\"comments\":[")?;
    for (idx, c) in doc.comments().into_iter().enumerate() {
        if idx > 0 {
            w.write_bytes(b",")?;
        }
        w.write_raw("{\"id\":")?;
        w.write_str(&c.id)?;
        w.write_raw(",\"author\":")?;
        w.write_opt_str(c.author.as_deref())?;
        w.write_raw(",\"initials\":")?;
        w.write_opt_str(c.initials.as_deref())?;
        w.write_raw(",\"date\":")?;
        w.write_opt_str(c.date.as_deref())?;
        w.write_raw(",\"parent_comment_id\":")?;
        w.write_opt_str(c.parent_comment_id.as_deref())?;
        w.write_raw(",\"text\":")?;
        w.write_str(&c.text)?;
        w.write_raw(",\"anchor\":")?;
        write_anchor(&mut w, &c.anchor)?;
        w.write_raw(",\"resolved\":")?;
        w.write_opt_bool(c.resolved)?;
        w.write_bytes(b"}")?;
    }
    w.write_bytes(b"]")?;

    w.write_raw(",\"header_footers\":[")?;
    for (idx, hf) in doc.header_footers().into_iter().enumerate() {
        if idx > 0 {
            w.write_bytes(b",")?;
        }
        w.write_raw("{\"id\":")?;
        w.write_str(&hf.id)?;
        w.write_raw(",\"kind\":")?;
        w.write_str(header_footer_kind_str(hf.kind))?;
        w.write_raw(",\"section\":")?;
        w.write_opt_u64(hf.section.map(|s| s as u64))?;
        w.write_raw(",\"text\":")?;
        w.write_str(&hf.text)?;
        w.write_bytes(b"}")?;
    }
    w.write_bytes(b"]")?;

    w.write_raw(",\"text_boxes\":[")?;
    for (idx, tb) in doc.text_boxes().into_iter().enumerate() {
        if idx > 0 {
            w.write_bytes(b",")?;
        }
        w.write_raw("{\"id\":")?;
        w.write_str(&tb.id)?;
        w.write_raw(",\"text\":")?;
        w.write_str(&tb.text)?;
        w.write_raw(",\"anchor\":")?;
        write_anchor(&mut w, &tb.anchor)?;
        w.write_bytes(b"}")?;
    }
    w.write_bytes(b"]")?;

    w.write_raw(",\"images\":[")?;
    for (idx, img) in doc.images().iter().enumerate() {
        if idx > 0 {
            w.write_bytes(b",")?;
        }
        w.write_raw("{\"index\":")?;
        w.write_u64(idx as u64)?;
        w.write_raw(",\"alt\":")?;
        w.write_opt_str(img.alt.as_deref())?;
        w.write_raw(",\"mime\":")?;
        w.write_opt_str(img.mime.as_deref())?;
        w.write_raw(",\"width_px\":")?;
        w.write_opt_u64(img.width_px.map(u64::from))?;
        w.write_raw(",\"height_px\":")?;
        w.write_opt_u64(img.height_px.map(u64::from))?;
        w.write_raw(",\"byte_length\":")?;
        w.write_u64(img.bytes.as_ref().map_or(0, Vec::len) as u64)?;
        w.write_bytes(b"}")?;
    }
    w.write_raw("]}")?;

    w.finish()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn serializes_authored_model_and_enforces_depth_and_byte_limits() {
        let model = rwml::DocBuilder::new()
            .title("Spec \"quoted\"\nline\t\\end")
            .paragraph("Hello world")
            .build();
        let bytes = rwml::try_write_docx(&model).unwrap();
        let doc = rwml::Document::open(&bytes).unwrap();
        let raw = serialize_document_model(&doc).unwrap();
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["schema_version"], 1);
        assert_eq!(parsed["format"], "docx");
        assert_eq!(
            parsed["core_properties"]["title"],
            "Spec \"quoted\"\nline\t\\end"
        );
        assert_eq!(parsed["blocks"][0]["kind"], "paragraph");
        assert_eq!(parsed["blocks"][0]["text"], "Hello world");

        // Verify control character JSON escaping directly on the streaming writer.
        let mut esc_w = BoundedJsonWriter::new(1024);
        esc_w.write_str("a\x01\x08\x0c\n\r\t\"\\b").unwrap();
        let esc_json = esc_w.finish().unwrap();
        assert_eq!(
            serde_json::from_str::<String>(&esc_json).unwrap(),
            "a\x01\x08\x0c\n\r\t\"\\b"
        );

        // Verify streaming byte limit aborts immediately without full allocation.
        let small_err = serialize_document_model_with_max_bytes(&doc, 128).unwrap_err();
        assert_eq!(small_err.kind, "limit_exceeded");

        // Verify depth limit fails closed.
        let mut block = rwml::Block::Paragraph(rwml::Paragraph::default());
        for _ in 0..=MAX_MODEL_JSON_DEPTH {
            block = rwml::Block::Table(rwml::Table {
                rows: vec![rwml::Row {
                    cells: vec![rwml::Cell {
                        blocks: vec![block],
                        ..Default::default()
                    }],
                }],
                ..Default::default()
            });
        }
        let mut w = BoundedJsonWriter::new(MAX_MODEL_JSON_BYTES);
        let err = write_blocks(&mut w, &[block], 0).unwrap_err();
        assert_eq!(err.kind, "limit_exceeded");
    }
}
