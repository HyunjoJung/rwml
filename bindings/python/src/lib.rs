//! Native Python bindings (`rwml_py`) over the public `rwml` Rust API.

#![deny(unsafe_code)]

mod edit_ops;
mod errors;
mod model_json;

use std::fs::File;
use std::io::Read;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use pyo3::exceptions::PyTypeError;
use pyo3::prelude::*;
use pyo3::types::{PyByteArray, PyBytes, PyDict, PyList};
use serde_json::{json, Map, Value};

use crate::edit_ops::{
    apply_native_operations, parse_core_property, parse_edit_operations, EditOp,
};
#[cfg(not(feature = "render"))]
use crate::errors::unsupported_feature_error;
use crate::errors::{
    classify_io_error, classify_rwml_error, edit_rejected_error, internal_lock_error,
    internal_panic_error, limit_exceeded_error, read_only_error, to_py_err, ClassifiedError,
    ErrorContext,
};
use crate::model_json::{
    format_as_str, read_only_reason_as_str, serialize_document_model, serialize_edit_capability,
};

// Compile-time assertion that `rwml::Document` is `Send`, guaranteeing that
// `Mutex<DocumentInner>` is `Send + Sync` for safe multi-threaded Python access.
const _: fn() = || {
    fn assert_send<T: Send>() {}
    assert_send::<rwml::Document>();
};

struct DocumentInner {
    doc: rwml::Document,
    limits: rwml::DocumentLimits,
    max_pages: Option<usize>,
}

