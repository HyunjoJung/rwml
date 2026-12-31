#![cfg(feature = "docx")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::io::Read;

use rwml::{DocBuilder, Document, DocumentFormat};

fn package_parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts = BTreeMap::new();
    for index in 0..archive.len() {
        let mut entry = archive.by_index(index).unwrap();
        if entry.is_dir() {
            continue;
        }
        let mut payload = Vec::new();
        entry.read_to_end(&mut payload).unwrap();
        parts.insert(entry.name().unwrap().into_owned(), payload);
    }
    parts
}

#[test]
fn wasm_read_api_uses_core_document_surface() {
    let model = DocBuilder::new()
        .heading(1, "WASM report")
        .paragraph("Browser diagnostics")
        .build();
    let bytes = rwml::write_docx(&model);

    assert_eq!(
        rwml::wasm::extract_text(&bytes).expect("wasm extract text"),
        "WASM report\nBrowser diagnostics"
    );
    assert_eq!(
        rwml::wasm::markdown(&bytes).expect("wasm markdown"),
        "# **WASM report**\n\nBrowser diagnostics"
    );
    assert!(
        rwml::wasm::html(&bytes)
            .expect("wasm html")
            .contains("<h1><strong>WASM report</strong></h1>"),
        "wasm html should use core exporter"
    );

    let report_json = rwml::wasm::report_json(&bytes).expect("wasm report json");
    assert!(
        report_json.starts_with(r#"{"schema_version":1,"format":"docx","#),
        "{report_json}"
    );
    assert!(report_json.contains(r#""paragraphs":2"#), "{report_json}");

    let report = rwml::wasm::report(&bytes).expect("wasm report");
    assert_eq!(
        report.schema_version(),
        rwml::DOCUMENT_REPORT_SCHEMA_VERSION
    );
    assert_eq!(report.format, DocumentFormat::Docx);
    assert_eq!(report.stats.paragraphs, 2);
    assert_eq!(rwml::wasm::MAX_EXPORT_OUTPUT_BYTES, 16 * 1024 * 1024);
    assert_eq!(
        rwml::wasm::max_export_output_bytes(),
        rwml::wasm::MAX_EXPORT_OUTPUT_BYTES
    );
    assert_eq!(rwml::wasm::MAX_EDIT_OPERATIONS_JSON_BYTES, 1024 * 1024);
    assert_eq!(
        rwml::wasm::max_edit_operations_json_bytes(),
        rwml::wasm::MAX_EDIT_OPERATIONS_JSON_BYTES
    );
    assert_eq!(rwml::wasm::MAX_EDIT_OPERATIONS, 1_000);
    assert_eq!(
        rwml::wasm::max_edit_operations(),
        rwml::wasm::MAX_EDIT_OPERATIONS
    );
}

#[test]
fn wasm_to_docx_converts_legacy_doc_and_rtf_into_editable_docx() {
    let legacy = include_bytes!("../corpus/public/benchmark/sample/nested_tables.doc");
    let converted_doc = rwml::wasm::to_docx(legacy).expect("convert legacy .doc to .docx");
    assert!(converted_doc.starts_with(b"PK\x03\x04"));
    let reopened_doc = Document::open(&converted_doc).expect("reopen converted .doc");
    assert_eq!(reopened_doc.report().format, DocumentFormat::Docx);
    assert!(reopened_doc.edit_capability().package_preserving);

    let rtf = concat!(
        r"{\rtf1\ansi\ansicpg949\deff0",
        r"{\fonttbl{\f0\fcharset129 Batang;}}",
        r"\pard\f0 \'c7\'d1\'b1\'db \'b9\'ae\'bc\'ad \'c5\'d7\'bd\'ba\'c6\'ae\par}"
    )
    .as_bytes();
    let converted_rtf = rwml::wasm::to_docx(rtf).expect("convert .rtf to .docx");
    assert!(converted_rtf.starts_with(b"PK\x03\x04"));
    assert_eq!(
        rwml::wasm::extract_text(&converted_rtf).expect("extract converted rtf"),
        "한글 문서 테스트"
    );
    let inspected = rwml::wasm::inspect_editable_paragraphs(&converted_rtf)
        .expect("inspect converted rtf docx");
    assert!(
        inspected.contains(r#""package_preserving":true"#),
        "{inspected}"
    );
    assert!(inspected.contains("한글 문서 테스트"), "{inspected}");
}

#[test]
fn wasm_edit_docx_preserves_untouched_parts_and_reports_edited_parts() {
    let source = include_bytes!("../corpus/public/synthetic/kitchen_sink.docx");
    let before_parts = package_parts(source);

    let inspected =
        rwml::wasm::inspect_editable_paragraphs(source).expect("inspect kitchen_sink.docx");
    assert!(
        inspected.contains(r#""package_preserving":true"#),
        "{inspected}"
    );
    // Paragraph 1 carries `<w:commentRangeStart>/<w:commentRangeEnd>` and is excluded
    // from plain-text paragraph editing so comment anchors cannot be silently collapsed.
    assert!(!inspected.contains("COMMENTED"), "{inspected}");
    assert!(inspected.contains("Footnoted"), "{inspected}");
    assert!(
        rwml::wasm::edit_docx(
            source,
            r#"[{"op":"set_paragraph_text","index":1,"text":"MUST FAIL"}]"#
        )
        .is_err(),
        "set_paragraph_text must reject paragraphs carrying comment anchors"
    );

    let ops = r#"[
        {"op":"set_paragraph_text","index":2,"text":"Footnoted EDITED"},
        {"op":"replace_body_substring","old":"PLAIN OLD","new":"PLAIN UPDATED"},
        {"op":"set_core_property","property":"title","value":"WASM Edited Kitchen Sink"},
        {"op":"set_core_property","property":"creator","value":"WASM Tester"}
    ]"#;
    let edited = rwml::wasm::edit_docx(source, ops).expect("edit kitchen_sink.docx");
    assert!(edited.applied_operations >= 4);
    assert!(edited.edited_parts.iter().any(|p| p == "word/document.xml"));
    assert!(edited.edited_parts.iter().any(|p| p == "docProps/core.xml"));
    assert!(
        edited.report_json.contains(r#""word/document.xml""#)
            && edited.report_json.contains(r#""docProps/core.xml""#),
        "{}",
        edited.report_json
    );
    assert!(
        edited.report_json.contains("WASM Edited Kitchen Sink"),
        "{}",
        edited.report_json
    );

    // Every untouched part (media, comments, footnotes, headers/footers, etc.) stays byte-identical.
    let after_parts = package_parts(&edited.bytes);
    for (part_name, payload) in &before_parts {
        if !edited.edited_parts.iter().any(|p| p == part_name) {
            assert_eq!(
                after_parts.get(part_name),
                Some(payload),
                "untouched part {part_name} was modified"
            );
        }
    }

    let reopened = Document::open(&edited.bytes).expect("reopen edited docx");
    assert!(reopened.main_text().contains("Footnoted EDITED"));
    assert!(reopened.main_text().contains("COMMENTED"));
    assert!(reopened.main_text().contains("PLAIN UPDATED"));
    assert!(!reopened.main_text().contains("PLAIN OLD"));
    assert_eq!(
        reopened.core_properties().title.as_deref(),
        Some("WASM Edited Kitchen Sink")
    );
    assert_eq!(
        reopened.core_properties().creator.as_deref(),
        Some("WASM Tester")
    );
}

#[test]
fn wasm_edit_docx_fails_closed_on_read_only_and_invalid_operations() {
    let legacy = include_bytes!("../corpus/public/benchmark/sample/nested_tables.doc");
    let doc_inspect = rwml::wasm::inspect_editable_paragraphs(legacy).expect("inspect .doc");
    assert!(doc_inspect.contains(r#""package_preserving":false"#));
    assert!(doc_inspect.contains(r#""legacy_doc""#));
    let doc_err = rwml::wasm::edit_docx(legacy, "[]").unwrap_err();
    assert!(
        doc_err.to_string().contains("read-only document:"),
        "{doc_err}"
    );

    let rtf = br"{\rtf1\ansi Hello RTF\par}";
    let rtf_inspect = rwml::wasm::inspect_editable_paragraphs(rtf).expect("inspect .rtf");
    assert!(rtf_inspect.contains(r#""package_preserving":false"#));
    assert!(rtf_inspect.contains(r#""rtf""#));
    let rtf_err = rwml::wasm::edit_docx(rtf, "[]").unwrap_err();
    assert!(
        rtf_err.to_string().contains("read-only document:"),
        "{rtf_err}"
    );

    let docx = rwml::write_docx(&DocBuilder::new().paragraph("Alpha").build());
    // Invalid JSON / unknown op / empty substring / out-of-range / oversized batch
    for bad_ops in [
        "not json",
        "{}",
        r#"[{"op":"unknown_op"}]"#,
        r#"[{"op":"replace_body_substring","old":"","new":"x"}]"#,
        r#"[{"op":"set_paragraph_text","index":0,"text":"ok","extra":"bad"}]"#,
        r#"[{"op":"set_core_property","property":"nope","value":"x"}]"#,
        r#"[{"op":"set_paragraph_text","index":99,"text":"oob"}]"#,
    ] {
        assert!(
            rwml::wasm::edit_docx(&docx, bad_ops).is_err(),
            "expected error for {bad_ops}"
        );
    }

    // Over MAX_EDIT_OPERATIONS (1,001 ops)
    let too_many = format!(
        "[{}]",
        std::iter::repeat_n(r#"{"op":"replace_body_text","old":"a","new":"a"}"#, 1001)
            .collect::<Vec<_>>()
            .join(",")
    );
    let count_err = rwml::wasm::edit_docx(&docx, &too_many).unwrap_err();
    assert!(
        count_err.to_string().contains("invalid edit operations:"),
        "{count_err}"
    );
    assert!(count_err.is_limit_exceeded(), "{count_err}");

    // Over MAX_EDIT_OPERATIONS_JSON_BYTES (> 1 MiB)
    let huge = format!(
        r#"[{{"op":"set_core_property","property":"title","value":"{}"}}]"#,
        "x".repeat(rwml::wasm::MAX_EDIT_OPERATIONS_JSON_BYTES + 16)
    );
    let size_err = rwml::wasm::edit_docx(&docx, &huge).unwrap_err();
    assert!(
        size_err
            .to_string()
            .contains("edit operations JSON exceeds"),
        "{size_err}"
    );
    assert!(size_err.is_limit_exceeded(), "{size_err}");
}

#[test]
fn wasm_edit_docx_parses_near_limit_json_strings_in_linear_time() {
    let docx = rwml::write_docx(&DocBuilder::new().paragraph("placeholder").build());
    // Near-1 MiB ASCII + Korean UTF-8 strings would take >17s with O(N^2) UTF-8 re-validation;
    // linear parsing finishes in a few milliseconds even in debug builds.
    let ascii_payload = "A".repeat(900_000);
    let ascii_ops =
        format!(r#"[{{"op":"set_paragraph_text","index":0,"text":"{ascii_payload}"}}]"#);
    assert!(ascii_ops.len() <= rwml::wasm::MAX_EDIT_OPERATIONS_JSON_BYTES);
    let started = std::time::Instant::now();
    let edited = rwml::wasm::edit_docx(&docx, &ascii_ops).expect("near-1 MiB ASCII edit");
    assert!(
        started.elapsed() < std::time::Duration::from_secs(5),
        "near-1 MiB ASCII JSON parse took too long: {:?}",
        started.elapsed()
    );
    assert_eq!(
        rwml::wasm::extract_text(&edited.bytes).expect("extract edited"),
        ascii_payload
    );

    // 300,000 Korean chars = 900,000 UTF-8 bytes (< 1 MiB)
    let korean_payload = "한".repeat(300_000);
    let korean_ops =
        format!(r#"[{{"op":"set_paragraph_text","index":0,"text":"{korean_payload}"}}]"#);
    assert!(korean_ops.len() <= rwml::wasm::MAX_EDIT_OPERATIONS_JSON_BYTES);
    let started_ko = std::time::Instant::now();
    let edited_ko = rwml::wasm::edit_docx(&docx, &korean_ops).expect("near-1 MiB Korean edit");
    assert!(
        started_ko.elapsed() < std::time::Duration::from_secs(5),
        "near-1 MiB Korean JSON parse took too long: {:?}",
        started_ko.elapsed()
    );
    assert_eq!(
        rwml::wasm::extract_text(&edited_ko.bytes).expect("extract edited Korean"),
        korean_payload
    );
}

#[test]
fn wasm_edit_docx_preflights_part_size_before_amplifying_replacements() {
    // 50,000 'a' characters in one paragraph; replacing each 'a' with 500 KiB 'b'
    // would amplify to 25 GiB if allocated before preflighting DEFAULT_MAX_PART_BYTES.
    let seed_sub = "a".repeat(50_000);
    let docx_sub = rwml::write_docx(&DocBuilder::new().paragraph(&seed_sub).build());
    let big_new = "b".repeat(500_000);
    let sub_ops = format!(r#"[{{"op":"replace_body_substring","old":"a","new":"{big_new}"}}]"#);
    let sub_err = rwml::wasm::edit_docx(&docx_sub, &sub_ops).unwrap_err();
    assert!(
        sub_err
            .to_string()
            .contains("part word/document.xml exceeds the size budget"),
        "{sub_err}"
    );
    assert!(sub_err.is_limit_exceeded(), "{sub_err}");

    // Same preflight for exact-run replace_body_text across 200 matching runs -> 100 MiB > 64 MiB.
    let mut builder = DocBuilder::new();
    for _ in 0..200 {
        builder = builder.paragraph("x");
    }
    let docx_exact = rwml::write_docx(&builder.build());
    let exact_ops = format!(r#"[{{"op":"replace_body_text","old":"x","new":"{big_new}"}}]"#);
    let exact_err = rwml::wasm::edit_docx(&docx_exact, &exact_ops).unwrap_err();
    assert!(
        exact_err
            .to_string()
            .contains("part word/document.xml exceeds the size budget"),
        "{exact_err}"
    );
    assert!(exact_err.is_limit_exceeded(), "{exact_err}");
}

#[test]
fn wasm_set_paragraph_text_rejects_hyperlinks_comment_anchors_and_ruby() {
    use std::io::Write;
    let mut raw = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut raw));
        let opt = zip::write::SimpleFileOptions::default();
        for (name, body) in [
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
            ),
            (
                "word/document.xml",
                concat!(
                    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>"#,
                    r#"<w:p><w:r><w:t>Plain</w:t></w:r></w:p>"#,
                    r#"<w:p><w:r><w:t>Visit </w:t></w:r><w:hyperlink w:anchor="sec1"><w:r><w:t>Link</w:t></w:r></w:hyperlink></w:p>"#,
                    r#"<w:p><w:r><w:t>Before </w:t></w:r><w:commentRangeStart w:id="0"/><w:r><w:t>Note</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p>"#,
                    r#"<w:p><w:r><w:ruby><w:rt><w:r><w:t>とうきょう</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>東京</w:t></w:r></w:rubyBase></w:ruby></w:r></w:p>"#,
                    r#"<w:p><w:r><w:t>Point</w:t></w:r><w:r><w:commentReference w:id="1"/></w:r></w:p>"#,
                    r#"</w:body></w:document>"#
                ),
            ),
        ] {
            zw.start_file(name, opt).unwrap();
            zw.write_all(body.as_bytes()).unwrap();
        }
        zw.finish().unwrap();
    }

    let inspected = rwml::wasm::inspect_editable_paragraphs(&raw).unwrap();
    assert!(
        inspected.contains(r#""index":0,"text":"Plain""#),
        "{inspected}"
    );
    for excluded in ["Visit", "Link", "Note", "とうきょう", "東京", "Point"] {
        assert!(
            !inspected.contains(excluded),
            "unsafe paragraph containing {excluded:?} must be excluded: {inspected}"
        );
    }

    for unsafe_index in 1..=4 {
        let ops = format!(r#"[{{"op":"set_paragraph_text","index":{unsafe_index},"text":"X"}}]"#);
        let err = rwml::wasm::edit_docx(&raw, &ops).unwrap_err();
        assert!(
            err.to_string().contains("cannot be edited as plain text"),
            "index={unsafe_index}: {err}"
        );
    }

    // Editing the safe paragraph still succeeds and preserves the unsafe constructs intact.
    let edited = rwml::wasm::edit_docx(
        &raw,
        r#"[{"op":"set_paragraph_text","index":0,"text":"PlainUpdated"}]"#,
    )
    .unwrap();
    let doc_xml =
        String::from_utf8(package_parts(&edited.bytes)["word/document.xml"].clone()).unwrap();
    assert!(doc_xml.contains("<w:t>PlainUpdated</w:t>"), "{doc_xml}");
    assert!(doc_xml
        .contains(r#"<w:hyperlink w:anchor="sec1"><w:r><w:t>Link</w:t></w:r></w:hyperlink>"#));
    assert!(doc_xml.contains(
        r#"<w:commentRangeStart w:id="0"/><w:r><w:t>Note</w:t></w:r><w:commentRangeEnd w:id="0"/>"#
    ));
    assert!(doc_xml.contains("<w:rt><w:r><w:t>とうきょう</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>東京</w:t></w:r></w:rubyBase>"));
}
