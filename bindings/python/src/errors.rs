//! Structured error classification and Python `RwmlError` conversion.

#![deny(unsafe_code)]

use std::any::Any;
use std::path::Path;

use pyo3::exceptions::PyRuntimeError;
use pyo3::prelude::*;
use pyo3::sync::PyOnceLock;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyString};
use serde_json::{Map, Value};

static RWML_ERROR_CLASS: PyOnceLock<Py<PyAny>> = PyOnceLock::new();

/// Operation context used to disambiguate generic `rwml::Error::Docx` failures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErrorContext {
    Open,
    Export,
    Edit,
    Render,
}

/// Platform-neutral error payload before conversion to a Python `RwmlError`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ClassifiedError {
    pub(crate) kind: &'static str,
    pub(crate) message: String,
    pub(crate) details: Option<Map<String, Value>>,
}

impl ClassifiedError {
    pub(crate) fn new(
        kind: &'static str,
        message: impl Into<String>,
        details: Option<Map<String, Value>>,
    ) -> Self {
        Self {
            kind,
            message: message.into(),
            details,
        }
    }
}

fn details_with(pairs: &[(&str, Value)]) -> Option<Map<String, Value>> {
    let mut map = Map::with_capacity(pairs.len());
    for (k, v) in pairs {
        map.insert((*k).to_owned(), v.clone());
    }
    Some(map)
}

fn is_read_only_docx_message(cause: &str) -> bool {
    cause.starts_with("read-only document:")
        || cause.contains("preserves an opened .docx package")
        || cause.contains("cannot preserve this package")
        || cause.contains("requires a .docx")
        || cause.contains("package-preserving edits require an editable .docx")
        || cause.contains("opened from a legacy .doc")
        || cause.contains("opened from an .rtf")
}

/// Map a core `rwml::Error` to a stable `RwmlError` classification.
pub(crate) fn classify_rwml_error(error: &rwml::Error, context: ErrorContext) -> ClassifiedError {
    use rwml::Error;

    let message = error.to_string();

    if error.is_limit_exceeded() {
        let location = if error.is_export_output_limit_exceeded() {
            "output"
        } else if matches!(error, Error::Docx(cause) if cause.starts_with("edit operations JSON exceeds ") || cause.starts_with("invalid edit operations: operation count exceeds "))
        {
            "input"
        } else if matches!(error, Error::Render(_)) {
            "output"
        } else {
            "document"
        };
        let raw_kind = match error {
            Error::Docx(_) => "docx",
            Error::PieceTable(_) => "piece_table",
            Error::Rtf(_) => "rtf",
            Error::Render(_) if error.is_export_output_limit_exceeded() => "output_too_large",
            Error::Render(_) => "render",
            _ => "limit",
        };
        return ClassifiedError::new(
            "limit_exceeded",
            message,
            details_with(&[
                ("location", Value::String(location.to_owned())),
                ("raw_kind", Value::String(raw_kind.to_owned())),
            ]),
        );
    }

    match error {
        Error::Encrypted { obfuscated } => ClassifiedError::new(
            "encrypted_document",
            message,
            details_with(&[
                ("location", Value::String("document".to_owned())),
                ("obfuscated", Value::Bool(*obfuscated)),
            ]),
        ),
        Error::NoText => ClassifiedError::new(
            "no_text",
            message,
            details_with(&[("location", Value::String("document".to_owned()))]),
        ),
        Error::NotOle2 => ClassifiedError::new(
            "malformed_document",
            message,
            details_with(&[
                ("location", Value::String("container".to_owned())),
                ("raw_kind", Value::String("not_ole2".to_owned())),
            ]),
        ),
        Error::Cfb(cause) => ClassifiedError::new(
            "malformed_document",
            message,
            details_with(&[
                ("location", Value::String("container".to_owned())),
                ("raw_kind", Value::String("cfb".to_owned())),
                ("cause", Value::String(cause.to_string())),
            ]),
        ),
        Error::MissingStream(stream) => ClassifiedError::new(
            "malformed_document",
            message,
            details_with(&[
                ("location", Value::String("container".to_owned())),
                ("raw_kind", Value::String("missing_stream".to_owned())),
                ("stream", Value::String((*stream).to_owned())),
            ]),
        ),
        Error::Fib(cause) => ClassifiedError::new(
            "malformed_document",
            message,
            details_with(&[
                ("location", Value::String("document".to_owned())),
                ("raw_kind", Value::String("fib".to_owned())),
                ("cause", Value::String((*cause).to_owned())),
            ]),
        ),
        Error::PieceTable(cause) => ClassifiedError::new(
            "malformed_document",
            message,
            details_with(&[
                ("location", Value::String("document".to_owned())),
                ("raw_kind", Value::String("piece_table".to_owned())),
                ("cause", Value::String(cause.clone())),
            ]),
        ),
        Error::UnsupportedVersion(nfib) => ClassifiedError::new(
            "unsupported_feature",
            message,
            details_with(&[
                ("location", Value::String("document".to_owned())),
                ("raw_kind", Value::String("unsupported_version".to_owned())),
                ("nfib", Value::from(*nfib)),
            ]),
        ),
        Error::Docx(cause) => {
            if is_read_only_docx_message(cause) {
                return ClassifiedError::new(
                    "read_only_document",
                    message,
                    details_with(&[
                        ("location", Value::String("document".to_owned())),
                        ("cause", Value::String(cause.clone())),
                    ]),
                );
            }
            if cause.contains("support not compiled in") {
                return ClassifiedError::new(
                    "unsupported_feature",
                    message,
                    details_with(&[
                        ("location", Value::String("feature".to_owned())),
                        ("feature", Value::String("docx".to_owned())),
                        ("cause", Value::String(cause.clone())),
                    ]),
                );
            }
            if context == ErrorContext::Edit || cause.starts_with("invalid edit operations:") {
                return ClassifiedError::new(
                    "edit_rejected",
                    message,
                    details_with(&[
                        ("location", Value::String("edit".to_owned())),
                        ("cause", Value::String(cause.clone())),
                    ]),
                );
            }
            ClassifiedError::new(
                "malformed_document",
                message,
                details_with(&[
                    ("location", Value::String("document".to_owned())),
                    ("raw_kind", Value::String("docx".to_owned())),
                    ("cause", Value::String(cause.clone())),
                ]),
            )
        }
        Error::Rtf(cause) => ClassifiedError::new(
            "malformed_document",
            message,
            details_with(&[
                ("location", Value::String("document".to_owned())),
                ("raw_kind", Value::String("rtf".to_owned())),
                ("cause", Value::String(cause.clone())),
            ]),
        ),
        Error::Render(cause) => ClassifiedError::new(
            "render_error",
            message,
            details_with(&[
                (
                    "location",
                    Value::String(
                        if context == ErrorContext::Render {
                            "render"
                        } else {
                            "output"
                        }
                        .to_owned(),
                    ),
                ),
                ("cause", Value::String(cause.clone())),
            ]),
        ),
        _ => ClassifiedError::new(
            "unknown",
            message,
            details_with(&[("location", Value::String("document".to_owned()))]),
        ),
    }
}

