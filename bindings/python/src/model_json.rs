//! Bounded, deterministic JSON serialization for `DocModel` and `EditCapability`.

#![deny(unsafe_code)]

use serde_json::{json, Map, Value};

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

pub(crate) fn serialize_edit_capability(cap: &rwml::EditCapability) -> String {
    let reasons: Vec<&'static str> = cap
        .read_only_reasons
        .iter()
        .map(read_only_reason_as_str)
        .collect();
    json!({
        "package_preserving": cap.package_preserving,
        "read_only_reasons": reasons,
    })
    .to_string()
}

fn finite_f32(v: f32) -> Value {
    if v.is_finite() {
        json!(v)
    } else {
        Value::Null
    }
}

fn opt_finite_f32(v: Option<f32>) -> Value {
    v.map_or(Value::Null, finite_f32)
}

fn finite_f64(v: f64) -> Value {
    if v.is_finite() {
        json!(v)
    } else {
        Value::Null
    }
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

fn color_value(color: Option<rwml::Color>) -> Value {
    match color {
        Some(c) => Value::String(format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)),
        None => Value::Null,
    }
}

fn serialize_image_meta(img: &rwml::Image) -> Value {
    json!({
        "alt": img.alt,
        "mime": img.mime,
        "width_px": img.width_px,
        "height_px": img.height_px,
        "has_bytes": img.bytes.is_some(),
        "byte_length": img.bytes.as_ref().map_or(0, Vec::len),
        "rotation_degrees": img.rotation_degrees,
    })
}

fn serialize_field_role(role: &rwml::FieldRole) -> Value {
    match role {
        rwml::FieldRole::None => Value::Null,
        rwml::FieldRole::Hyperlink { url } => json!({ "kind": "hyperlink", "url": url }),
        rwml::FieldRole::Simple { instruction } => {
            json!({ "kind": "simple", "instruction": instruction })
        }
        rwml::FieldRole::Other => json!({ "kind": "other" }),
    }
}

fn serialize_run(run: &rwml::Run) -> Value {
    json!({
        "text": run.text,
        "props": {
            "bold": run.props.bold,
            "italic": run.props.italic,
            "underline": run.props.underline,
            "strike": run.props.strike,
            "hidden": run.props.hidden,
            "font": run.props.font,
            "size_half_pt": run.props.size_half_pt,
            "color": color_value(run.props.color),
            "highlight": run.props.highlight,
            "vert_align": vert_align_str(run.props.vert_align),
            "small_caps": run.props.small_caps,
            "caps": run.props.caps,
            "rtl": run.props.rtl,
        },
        "field": serialize_field_role(&run.field),
        "image": run.image.as_ref().map(serialize_image_meta),
    })
}

fn serialize_paragraph(p: &rwml::Paragraph) -> Value {
    let list = p.props.list.as_ref().map(|l| {
        json!({
            "level": l.level,
            "ordered": l.ordered,
            "label": l.label,
        })
    });
    let runs: Vec<Value> = p.runs.iter().map(serialize_run).collect();
    json!({
        "kind": "paragraph",
        "text": p.text(),
        "props": {
            "style_id": p.props.style_id,
            "style_name": p.props.style_name,
            "heading_level": p.props.heading_level,
            "align": align_str(p.props.align),
            "outline_level": p.props.outline_level,
            "list": list,
            "spacing": {
                "before_pt": opt_finite_f32(p.props.spacing.before_pt),
                "after_pt": opt_finite_f32(p.props.spacing.after_pt),
                "line_pct": opt_finite_f32(p.props.spacing.line_pct),
            },
            "indent": {
                "left_pt": opt_finite_f32(p.props.indent.left_pt),
                "right_pt": opt_finite_f32(p.props.indent.right_pt),
                "first_line_pt": opt_finite_f32(p.props.indent.first_line_pt),
                "hanging_pt": opt_finite_f32(p.props.indent.hanging_pt),
            },
            "shading": color_value(p.props.shading),
            "page_break_before": p.props.page_break_before,
            "bidi": p.props.bidi,
        },
        "runs": runs,
    })
}

fn serialize_page_setup(page: &rwml::PageSetup) -> Value {
    json!({
        "width_pt": finite_f32(page.width_pt),
        "height_pt": finite_f32(page.height_pt),
        "margin_pt": finite_f32(page.margin_pt),
        "margin_left_pt": opt_finite_f32(page.margin_left_pt),
        "margin_right_pt": opt_finite_f32(page.margin_right_pt),
        "margin_top_pt": opt_finite_f32(page.margin_top_pt),
        "margin_bottom_pt": opt_finite_f32(page.margin_bottom_pt),
        "landscape": page.landscape,
    })
}

