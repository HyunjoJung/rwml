//! Browser/WASM adapter functions over the same core [`crate::Document`] API.
//!
//! This module is intentionally thin: it does not parse Word files a second way.
//! The exported functions accept raw Word bytes, call the normal Rust core, and
//! return strings or bounded `.docx` packages convenient for JavaScript demos,
//! `rwml-wasm`, and browser tests.

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
use crate::CoreProperty;
use crate::Document;
#[cfg(feature = "docx")]
use crate::Error;
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
use crate::{DocumentReport, Result};

#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
use wasm_bindgen::prelude::*;

/// Maximum output size returned by one WebAssembly Markdown, HTML, or `.docx`
/// export/edit call (16 MiB).
///
/// This is intentionally lower than [`crate::DEFAULT_MAX_EXPORT_BYTES`]
/// because WebAssembly retains the Rust buffer while `wasm-bindgen` copies it
/// into JavaScript memory.
pub const MAX_EXPORT_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// Maximum UTF-8 byte length accepted for the JSON edit batch passed to
/// [`edit_docx`] (1 MiB).
pub const MAX_EDIT_OPERATIONS_JSON_BYTES: usize = 1024 * 1024;

/// Maximum number of operations accepted in one [`edit_docx`] JSON batch.
pub const MAX_EDIT_OPERATIONS: usize = 1_000;

/// Return the maximum Markdown, HTML, or `.docx` output size in bytes.
#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
#[wasm_bindgen(js_name = maxExportOutputBytes)]
pub fn max_export_output_bytes() -> usize {
    MAX_EXPORT_OUTPUT_BYTES
}

/// Return the maximum Markdown, HTML, or `.docx` output size in bytes.
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn max_export_output_bytes() -> usize {
    MAX_EXPORT_OUTPUT_BYTES
}

/// Return the maximum UTF-8 byte length accepted for `editDocx` operations JSON.
#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
#[wasm_bindgen(js_name = maxEditOperationsJsonBytes)]
pub fn max_edit_operations_json_bytes() -> usize {
    MAX_EDIT_OPERATIONS_JSON_BYTES
}

/// Return the maximum UTF-8 byte length accepted for `editDocx` operations JSON.
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn max_edit_operations_json_bytes() -> usize {
    MAX_EDIT_OPERATIONS_JSON_BYTES
}

/// Return the maximum number of edit operations allowed in one `editDocx` batch.
#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
#[wasm_bindgen(js_name = maxEditOperations)]
pub fn max_edit_operations() -> usize {
    MAX_EDIT_OPERATIONS
}

/// Return the maximum number of edit operations allowed in one `editDocx` batch.
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn max_edit_operations() -> usize {
    MAX_EDIT_OPERATIONS
}

/// Result returned by [`edit_docx`] after committing a package-preserving edit
/// transaction.
#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmEditResult {
    /// Saved `.docx` package bytes with untouched parts preserved verbatim.
    pub bytes: Vec<u8>,
    /// Diagnostics JSON captured after committing the edit session, including
    /// `edited_parts` and refreshed document statistics.
    pub report_json: String,
    /// Package part paths modified by the committed edit batch.
    pub edited_parts: Vec<String>,
    /// Total number of edits applied across all operations in the batch.
    pub applied_operations: usize,
}

/// Extract normalized plain text from `.doc`, `.docx`, or `.rtf` bytes.
#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
#[wasm_bindgen(js_name = extractText)]
pub fn extract_text(bytes: &[u8]) -> std::result::Result<String, JsValue> {
    crate::extract_text(bytes).map_err(js_error)
}

/// Extract normalized plain text from `.doc`, `.docx`, or `.rtf` bytes.
///
/// # Errors
///
/// Returns an error if the bytes cannot be parsed as `.doc`/`.docx`/`.rtf`,
/// exceed resource limits, or contain no indexable text.
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn extract_text(bytes: &[u8]) -> Result<String> {
    crate::extract_text(bytes)
}

/// Convert Word bytes to Markdown through the core document model, bounded by
/// [`MAX_EXPORT_OUTPUT_BYTES`].
#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
#[wasm_bindgen(js_name = markdown)]
pub fn markdown(bytes: &[u8]) -> std::result::Result<String, JsValue> {
    Document::open(bytes)
        .and_then(|document| document.to_markdown_with_max_bytes(MAX_EXPORT_OUTPUT_BYTES))
        .map_err(js_error)
}

