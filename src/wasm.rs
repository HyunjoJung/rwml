//! Browser/WASM adapter functions over the same core [`crate::Document`] API.
//!
//! This module is intentionally thin: it does not parse Word files a second way.
//! The exported functions accept raw Word bytes, call the normal Rust core, and
//! return strings that are convenient for JavaScript demos and browser tests.

use crate::Document;
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
use crate::{DocumentReport, Result};

#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
use wasm_bindgen::prelude::*;

/// Maximum UTF-8 output size returned by one WebAssembly Markdown or HTML
/// export call (16 MiB).
///
/// This is intentionally lower than [`crate::DEFAULT_MAX_EXPORT_BYTES`]
/// because WebAssembly retains the Rust string while `wasm-bindgen` copies it
/// into JavaScript memory.
pub const MAX_EXPORT_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

/// Return the maximum Markdown or HTML output size in UTF-8 bytes.
#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
#[wasm_bindgen(js_name = maxExportOutputBytes)]
pub fn max_export_output_bytes() -> usize {
    MAX_EXPORT_OUTPUT_BYTES
}

/// Return the maximum Markdown or HTML output size in UTF-8 bytes.
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn max_export_output_bytes() -> usize {
    MAX_EXPORT_OUTPUT_BYTES
}

/// Extract normalized plain text from `.doc` or `.docx` bytes.
#[cfg(all(target_arch = "wasm32", not(feature = "external-wasm-bindings")))]
#[wasm_bindgen(js_name = extractText)]
pub fn extract_text(bytes: &[u8]) -> std::result::Result<String, JsValue> {
    crate::extract_text(bytes).map_err(js_error)
}

/// Extract normalized plain text from `.doc` or `.docx` bytes.
///
/// # Errors
///
/// Returns an error if the bytes cannot be parsed as `.doc`/`.docx`, exceed
/// resource limits, or contain no indexable text.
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
/// Returns an error if the bytes cannot be opened as a `.doc` or `.docx`
/// document.
#[cfg(any(not(target_arch = "wasm32"), feature = "external-wasm-bindings"))]
pub fn report_json(bytes: &[u8]) -> Result<String> {
    Document::open(bytes).map(|document| report_with_content_warnings(&document))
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