fn run_detached<T, F>(py: Python<'_>, f: F) -> PyResult<T>
where
    T: Send,
    F: FnOnce() -> Result<T, ClassifiedError> + Send,
{
    let result = py.detach(|| match catch_unwind(AssertUnwindSafe(f)) {
        Ok(res) => res,
        Err(payload) => Err(internal_panic_error(payload)),
    });
    result.map_err(|err| to_py_err(py, err))
}

fn input_limit_error(actual: usize, limit: usize) -> ClassifiedError {
    let mut details = Map::new();
    details.insert("location".to_owned(), Value::String("input".to_owned()));
    details.insert("limit".to_owned(), Value::from(limit));
    details.insert("actual".to_owned(), Value::from(actual));
    limit_exceeded_error(
        format!("input size ({actual} bytes) exceeds max_input_bytes ({limit} bytes)"),
        details,
    )
}

fn extract_input_bytes(
    py: Python<'_>,
    data: &Bound<'_, PyAny>,
    max_input_bytes: Option<usize>,
) -> PyResult<Vec<u8>> {
    if let Ok(bytes) = data.cast::<PyBytes>() {
        let slice = bytes.as_bytes();
        if let Some(limit) = max_input_bytes {
            if slice.len() > limit {
                return Err(to_py_err(py, input_limit_error(slice.len(), limit)));
            }
        }
        return Ok(slice.to_vec());
    }

    if let Ok(bytearray) = data.cast::<PyByteArray>() {
        let len = bytearray.len();
        if let Some(limit) = max_input_bytes {
            if len > limit {
                return Err(to_py_err(py, input_limit_error(len, limit)));
            }
        }
        return Ok(bytearray.to_vec());
    }

    let builtins = py.import("builtins")?;
    let mv_type = builtins.getattr("memoryview")?;
    if data.is_instance(&mv_type)? {
        let nbytes: usize = data.getattr("nbytes")?.extract()?;
        if let Some(limit) = max_input_bytes {
            if nbytes > limit {
                return Err(to_py_err(py, input_limit_error(nbytes, limit)));
            }
        }
        // Single-copy fast path for full, contiguous 1D byte views over `bytes`/`bytearray`
        // (avoids allocating an intermediate `PyBytes` via `memoryview.tobytes()`).
        let is_c_contiguous: bool = data
            .getattr("c_contiguous")
            .and_then(|v| v.extract())
            .unwrap_or(false);
        let ndim: usize = data.getattr("ndim").and_then(|v| v.extract()).unwrap_or(0);
        let itemsize: usize = data
            .getattr("itemsize")
            .and_then(|v| v.extract())
            .unwrap_or(0);
        let strides: Vec<isize> = data
            .getattr("strides")
            .and_then(|v| v.extract())
            .unwrap_or_default();
        if is_c_contiguous && ndim == 1 && itemsize == 1 && strides == [1] {
            if let Ok(backing) = data.getattr("obj") {
                if let Ok(bytes) = backing.cast::<PyBytes>() {
                    if bytes.as_bytes().len() == nbytes {
                        return Ok(bytes.as_bytes().to_vec());
                    }
                } else if let Ok(bytearray) = backing.cast::<PyByteArray>() {
                    if bytearray.len() == nbytes {
                        return Ok(bytearray.to_vec());
                    }
                }
            }
        }
        let raw_obj = data.call_method0("tobytes")?;
        let raw_bytes = raw_obj.cast::<PyBytes>()?;
        return Ok(raw_bytes.as_bytes().to_vec());
    }

    Err(PyTypeError::new_err(
        "expected bytes, bytearray, or memoryview",
    ))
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

fn build_limits(
    max_decompressed_bytes: Option<u64>,
    max_text_bytes: Option<usize>,
) -> rwml::DocumentLimits {
    let mut limits = rwml::DocumentLimits::new();
    if let Some(v) = max_decompressed_bytes {
        limits = limits.with_max_decompressed_bytes(v);
    }
    if let Some(v) = max_text_bytes {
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
        "PDF rendering is not enabled in this rwml-py build (rebuild with the 'render' Cargo feature)",
    ))
}

/// An opened Word document (`.docx`, `.doc`, or `.rtf`).
#[pyclass(module = "rwml_py", frozen)]
pub struct Document {
    inner: Mutex<DocumentInner>,
}

impl Document {
    fn from_bytes(
        bytes: &[u8],
        max_decompressed_bytes: Option<u64>,
        max_text_bytes: Option<usize>,
        max_pages: Option<usize>,
    ) -> Result<Self, ClassifiedError> {
        let limits = build_limits(max_decompressed_bytes, max_text_bytes);
        let doc = rwml::Document::open_with_limits(bytes, &limits)
            .map_err(|err| classify_rwml_error(&err, ErrorContext::Open))?;
        Ok(Self {
            inner: Mutex::new(DocumentInner {
                doc,
                limits,
                max_pages,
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
                    "{} (set_body_paragraph_text and replace_body_substring delegate via rwml 0.3.0's 16 MiB adapter; use native replace_body_text, set_table_cell_text, or set_core_property for >16 MiB packages)",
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

#[pymethods]
impl Document {
    /// Detected source format: `"docx"`, `"doc"`, or `"rtf"`.
    #[getter]
    fn format(&self, py: Python<'_>) -> PyResult<&'static str> {
        run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(format_as_str(guard.doc.report().format))
        })
    }

    /// Return normalized plain text across all sub-documents.
    fn text(&self, py: Python<'_>) -> PyResult<String> {
        run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(guard.doc.text())
        })
    }

    /// Return normalized main body text.
    fn main_text(&self, py: Python<'_>) -> PyResult<String> {
        run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(guard.doc.main_text())
        })
    }

    /// Return extracted comment/annotation text.
    fn annotation_text(&self, py: Python<'_>) -> PyResult<String> {
        run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(guard.doc.annotation_text())
        })
    }

    /// Render the document as GitHub-Flavored Markdown.
    fn to_markdown(&self, py: Python<'_>) -> PyResult<String> {
        run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            guard
                .doc
                .to_markdown_with_max_bytes(rwml::DEFAULT_MAX_EXPORT_BYTES)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Export))
        })
    }

    /// Render the document as semantic HTML.
    fn to_html(&self, py: Python<'_>) -> PyResult<String> {
        run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            guard
                .doc
                .to_html_with_max_bytes(rwml::DEFAULT_MAX_EXPORT_BYTES)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Export))
        })
    }

    /// Convert the document to a fresh `.docx` byte buffer, bounded by `DEFAULT_MAX_EXPORT_BYTES`.
    fn to_docx<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            let out = guard.doc.to_docx();
            if out.is_empty() {
                // Probe fallible writer to surface the true core error kind (e.g.
                // table nesting `limit_exceeded` vs ZIP packaging failure).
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
        Ok(PyBytes::new(py, &bytes))
    }

    /// Render the document to PDF bytes (requires the `render` feature).
    fn to_pdf<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            render_document_pdf(&guard.doc, guard.max_pages)
        })?;
        Ok(PyBytes::new(py, &bytes))
    }

    /// Return machine-readable `DocumentReport` + `ContentWarning` JSON.
    fn report_json(&self, py: Python<'_>) -> PyResult<String> {
        run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(guard
                .doc
                .report()
                .to_json_with_content_warnings(&guard.doc.content_warnings()))
        })
    }

    /// Return bounded structured JSON for `DocModel` and document annotations.
    fn model_json(&self, py: Python<'_>) -> PyResult<String> {
        run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            serialize_document_model(&guard.doc)
        })
    }

    /// Return JSON describing package-preserving edit capability and read-only reasons.
    fn edit_capability_json(&self, py: Python<'_>) -> PyResult<String> {
        run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            Ok(serialize_edit_capability(&guard.doc.edit_capability()))
        })
    }

    /// Inspect directly editable body paragraphs as a list of `{"index": int, "text": str}`.
    fn inspect_editable_paragraphs<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let paragraphs: Vec<(usize, String)> = run_detached(py, || {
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
                        .and_then(|v| usize::try_from(v).ok())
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
                    out.push((index, text));
                }
            }
            Ok(out)
        })?;

        let list = PyList::empty(py);
        for (index, text) in paragraphs {
            let entry = PyDict::new(py);
            entry.set_item("index", index)?;
            entry.set_item("text", text)?;
            list.append(entry)?;
        }
        Ok(list)
    }

    /// Replace exact matching body text runs while preserving untouched `.docx` parts.
    fn replace_body_text(&self, py: Python<'_>, old: String, new: String) -> PyResult<usize> {
        run_detached(py, || {
            let mut guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            ensure_editable(&guard.doc)?;
            let mut session = guard
                .doc
                .edit_session()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            let count = session
                .replace_body_text(&old, &new)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            session
                .commit()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            Ok(count)
        })
    }

    /// Replace matching substrings inside body text runs while preserving untouched `.docx` parts.
    ///
    /// Note: in `rwml 0.3.0`, this operation delegates through `rwml::wasm::edit_docx`,
    /// which enforces a 16 MiB saved `.docx` output ceiling. For larger `.docx` files,
    /// use native `replace_body_text`, `set_table_cell_text`, or `set_core_property`.
    fn replace_body_substring(&self, py: Python<'_>, old: String, new: String) -> PyResult<usize> {
        run_detached(py, || {
            if old.is_empty() {
                return Err(edit_rejected_error(
                    "replace_body_substring requires non-empty search text",
                    None,
                ));
            }
            let ops_json = json!([
                {
                    "op": "replace_body_substring",
                    "old": old,
                    "new": new,
                }
            ])
            .to_string();
            let (_parts, count) = self.apply_wasm_edit_batch(&ops_json)?;
            Ok(count)
        })
    }

    /// Set the text of a directly editable body paragraph by index.
    ///
    /// Note: in `rwml 0.3.0`, this operation delegates through `rwml::wasm::edit_docx`,
    /// which enforces a 16 MiB saved `.docx` output ceiling. For larger `.docx` files,
    /// use native `replace_body_text`, `set_table_cell_text`, or `set_core_property`.
    fn set_body_paragraph_text(&self, py: Python<'_>, index: usize, text: String) -> PyResult<()> {
        run_detached(py, || {
            let ops_json = json!([
                {
                    "op": "set_paragraph_text",
                    "index": index,
                    "text": text,
                }
            ])
            .to_string();
            let _ = self.apply_wasm_edit_batch(&ops_json)?;
            Ok(())
        })
    }

    /// Set the text of a table cell `(table, row, col)` while preserving untouched `.docx` parts.
    fn set_table_cell_text(
        &self,
        py: Python<'_>,
        table: usize,
        row: usize,
        col: usize,
        text: String,
    ) -> PyResult<()> {
        run_detached(py, || {
            let mut guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            ensure_editable(&guard.doc)?;
            let mut session = guard
                .doc
                .edit_session()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            session
                .set_table_cell_text(table, row, col, &text)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            session
                .commit()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?;
            Ok(())
        })
    }

    /// Set a `.docx` core document property (e.g. `"title"`, `"creator"`, `"subject"`).
    fn set_core_property(&self, py: Python<'_>, name: String, value: String) -> PyResult<()> {
        run_detached(py, || {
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
    ///
    /// Batches using only native `rwml::EditSession` operations (`replace_body_text`,
    /// `replace_header_footer_text`, `replace_note_text`, `set_core_property`,
    /// `insert_body_paragraph`, `remove_body_block`, `move_body_block`, `set_table_cell_text`,
    /// `accept_all_revisions`, `reject_all_revisions`, `set_hyperlink_target`,
    /// `set_comment_text`, `fill_content_control_by_tag`) execute directly in memory with
    /// no 16 MiB adapter cap. Batches containing `set_paragraph_text` or
    /// `replace_body_substring` delegate through `rwml::wasm::edit_docx` (16 MiB cap).
    fn apply_edit_operations(&self, py: Python<'_>, ops_json: String) -> PyResult<Vec<String>> {
        run_detached(py, || {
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

    /// Save the retained `.docx` package to bytes with untouched parts preserved verbatim.
    fn save<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = run_detached(py, || {
            let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
            ensure_editable(&guard.doc)?;
            guard
                .doc
                .save()
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))
        })?;
        Ok(PyBytes::new(py, &bytes))
    }

    /// Save the retained `.docx` package to a filesystem path.
    fn save_path(&self, py: Python<'_>, path: PathBuf) -> PyResult<()> {
        run_detached(py, || {
            let bytes = {
                let guard = self.inner.lock().map_err(|_| internal_lock_error())?;
                ensure_editable(&guard.doc)?;
                guard
                    .doc
                    .save()
                    .map_err(|err| classify_rwml_error(&err, ErrorContext::Edit))?
            };
            std::fs::write(&path, &bytes).map_err(|err| classify_io_error(&err, &path))?;
            Ok(())
        })
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let fmt = self.format(py)?;
        Ok(format!("Document(format={fmt:?})"))
    }
}

/// Open a `.docx`, `.doc`, or `.rtf` document from raw bytes, bytearray, or memoryview.
#[pyfunction]
#[pyo3(signature = (
    data,
    *,
    max_input_bytes = None,
    max_decompressed_bytes = None,
    max_text_bytes = None,
    max_pages = None
))]
fn open(
    py: Python<'_>,
    data: &Bound<'_, PyAny>,
    max_input_bytes: Option<usize>,
    max_decompressed_bytes: Option<u64>,
    max_text_bytes: Option<usize>,
    max_pages: Option<usize>,
) -> PyResult<Document> {
    let bytes = extract_input_bytes(py, data, max_input_bytes)?;
    run_detached(py, move || {
        Document::from_bytes(&bytes, max_decompressed_bytes, max_text_bytes, max_pages)
    })
}

