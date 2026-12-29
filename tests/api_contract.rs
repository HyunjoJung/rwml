//! Compile-time checks for rwml's public API threading, unwind-safety,
//! error trait, schema constant, and crate-root re-export contracts.

use std::panic::{RefUnwindSafe, UnwindSafe};

use rwml::{
    Block, Cell, Chart, Comment, ContentWarning, CoreProperties, CoreProperty, DocBuilder, DocMeta,
    DocModel, DocSetup, Document, DocumentFormat, DocumentLimits, DocumentReport, DocumentWarning,
    EditCapability, EditReadOnlyReason, Error, FeatureInventory, Field, FieldContext,
    FieldEvaluationReason, FieldKind, FloatingShape, HeaderFooter, Image, MetafileFormat,
    MetafileInfo, Note, OpenOptions, PageSetup, Paragraph, RenderReport, RenderWarning,
    RenderedPdf, Revision, Run, SectionSetup, Stats, Table, TextBox, DEFAULT_MAX_ARCHIVE_ENTRIES,
    DEFAULT_MAX_DECOMPRESSED_BYTES, DEFAULT_MAX_EXPORT_BYTES, DEFAULT_MAX_PART_BYTES,
    DEFAULT_MAX_REPEATED_CHART_BYTES, DEFAULT_MAX_REPEATED_HEADER_FOOTER_BYTES,
    DEFAULT_MAX_REPEATED_PICTURE_BYTES, DEFAULT_MAX_TEXT_BYTES, DEFAULT_MAX_TOTAL_MEDIA_BYTES,
    DEFAULT_MAX_XML_GENERAL_REFS, DOCUMENT_REPORT_SCHEMA_VERSION, RENDER_REPORT_SCHEMA_VERSION,
};

fn assert_send_sync_static<T: Send + Sync + 'static>() {}
fn assert_unwind_safe<T: UnwindSafe + RefUnwindSafe>() {}
fn assert_std_error<T: std::error::Error + Send + Sync + 'static>() {}

#[test]
fn core_document_model_and_report_types_are_send_sync_static() {
    assert_send_sync_static::<Document>();
    assert_send_sync_static::<DocModel>();
    assert_send_sync_static::<DocBuilder>();
    assert_send_sync_static::<DocumentLimits>();
    assert_send_sync_static::<OpenOptions>();
    assert_send_sync_static::<DocumentReport>();
    assert_send_sync_static::<DocumentFormat>();
    assert_send_sync_static::<DocumentWarning>();
    assert_send_sync_static::<ContentWarning>();
    assert_send_sync_static::<EditCapability>();
    assert_send_sync_static::<EditReadOnlyReason>();
    assert_send_sync_static::<FeatureInventory>();
    assert_send_sync_static::<CoreProperties>();
    assert_send_sync_static::<CoreProperty>();
    assert_send_sync_static::<RenderReport>();
    assert_send_sync_static::<RenderWarning>();
    assert_send_sync_static::<RenderedPdf>();
    assert_send_sync_static::<Block>();
    assert_send_sync_static::<Paragraph>();
    assert_send_sync_static::<Run>();
    assert_send_sync_static::<Table>();
    assert_send_sync_static::<Cell>();
    assert_send_sync_static::<Image>();
    assert_send_sync_static::<Chart>();
    assert_send_sync_static::<Comment>();
    assert_send_sync_static::<Field>();
    assert_send_sync_static::<FieldContext>();
    assert_send_sync_static::<FieldKind>();
    assert_send_sync_static::<FieldEvaluationReason>();
    assert_send_sync_static::<FloatingShape>();
    assert_send_sync_static::<HeaderFooter>();
    assert_send_sync_static::<MetafileFormat>();
    assert_send_sync_static::<MetafileInfo>();
    assert_send_sync_static::<Note>();
    assert_send_sync_static::<PageSetup>();
    assert_send_sync_static::<SectionSetup>();
    assert_send_sync_static::<DocSetup>();
    assert_send_sync_static::<DocMeta>();
    assert_send_sync_static::<Stats>();
    assert_send_sync_static::<Revision>();
    assert_send_sync_static::<TextBox>();
    assert_std_error::<Error>();

    #[cfg(feature = "docx")]
    {
        assert_send_sync_static::<rwml::EditSession<'static>>();
        assert_send_sync_static::<rwml::BodyBlockInfo>();
        assert_send_sync_static::<rwml::BodyBlockKind>();
        assert_send_sync_static::<rwml::wasm::WasmEditResult>();
    }

    #[cfg(feature = "docx")]
    {
        assert_unwind_safe::<rwml::wasm::WasmEditResult>();
    }

    #[cfg(feature = "render")]
    {
        assert_send_sync_static::<rwml::RenderLimits>();
        assert_send_sync_static::<rwml::RenderOptions>();
        assert_send_sync_static::<rwml::LayoutPages>();
    }
}

