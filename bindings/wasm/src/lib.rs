//! Bounded JavaScript adapters over the shared `rwml::wasm` API for reading,
//! `.docx` conversion, and package-preserving `.docx` editing.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

use wasm_bindgen::prelude::*;

/// Maximum accepted synchronous input size: 32 MiB.
pub const MAX_INPUT_BYTES: usize = 32 * 1024 * 1024;

/// Maximum Markdown, HTML, or `.docx` output size returned by one export or
/// edit call: 16 MiB.
pub const MAX_EXPORT_OUTPUT_BYTES: usize = rwml::wasm::MAX_EXPORT_OUTPUT_BYTES;

/// Maximum UTF-8 byte length accepted for `editDocx` JSON operation batches:
/// 1 MiB.
pub const MAX_EDIT_OPERATIONS_JSON_BYTES: usize = rwml::wasm::MAX_EDIT_OPERATIONS_JSON_BYTES;

/// Maximum number of operations accepted in one `editDocx` JSON batch: 1,000.
pub const MAX_EDIT_OPERATIONS: usize = rwml::wasm::MAX_EDIT_OPERATIONS;

#[wasm_bindgen(typescript_custom_section)]
const ERROR_TYPES: &str = r#"
/** Stable error shape thrown by rwml-wasm functions. */
export interface RwmlErrorObject extends Error {
  readonly name: "RwmlError";
  readonly kind: string;
  readonly location: string;
  readonly cause: string | null;
}

/** Result returned by editDocx after committing a package-preserving edit batch. */
export interface RwmlEditResult {
  readonly bytes: Uint8Array;
  readonly reportJson: string;
  readonly editedParts: string[];
  readonly appliedOperations: number;
}
"#;

fn error_details(error: &rwml::Error) -> (&'static str, &'static str, Option<String>) {
    use rwml::Error;
    match error {
        Error::NotOle2 => ("not_ole2", "container", None),
        Error::Cfb(cause) => ("cfb", "container", Some(cause.to_string())),
        Error::MissingStream(cause) => ("missing_stream", "container", Some((*cause).into())),
        Error::Fib(cause) => ("fib", "document", Some((*cause).into())),
        Error::PieceTable(cause) => ("piece_table", "document", Some(cause.clone())),
        Error::Encrypted { .. } => ("encrypted", "document", None),
        Error::UnsupportedVersion(_) => ("unsupported_version", "document", None),
        Error::NoText => ("no_text", "document", None),
        Error::Docx(cause) if cause.starts_with("read-only document:") => {
            ("read_only_document", "document", Some(cause.clone()))
        }
        Error::Docx(cause) if cause.starts_with("invalid edit operations:") => {
            ("invalid_edit_operations", "input", Some(cause.clone()))
        }
        Error::Docx(cause) if cause.starts_with("edit operations JSON exceeds ") => {
            ("input_too_large", "input", Some(cause.clone()))
        }
        Error::Docx(cause) => ("docx", "document", Some(cause.clone())),
        Error::Rtf(cause) => ("rtf", "document", Some(cause.clone())),
        Error::Render(cause) if error.is_export_output_limit_exceeded() => {
            ("output_too_large", "output", Some(cause.clone()))
        }
        Error::Render(cause) => ("render", "output", Some(cause.clone())),
        _ => ("unknown", "document", Some(error.to_string())),
    }
}

fn make_error(kind: &str, message: &str, location: &str, cause: Option<&str>) -> JsValue {
    let error = js_sys::Error::new(message);
    error.set_name("RwmlError");
    for (key, value) in [
        ("kind", JsValue::from_str(kind)),
        ("location", JsValue::from_str(location)),
        ("cause", cause.map_or(JsValue::NULL, JsValue::from_str)),
    ] {
        let _ = js_sys::Reflect::set(error.as_ref(), &JsValue::from_str(key), &value);
    }
    error.into()
}

fn js_error(error: rwml::Error) -> JsValue {
    let (kind, location, cause) = error_details(&error);
    make_error(kind, &error.to_string(), location, cause.as_deref())
}