/// Open a `.docx`, `.doc`, or `.rtf` document from a file path.
#[pyfunction]
#[pyo3(signature = (
    path,
    *,
    max_input_bytes = None,
    max_decompressed_bytes = None,
    max_text_bytes = None,
    max_pages = None
))]
fn open_path(
    py: Python<'_>,
    path: PathBuf,
    max_input_bytes: Option<usize>,
    max_decompressed_bytes: Option<u64>,
    max_text_bytes: Option<usize>,
    max_pages: Option<usize>,
) -> PyResult<Document> {
    run_detached(py, move || {
        let bytes = read_path_bounded(&path, max_input_bytes)?;
        Document::from_bytes(&bytes, max_decompressed_bytes, max_text_bytes, max_pages)
    })
}

/// Extract normalized plain text directly from `.docx`, `.doc`, or `.rtf` bytes.
#[pyfunction]
#[pyo3(signature = (
    data,
    *,
    max_input_bytes = None,
    max_decompressed_bytes = None,
    max_text_bytes = None
))]
fn extract_text(
    py: Python<'_>,
    data: &Bound<'_, PyAny>,
    max_input_bytes: Option<usize>,
    max_decompressed_bytes: Option<u64>,
    max_text_bytes: Option<usize>,
) -> PyResult<String> {
    let bytes = extract_input_bytes(py, data, max_input_bytes)?;
    run_detached(py, move || {
        if max_decompressed_bytes.is_none() && max_text_bytes.is_none() {
            rwml::extract_text(&bytes).map_err(|err| classify_rwml_error(&err, ErrorContext::Open))
        } else {
            let limits = build_limits(max_decompressed_bytes, max_text_bytes);
            rwml::OpenOptions::new()
                .with_limits(limits)
                .extract_text(&bytes)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Open))
        }
    })
}