pub(crate) fn read_only_error(format: &str, reasons: &[&str]) -> ClassifiedError {
    let reason_text = if reasons.is_empty() {
        format.to_owned()
    } else {
        reasons.join(", ")
    };
    ClassifiedError::new(
        "read_only_document",
        format!(
            "read-only document: package-preserving edits require an editable .docx (format: {format}, reasons: {reason_text})"
        ),
        details_with(&[
            ("location", Value::String("document".to_owned())),
            ("format", Value::String(format.to_owned())),
            (
                "reasons",
                Value::Array(reasons.iter().map(|r| Value::String((*r).to_owned())).collect()),
            ),
        ]),
    )
}

#[cfg(any(not(feature = "render"), test))]
pub(crate) fn unsupported_feature_error(feature: &str, message: &str) -> ClassifiedError {
    ClassifiedError::new(
        "unsupported_feature",
        message.to_owned(),
        details_with(&[
            ("location", Value::String("feature".to_owned())),
            ("feature", Value::String(feature.to_owned())),
        ]),
    )
}

pub(crate) fn limit_exceeded_error(
    message: String,
    details: Map<String, Value>,
) -> ClassifiedError {
    ClassifiedError::new("limit_exceeded", message, Some(details))
}

pub(crate) fn edit_rejected_error(
    message: impl Into<String>,
    cause: Option<String>,
) -> ClassifiedError {
    let mut details = Map::new();
    details.insert("location".to_owned(), Value::String("edit".to_owned()));
    if let Some(c) = cause {
        details.insert("cause".to_owned(), Value::String(c));
    }
    ClassifiedError::new("edit_rejected", message, Some(details))
}

pub(crate) fn classify_io_error(error: &std::io::Error, path: &Path) -> ClassifiedError {
    let mut details = Map::new();
    details.insert("location".to_owned(), Value::String("io".to_owned()));
    details.insert(
        "io_kind".to_owned(),
        Value::String(format!("{:?}", error.kind())),
    );
    if let Some(code) = error.raw_os_error() {
        details.insert("os_error".to_owned(), Value::from(code));
    }
    if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
        details.insert("file_name".to_owned(), Value::String(name.to_owned()));
    }
    ClassifiedError::new("io_error", format!("I/O error: {error}"), Some(details))
}

pub(crate) fn internal_panic_error(payload: Box<dyn Any + Send>) -> ClassifiedError {
    let detail = if let Some(msg) = payload.downcast_ref::<&str>() {
        (*msg).to_owned()
    } else if let Some(msg) = payload.downcast_ref::<String>() {
        msg.clone()
    } else {
        "unexpected internal panic".to_owned()
    };
    ClassifiedError::new(
        "internal_error",
        format!("internal error in rwml_py: {detail}"),
        details_with(&[("location", Value::String("internal".to_owned()))]),
    )
}

