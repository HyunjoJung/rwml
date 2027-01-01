//! Strict JSON parser and native `EditSession` dispatcher for `apply_edit_operations`.
//!
//! All operations backed by public `rwml::Document` / `rwml::EditSession` APIs
//! execute directly in-memory against the retained OPC package with no 16 MiB
//! WebAssembly adapter cap and no extra ZIP serialization round-trips.
//! Only operations that remain `pub(crate)` in `rwml 0.3.0` (`set_paragraph_text`
//! and `replace_body_substring`) require delegation to `rwml::wasm::edit_docx`.

#![deny(unsafe_code)]

use serde_json::{Map, Value};

use crate::errors::{
    classify_rwml_error, edit_rejected_error, limit_exceeded_error, ClassifiedError, ErrorContext,
};

pub(crate) const MAX_EDIT_OPERATIONS_JSON_BYTES: usize = rwml::wasm::MAX_EDIT_OPERATIONS_JSON_BYTES;
pub(crate) const MAX_EDIT_OPERATIONS: usize = rwml::wasm::MAX_EDIT_OPERATIONS;

pub(crate) fn parse_core_property(name: &str) -> Result<rwml::CoreProperty, ClassifiedError> {
    match name {
        "title" => Ok(rwml::CoreProperty::Title),
        "subject" => Ok(rwml::CoreProperty::Subject),
        "creator" => Ok(rwml::CoreProperty::Creator),
        "description" => Ok(rwml::CoreProperty::Description),
        "keywords" => Ok(rwml::CoreProperty::Keywords),
        "last_modified_by" => Ok(rwml::CoreProperty::LastModifiedBy),
        "category" => Ok(rwml::CoreProperty::Category),
        "content_status" => Ok(rwml::CoreProperty::ContentStatus),
        "created" => Ok(rwml::CoreProperty::Created),
        "modified" => Ok(rwml::CoreProperty::Modified),
        "last_printed" => Ok(rwml::CoreProperty::LastPrinted),
        "revision" => Ok(rwml::CoreProperty::Revision),
        "version" => Ok(rwml::CoreProperty::Version),
        _ => Err(edit_rejected_error(
            format!("unsupported core property: {name:?}"),
            Some(format!("unsupported core property: {name:?}")),
        )),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum EditOp {
    // Native public rwml 0.3.0 EditSession operations (no 16 MiB cap):
    ReplaceBodyText {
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
        property: rwml::CoreProperty,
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
    SetHyperlinkTarget {
        hyperlink_index: usize,
        target: String,
    },
    SetCommentText {
        comment_id: String,
        text: String,
    },
    FillContentControlByTag {
        tag: String,
        text: String,
    },
    // Operations that remain `pub(crate)` in rwml 0.3.0 and delegate via rwml::wasm:
    SetParagraphText {
        index: usize,
        text: String,
    },
    ReplaceBodySubstring {
        old: String,
        new: String,
    },
}

impl EditOp {
    pub(crate) fn is_native(&self) -> bool {
        !matches!(
            self,
            EditOp::SetParagraphText { .. } | EditOp::ReplaceBodySubstring { .. }
        )
    }
}

fn invalid_ops(detail: impl std::fmt::Display) -> ClassifiedError {
    let msg = format!("invalid edit operations: {detail}");
    edit_rejected_error(msg.clone(), Some(msg))
}

enum Scalar {
    String(String),
    Usize(usize),
}

struct JsonCursor<'a> {
    input: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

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

    fn expect_byte(&mut self, expected: u8) -> Result<(), ClassifiedError> {
        self.skip_ws();
        match self.peek() {
            Some(b) if b == expected => {
                self.pos += 1;
                Ok(())
            }
            Some(b) => Err(invalid_ops(format!(
                "expected '{}' at byte {}, found '{}'",
                expected as char, self.pos, b as char
            ))),
            None => Err(invalid_ops(format!(
                "unexpected end of JSON while expecting '{}'",
                expected as char
            ))),
        }
    }

    fn parse_hex_u16(&mut self) -> Result<u16, ClassifiedError> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| invalid_ops("truncated \\uXXXX escape"))?;
        self.pos += 4;
        let mut value = 0u16;
        for &b in slice {
            let digit = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return Err(invalid_ops("invalid hex digit in \\uXXXX escape")),
            };
            value = (value << 4) | digit;
        }
        Ok(value)
    }

    fn parse_string(&mut self) -> Result<String, ClassifiedError> {
        self.expect_byte(b'"')?;
        let mut out = String::new();
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'"' {
                self.pos += 1;
                return Ok(out);
            }
            if b < 0x20 {
                return Err(invalid_ops(format!(
                    "unescaped control character in JSON string at byte {}",
                    self.pos
                )));
            }
            if b == b'\\' {
                self.pos += 1;
                let esc = *self
                    .bytes
                    .get(self.pos)
                    .ok_or_else(|| invalid_ops("unterminated escape sequence"))?;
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
                                return Err(invalid_ops(
                                    "lone high surrogate in JSON string escape",
                                ));
                            }
                            self.pos += 2;
                            let low = self.parse_hex_u16()?;
                            if !(0xDC00..=0xDFFF).contains(&low) {
                                return Err(invalid_ops(
                                    "invalid low surrogate in JSON string escape",
                                ));
                            }
                            let combined = 0x10000
                                + (((u32::from(code) - 0xD800) << 10) | (u32::from(low) - 0xDC00));
                            let ch = char::from_u32(combined).ok_or_else(|| {
                                invalid_ops("invalid Unicode scalar in JSON escape")
                            })?;
                            out.push(ch);
                        } else if (0xDC00..=0xDFFF).contains(&code) {
                            return Err(invalid_ops(
                                "unexpected low surrogate in JSON string escape",
                            ));
                        } else {
                            let ch = char::from_u32(u32::from(code)).ok_or_else(|| {
                                invalid_ops("invalid Unicode scalar in JSON escape")
                            })?;
                            out.push(ch);
                        }
                    }
                    _ => {
                        return Err(invalid_ops(format!(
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
                .ok_or_else(|| invalid_ops("invalid UTF-8 in JSON string"))?;
            out.push(ch);
            self.pos += ch.len_utf8();
        }
        Err(invalid_ops("unterminated JSON string"))
    }

    fn parse_usize(&mut self) -> Result<usize, ClassifiedError> {
        self.skip_ws();
        let start = self.pos;
        let first = *self
            .bytes
            .get(self.pos)
            .ok_or_else(|| invalid_ops("expected non-negative integer"))?;
        if !first.is_ascii_digit() {
            return Err(invalid_ops(format!(
                "expected non-negative integer at byte {start}"
            )));
        }
        let mut value = 0usize;
        if first == b'0' {
            self.pos += 1;
            if self.peek().is_some_and(|b| b.is_ascii_digit()) {
                return Err(invalid_ops("leading zeros are not valid in JSON"));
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
                    .ok_or_else(|| invalid_ops("integer overflow in edit operation"))?;
                self.pos += 1;
            }
        }
        if matches!(self.peek(), Some(b'.' | b'e' | b'E')) {
            return Err(invalid_ops("expected integer, found floating-point number"));
        }
        Ok(value)
    }

    fn parse_scalar(&mut self) -> Result<Scalar, ClassifiedError> {
        self.skip_ws();
        match self.peek() {
            Some(b'"') => self.parse_string().map(Scalar::String),
            Some(b'0'..=b'9') => self.parse_usize().map(Scalar::Usize),
            _ => Err(invalid_ops(format!(
                "unsupported JSON value type at byte {} (expected string or non-negative integer)",
                self.pos
            ))),
        }
    }

    fn parse_object(&mut self) -> Result<Vec<(String, Scalar)>, ClassifiedError> {
        self.expect_byte(b'{')?;
        let mut fields: Vec<(String, Scalar)> = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(fields);
        }
        loop {
            if fields.len() >= 16 {
                return Err(invalid_ops("too many fields in edit operation object"));
            }
            let key = self.parse_string()?;
            if fields.iter().any(|(existing, _)| existing == &key) {
                return Err(invalid_ops(format!(
                    "duplicate field {key:?} in edit operation"
                )));
            }
            self.expect_byte(b':')?;
            let value = self.parse_scalar()?;
            fields.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(fields);
                }
                _ => {
                    return Err(invalid_ops(format!(
                        "expected ',' or '}}' in operation object at byte {}",
                        self.pos
                    )));
                }
            }
        }
    }
}