fn serialize_blocks(blocks: &[rwml::Block], depth: usize) -> Result<Vec<Value>, ClassifiedError> {
    if depth > MAX_MODEL_JSON_DEPTH {
        let mut details = Map::new();
        details.insert("location".to_owned(), Value::String("output".to_owned()));
        details.insert("max_depth".to_owned(), Value::from(MAX_MODEL_JSON_DEPTH));
        return Err(limit_exceeded_error(
            format!("model_json exceeded maximum table nesting depth ({MAX_MODEL_JSON_DEPTH})"),
            details,
        ));
    }

    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let val = match block {
            rwml::Block::Paragraph(p) => serialize_paragraph(p),
            rwml::Block::Table(t) => {
                let mut rows = Vec::with_capacity(t.rows.len());
                for row in &t.rows {
                    let mut cells = Vec::with_capacity(row.cells.len());
                    for cell in &row.cells {
                        let cell_blocks = serialize_blocks(&cell.blocks, depth + 1)?;
                        cells.push(json!({
                            "blocks": cell_blocks,
                            "row_span": cell.row_span,
                            "col_span": cell.col_span,
                            "is_header": cell.is_header,
                            "shading": color_value(cell.shading),
                            "valign": vcell_str(cell.valign),
                            "width_pct": opt_finite_f32(cell.width_pct),
                        }));
                    }
                    rows.push(json!({ "cells": cells }));
                }
                let col_widths: Vec<Value> =
                    t.col_widths_pct.iter().copied().map(finite_f32).collect();
                json!({
                    "kind": "table",
                    "header_rows": t.header_rows,
                    "col_widths_pct": col_widths,
                    "width_pct": opt_finite_f32(t.width_pct),
                    "fixed_layout": t.fixed_layout,
                    "align": t.align.map(align_str),
                    "bidi_visual": t.bidi_visual,
                    "rows": rows,
                })
            }
            rwml::Block::Image(img) => {
                let mut obj = serialize_image_meta(img);
                if let Value::Object(ref mut map) = obj {
                    map.insert("kind".to_owned(), Value::String("image".to_owned()));
                }
                obj
            }
            rwml::Block::Chart(c) => {
                let series: Vec<Value> = c
                    .series
                    .iter()
                    .map(|s| {
                        json!({
                            "name": s.name,
                            "values": s.values.iter().copied().map(finite_f64).collect::<Vec<_>>(),
                            "bubble_sizes": s.bubble_sizes.iter().copied().map(finite_f64).collect::<Vec<_>>(),
                        })
                    })
                    .collect();
                json!({
                    "kind": "chart",
                    "chart_kind": format!("{:?}", c.kind),
                    "title": c.title,
                    "categories": c.categories,
                    "series": series,
                    "width_px": c.width_px,
                    "height_px": c.height_px,
                    "alt": c.alt,
                })
            }
            rwml::Block::PageBreak => json!({ "kind": "page_break" }),
            rwml::Block::SectionBreak(s) => json!({
                "kind": "section_break",
                "section_break": s.section_break.map(|k| format!("{k:?}")),
                "page": serialize_page_setup(&s.page),
                "title_page": s.title_page,
                "page_numbers": s.page_numbers,
                "columns": s.columns,
            }),
        };
        out.push(val);
    }
    Ok(out)
}

fn serialize_anchor(anchor: &Option<rwml::TextAnchor>) -> Value {
    match anchor {
        Some(a) => json!({ "id": a.id, "text": a.text }),
        None => Value::Null,
    }
}

