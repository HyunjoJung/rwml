//! Native Node.js bindings (`rwml-native`, napi-rs) over the public `rwml` Rust API.

#![deny(unsafe_code)]

mod edit_ops;
mod errors;
mod model_json;

use std::fs::File;
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::sync::Mutex;

use napi::bindgen_prelude::{Buffer, Uint8Array};
use napi::Status;
use napi_derive::napi;
use serde_json::{json, Map, Value};

use crate::edit_ops::{
    apply_native_operations, parse_core_property, parse_edit_operations, EditOp,
};
#[cfg(not(feature = "render"))]
use crate::errors::unsupported_feature_error;
use crate::errors::{
    classify_io_error, classify_rwml_error, edit_rejected_error, internal_lock_error,
    internal_panic_error, limit_exceeded_error, read_only_error, to_napi_err, ClassifiedError,
    ErrorContext,
};
use crate::model_json::{
    format_as_str, read_only_reason_as_str, serialize_document_model, serialize_edit_capability,
};

/// Maximum exact integer representable in IEEE-754 double (`Number.MAX_SAFE_INTEGER`).
const MAX_SAFE_JS_INTEGER: f64 = 9_007_199_254_740_991.0;

// Compile-time assertion that `rwml::Document` is `Send`, guaranteeing that
// `Mutex<DocumentInner>` is `Send + Sync`.
const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<rwml::Document>();
};

struct DocumentInner {
    doc: rwml::Document,
    limits: rwml::DocumentLimits,
    max_pages: Option<usize>,
}

/// Optional resource limits accepted by `open`, `openPath`, `extractText`, and `toPdf`.
#[napi(object)]
#[derive(Debug, Default, Clone)]
pub struct OpenOptions {
    pub max_input_bytes: Option<f64>,
    pub max_decompressed_bytes: Option<f64>,
    pub max_text_bytes: Option<f64>,
    pub max_pages: Option<f64>,
}

/// Metadata for a directly editable body paragraph returned by `inspectEditableParagraphs`.
#[napi(object)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditableParagraph {
    pub index: u32,
    pub text: String,
}

#[derive(Debug, Default, Clone, Copy)]
struct ParsedLimits {
    max_input_bytes: Option<usize>,
    max_decompressed_bytes: Option<u64>,
    max_text_bytes: Option<usize>,
    max_pages: Option<usize>,
}

fn validate_non_negative_u64(name: &str, value: Option<f64>) -> napi::Result<Option<u64>> {
    let Some(v) = value else {
        return Ok(None);
    };
    if !v.is_finite() || v < 0.0 || v.fract() != 0.0 || v > MAX_SAFE_JS_INTEGER {
        return Err(napi::Error::new(
            Status::InvalidArg,
            format!("{name} must be a non-negative safe integer"),
        ));
    }
    Ok(Some(v as u64))
}

fn validate_non_negative_usize(name: &str, value: Option<f64>) -> napi::Result<Option<usize>> {
    let Some(u) = validate_non_negative_u64(name, value)? else {
        return Ok(None);
    };
    usize::try_from(u).map(Some).map_err(|_| {
        napi::Error::new(
            Status::InvalidArg,
            format!("{name} exceeds platform integer limit"),
        )
    })
}

fn validate_index_arg(name: &str, value: f64) -> napi::Result<usize> {
    validate_non_negative_usize(name, Some(value))?.ok_or_else(|| {
        napi::Error::new(
            Status::InvalidArg,
            format!("{name} must be a non-negative safe integer"),
        )
    })
}

fn parse_open_options(options: Option<OpenOptions>) -> napi::Result<ParsedLimits> {
    let Some(opts) = options else {
        return Ok(ParsedLimits::default());
    };
    Ok(ParsedLimits {
        max_input_bytes: validate_non_negative_usize("maxInputBytes", opts.max_input_bytes)?,
        max_decompressed_bytes: validate_non_negative_u64(
            "maxDecompressedBytes",
            opts.max_decompressed_bytes,
        )?,
        max_text_bytes: validate_non_negative_usize("maxTextBytes", opts.max_text_bytes)?,
        max_pages: validate_non_negative_usize("maxPages", opts.max_pages)?,
    })
}