fn checked_input_bytes(bytes: &js_sys::Uint8Array) -> Result<Vec<u8>, JsValue> {
    if !bytes.is_instance_of::<js_sys::Uint8Array>() {
        return Err(make_error(
            "input_type",
            "Expected Uint8Array input",
            "input",
            None,
        ));
    }
    if bytes.length() as usize > MAX_INPUT_BYTES {
        return Err(make_error(
            "input_too_large",
            "rwml-wasm accepts at most 33554432 input bytes (32 MiB)",
            "input",
            None,
        ));
    }
    Ok(bytes.to_vec())
}

fn read(
    bytes: &js_sys::Uint8Array,
    operation: fn(&[u8]) -> rwml::Result<String>,
) -> Result<String, JsValue> {
    let input = checked_input_bytes(bytes)?;
    operation(&input).map_err(js_error)
}

/// Return the maximum accepted input size in bytes.
#[wasm_bindgen(js_name = maxInputBytes)]
pub fn max_input_bytes() -> usize {
    MAX_INPUT_BYTES
}

/// Return the maximum Markdown, HTML, or `.docx` export/edit output size in
/// bytes.
#[wasm_bindgen(js_name = maxExportOutputBytes)]
pub fn max_export_output_bytes() -> usize {
    MAX_EXPORT_OUTPUT_BYTES
}

/// Return the maximum UTF-8 byte length accepted for `editDocx` operations JSON.
#[wasm_bindgen(js_name = maxEditOperationsJsonBytes)]
pub fn max_edit_operations_json_bytes() -> usize {
    MAX_EDIT_OPERATIONS_JSON_BYTES
}

/// Return the maximum number of edit operations allowed in one `editDocx` batch.
#[wasm_bindgen(js_name = maxEditOperations)]
pub fn max_edit_operations() -> usize {
    MAX_EDIT_OPERATIONS
}

/// Extract normalized plain text from legacy `.doc`, modern `.docx`, or `.rtf`
/// bytes.
#[wasm_bindgen(js_name = extractText)]
pub fn extract_text(bytes: &js_sys::Uint8Array) -> Result<String, JsValue> {
    read(bytes, rwml::wasm::extract_text)
}

/// Export Markdown using the shared document model and exporter.
#[wasm_bindgen(js_name = toMarkdown)]
pub fn to_markdown(bytes: &js_sys::Uint8Array) -> Result<String, JsValue> {
    read(bytes, rwml::wasm::markdown)
}

/// Export an HTML fragment using the shared document model and exporter.
#[wasm_bindgen(js_name = toHtml)]
pub fn to_html(bytes: &js_sys::Uint8Array) -> Result<String, JsValue> {
    read(bytes, rwml::wasm::html)
}

/// Return compact feature diagnostics JSON for the document.
#[wasm_bindgen(js_name = reportJson)]
pub fn report_json(bytes: &js_sys::Uint8Array) -> Result<String, JsValue> {
    read(bytes, rwml::wasm::report_json)
}

/// Convert `.doc`, `.docx`, or `.rtf` bytes to a fresh `.docx` package bounded
/// by `maxExportOutputBytes()`.
#[wasm_bindgen(js_name = toDocx)]
pub fn to_docx(bytes: &js_sys::Uint8Array) -> Result<js_sys::Uint8Array, JsValue> {
    let input = checked_input_bytes(bytes)?;
    let output = rwml::wasm::to_docx(&input).map_err(js_error)?;
    Ok(js_sys::Uint8Array::from(output.as_slice()))
}

/// Inspect package-preservation capability, core properties, and directly
/// editable body paragraphs for `.doc`, `.docx`, or `.rtf` bytes.
#[wasm_bindgen(js_name = inspectEditableParagraphs)]
pub fn inspect_editable_paragraphs(bytes: &js_sys::Uint8Array) -> Result<String, JsValue> {
    read(bytes, rwml::wasm::inspect_editable_paragraphs)
}