fn take_string(fields: &mut Vec<(String, Scalar)>, name: &str) -> Result<String, ClassifiedError> {
    let pos = fields
        .iter()
        .position(|(k, _)| k == name)
        .ok_or_else(|| invalid_ops(format!("missing required string field {name:?}")))?;
    match fields.remove(pos).1 {
        Scalar::String(s) => Ok(s),
        Scalar::Usize(_) => Err(invalid_ops(format!("field {name:?} must be a string"))),
    }
}

fn take_usize(fields: &mut Vec<(String, Scalar)>, name: &str) -> Result<usize, ClassifiedError> {
    let pos = fields
        .iter()
        .position(|(k, _)| k == name)
        .ok_or_else(|| invalid_ops(format!("missing required integer field {name:?}")))?;
    match fields.remove(pos).1 {
        Scalar::Usize(n) => Ok(n),
        Scalar::String(_) => Err(invalid_ops(format!(
            "field {name:?} must be a non-negative integer"
        ))),
    }
}

fn ensure_no_extra_fields(
    fields: &[(String, Scalar)],
    op_name: &str,
) -> Result<(), ClassifiedError> {
    if let Some((extra, _)) = fields.first() {
        return Err(invalid_ops(format!(
            "unexpected field {extra:?} for operation {op_name:?}"
        )));
    }
    Ok(())
}