fn field_kind_string(kind: &rwml::FieldKind) -> String {
    match kind {
        rwml::FieldKind::Hyperlink => "HYPERLINK".to_owned(),
        rwml::FieldKind::Page => "PAGE".to_owned(),
        rwml::FieldKind::Toc => "TOC".to_owned(),
        rwml::FieldKind::Filename => "FILENAME".to_owned(),
        rwml::FieldKind::MergeField => "MERGEFIELD".to_owned(),
        rwml::FieldKind::Ref => "REF".to_owned(),
        rwml::FieldKind::PageRef => "PAGEREF".to_owned(),
        rwml::FieldKind::NoteRef => "NOTEREF".to_owned(),
        rwml::FieldKind::TocEntry => "TC".to_owned(),
        rwml::FieldKind::Sequence => "SEQ".to_owned(),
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
        | rwml::FieldKind::Unknown(name) => name.clone(),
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

fn serialize_core_properties(core: &rwml::CoreProperties) -> Value {
    json!({
        "title": core.title,
        "subject": core.subject,
        "creator": core.creator,
        "description": core.description,
        "keywords": core.keywords,
        "category": core.category,
        "content_status": core.content_status,
        "last_modified_by": core.last_modified_by,
        "created": core.created,
        "modified": core.modified,
        "last_printed": core.last_printed,
        "revision": core.revision,
        "version": core.version,
    })
}

/// Serialize `DocModel` and document annotations into bounded, deterministic JSON.
pub(crate) fn serialize_document_model(doc: &rwml::Document) -> Result<String, ClassifiedError> {
    let report = doc.report();
    let model = doc.model();
    let core = doc.core_properties();
    let blocks = serialize_blocks(&model.blocks, 0)?;

    let fields: Vec<Value> = doc
        .fields()
        .into_iter()
        .map(|f| {
            json!({
                "kind": field_kind_string(&f.kind),
                "instruction": f.instruction,
                "result": f.result,
                "computed_result": f.computed_result,
            })
        })
        .collect();

    let notes: Vec<Value> = doc
        .notes()
        .into_iter()
        .map(|n| {
            json!({
                "id": n.id,
                "kind": note_kind_str(n.kind),
                "text": n.text,
                "anchor": serialize_anchor(&n.anchor),
            })
        })
        .collect();

    let comments: Vec<Value> = doc
        .comments()
        .into_iter()
        .map(|c| {
            json!({
                "id": c.id,
                "author": c.author,
                "initials": c.initials,
                "date": c.date,
                "parent_comment_id": c.parent_comment_id,
                "text": c.text,
                "anchor": serialize_anchor(&c.anchor),
                "resolved": c.resolved,
            })
        })
        .collect();

    let header_footers: Vec<Value> = doc
        .header_footers()
        .into_iter()
        .map(|hf| {
            json!({
                "id": hf.id,
                "kind": header_footer_kind_str(hf.kind),
                "section": hf.section,
                "text": hf.text,
            })
        })
        .collect();

    let text_boxes: Vec<Value> = doc
        .text_boxes()
        .into_iter()
        .map(|tb| {
            json!({
                "id": tb.id,
                "text": tb.text,
                "anchor": serialize_anchor(&tb.anchor),
            })
        })
        .collect();

    let images: Vec<Value> = doc
        .images()
        .iter()
        .enumerate()
        .map(|(index, img)| {
            json!({
                "index": index,
                "alt": img.alt,
                "mime": img.mime,
                "width_px": img.width_px,
                "height_px": img.height_px,
                "byte_length": img.bytes.as_ref().map_or(0, Vec::len),
            })
        })
        .collect();

    let payload = json!({
        "schema_version": MODEL_JSON_SCHEMA_VERSION,
        "format": format_as_str(report.format),
        "meta": {
            "codepage": model.meta.codepage,
            "lid": model.meta.lid,
            "stats": {
                "paragraphs": model.meta.stats.paragraphs,
                "tables": model.meta.stats.tables,
                "figures": model.meta.stats.figures,
                "text_chars": model.meta.stats.text_chars,
            },
        },
        "core_properties": serialize_core_properties(&core),
        "custom_properties": model.custom_properties,
        "page_setup": serialize_page_setup(&model.setup.page),
        "blocks": blocks,
        "fields": fields,
        "notes": notes,
        "comments": comments,
        "header_footers": header_footers,
        "text_boxes": text_boxes,
        "images": images,
    });

    let serialized = payload.to_string();
    if serialized.len() > MAX_MODEL_JSON_BYTES {
        let mut details = Map::new();
        details.insert("location".to_owned(), Value::String("output".to_owned()));
        details.insert("limit".to_owned(), Value::from(MAX_MODEL_JSON_BYTES));
        details.insert("actual".to_owned(), Value::from(serialized.len()));
        return Err(limit_exceeded_error(
            format!(
                "model_json output ({} bytes) exceeds the {MAX_MODEL_JSON_BYTES}-byte limit",
                serialized.len()
            ),
            details,
        ));
    }

    Ok(serialized)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn serializes_authored_model_and_enforces_depth_limit() {
        let model = rwml::DocBuilder::new()
            .title("Spec")
            .paragraph("Hello world")
            .build();
        let bytes = rwml::try_write_docx(&model).unwrap();
        let doc = rwml::Document::open(&bytes).unwrap();
        let raw = serialize_document_model(&doc).unwrap();
        let parsed: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(parsed["schema_version"], 1);
        assert_eq!(parsed["format"], "docx");
        assert_eq!(parsed["core_properties"]["title"], "Spec");
        assert_eq!(parsed["blocks"][0]["kind"], "paragraph");
        assert_eq!(parsed["blocks"][0]["text"], "Hello world");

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
        let err = serialize_blocks(&[block], 0).unwrap_err();
        assert_eq!(err.kind, "limit_exceeded");
    }
}