fn run_safely<T, F>(f: F) -> napi::Result<T>
where
    F: FnOnce() -> Result<T, ClassifiedError>,
{
    let result = match catch_unwind(AssertUnwindSafe(f)) {
        Ok(res) => res,
        Err(payload) => Err(internal_panic_error(payload)),
    };
    result.map_err(to_napi_err)
}

fn input_limit_error(actual: usize, limit: usize) -> ClassifiedError {
    let mut details = Map::new();
    details.insert("location".to_owned(), Value::String("input".to_owned()));
    details.insert("limit".to_owned(), Value::from(limit));
    details.insert("actual".to_owned(), Value::from(actual));
    limit_exceeded_error(
        format!("input size ({actual} bytes) exceeds maxInputBytes ({limit} bytes)"),
        details,
    )
}

fn check_input_slice(
    slice: &[u8],
    max_input_bytes: Option<usize>,
) -> Result<&[u8], ClassifiedError> {
    if let Some(limit) = max_input_bytes {
        if slice.len() > limit {
            return Err(input_limit_error(slice.len(), limit));
        }
    }
    Ok(slice)
}

fn read_path_bounded(
    path: &Path,
    max_input_bytes: Option<usize>,
) -> Result<Vec<u8>, ClassifiedError> {
    let mut file = File::open(path).map_err(|err| classify_io_error(&err, path))?;
    if let Some(limit) = max_input_bytes {
        if let Ok(meta) = file.metadata() {
            if meta.is_file() && meta.len() > limit as u64 {
                let actual = usize::try_from(meta.len()).unwrap_or(usize::MAX);
                return Err(input_limit_error(actual, limit));
            }
        }
        let cap = (limit as u64).saturating_add(1);
        let mut buf = Vec::new();
        file.take(cap)
            .read_to_end(&mut buf)
            .map_err(|err| classify_io_error(&err, path))?;
        if buf.len() > limit {
            return Err(input_limit_error(buf.len(), limit));
        }
        return Ok(buf);
    }
    let mut buf = Vec::new();
    file.read_to_end(&mut buf)
        .map_err(|err| classify_io_error(&err, path))?;
    Ok(buf)
}

fn build_limits(parsed: ParsedLimits) -> rwml::DocumentLimits {
    let mut limits = rwml::DocumentLimits::new();
    if let Some(v) = parsed.max_decompressed_bytes {
        limits = limits.with_max_decompressed_bytes(v);
    }
    if let Some(v) = parsed.max_text_bytes {
        limits = limits.with_max_text_bytes(v);
    }
    limits
}

fn ensure_editable(doc: &rwml::Document) -> Result<(), ClassifiedError> {
    let cap = doc.edit_capability();
    if cap.package_preserving {
        return Ok(());
    }
    let format = format_as_str(doc.report().format);
    let reasons: Vec<&'static str> = cap
        .read_only_reasons
        .iter()
        .map(read_only_reason_as_str)
        .collect();
    Err(read_only_error(format, &reasons))
}

#[cfg(feature = "render")]
fn render_document_pdf(
    doc: &rwml::Document,
    max_pages: Option<usize>,
) -> Result<Vec<u8>, ClassifiedError> {
    let mut options = rwml::RenderOptions::new();
    #[cfg(feature = "bundled-fonts")]
    {
        options = options.with_fonts([
            rwml_fonts::noto_sans_kr_subset_with_hanja().to_vec(),
            rwml_fonts::noto_sans_arabic_subset().to_vec(),
            rwml_fonts::noto_sans_hebrew_subset().to_vec(),
        ]);
    }
    if let Some(pages) = max_pages {
        options = options.with_max_pages(pages);
    }
    doc.to_pdf_with_options(&options)
        .map_err(|err| classify_rwml_error(&err, ErrorContext::Render))
}