pub(crate) fn internal_lock_error() -> ClassifiedError {
    ClassifiedError::new(
        "internal_error",
        "internal document lock was poisoned by a prior error",
        details_with(&[("location", Value::String("internal".to_owned()))]),
    )
}

fn json_value_to_py(py: Python<'_>, value: &Value) -> PyResult<Py<PyAny>> {
    match value {
        Value::Null => Ok(py.None()),
        Value::Bool(b) => Ok(PyBool::new(py, *b).to_owned().into_any().unbind()),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(PyInt::new(py, i).into_any().unbind())
            } else if let Some(u) = n.as_u64() {
                Ok(PyInt::new(py, u).into_any().unbind())
            } else if let Some(f) = n.as_f64() {
                Ok(PyFloat::new(py, f).into_any().unbind())
            } else {
                Ok(py.None())
            }
        }
        Value::String(s) => Ok(PyString::new(py, s).into_any().unbind()),
        Value::Array(items) => {
            let list = PyList::empty(py);
            for item in items {
                list.append(json_value_to_py(py, item)?)?;
            }
            Ok(list.into_any().unbind())
        }
        Value::Object(map) => {
            let dict = PyDict::new(py);
            for (k, v) in map {
                dict.set_item(k, json_value_to_py(py, v)?)?;
            }
            Ok(dict.into_any().unbind())
        }
    }
}

fn rwml_error_class(py: Python<'_>) -> PyResult<&Bound<'_, PyAny>> {
    let cls = RWML_ERROR_CLASS.get_or_try_init(py, || -> PyResult<Py<PyAny>> {
        let module = py.import("rwml_py._errors")?;
        let error_cls = module.getattr("RwmlError")?;
        Ok(error_cls.unbind())
    })?;
    Ok(cls.bind(py))
}

/// Convert a `ClassifiedError` into a Python `rwml_py.RwmlError` instance.
pub(crate) fn to_py_err(py: Python<'_>, err: ClassifiedError) -> PyErr {
    let Ok(cls) = rwml_error_class(py) else {
        return PyRuntimeError::new_err(format!("[{}] {}", err.kind, err.message));
    };
    let kwargs = PyDict::new(py);
    if kwargs.set_item("kind", err.kind).is_err() {
        return PyRuntimeError::new_err(err.message);
    }
    let details_obj = match err.details {
        Some(map) => match json_value_to_py(py, &Value::Object(map)) {
            Ok(obj) => obj,
            Err(_) => py.None(),
        },
        None => py.None(),
    };
    if kwargs.set_item("details", details_obj).is_err() {
        return PyRuntimeError::new_err(err.message);
    }
    match cls.call((err.message.as_str(),), Some(&kwargs)) {
        Ok(instance) => PyErr::from_value(instance),
        Err(call_err) => call_err,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_core_errors_into_stable_kinds() {
        assert_eq!(
            classify_rwml_error(&rwml::Error::NotOle2, ErrorContext::Open).kind,
            "malformed_document"
        );
        assert_eq!(
            classify_rwml_error(
                &rwml::Error::Encrypted { obfuscated: false },
                ErrorContext::Open
            )
            .kind,
            "encrypted_document"
        );
        assert_eq!(
            classify_rwml_error(&rwml::Error::NoText, ErrorContext::Open).kind,
            "no_text"
        );
        assert_eq!(
            classify_rwml_error(
                &rwml::Error::Docx("extracted text exceeds limit (100 bytes)".into()),
                ErrorContext::Open
            )
            .kind,
            "limit_exceeded"
        );
        assert_eq!(
            classify_rwml_error(
                &rwml::Error::Docx(
                    "read-only document: package-preserving edits require an editable .docx (reasons: legacy_doc)".into()
                ),
                ErrorContext::Edit
            )
            .kind,
            "read_only_document"
        );
        assert_eq!(
            classify_rwml_error(
                &rwml::Error::Docx(
                    "invalid edit operations: unsupported operation \"noop\"".into()
                ),
                ErrorContext::Edit
            )
            .kind,
            "edit_rejected"
        );
        assert_eq!(
            classify_rwml_error(
                &rwml::Error::Render("rendered page count exceeds limit (5)".into()),
                ErrorContext::Render
            )
            .kind,
            "limit_exceeded"
        );
        assert_eq!(
            unsupported_feature_error("render", "not built with render").kind,
            "unsupported_feature"
        );
    }

    #[test]
    fn classifies_io_error_with_metadata() {
        let io_err = std::io::Error::new(std::io::ErrorKind::NotFound, "missing file");
        let classified = classify_io_error(&io_err, Path::new("missing.docx"));
        assert_eq!(classified.kind, "io_error");
        assert!(classified.details.is_some());
    }
}