/// Convert Word bytes to Markdown through the core document model, bounded by
/// [`MAX_EXPORT_OUTPUT_BYTES`].
///
/// # Errors
///
/// Returns an error if the document cannot be opened or if the rendered
/// Markdown exceeds [`MAX_EXPORT_OUTPUT_BYTES`].
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn markdown(bytes: &[u8]) -> Result<String> {
    Document::open(bytes)
        .and_then(|document| document.to_markdown_with_max_bytes(MAX_EXPORT_OUTPUT_BYTES))
}

/// Convert Word bytes to HTML through the core document model, bounded by
/// [`MAX_EXPORT_OUTPUT_BYTES`].
#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
#[wasm_bindgen(js_name = html)]
pub fn html(bytes: &[u8]) -> std::result::Result<String, JsValue> {
    Document::open(bytes)
        .and_then(|document| document.to_html_with_max_bytes(MAX_EXPORT_OUTPUT_BYTES))
        .map_err(js_error)
}

/// Convert Word bytes to HTML through the core document model, bounded by
/// [`MAX_EXPORT_OUTPUT_BYTES`].
///
/// # Errors
///
/// Returns an error if the document cannot be opened or if the rendered HTML
/// exceeds [`MAX_EXPORT_OUTPUT_BYTES`].
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn html(bytes: &[u8]) -> Result<String> {
    Document::open(bytes)
        .and_then(|document| document.to_html_with_max_bytes(MAX_EXPORT_OUTPUT_BYTES))
}

/// Return compact diagnostics JSON for Word bytes, including content warnings.
#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
#[wasm_bindgen(js_name = reportJson)]
pub fn report_json(bytes: &[u8]) -> std::result::Result<String, JsValue> {
    Document::open(bytes)
        .map(|document| report_with_content_warnings(&document))
        .map_err(js_error)
}

/// Return compact diagnostics JSON for Word bytes, including content warnings.
///
/// # Errors
///
/// Returns an error if the bytes cannot be opened as a `.doc`, `.docx`, or
/// `.rtf` document.
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn report_json(bytes: &[u8]) -> Result<String> {
    Document::open(bytes).map(|document| report_with_content_warnings(&document))
}

/// Convert `.doc`, `.docx`, or `.rtf` bytes to a fresh `.docx` package bounded
/// by [`MAX_EXPORT_OUTPUT_BYTES`].
#[cfg(all(
    feature = "docx",
    target_arch = "wasm32",
    not(feature = "external-wasm-bindings")
))]
#[wasm_bindgen(js_name = toDocx)]
pub fn to_docx(bytes: &[u8]) -> std::result::Result<Vec<u8>, JsValue> {
    to_docx_impl(bytes).map_err(js_error)
}

/// Convert `.doc`, `.docx`, or `.rtf` bytes to a fresh `.docx` package bounded
/// by [`MAX_EXPORT_OUTPUT_BYTES`].
///
/// # Errors
///
/// Returns an error if the input cannot be opened, if `.docx` generation fails
/// (for example due to table nesting deeper than 64 levels), or if the output
/// exceeds [`MAX_EXPORT_OUTPUT_BYTES`].
#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
pub fn to_docx(bytes: &[u8]) -> Result<Vec<u8>> {
    to_docx_impl(bytes)
}

#[cfg(feature = "docx")]
fn to_docx_impl(bytes: &[u8]) -> crate::Result<Vec<u8>> {
    let document = Document::open(bytes)?;
    let docx = document.try_to_fresh_docx(true)?;
    check_docx_output_limit(docx)
}

/// Inspect package-preservation capability, core properties, and directly
/// editable body paragraphs for `.doc`, `.docx`, or `.rtf` bytes.
#[cfg(all(
    feature = "docx",
    target_arch = "wasm32",
    not(feature = "external-wasm-bindings")
))]
#[wasm_bindgen(js_name = inspectEditableParagraphs)]
pub fn inspect_editable_paragraphs(bytes: &[u8]) -> std::result::Result<String, JsValue> {
    inspect_editable_paragraphs_impl(bytes).map_err(js_error)
}