#[cfg(not(feature = "render"))]
fn render_document_pdf(
    _doc: &rwml::Document,
    _max_pages: Option<usize>,
) -> Result<Vec<u8>, ClassifiedError> {
    Err(unsupported_feature_error(
        "render",
        "PDF rendering is not enabled in this rwml-native build (rebuild with the 'render' Cargo feature)",
    ))
}

/// Internal native handle wrapped by the exported JavaScript `Document` class.
#[napi]
pub struct NativeDocument {
    inner: Mutex<DocumentInner>,
}

impl NativeDocument {
    fn from_bytes(bytes: &[u8], parsed: ParsedLimits) -> Result<Self, ClassifiedError> {
        let limits = build_limits(parsed);
        let doc = rwml::Document::open_with_limits(bytes, &limits)
            .map_err(|err| classify_rwml_error(&err, ErrorContext::Open))?;
        Ok(Self {
            inner: Mutex::new(DocumentInner {
                doc,
                limits,
                max_pages: parsed.max_pages,
            }),
        })
    }

    fn apply_wasm_edit_batch(
        &self,
        ops_json: &str,
    ) -> Result<(Vec<String>, usize), ClassifiedError> {
        let mut guard = self.inner.lock().map_err(|_| internal_lock_error())?;
        ensure_editable(&guard.doc)?;
        let current_bytes = guard
            .doc
            .save()
            .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
        let edited = rwml::wasm::edit_docx(&current_bytes, ops_json).map_err(|err| {
            let mut classified = classify_rwml_error(&err, ErrorContext::Edit);
            if err.is_export_output_limit_exceeded() {
                classified.message = format!(
                    "{} (setBodyParagraphText and replaceBodySubstring delegate via rwml 0.3.0's 16 MiB adapter; use native replaceBodyText, setTableCellText, or setCoreProperty for >16 MiB packages)",
                    classified.message
                );
            }
            classified
        })?;
        let reopened = rwml::Document::open_with_limits(&edited.bytes, &guard.limits)
            .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
        guard.doc = reopened;
        Ok((edited.edited_parts, edited.applied_operations))
    }
}