/// Render `.docx`, `.doc`, or `.rtf` bytes directly to PDF bytes (requires `render` feature).
#[pyfunction]
#[pyo3(signature = (
    data,
    *,
    max_input_bytes = None,
    max_decompressed_bytes = None,
    max_text_bytes = None,
    max_pages = None
))]
fn to_pdf<'py>(
    py: Python<'py>,
    data: &Bound<'_, PyAny>,
    max_input_bytes: Option<usize>,
    max_decompressed_bytes: Option<u64>,
    max_text_bytes: Option<usize>,
    max_pages: Option<usize>,
) -> PyResult<Bound<'py, PyBytes>> {
    let bytes = extract_input_bytes(py, data, max_input_bytes)?;
    let pdf: Vec<u8> = run_detached(py, move || {
        #[cfg(not(feature = "render"))]
        {
            let _ = (bytes, max_decompressed_bytes, max_text_bytes, max_pages);
            Err(unsupported_feature_error(
                "render",
                "PDF rendering is not enabled in this rwml-py build (rebuild with the 'render' Cargo feature)",
            ))
        }
        #[cfg(feature = "render")]
        {
            let limits = build_limits(max_decompressed_bytes, max_text_bytes);
            let doc = rwml::Document::open_with_limits(&bytes, &limits)
                .map_err(|err| classify_rwml_error(&err, ErrorContext::Open))?;
            render_document_pdf(&doc, max_pages)
        }
    })?;
    Ok(PyBytes::new(py, &pdf))
}

/// Return `True` if this build includes native PDF rendering support.
#[pyfunction]
fn has_render_support() -> bool {
    cfg!(feature = "render")
}

/// Return the `rwml-py` package version string.
#[pyfunction]
fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

#[pymodule]
fn _rwml_py(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Document>()?;
    m.add_function(wrap_pyfunction!(open, m)?)?;
    m.add_function(wrap_pyfunction!(open_path, m)?)?;
    m.add_function(wrap_pyfunction!(extract_text, m)?)?;
    m.add_function(wrap_pyfunction!(to_pdf, m)?)?;
    m.add_function(wrap_pyfunction!(has_render_support, m)?)?;
    m.add_function(wrap_pyfunction!(version, m)?)?;
    Ok(())
}