/// Inspect package-preservation capability, core properties, and directly
/// editable body paragraphs for `.doc`, `.docx`, or `.rtf` bytes.
///
/// Read-only inputs (`.doc`, `.rtf`, incomplete or lossy `.docx`) succeed with
/// `"package_preserving":false`, machine-readable `"read_only_reasons"`, and an
/// empty `"paragraphs"` array so callers can prompt for explicit conversion.
///
/// # Errors
///
/// Returns an error if the bytes cannot be opened as a `.doc`, `.docx`, or
/// `.rtf` document.
#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
pub fn inspect_editable_paragraphs(bytes: &[u8]) -> Result<String> {
    inspect_editable_paragraphs_impl(bytes)
}

#[cfg(feature = "docx")]
fn inspect_editable_paragraphs_impl(bytes: &[u8]) -> crate::Result<String> {
    use std::fmt::Write as _;

    let document = Document::open(bytes)?;
    let report = document.report();
    let capability = document.edit_capability();
    let core = document.core_properties();
    let (body_block_count, paragraphs) = if capability.package_preserving {
        let blocks = document.body_blocks().map(|b| b.len()).unwrap_or(0);
        let paras = document.editable_body_paragraphs()?;
        (blocks, paras)
    } else {
        (0, Vec::new())
    };

    let mut out = String::new();
    out.push_str("{\"schema_version\":1,\"format\":");
    crate::report::push_json_string(&mut out, report.format.as_json_str());
    out.push_str(",\"package_preserving\":");
    out.push_str(if capability.package_preserving {
        "true"
    } else {
        "false"
    });
    out.push_str(",\"read_only_reasons\":[");
    for (idx, reason) in capability.read_only_reasons.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        crate::report::push_json_string(&mut out, reason.as_json_str());
    }
    out.push_str("],\"core_properties\":{");
    let props: [(&str, Option<&str>); 13] = [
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
    for (idx, (key, value)) in props.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        crate::report::push_json_string(&mut out, key);
        out.push(':');
        if let Some(text) = value {
            crate::report::push_json_string(&mut out, text);
        } else {
            out.push_str("null");
        }
    }
    out.push_str("},\"body_block_count\":");
    let _ = write!(out, "{body_block_count}");
    out.push_str(",\"paragraphs\":[");
    for (idx, (para_index, text)) in paragraphs.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        let _ = write!(out, "{{\"index\":{para_index},\"text\":");
        crate::report::push_json_string(&mut out, text);
        out.push('}');
    }
    out.push_str("]}");
    Ok(out)
}