#[napi]
impl NativeDocument {
    /// Detected source format: `"docx"`, `"doc"`, or `"rtf"`.
    #[napi(getter)]
    pub fn format(&self) -> napi::Result<String> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(format_as_str(guard.doc.report().format).to_owned())
        })
    }

    /// Return normalized plain text across all sub-documents.
    #[napi]
    pub fn text(&self) -> napi::Result<String> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(guard.doc.text())
        })
    }

    /// Return normalized main body text.
    #[napi]
    pub fn main_text(&self) -> napi::Result<String> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(guard.doc.main_text())
        })
    }

    /// Return extracted comment/annotation text.
    #[napi]
    pub fn annotation_text(&self) -> napi::Result<String> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(guard.doc.annotation_text())
        })
    }

    /// Render the document as GitHub-Flavored Markdown.
    #[napi]
    pub fn to_markdown(&self) -> napi::Result<String> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            guard
                .doc
                .to_markdown_with_max_bytes(rwml::DEFAULT_MAX_EXPORT_BYTES)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Export))
        })
    }

    /// Render the document as semantic HTML.
    #[napi]
    pub fn to_html(&self) -> napi::Result<String> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            guard
                .doc
                .to_html_with_max_bytes(rwml::DEFAULT_MAX_EXPORT_BYTES)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Export))
        })
    }

    /// Convert the document to a fresh `.docx` buffer, bounded by `DEFAULT_MAX_EXPORT_BYTES`.
    #[napi]
    pub fn to_docx(&self) -> napi::Result<Buffer> {
        let bytes = run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            let out = guard.doc.to_docx();
            if out.is_empty() {
                let model = guard.doc.model();
                return match rwml::try_write_docx(&model) {
                    Ok(fallback) => {
                        if fallback.len() > rwml::DEFAULT_MAX_EXPORT_BYTES {
                            let mut details = Map::new();
                            details
                                .insert("location".to_owned(), Value::String("output".to_owned()));
                            details.insert(
                                "limit".to_owned(),
                                Value::from(rwml::DEFAULT_MAX_EXPORT_BYTES),
                            );
                            details.insert("actual".to_owned(), Value::from(fallback.len()));
                            return Err(limit_exceeded_error(
                                format!(
                                    "DOCX export output ({} bytes) exceeds the {}-byte limit",
                                    fallback.len(),
                                    rwml::DEFAULT_MAX_EXPORT_BYTES
                                ),
                                details,
                            ));
                        }
                        Ok(fallback)
                    }
                    Err(err) => Err(classify_rwml_error(&err, ErrorContext::Export)),
                };
            }
            if out.len() > rwml::DEFAULT_MAX_EXPORT_BYTES {
                let mut details = Map::new();
                details.insert("location".to_owned(), Value::String("output".to_owned()));
                details.insert(
                    "limit".to_owned(),
                    Value::from(rwml::DEFAULT_MAX_EXPORT_BYTES),
                );
                details.insert("actual".to_owned(), Value::from(out.len()));
                return Err(limit_exceeded_error(
                    format!(
                        "DOCX export output ({} bytes) exceeds the {}-byte limit",
                        out.len(),
                        rwml::DEFAULT_MAX_EXPORT_BYTES
                    ),
                    details,
                ));
            }
            Ok(out)
        })?;
        Ok(Buffer::from(bytes))
    }

    /// Render the document to PDF bytes (requires the `render` feature).
    #[napi]
    pub fn to_pdf(&self) -> napi::Result<Buffer> {
        let bytes = run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            render_document_pdf(&guard.doc, guard.max_pages)
        })?;
        Ok(Buffer::from(bytes))
    }

    /// Return machine-readable `DocumentReport` + `ContentWarning` JSON.
    #[napi]
    pub fn report_json(&self) -> napi::Result<String> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(guard
                .doc
                .report()
                .to_json_with_content_warnings(&guard.doc.content_warnings()))
        })
    }

    /// Return bounded structured JSON for `DocModel` and document annotations.
    #[napi]
    pub fn model_json(&self) -> napi::Result<String> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            serialize_document_model(&guard.doc)
        })
    }

    /// Return JSON describing package-preserving edit capability and read-only reasons.
    #[napi]
    pub fn edit_capability_json(&self) -> napi::Result<String> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(serialize_edit_capability(&guard.doc.edit_capability()))
        })
    }

    /// Inspect directly editable body paragraphs as an array of `{ index, text }`.
    #[napi]
    pub fn inspect_editable_paragraphs(&self) -> napi::Result<Vec<EditableParagraph>> {
        run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            if !guard.doc.edit_capability().package_preserving {
                return Ok(Vec::new());
            }
            let saved = guard
                .doc
                .save()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            let raw = rwml::wasm::inspect_editable_paragraphs(&saved)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            let parsed: Value = serde_json::from_str(&raw).map_err(|err| {
                edit_rejected_error(
                    format!("failed to parse editable paragraphs metadata: {err}"),
                    None,
                )
            })?;
            let mut out = Vec::new();
            if let Some(items) = parsed.get("paragraphs").and_then(Value::as_array) {
                for item in items {
                    let index = item
                        .get("index")
                        .and_then(Value::as_u64)
                        .and_then(|v| u32::try_from(v).ok())
                        .ok_or_else(|| {
                            edit_rejected_error("invalid paragraph index in metadata", None)
                        })?;
                    let text = item
                        .get("text")
                        .and_then(Value::as_str)
                        .ok_or_else(|| {
                            edit_rejected_error("invalid paragraph text in metadata", None)
                        })?
                        .to_owned();
                    out.push(EditableParagraph { index, text });
                }
            }
            Ok(out)
        })
    }

    /// Replace exact matching body text runs while preserving untouched `.docx` parts.
    #[napi]
    pub fn replace_body_text(&self, old_text: String, new_text: String) -> napi::Result<u32> {
        run_safely(|| {
            let mut guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            ensure_editable(&guard.doc)?;
            let mut session = guard
                .doc
                .edit_session()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            let count = session
                .replace_body_text(&old_text, &new_text)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            session
                .commit()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            Ok(u32::try_from(count).unwrap_or(u32::MAX))
        })
    }

    /// Replace matching substrings inside body text runs while preserving untouched `.docx` parts.
    ///
    /// Note: in `rwml 0.3.0`, this operation delegates through `rwml::wasm::edit_docx`
    /// (16 MiB saved `.docx` ceiling).
    #[napi]
    pub fn replace_body_substring(&self, old_text: String, new_text: String) -> napi::Result<u32> {
        run_safely(|| {
            if old_text.is_empty() {
                return Err(edit_rejected_error(
                    "replaceBodySubstring requires non-empty search text",
                    None,
                ));
            }
            let ops_json = json!([
                {
                    "op": "replace_body_substring",
                    "old": old_text,
                    "new": new_text,
                }
            ])
            .to_string();
            let (_parts, count) = self.apply_wasm_edit_batch(&ops_json)?;
            Ok(u32::try_from(count).unwrap_or(u32::MAX))
        })
    }

    /// Set the text of a directly editable body paragraph by index.
    ///
    /// Note: in `rwml 0.3.0`, this operation delegates through `rwml::wasm::edit_docx`
    /// (16 MiB saved `.docx` ceiling).
    #[napi]
    pub fn set_body_paragraph_text(&self, index: f64, text: String) -> napi::Result<()> {
        let idx = validate_index_arg("index", index)?;
        run_safely(|| {
            let ops_json = json!([
                {
                    "op": "set_paragraph_text",
                    "index": idx,
                    "text": text,
                }
            ])
            .to_string();
            let _ = self.apply_wasm_edit_batch(&ops_json)?;
            Ok(())
        })
    }

    /// Set the text of a table cell `(table, row, col)` while preserving untouched `.docx` parts.
    #[napi]
    pub fn set_table_cell_text(
        &self,
        table: f64,
        row: f64,
        col: f64,
        text: String,
    ) -> napi::Result<()> {
        let table_idx = validate_index_arg("table", table)?;
        let row_idx = validate_index_arg("row", row)?;
        let col_idx = validate_index_arg("col", col)?;
        run_safely(|| {
            let mut guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            ensure_editable(&guard.doc)?;
            let mut session = guard
                .doc
                .edit_session()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            session
                .set_table_cell_text(table_idx, row_idx, col_idx, &text)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            session
                .commit()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            Ok(())
        })
    }

    /// Set a `.docx` core document property (e.g. `"title"`, `"creator"`, `"subject"`).
    #[napi]
    pub fn set_core_property(&self, name: String, value: String) -> napi::Result<()> {
        run_safely(|| {
            let property = parse_core_property(&name)?;
            let mut guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            ensure_editable(&guard.doc)?;
            let mut session = guard
                .doc
                .edit_session()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            session
                .set_core_property(property, &value)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            session
                .commit()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            Ok(())
        })
    }

    /// Atomically apply a JSON array of package-preserving edit operations and return edited part paths.
    #[napi]
    pub fn apply_edit_operations(&self, ops_json: String) -> napi::Result<Vec<String>> {
        run_safely(|| {
            let ops = parse_edit_operations(&ops_json)?;
            if ops.iter().all(EditOp::is_native) {
                let mut guard = self.inner.lock().map_err(|_| internal_lock_error())?;
                ensure_editable(&guard.doc)?;
                return apply_native_operations(&mut guard.doc, &ops);
            }
            let (parts, _count) = self.apply_wasm_edit_batch(&ops_json)?;
            Ok(parts)
        })
    }

    /// Save the retained `.docx` package to a `Buffer` with untouched parts preserved verbatim.
    #[napi]
    pub fn save(&self) -> napi::Result<Buffer> {
        let bytes = run_safely(|| {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            ensure_editable(&guard.doc)?;
            guard
                .doc
                .save()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))
        })?;
        Ok(Buffer::from(bytes))
    }

    /// Save the retained `.docx` package to a filesystem path without touching the target on failure.
    #[napi]
    pub fn save_path(&self, path: String) -> napi::Result<()> {
        run_safely(|| {
            let target = Path::new(&path);
            let bytes = {
                let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
                ensure_editable(&guard.doc)?;
                guard
                    .doc
                    .save()
                    .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?
            };
            std::fs::write(target, &bytes).map_err(|err| classify_io_error(&err, target))?;
            Ok(())
        })
    }
}