#[test]
fn core_owned_types_are_unwind_safe() {
    assert_unwind_safe::<Document>();
    assert_unwind_safe::<DocModel>();
    assert_unwind_safe::<DocBuilder>();
    assert_unwind_safe::<DocumentLimits>();
    assert_unwind_safe::<OpenOptions>();
    assert_unwind_safe::<DocumentReport>();
    assert_unwind_safe::<ContentWarning>();
    assert_unwind_safe::<RenderReport>();
    assert_unwind_safe::<RenderedPdf>();

    #[cfg(feature = "docx")]
    {
        assert_unwind_safe::<rwml::wasm::WasmEditResult>();
    }

    #[cfg(feature = "render")]
    {
        assert_unwind_safe::<rwml::RenderLimits>();
        assert_unwind_safe::<rwml::RenderOptions>();
        assert_unwind_safe::<rwml::LayoutPages>();
    }
}

#[test]
fn root_reexports_constants_and_error_helpers_remain_nameable() {
    const {
        assert!(DOCUMENT_REPORT_SCHEMA_VERSION == 1);
        assert!(RENDER_REPORT_SCHEMA_VERSION == 1);
        assert!(DEFAULT_MAX_DECOMPRESSED_BYTES > 0);
        assert!(DEFAULT_MAX_PART_BYTES > 0);
        assert!(DEFAULT_MAX_ARCHIVE_ENTRIES > 0);
        assert!(DEFAULT_MAX_TEXT_BYTES > 0);
        assert!(DEFAULT_MAX_XML_GENERAL_REFS > 0);
        assert!(DEFAULT_MAX_TOTAL_MEDIA_BYTES > 0);
        assert!(DEFAULT_MAX_REPEATED_HEADER_FOOTER_BYTES > 0);
        assert!(DEFAULT_MAX_REPEATED_PICTURE_BYTES > 0);
        assert!(DEFAULT_MAX_REPEATED_CHART_BYTES > 0);
        assert!(DEFAULT_MAX_EXPORT_BYTES > 0);
    }

    let err = Document::open(&[]).err();
    assert!(matches!(err, Some(Error::NotOle2)));
    if let Some(err) = err {
        assert!(!err.is_limit_exceeded());
        assert!(!err.is_export_output_limit_exceeded());
    }

    let rtf_doc = Document::open(b"{\\rtf1\\ansi Hello RTF}").ok();
    assert!(rtf_doc.is_some());
    if let Some(doc) = rtf_doc {
        let report = doc.report();
        assert_eq!(report.format, DocumentFormat::Rtf);
        assert!(!report.edit.package_preserving);
        assert_eq!(report.edit.read_only_reasons, vec![EditReadOnlyReason::Rtf]);
    }

    let rtf_limit_err = OpenOptions::new()
        .with_max_text_bytes(4)
        .open(b"{\\rtf1\\ansi Hello world}")
        .err();
    assert!(matches!(rtf_limit_err, Some(Error::Rtf(_))));
    if let Some(err) = rtf_limit_err {
        assert!(err.is_limit_exceeded());
        assert!(!err.is_export_output_limit_exceeded());
    }

    let _limits: DocumentLimits = OpenOptions::new().limits().clone();
    let _extract_fn: fn(&[u8]) -> rwml::Result<String> = rwml::extract_text;
    let _wasm_limit: usize = rwml::wasm::MAX_EXPORT_OUTPUT_BYTES;
    let _wasm_ops_bytes: usize = rwml::wasm::MAX_EDIT_OPERATIONS_JSON_BYTES;
    let _wasm_ops_max: usize = rwml::wasm::MAX_EDIT_OPERATIONS;

    #[cfg(feature = "docx")]
    {
        let _write_fn: fn(&DocModel) -> Vec<u8> = rwml::write_docx;
        let _try_write_fn: fn(&DocModel) -> rwml::Result<Vec<u8>> = rwml::try_write_docx;
        let _wasm_to_docx: fn(&[u8]) -> rwml::Result<Vec<u8>> = rwml::wasm::to_docx;
        let _wasm_inspect: fn(&[u8]) -> rwml::Result<String> =
            rwml::wasm::inspect_editable_paragraphs;
        let _wasm_edit: fn(&[u8], &str) -> rwml::Result<rwml::wasm::WasmEditResult> =
            rwml::wasm::edit_docx;
    }

    #[cfg(feature = "docx")]
    {
        assert_unwind_safe::<rwml::wasm::WasmEditResult>();
    }

    #[cfg(feature = "render")]
    {
        const {
            assert!(rwml::DEFAULT_MAX_RENDER_PAGES > 0);
            assert!(rwml::DEFAULT_MAX_PDF_BYTES > 0);
            assert!(rwml::DEFAULT_MAX_RENDER_TABLE_DEPTH > 0);
        }
        let _render_opts = rwml::RenderOptions::new();
        let _render_limits: &rwml::RenderLimits = _render_opts.limits();
        let _render_fn: fn(&DocModel, &rwml::RenderOptions) -> rwml::Result<Vec<u8>> =
            rwml::render_pdf_with_options;
        let _render_report_fn: fn(&DocModel, &rwml::RenderOptions) -> rwml::Result<RenderedPdf> =
            rwml::render_pdf_with_options_and_report;
    }
}