/// Apply a JSON batch of package-preserving edits to an editable `.docx`
/// inside an atomic [`crate::EditSession`] and return the saved `.docx` bytes
/// alongside refreshed diagnostics (`edited_parts` included).
///
/// Fails closed on read-only inputs (`.doc`, `.rtf`, incomplete or lossy
/// `.docx`), invalid or oversized JSON operation batches, failing operations
/// (with automatic session rollback), or `.docx` output larger than
/// [`MAX_EXPORT_OUTPUT_BYTES`].
///
/// # Errors
///
/// Returns an error if `operations_json` exceeds
/// [`MAX_EDIT_OPERATIONS_JSON_BYTES`] or [`MAX_EDIT_OPERATIONS`] or fails
/// schema validation, if the document cannot be opened or is read-only, if any
/// edit operation fails, or if the saved `.docx` exceeds
/// [`MAX_EXPORT_OUTPUT_BYTES`].
#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
pub fn edit_docx(bytes: &[u8], operations_json: &str) -> Result<WasmEditResult> {
    if operations_json.len() > MAX_EDIT_OPERATIONS_JSON_BYTES {
        return Err(Error::Docx(format!(
            "edit operations JSON exceeds the configured {MAX_EDIT_OPERATIONS_JSON_BYTES}-byte limit"
        )));
    }
    let operations = parse_edit_operations(operations_json)?;
    let mut document = Document::open(bytes)?;
    let capability = document.edit_capability();
    if !capability.package_preserving {
        let reasons = capability
            .read_only_reasons
            .iter()
            .map(crate::EditReadOnlyReason::as_json_str)
            .collect::<Vec<_>>()
            .join(", ");
        return Err(Error::Docx(format!(
            "read-only document: package-preserving edits require an editable .docx (reasons: {reasons})"
        )));
    }

    let mut applied_operations = 0usize;
    {
        let mut session = document.edit_session()?;
        for op in operations {
            match op {
                EditOp::SetParagraphText { index, text } => {
                    if session.set_body_paragraph_text(index, &text)? {
                        applied_operations = applied_operations.saturating_add(1);
                    }
                }
                EditOp::ReplaceBodyText { old, new } => {
                    let count = session.replace_body_text(&old, &new)?;
                    applied_operations = applied_operations.saturating_add(count);
                }
                EditOp::ReplaceBodySubstring { old, new } => {
                    let count = session.replace_body_substring(&old, &new)?;
                    applied_operations = applied_operations.saturating_add(count);
                }
                EditOp::ReplaceHeaderFooterText { old, new } => {
                    let count = session.replace_header_footer_text(&old, &new)?;
                    applied_operations = applied_operations.saturating_add(count);
                }
                EditOp::ReplaceNoteText { old, new } => {
                    let count = session.replace_note_text(&old, &new)?;
                    applied_operations = applied_operations.saturating_add(count);
                }
                EditOp::SetCoreProperty { property, value } => {
                    session.set_core_property(property, &value)?;
                    applied_operations = applied_operations.saturating_add(1);
                }
                EditOp::InsertBodyParagraph { block_index, text } => {
                    session.insert_body_paragraph(block_index, &text)?;
                    applied_operations = applied_operations.saturating_add(1);
                }
                EditOp::RemoveBodyBlock { block_index } => {
                    session.remove_body_block(block_index)?;
                    applied_operations = applied_operations.saturating_add(1);
                }
                EditOp::MoveBodyBlock {
                    from_index,
                    to_index,
                } => {
                    session.move_body_block(from_index, to_index)?;
                    if from_index != to_index {
                        applied_operations = applied_operations.saturating_add(1);
                    }
                }
                EditOp::SetTableCellText {
                    table_index,
                    row_index,
                    cell_index,
                    text,
                } => {
                    session.set_table_cell_text(table_index, row_index, cell_index, &text)?;
                    applied_operations = applied_operations.saturating_add(1);
                }
                EditOp::AcceptAllRevisions => {
                    let count = session.accept_all_revisions()?;
                    applied_operations = applied_operations.saturating_add(count);
                }
                EditOp::RejectAllRevisions => {
                    let count = session.reject_all_revisions()?;
                    applied_operations = applied_operations.saturating_add(count);
                }
            }
        }
        session.commit()?;
    }

    let saved = check_docx_output_limit(document.save()?)?;
    let edited_parts = document.edited_parts();
    let report_json = report_with_content_warnings(&document);
    Ok(WasmEditResult {
        bytes: saved,
        report_json,
        edited_parts,
        applied_operations,
    })
}

#[cfg(feature = "docx")]
fn check_docx_output_limit(bytes: Vec<u8>) -> crate::Result<Vec<u8>> {
    if bytes.len() > MAX_EXPORT_OUTPUT_BYTES {
        return Err(Error::Render(format!(
            "DOCX export output ({} bytes) exceeds the configured {MAX_EXPORT_OUTPUT_BYTES}-byte limit",
            bytes.len()
        )));
    }
    Ok(bytes)
}

fn report_with_content_warnings(document: &Document) -> String {
    document
        .report()
        .to_json_with_content_warnings(&document.content_warnings())
}

/// Return the typed report for native Rust callers and host-side tests.
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn report(bytes: &[u8]) -> Result<DocumentReport> {
    Document::open(bytes).map(|document| document.report())
}