/// Open a `.docx`, `.doc`, or `.rtf` document from a `Buffer` or `Uint8Array`.
#[napi]
pub fn open(data: Uint8Array, options: Option<OpenOptions>) -> napi::Result<NativeDocument> {
    let parsed = parse_open_options(options)?;
    run_safely(|| {
        let slice = check_input_slice(&data, parsed.max_input_bytes)?;
        NativeDocument::from_bytes(slice, parsed)
    })
}

/// Open a `.docx`, `.doc`, or `.rtf` document from a filesystem path.
#[napi]
pub fn open_path(path: String, options: Option<OpenOptions>) -> napi::Result<NativeDocument> {
    let parsed = parse_open_options(options)?;
    run_safely(|| {
        let target = Path::new(&path);
        let bytes = read_path_bounded(target, parsed.max_input_bytes)?;
        NativeDocument::from_bytes(&bytes, parsed)
    })
}

/// Extract normalized plain text directly from `.docx`, `.doc`, or `.rtf` bytes.
#[napi]
pub fn extract_text(data: Uint8Array, options: Option<OpenOptions>) -> napi::Result<String> {
    let parsed = parse_open_options(options)?;
    run_safely(|| {
        let slice = check_input_slice(&data, parsed.max_input_bytes)?;
        if parsed.max_decompressed_bytes.is_none() && parsed.max_text_bytes.is_none() {
            rwml::extract_text(slice).map_err(|err| classify_rwml_error(&err, ErrorContext::Open))
        } else {
            let limits = build_limits(parsed);
            rwml::OpenOptions::new()
                .with_limits(limits)
                .extract_text(slice)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Open))
        }
    })
}