/// Apply a JSON batch of package-preserving edits to an editable `.docx`
/// document and return `{ bytes, reportJson, editedParts, appliedOperations }`.
#[wasm_bindgen(js_name = editDocx, unchecked_return_type = "RwmlEditResult")]
pub fn edit_docx(
    bytes: &js_sys::Uint8Array,
    #[wasm_bindgen(unchecked_param_type = "string")] operations_json: &JsValue,
) -> Result<JsValue, JsValue> {
    let input = checked_input_bytes(bytes)?;
    let Some(js_ops) = operations_json.dyn_ref::<js_sys::JsString>() else {
        return Err(make_error(
            "input_type",
            "Expected string operationsJson input",
            "input",
            None,
        ));
    };
    // UTF-16 code-unit length is always <= UTF-8 byte length; reject oversized
    // JS strings before copying them into WASM linear memory.
    if (js_ops.length() as usize) > MAX_EDIT_OPERATIONS_JSON_BYTES {
        return Err(make_error(
            "input_too_large",
            "rwml-wasm accepts at most 1048576 bytes (1 MiB) of edit operations JSON",
            "input",
            None,
        ));
    }
    let ops = String::from(js_ops);
    if ops.len() > MAX_EDIT_OPERATIONS_JSON_BYTES {
        return Err(make_error(
            "input_too_large",
            "rwml-wasm accepts at most 1048576 bytes (1 MiB) of edit operations JSON",
            "input",
            None,
        ));
    }
    let edited = rwml::wasm::edit_docx(&input, &ops).map_err(js_error)?;
    let result = js_sys::Object::new();
    let out_bytes = js_sys::Uint8Array::from(edited.bytes.as_slice());
    let edited_parts = js_sys::Array::new();
    for part in &edited.edited_parts {
        edited_parts.push(&JsValue::from_str(part));
    }
    for (key, value) in [
        ("bytes", JsValue::from(out_bytes)),
        ("reportJson", JsValue::from_str(&edited.report_json)),
        ("editedParts", JsValue::from(edited_parts)),
        (
            "appliedOperations",
            JsValue::from_f64(edited.applied_operations as f64),
        ),
    ] {
        let _ = js_sys::Reflect::set(result.as_ref(), &JsValue::from_str(key), &value);
    }
    Ok(result.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_preserve_typed_kind_location_and_cause() {
        assert_eq!(
            error_details(&rwml::Error::NotOle2),
            ("not_ole2", "container", None)
        );
        assert_eq!(
            error_details(&rwml::Error::Fib("truncated")),
            ("fib", "document", Some("truncated".into()))
        );
        assert_eq!(
            error_details(&rwml::Error::Encrypted { obfuscated: true }),
            ("encrypted", "document", None)
        );
        assert_eq!(
            error_details(&rwml::Error::Rtf(
                "RTF group nesting exceeds 512 levels".into()
            )),
            (
                "rtf",
                "document",
                Some("RTF group nesting exceeds 512 levels".into())
            )
        );
        assert_eq!(
            error_details(&rwml::Error::Docx(
                "read-only document: package-preserving edits require an editable .docx (reasons: rtf)".into()
            )),
            (
                "read_only_document",
                "document",
                Some("read-only document: package-preserving edits require an editable .docx (reasons: rtf)".into())
            )
        );
        assert_eq!(
            error_details(&rwml::Error::Docx(
                "invalid edit operations: unsupported operation \"noop\"".into()
            )),
            (
                "invalid_edit_operations",
                "input",
                Some("invalid edit operations: unsupported operation \"noop\"".into())
            )
        );
        assert_eq!(
            error_details(&rwml::Error::Render(
                "Markdown export output exceeds the configured 16-byte limit".into()
            )),
            (
                "output_too_large",
                "output",
                Some("Markdown export output exceeds the configured 16-byte limit".into())
            )
        );
        assert_eq!(
            error_details(&rwml::Error::Render(
                "DOCX export output (32 bytes) exceeds the configured 16-byte limit".into()
            )),
            (
                "output_too_large",
                "output",
                Some("DOCX export output (32 bytes) exceeds the configured 16-byte limit".into())
            )
        );
    }

    #[test]
    fn browser_limits_are_fixed_and_conservative() {
        assert_eq!(max_input_bytes(), 32 * 1024 * 1024);
        assert_eq!(max_export_output_bytes(), 16 * 1024 * 1024);
        assert_eq!(max_edit_operations_json_bytes(), 1024 * 1024);
        assert_eq!(max_edit_operations(), 1_000);
    }
}