#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
fn js_error(error: crate::Error) -> JsValue {
    JsValue::from_str(&error.to_string())
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
enum EditOp {
    SetParagraphText {
        index: usize,
        text: String,
    },
    ReplaceBodyText {
        old: String,
        new: String,
    },
    ReplaceBodySubstring {
        old: String,
        new: String,
    },
    ReplaceHeaderFooterText {
        old: String,
        new: String,
    },
    ReplaceNoteText {
        old: String,
        new: String,
    },
    SetCoreProperty {
        property: CoreProperty,
        value: String,
    },
    InsertBodyParagraph {
        block_index: usize,
        text: String,
    },
    RemoveBodyBlock {
        block_index: usize,
    },
    MoveBodyBlock {
        from_index: usize,
        to_index: usize,
    },
    SetTableCellText {
        table_index: usize,
        row_index: usize,
        cell_index: usize,
        text: String,
    },
    AcceptAllRevisions,
    RejectAllRevisions,
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
fn parse_core_property(name: &str) -> crate::Result<CoreProperty> {
    match name {
        "title" => Ok(CoreProperty::Title),
        "subject" => Ok(CoreProperty::Subject),
        "creator" => Ok(CoreProperty::Creator),
        "description" => Ok(CoreProperty::Description),
        "keywords" => Ok(CoreProperty::Keywords),
        "last_modified_by" => Ok(CoreProperty::LastModifiedBy),
        "category" => Ok(CoreProperty::Category),
        "content_status" => Ok(CoreProperty::ContentStatus),
        "created" => Ok(CoreProperty::Created),
        "modified" => Ok(CoreProperty::Modified),
        "last_printed" => Ok(CoreProperty::LastPrinted),
        "revision" => Ok(CoreProperty::Revision),
        "version" => Ok(CoreProperty::Version),
        _ => Err(invalid_edit_ops(format!(
            "unsupported core property: {name:?}"
        ))),
    }
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
fn invalid_edit_ops(detail: impl std::fmt::Display) -> Error {
    Error::Docx(format!("invalid edit operations: {detail}"))
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
enum JsonValue {
    String(String),
    Usize(usize),
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
struct JsonCursor<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
impl<'a> JsonCursor<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            input,
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn expect_byte(&mut self, expected: u8) -> crate::Result<()> {
        self.skip_ws();
        match self.peek() {
            Some(b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            Some(b) => Err(invalid_edit_ops(format!(
                "expected '{}' at byte {}, found '{}'",
                expected as char, self.pos, b as char
            ))),
            None => Err(invalid_edit_ops(format!(
                "unexpected end of JSON while expecting '{}'",
                expected as char
            ))),
        }
    }

    fn parse_string(&mut self) -> crate::Result<String> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b < 0x20 {
                return Err(invalid_edit_ops(format!(
                    "unescaped control character in JSON string at byte {}",
                    self.pos
                )));
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self
                    .bytes
                    .get(self.pos)
                    .ok_or_else(|| invalid_edit_ops("unterminated escape sequence"))?;
                self.pos += 1;
                match esc {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let code = self.parse_hex_u16()?;
                        if (0xD800..=0xDBFF).contains(&code) {
                            if self.bytes.get(self.pos..self.pos + 2) != Some(b"\\u") {
                                return Err(invalid_edit_ops(
                                    "lone high surrogate in JSON string escape",
                                ));
                            }
                            self.pos += 2;
                            let low = self.parse_hex_u16()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(invalid_edit_ops(
                                    "invalid low surrogate in JSON string escape",
                                ));
                            }
                            let combined = 0x10000
                                + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                            let ch = char::from_u32(combined).ok_or_else(|| {
                                invalid_edit_ops("invalid Unicode scalar in JSON escape")
                            })?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err(invalid_edit_ops(
                                "unexpected low surrogate in JSON string escape",
                            ));
                        } else {
                            let ch = char::from_u32(u32::from(code)).ok_or_else(|| {
                                invalid_edit_ops("invalid Unicode scalar in JSON escape")
                            })?;
                            out.push(ch);
                        }
                    }
                    _ => {
                        return Err(invalid_edit_ops(format!(
                            "invalid JSON escape '\\{}'",
                            esc as char
                        )));
                    }
                }
                continue;
            }
            if b < 0x80 {
                let start = self.pos;
                while let Some(&c) = self.bytes.get(self.pos) {
                    if c < 0x20 || c == b'"' || c == b'\\' || c >= 0x80 {
                        break;
                    }
                    self.pos += 1;
                }
                if let Some(chunk) = self.input.get(start..self.pos) {
                    out.push_str(chunk);
                }
                continue;
            }
            let ch = self
                .input
                .get(self.pos..)
                .and_then(|s| s.chars().next())
                .ok_or_else(|| invalid_edit_ops("invalid UTF-8 in JSON string"))?;
            out.push(ch);
            self.pos += ch.len_utf8();
        }
        Err(invalid_edit_ops("unterminated JSON string"))
    }

    fn parse_hex_u16(&mut self) -> crate::Result<u16> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| invalid_edit_ops("truncated \\uXXXX escape"))?;
        self.pos += 4;
        let mut value = 0u16;
        for &b in slice {
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return Err(invalid_edit_ops("invalid hex digit in \\uXXXX escape")),
            };
            value = (value << 4) | digit;
        }
        Ok(value)
    }

    fn parse_usize(&mut self) -> crate::Result<usize> {
        self.skip_ws();
        let start = self.pos;
        let first = *self
            .bytes
            .get(self.pos)
            .ok_or_else(|| invalid_edit_ops("expected non-negative integer"))?;
        if !first.is_ascii_digit() {
            return Err(invalid_edit_ops(format!(
                "expected non-negative integer at byte {start}"
            )));
        }
        let mut value = 0usize;
        if first == b'0' {
            self.pos += 1;
            if self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(invalid_edit_ops("leading zeros are not valid in JSON"));
            }
        } else {
            while let Some(b) = self.peek() {
                if !b.is_ascii_digit() {
                    break;
                }
                let digit = usize::from(b - b'0');
                value = value
                    .checked_mul(10)
                    .and_then(|v| v.checked_add(digit))
                    .ok_or_else(|| invalid_edit_ops("integer overflow in edit operation"))?;
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'.' | b'e' | b'E')) {
            return Err(invalid_edit_ops(
                "expected integer, found floating-point number",
            ));
        }
        Ok(value)
    }

    fn parse_scalar(&mut self) -> crate::Result<JsonValue> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.parse_string().map(JsonValue::String),
            Some(b'0'..=b'9') => self.parse_usize().map(JsonValue::Usize),
            _ => Err(invalid_edit_ops(format!(
                "unsupported JSON value type at byte {} (expected string or non-negative integer)",
                self.pos
            ))),
        }
    }

    fn parse_object(&mut self) -> crate::Result<Vec<(String, JsonValue)>> {
        self.expect_byte(b'{')?;
        let mut fields: Vec<(String, JsonValue)> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(fields);
        }
        loop {
            if fields.len() >= 16 {
                return Err(invalid_edit_ops("too many fields in edit operation object"));
            }
            let key = self.parse_string()?;
            if fields.iter().any(|(existing, _)| existing == &key) {
                return Err(invalid_edit_ops(format!(
                    "duplicate field {key:?} in edit operation"
                )));
            }
            self.expect_byte(b':')?;
            let value = self.parse_scalar()?;
            fields.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(fields);
                }
                _ => {
                    return Err(invalid_edit_ops(format!(
                        "expected ',' or '}}' in operation object at byte {}",
                        self.pos
                    )));
                }
            }
        }
    }
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
fn take_string(fields: &mut Vec<(String, JsonValue)>, name: &str) -> crate::Result<String> {
    let pos = fields
        .iter()
        .position(|(k, _)| k == name)
        .ok_or_else(|| invalid_edit_ops(format!("missing required string field {name:?}")))?;
    match fields.remove(pos).1 {
        JsonValue::String(s) => Ok(s),
        JsonValue::Usize(_) => Err(invalid_edit_ops(format!("field {name:?} must be a string"))),
    }
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
fn take_usize(fields: &mut Vec<(String, JsonValue)>, name: &str) -> crate::Result<usize> {
    let pos = fields
        .iter()
        .position(|(k, _)| k == name)
        .ok_or_else(|| invalid_edit_ops(format!("missing required integer field {name:?}")))?;
    match fields.remove(pos).1 {
        JsonValue::Usize(n) => Ok(n),
        JsonValue::String(_) => Err(invalid_edit_ops(format!(
            "field {name:?} must be a non-negative integer"
        ))),
    }
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
fn ensure_no_extra_fields(fields: &[(String, JsonValue)], op_name: &str) -> crate::Result<()> {
    if let Some((extra, _)) = fields.first() {
        return Err(invalid_edit_ops(format!(
            "unexpected field {extra:?} for operation {op_name:?}"
        )));
    }
    Ok(())
}

#[cfg(all(
    feature = "docx",
    any(not(target_arch = "wasm32"), feature = "external-wasm-bindings")
))]
fn parse_edit_operations(input: &str) -> crate::Result<Vec<EditOp>> {
    let mut cursor = JsonCursor::new(input);
    cursor.expect_byte(b'[')?;
    let mut ops = Vec::new();
    cursor.skip_ws();
    if cursor.peek() == Some(b']') {
        cursor.pos += 1;
        cursor.skip_ws();
        if cursor.pos != cursor.bytes.len() {
            return Err(invalid_edit_ops("trailing content after JSON array"));
        }
        return Ok(ops);
    }
    loop {
        if ops.len() >= MAX_EDIT_OPERATIONS {
            return Err(invalid_edit_ops(format!(
                "operation count exceeds the configured limit ({MAX_EDIT_OPERATIONS})"
            )));
        }
        let mut fields = cursor.parse_object()?;
        let op_name = take_string(&mut fields, "op")?;
        let op = match op_name.as_str() {
            "set_paragraph_text" => {
                let index = take_usize(&mut fields, "index")?;
                let text = take_string(&mut fields, "text")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::SetParagraphText { index, text }
            }
            "replace_body_text" => {
                let old = take_string(&mut fields, "old")?;
                let new = take_string(&mut fields, "new")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::ReplaceBodyText { old, new }
            }
            "replace_body_substring" => {
                let old = take_string(&mut fields, "old")?;
                if old.is_empty() {
                    return Err(invalid_edit_ops(
                        "replace_body_substring requires non-empty \"old\" text",
                    ));
                }
                let new = take_string(&mut fields, "new")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::ReplaceBodySubstring { old, new }
            }
            "replace_header_footer_text" => {
                let old = take_string(&mut fields, "old")?;
                let new = take_string(&mut fields, "new")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::ReplaceHeaderFooterText { old, new }
            }
            "replace_note_text" => {
                let old = take_string(&mut fields, "old")?;
                let new = take_string(&mut fields, "new")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::ReplaceNoteText { old, new }
            }
            "set_core_property" => {
                let property_name = take_string(&mut fields, "property")?;
                let property = parse_core_property(&property_name)?;
                let value = take_string(&mut fields, "value")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::SetCoreProperty { property, value }
            }
            "insert_body_paragraph" => {
                let block_index = take_usize(&mut fields, "block_index")?;
                let text = take_string(&mut fields, "text")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::InsertBodyParagraph { block_index, text }
            }
            "remove_body_block" => {
                let block_index = take_usize(&mut fields, "block_index")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::RemoveBodyBlock { block_index }
            }
            "move_body_block" => {
                let from_index = take_usize(&mut fields, "from_index")?;
                let to_index = take_usize(&mut fields, "to_index")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::MoveBodyBlock {
                    from_index,
                    to_index,
                }
            }
            "set_table_cell_text" => {
                let table_index = take_usize(&mut fields, "table_index")?;
                let row_index = take_usize(&mut fields, "row_index")?;
                let cell_index = take_usize(&mut fields, "cell_index")?;
                let text = take_string(&mut fields, "text")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::SetTableCellText {
                    table_index,
                    row_index,
                    cell_index,
                    text,
                }
            }
            "accept_all_revisions" => {
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::AcceptAllRevisions
            }
            "reject_all_revisions" => {
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::RejectAllRevisions
            }
            _ => {
                return Err(invalid_edit_ops(format!(
                    "unsupported operation {op_name:?}"
                )));
            }
        };
        ops.push(op);
        cursor.skip_ws();
        match cursor.peek() {
            Some(b',') => {
                cursor.pos += 1;
            }
            Some(b']') => {
                cursor.pos += 1;
                cursor.skip_ws();
                if cursor.pos != cursor.bytes.len() {
                    return Err(invalid_edit_ops("trailing content after JSON array"));
                }
                return Ok(ops);
            }
            _ => {
                return Err(invalid_edit_ops(format!(
                    "expected ',' or ']' in operations array at byte {}",
                    cursor.pos
                )));
            }
        }
    }
}