/// Render `.docx`, `.doc`, or `.rtf` bytes directly to a PDF `Buffer` (requires `render` feature).
#[napi]
pub fn to_pdf(data: Uint8Array, options: Option<OpenOptions>) -> napi::Result<Buffer> {
    let parsed = parse_open_options(options)?;
    let pdf: Vec<u8> = run_safely(|| {
        let slice = check_input_slice(&data, parsed.max_input_bytes)?;
        #[cfg(not(feature = "render"))]
        {
            let _ = slice;
            Err(unsupported_feature_error(
                "render",
                "PDF rendering is not enabled in this rwml-native build (rebuild with the 'render' Cargo feature)",
            ))
        }
        #[cfg(feature = "render")]
        {
            let limits = build_limits(parsed);
            let doc = rwml::Document::open_with_limits(slice, &limits)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Open))?;
            render_document_pdf(&doc, parsed.max_pages)
        }
    })?;
    Ok(Buffer::from(pdf))
}

/// Return `true` if this build includes native PDF rendering support.
#[napi]
pub fn has_render_support() -> bool {
    cfg!(feature = "render")
}

/// Return the `rwml-native` package version string.
#[napi]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn validates_open_options_boundaries() {
        assert!(parse_open_options(None).is_ok());
        assert!(parse_open_options(Some(OpenOptions {
            max_input_bytes: Some(0.0),
            max_decompressed_bytes: Some(1024.0),
            max_text_bytes: Some(512.0),
            max_pages: Some(10.0),
        }))
        .is_ok());

        for bad in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 1.5, 1e20] {
            assert!(
                validate_non_negative_usize("maxInputBytes", Some(bad)).is_err(),
                "expected {bad} to be rejected"
            );
            assert!(
                validate_non_negative_u64("maxDecompressedBytes", Some(bad)).is_err(),
                "expected {bad} to be rejected"
            );
        }
    }

    #[test]
    fn enforces_bounded_input_slice_and_read_path() {
        assert!(check_input_slice(b"1234", Some(4)).is_ok());
        assert_eq!(
            check_input_slice(b"12345", Some(4)).unwrap_err().kind,
            "limit_exceeded"
        );
    }
}