/// Strictly parse and validate a JSON array of edit operations.
pub(crate) fn parse_edit_operations(input: &str) -> Result<Vec<EditOp>, ClassifiedError> {
    if input.len() > MAX_EDIT_OPERATIONS_JSON_BYTES {
        let mut details = Map::new();
        details.insert("location".to_owned(), Value::String("input".to_owned()));
        details.insert(
            "limit".to_owned(),
            Value::from(MAX_EDIT_OPERATIONS_JSON_BYTES),
        );
        details.insert("actual".to_owned(), Value::from(input.len()));
        return Err(limit_exceeded_error(
            format!(
                "edit operations JSON exceeds the configured {MAX_EDIT_OPERATIONS_JSON_BYTES}-byte limit"
            ),
            details,
        ));
    }

    let mut cursor = JsonCursor::new(input);
    cursor.expect_byte(b'[')?;
    let mut ops = Vec::new();
    cursor.skip_ws();
    if cursor.peek() == Some(b']') {
        cursor.pos += 1;
        cursor.skip_ws();
        if cursor.pos != cursor.bytes.len() {
            return Err(invalid_ops("trailing content after JSON array"));
        }
        return Ok(ops);
    }

    loop {
        if ops.len() >= MAX_EDIT_OPERATIONS {
            let mut details = Map::new();
            details.insert("location".to_owned(), Value::String("input".to_owned()));
            details.insert("limit".to_owned(), Value::from(MAX_EDIT_OPERATIONS));
            return Err(limit_exceeded_error(
                format!(
                    "invalid edit operations: operation count exceeds the configured limit ({MAX_EDIT_OPERATIONS})"
                ),
                details,
            ));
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
                    return Err(invalid_ops(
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
            "set_hyperlink_target" => {
                let hyperlink_index = take_usize(&mut fields, "hyperlink_index")?;
                let target = take_string(&mut fields, "target")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::SetHyperlinkTarget {
                    hyperlink_index,
                    target,
                }
            }
            "set_comment_text" => {
                let comment_id = take_string(&mut fields, "comment_id")?;
                let text = take_string(&mut fields, "text")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::SetCommentText { comment_id, text }
            }
            "fill_content_control_by_tag" => {
                let tag = take_string(&mut fields, "tag")?;
                let text = take_string(&mut fields, "text")?;
                ensure_no_extra_fields(&fields, &op_name)?;
                EditOp::FillContentControlByTag { tag, text }
            }
            _ => {
                return Err(invalid_ops(format!("unsupported operation {op_name:?}")));
            }
        };
        ops.push(op);
        cursor.skip_ws();
        match cursor.peek() {
            Some(b',') => cursor.pos += 1,
            Some(b']') => {
                cursor.pos += 1;
                cursor.skip_ws();
                if cursor.pos != cursor.bytes.len() {
                    return Err(invalid_ops("trailing content after JSON array"));
                }
                return Ok(ops);
            }
            _ => {
                return Err(invalid_ops(format!(
                    "expected ',' or ']' in operations array at byte {}",
                    cursor.pos
                )));
            }
        }
    }
}

/// Apply native public `EditSession` operations atomically directly against `doc`.
pub(crate) fn apply_native_operations(
    doc: &mut rwml::Document,
    ops: &[EditOp],
) -> Result<Vec<String>, ClassifiedError> {
    {
        let mut session = doc
            .edit_session()
            .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
        for op in ops {
            match op {
                EditOp::ReplaceBodyText { old, new } => {
                    session
                        .replace_body_text(old, new)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::ReplaceHeaderFooterText { old, new } => {
                    session
                        .replace_header_footer_text(old, new)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::ReplaceNoteText { old, new } => {
                    session
                        .replace_note_text(old, new)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::SetCoreProperty { property, value } => {
                    session
                        .set_core_property(*property, value)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::InsertBodyParagraph { block_index, text } => {
                    session
                        .insert_body_paragraph(*block_index, text)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::RemoveBodyBlock { block_index } => {
                    session
                        .remove_body_block(*block_index)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::MoveBodyBlock {
                    from_index,
                    to_index,
                } => {
                    session
                        .move_body_block(*from_index, *to_index)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::SetTableCellText {
                    table_index,
                    row_index,
                    cell_index,
                    text,
                } => {
                    session
                        .set_table_cell_text(*table_index, *row_index, *cell_index, text)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::AcceptAllRevisions => {
                    session
                        .accept_all_revisions()
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::RejectAllRevisions => {
                    session
                        .reject_all_revisions()
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::SetHyperlinkTarget {
                    hyperlink_index,
                    target,
                } => {
                    session
                        .set_hyperlink_target(*hyperlink_index, target)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::SetCommentText { comment_id, text } => {
                    session
                        .set_comment_text(comment_id, text)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::FillContentControlByTag { tag, text } => {
                    session
                        .fill_content_control_by_tag(tag, text)
                        .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
                }
                EditOp::SetParagraphText { .. } | EditOp::ReplaceBodySubstring { .. } => {
                    return Err(edit_rejected_error(
                        "non-native operation dispatched to native session",
                        None,
                    ));
                }
            }
        }
        session
            .commit()
            .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
    }
    Ok(doc.edited_parts())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn parses_native_and_wasm_ops_and_rejects_malformed_inputs() {
        let ops = parse_edit_operations(
            r#"[{"op":"set_core_property","property":"title","value":"A"},{"op":"replace_body_text","old":"x","new":"y"}]"#,
        )
        .unwrap();
        assert_eq!(ops.len(), 2);
        assert!(ops.iter().all(EditOp::is_native));

        let mixed = parse_edit_operations(r#"[{"op":"set_paragraph_text","index":0,"text":"Hi"}]"#)
            .unwrap();
        assert!(!mixed[0].is_native());

        // Reject duplicate keys, unknown op, extra field, >1000 ops.
        assert_eq!(
            parse_edit_operations(r#"[{"op":"accept_all_revisions","op":"accept_all_revisions"}]"#)
                .unwrap_err()
                .kind,
            "edit_rejected"
        );
        assert_eq!(
            parse_edit_operations(r#"[{"op":"noop"}]"#)
                .unwrap_err()
                .kind,
            "edit_rejected"
        );
        assert_eq!(
            parse_edit_operations(r#"[{"op":"accept_all_revisions","extra":"x"}]"#)
                .unwrap_err()
                .kind,
            "edit_rejected"
        );
    }
}
