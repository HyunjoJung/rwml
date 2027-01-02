//! Integration tests for caller-configurable resource limits, export/WASM output
//! guards, ZIP compression pre-validation, report `schema_version`, and CLI guards.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use rwml::{
    Document, DocumentLimits, OpenOptions, DEFAULT_MAX_DECOMPRESSED_BYTES,
    DEFAULT_MAX_EXPORT_BYTES, DEFAULT_MAX_TEXT_BYTES, DEFAULT_MAX_XML_GENERAL_REFS,
    DOCUMENT_REPORT_SCHEMA_VERSION,
};

#[cfg(feature = "docx")]
fn docx_package(parts: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::Write;
    let mut out = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        let opt = zip::write::SimpleFileOptions::default();
        let fixed: [(&str, &[u8]); 2] = [
            (
                "[Content_Types].xml",
                br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
            ),
        ];
        for (name, body) in fixed.iter().chain(parts) {
            zip.start_file(*name, opt).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
    }
    out
}

#[cfg(feature = "docx")]
fn simple_docx(body_text: &str) -> Vec<u8> {
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>{body_text}</w:t></w:r></w:p></w:body></w:document>"#
    );
    docx_package(&[("word/document.xml", xml.as_bytes())])
}

#[cfg(feature = "docx")]
fn sample_png_with_padding(padding_len: usize) -> Vec<u8> {
    // Valid 1x1 PNG followed by harmless trailing bytes inside the media part.
    let mut png = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ];
    png.resize(png.len() + padding_len, 0x42);
    png
}

#[cfg(feature = "docx")]
fn docx_with_image(text: &str, image_bytes: &[u8]) -> Vec<u8> {
    let doc_xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><w:body><w:p><w:r><w:t>{text}</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><a:graphic><a:blip r:embed="rIdImg"/></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#
    );
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#;
    docx_package(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels),
        ("word/media/image1.png", image_bytes),
    ])
}

#[test]
fn document_limits_defaults_match_documented_constants() {
    let limits = DocumentLimits::default();
    assert_eq!(
        limits.max_decompressed_bytes,
        DEFAULT_MAX_DECOMPRESSED_BYTES
    );
    assert_eq!(limits.max_text_bytes, DEFAULT_MAX_TEXT_BYTES);
    assert_eq!(limits.max_xml_general_refs, DEFAULT_MAX_XML_GENERAL_REFS);
    assert!(!limits.skip_image_bytes);
    assert_eq!(DEFAULT_MAX_EXPORT_BYTES, 256 << 20);
    assert_eq!(DOCUMENT_REPORT_SCHEMA_VERSION, 1);
    assert_eq!(rwml::RENDER_REPORT_SCHEMA_VERSION, 1);
    let opts = OpenOptions::new().with_max_text_bytes(1234);
    assert_eq!(opts.limits().max_text_bytes, 1234);
}

#[test]
fn legacy_doc_max_text_bytes_enforces_exact_boundary_and_default_parity() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("corpus/public/benchmark/sample/nested_tables.doc");
    let bytes = std::fs::read(path).expect("read legacy doc fixture");

    let baseline = Document::open(&bytes).expect("open default");
    let with_default = Document::open_with_limits(&bytes, &DocumentLimits::default())
        .expect("open default limits");
    let with_options = OpenOptions::new().open(&bytes).expect("open options");
    assert_eq!(baseline.text(), with_default.text());
    assert_eq!(baseline.text(), with_options.text());
    assert_eq!(baseline.model(), with_default.model());

    let text_len = baseline.text().len();
    assert!(text_len > 1);

    let at_limit = OpenOptions::new()
        .with_max_text_bytes(text_len)
        .open(&bytes)
        .expect("exact text byte limit should succeed");
    assert_eq!(at_limit.text(), baseline.text());

    let over_limit = OpenOptions::new()
        .with_max_text_bytes(text_len - 1)
        .open(&bytes);
    let err = over_limit.expect_err("text exceeding max_text_bytes must fail");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert!(
        err.to_string().contains("extracted text exceeds limit"),
        "unexpected error: {err}"
    );
}

#[test]
fn legacy_doc_skip_image_bytes_omits_payloads_while_preserving_text() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("corpus/public/benchmark/sample/floating_text_bearing.doc");
    let bytes = std::fs::read(path).expect("read legacy doc fixture");

    let baseline = Document::open(&bytes).expect("open default");
    let skipped = OpenOptions::new()
        .with_skip_image_bytes(true)
        .open(&bytes)
        .expect("open with skip_image_bytes");

    assert_eq!(skipped.text(), baseline.text());
    assert!(skipped.images().is_empty());
    assert!(
        !skipped
            .content_warnings()
            .iter()
            .any(|w| matches!(w, rwml::ContentWarning::OmittedPictures { .. })),
        "explicit skip_image_bytes should not emit OmittedPictures warning"
    );
}

#[cfg(feature = "docx")]
#[test]
fn docx_max_decompressed_bytes_bounds_total_package_expansion() {
    let payload = "A".repeat(4096);
    let bytes = simple_docx(&payload);

    let err = OpenOptions::new()
        .with_max_decompressed_bytes(1024)
        .open(&bytes)
        .expect_err("decompressed bytes over limit must fail");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    let msg = err.to_string();
    assert!(
        msg.contains("decompressed") || msg.contains("size budget"),
        "unexpected error: {msg}"
    );

    let doc = OpenOptions::new()
        .with_max_decompressed_bytes(64 << 10)
        .open(&bytes)
        .expect("sufficient decompressed budget succeeds");
    assert_eq!(doc.text(), payload);
}

#[cfg(feature = "docx")]
#[test]
fn docx_max_text_bytes_enforces_exact_global_boundary() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rIdH"/></w:sectPr></w:body></w:document>"#;
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdH" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#;
    let hdr = r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>HeaderText</w:t></w:r></w:p></w:hdr>"#;
    let bytes = docx_package(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/header1.xml", hdr.as_bytes()),
    ]);

    let baseline = Document::open(&bytes).unwrap();
    assert_eq!(baseline.text(), "Hello\nHeaderText");
    let exact = baseline.text().len();

    let ok = OpenOptions::new()
        .with_max_text_bytes(exact)
        .open(&bytes)
        .expect("exact global text limit succeeds");
    assert_eq!(ok.text(), "Hello\nHeaderText");

    let err = OpenOptions::new()
        .with_max_text_bytes(exact - 1)
        .open(&bytes)
        .expect_err("body + header text exceeding max_text_bytes must fail");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert!(
        err.to_string().contains("extracted text exceeds limit"),
        "unexpected error: {err}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn docx_max_xml_general_refs_rejects_excess_references_before_parsing() {
    let entities = "&amp;".repeat(50);
    let bytes = simple_docx(&entities);

    let err = OpenOptions::new()
        .with_max_xml_general_refs(10)
        .open(&bytes)
        .expect_err("XML exceeding max_xml_general_refs must fail");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert!(
        err.to_string().contains("entity/character references"),
        "unexpected error: {err}"
    );

    let ok = OpenOptions::new()
        .with_max_xml_general_refs(50)
        .open(&bytes)
        .expect("exact ref count succeeds");
    assert_eq!(ok.text(), "&".repeat(50));
}

#[cfg(feature = "docx")]
#[test]
fn docx_skip_image_bytes_skips_media_decompression_and_retains_structure() {
    let image = sample_png_with_padding(32 * 1024);
    let bytes = docx_with_image("Text beside image", &image);

    // Without skip_image_bytes, a tight decompression budget rejects the large image.
    assert!(OpenOptions::new()
        .with_max_decompressed_bytes(8 * 1024)
        .open(&bytes)
        .is_err());

    // With skip_image_bytes, image media is not decompressed or retained, so the tight
    // decompression budget succeeds cleanly and preserves text/structure.
    let doc = OpenOptions::new()
        .with_max_decompressed_bytes(8 * 1024)
        .with_skip_image_bytes(true)
        .open(&bytes)
        .expect("skip_image_bytes should succeed under tight decompression budget");
    assert_eq!(doc.text(), "Text beside image");
    assert!(doc.images().is_empty());
    assert!(
        !doc.content_warnings()
            .iter()
            .any(|w| matches!(w, rwml::ContentWarning::OmittedPictures { .. })),
        "explicit skip_image_bytes should not emit OmittedPictures warning"
    );
    assert!(!doc.edit_capability().package_preserving);
    let save_err = doc
        .save()
        .expect_err("save must reject skipped-media package");
    assert!(
        save_err.to_string().contains("skip_image_bytes")
            && !save_err.to_string().contains("corrupt"),
        "unexpected save error: {save_err}"
    );

    // Also verify on a real-producer corpus fixture that contains embedded images.
    let corpus_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("corpus/public/vendored/python-docx/having-images.docx");
    let corpus_bytes = std::fs::read(corpus_path).expect("read having-images.docx");
    let full = Document::open(&corpus_bytes).expect("open full");
    let light = OpenOptions::new()
        .with_skip_image_bytes(true)
        .open(&corpus_bytes)
        .expect("open light");
    assert!(!full.images().is_empty());
    assert!(light.images().is_empty());
    assert_eq!(light.text(), full.text());
}

#[cfg(feature = "docx")]
#[test]
fn docx_unsupported_zip_compression_method_fails_explicitly() {
    use std::io::Write;

    let mut out = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        let opt = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, body) in [
            (
                "[Content_Types].xml",
                br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.as_slice(),
            ),
            (
                "_rels/.rels",
                br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.as_slice(),
            ),
            (
                "word/document.xml",
                br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>"#.as_slice(),
            ),
            ("word/styles.xml", br#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#.as_slice()),
        ] {
            zip.start_file(name, opt).unwrap();
            zip.write_all(body).unwrap();
        }
        zip.finish().unwrap();
    }

    // Patch the compression method of `word/styles.xml` (4th local header and 4th central header)
    // to 12 (BZIP2) — previously `styles.xml` would have been silently skipped.
    let local_positions: Vec<usize> = out
        .windows(4)
        .enumerate()
        .filter_map(|(idx, w)| (w == b"PK\x03\x04").then_some(idx))
        .collect();
    let central_positions: Vec<usize> = out
        .windows(4)
        .enumerate()
        .filter_map(|(idx, w)| (w == b"PK\x01\x02").then_some(idx))
        .collect();
    let local = *local_positions.last().unwrap();
    let central = *central_positions.last().unwrap();
    out[local + 8..local + 10].copy_from_slice(&12u16.to_le_bytes());
    out[central + 10..central + 12].copy_from_slice(&12u16.to_le_bytes());

    let err = Document::open(&out).expect_err("unsupported compression method must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("word/styles.xml") && msg.contains("unsupported ZIP compression method"),
        "unexpected error: {msg}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn export_max_bytes_bounds_markdown_and_html_and_matches_default_output() {
    let bytes = simple_docx("Bounded export content");
    let doc = Document::open(&bytes).unwrap();

    let md = doc.to_markdown();
    let html = doc.to_html();

    assert_eq!(doc.to_markdown_with_max_bytes(md.len()).unwrap(), md);
    let md_err = doc
        .to_markdown_with_max_bytes(md.len() - 1)
        .expect_err("markdown over limit must fail");
    assert!(md_err.is_limit_exceeded(), "unexpected error: {md_err}");
    assert!(
        md_err.is_export_output_limit_exceeded(),
        "unexpected error: {md_err}"
    );
    assert!(
        !md_err.to_string().contains("render failed"),
        "export error should not say render failed: {md_err}"
    );

    assert_eq!(doc.to_html_with_max_bytes(html.len()).unwrap(), html);
    let html_err = doc
        .to_html_with_max_bytes(html.len() - 1)
        .expect_err("html over limit must fail");
    assert!(html_err.is_limit_exceeded(), "unexpected error: {html_err}");
    assert!(
        html_err.is_export_output_limit_exceeded(),
        "unexpected error: {html_err}"
    );
    assert!(
        !html_err.to_string().contains("render failed"),
        "export error should not say render failed: {html_err}"
    );

    assert_eq!(rwml::wasm::MAX_EXPORT_OUTPUT_BYTES, 16 * 1024 * 1024);
    assert_eq!(rwml::wasm::max_export_output_bytes(), 16 * 1024 * 1024);
}

#[cfg(feature = "docx")]
#[test]
fn report_json_includes_schema_version_and_default_limits_match_corpus() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("corpus/public/synthetic/unsupported_objects.docx");
    let bytes = std::fs::read(path).expect("read public docx fixture");

    let doc = Document::open(&bytes).unwrap();
    let with_limits = Document::open_with_limits(&bytes, &DocumentLimits::default()).unwrap();
    assert_eq!(doc.text(), with_limits.text());
    assert_eq!(doc.to_markdown(), with_limits.to_markdown());
    assert_eq!(doc.to_html(), with_limits.to_html());

    let report = doc.report();
    assert_eq!(report.schema_version(), DOCUMENT_REPORT_SCHEMA_VERSION);
    let json = report.to_json();
    assert!(json.starts_with(r#"{"schema_version":1,"format":"docx","#));
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn render_options_enforces_page_pdf_byte_and_table_depth_limits() {
    use rwml::{DocBuilder, RenderOptions, RENDER_REPORT_SCHEMA_VERSION};

    let bytes = simple_docx("Render limits test");
    let doc = Document::open(&bytes).unwrap();

    let default_rendered = doc
        .to_pdf_with_options_and_report(&RenderOptions::default())
        .expect("default render options succeed");
    assert!(default_rendered.pdf.starts_with(b"%PDF"));
    assert_eq!(
        default_rendered.report.schema_version(),
        RENDER_REPORT_SCHEMA_VERSION
    );
    assert!(default_rendered
        .report
        .to_json()
        .starts_with(r#"{"schema_version":1,"pages":"#));

    let page_err = doc
        .to_pdf_with_options(&RenderOptions::new().with_max_pages(0))
        .expect_err("max_pages=0 must reject 1-page document");
    assert!(page_err.is_limit_exceeded(), "unexpected error: {page_err}");
    assert!(
        page_err.to_string().contains("rendered page count"),
        "unexpected error: {page_err}"
    );

    let size_err = doc
        .to_pdf_with_options(&RenderOptions::new().with_max_pdf_bytes(16))
        .expect_err("tiny max_pdf_bytes must reject PDF output");
    assert!(size_err.is_limit_exceeded(), "unexpected error: {size_err}");
    assert!(
        size_err.to_string().contains("PDF output"),
        "unexpected error: {size_err}"
    );

    let model = DocBuilder::new().table([["cell"]]).build();
    let depth_err =
        rwml::render_pdf_with_options(&model, &RenderOptions::new().with_max_table_depth(0))
            .expect_err("max_table_depth=0 must reject model containing a table");
    assert!(
        depth_err.is_limit_exceeded(),
        "unexpected error: {depth_err}"
    );
    assert!(
        depth_err.to_string().contains("table nesting exceeds"),
        "unexpected error: {depth_err}"
    );

    // RenderOptions::Debug redacts raw font bytes and exposes only count/lengths.
    let opts = RenderOptions::new()
        .with_fonts([vec![0xDE, 0xAD, 0xBE, 0xEF]])
        .with_font(vec![1u8, 2u8]);
    assert_eq!(opts.fonts().len(), 2);
    let debug = format!("{opts:?}");
    assert!(
        debug.contains("font_count: 2") && debug.contains("font_byte_lengths: [4, 2]"),
        "unexpected RenderOptions debug: {debug}"
    );
    assert!(
        !debug.contains("222"),
        "RenderOptions debug must not dump raw font bytes: {debug}"
    );

    // Multi-page document aborts pagination early when max_pages is exceeded, while
    // legacy try_to_pdf() remains unbounded.
    let mut multi = DocBuilder::new();
    for i in 0..5 {
        if i > 0 {
            multi = multi.page_break();
        }
        multi = multi.paragraph(format!("Page {}", i + 1));
    }
    let multi_model = multi.build();
    let multi_err =
        rwml::render_pdf_with_options(&multi_model, &RenderOptions::new().with_max_pages(2))
            .expect_err("5-page model must fail under max_pages(2)");
    assert!(
        multi_err.is_limit_exceeded(),
        "unexpected error: {multi_err}"
    );
    assert!(rwml::try_render_pdf(&multi_model)
        .expect("legacy try_render_pdf succeeds")
        .starts_with(b"%PDF"));
}

#[cfg(all(feature = "docx", feature = "render"))]
fn captioned_repeating_header_table_docx(body_rows: usize, last_row_keep_next: bool) -> Vec<u8> {
    let mut rows_xml = String::from(
        r#"<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p><w:r><w:t>Header Col</w:t></w:r></w:p></w:tc></w:tr>"#,
    );
    for i in 0..body_rows {
        let keep_next = if last_row_keep_next && i + 1 == body_rows {
            "<w:pPr><w:keepNext/></w:pPr>"
        } else {
            ""
        };
        rows_xml.push_str(&format!(
            r#"<w:tr><w:tc><w:p>{keep_next}<w:r><w:t>Row {i}</w:t></w:r></w:p></w:tc></w:tr>"#
        ));
    }
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>Table Caption</w:t></w:r></w:p><w:tbl>{rows_xml}</w:tbl></w:body></w:document>"#
    );
    docx_package(&[("word/document.xml", xml.as_bytes())])
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn render_max_pages_bounds_captioned_repeating_header_table() {
    use rwml::RenderOptions;

    let bytes = captioned_repeating_header_table_docx(120, false);
    let doc = Document::open(&bytes).expect("open captioned table docx");
    let baseline = doc
        .to_pdf_with_options_and_report(&RenderOptions::default())
        .expect("default render succeeds");
    let pages = baseline.report.pages;
    assert!(
        pages >= 3,
        "expected multi-page table spanning at least 3 pages, got {pages}"
    );

    for limit in [0, 1, pages - 1] {
        let err = doc
            .to_pdf_with_options(&RenderOptions::new().with_max_pages(limit))
            .expect_err("table exceeding max_pages must fail");
        assert!(
            err.is_limit_exceeded(),
            "limit={limit}: unexpected error: {err}"
        );
    }

    let exact = doc
        .to_pdf_with_options_and_report(&RenderOptions::new().with_max_pages(pages))
        .expect("exact max_pages boundary should succeed");
    assert_eq!(exact.report.pages, pages);
    assert!(
        exact.report.warnings.is_empty(),
        "{:?}",
        exact.report.warnings
    );
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn render_single_page_table_ending_with_keep_next_stays_one_page() {
    use rwml::RenderOptions;

    let bytes = captioned_repeating_header_table_docx(3, true);
    let doc = Document::open(&bytes).expect("open single-page keepNext table docx");
    let rendered = doc
        .to_pdf_with_options_and_report(&RenderOptions::new().with_max_pages(1))
        .expect("single-page table ending with keepNext should fit in 1 page");
    assert_eq!(rendered.report.pages, 1);
}

#[cfg(feature = "docx")]
#[test]
fn cli_supports_version_rejects_extra_args_and_bounds_input_size() {
    use std::process::Command;
    use std::time::{SystemTime, UNIX_EPOCH};

    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_rwml"))
            .args(args)
            .output()
            .expect("run rwml cli")
    };

    for flag in ["-V", "--version"] {
        let out = run(&[flag]);
        assert!(out.status.success(), "{flag} failed");
        assert_eq!(
            String::from_utf8(out.stdout).unwrap().trim(),
            format!("rwml {}", env!("CARGO_PKG_VERSION"))
        );
    }

    let extra_version = run(&["--version", "extra"]);
    assert_eq!(extra_version.status.code(), Some(64));

    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let input_path = std::env::temp_dir().join(format!(
        "rwml-limits-cli-{}-{stamp}.docx",
        std::process::id()
    ));
    std::fs::write(&input_path, simple_docx("CLI test")).unwrap();
    let input = input_path.to_str().unwrap();
    let output_path = std::env::temp_dir().join(format!(
        "rwml-limits-cli-out-{}-{stamp}.docx",
        std::process::id()
    ));
    let output = output_path.to_str().unwrap();

    for extra_args in [
        &["extract", input, "extra"][..],
        &["diagnose", input, "extra"][..],
        &["convert", input, "md", "extra"][..],
        &["to-docx", input, output, "extra"][..],
    ] {
        let out = run(extra_args);
        assert_eq!(
            out.status.code(),
            Some(64),
            "expected usage error (64) for {extra_args:?}, stderr={}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let oversized_path = std::env::temp_dir().join(format!(
        "rwml-limits-oversized-{}-{stamp}.docx",
        std::process::id()
    ));
    let file = std::fs::File::create(&oversized_path).unwrap();
    file.set_len((512 << 20) + 1).unwrap();
    drop(file);

    let oversized = run(&["extract", oversized_path.to_str().unwrap()]);
    let _ = std::fs::remove_file(&oversized_path);
    let _ = std::fs::remove_file(&input_path);
    let _ = std::fs::remove_file(&output_path);

    assert_eq!(oversized.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&oversized.stderr);
    assert!(
        stderr.contains("exceeds the") && stderr.contains("CLI limit"),
        "expected size limit error, got stderr={stderr}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn docx_failed_crc_zip_reads_charge_max_decompressed_bytes() {
    use std::io::Write;

    let payload = vec![0u8; 1 << 20];
    let mut out = Vec::new();
    {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        let opt = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        let base: [(&str, &[u8]); 3] = [
            (
                "[Content_Types].xml",
                br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
            ),
            (
                "word/document.xml",
                br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>"#,
            ),
        ];
        for (name, body) in base {
            zip.start_file(name, opt).unwrap();
            zip.write_all(body).unwrap();
        }
        for i in 0..20 {
            zip.start_file(format!("word/extra/bad{i:02}.bin"), opt)
                .unwrap();
            zip.write_all(&payload).unwrap();
        }
        zip.finish().unwrap();
    }

    // Corrupt the CRC-32 of the 20 extra 1 MiB entries (indices 3..23) in both local
    // and central directory headers so each read decompresses 1 MiB and then fails CRC.
    let local_positions: Vec<usize> = out
        .windows(4)
        .enumerate()
        .filter_map(|(idx, w)| (w == b"PK\x03\x04").then_some(idx))
        .collect();
    let central_positions: Vec<usize> = out
        .windows(4)
        .enumerate()
        .filter_map(|(idx, w)| (w == b"PK\x01\x02").then_some(idx))
        .collect();
    assert_eq!(local_positions.len(), 23);
    assert_eq!(central_positions.len(), 23);
    for idx in 3..23 {
        let lp = local_positions[idx];
        let cp = central_positions[idx];
        out[lp + 14] ^= 0xFF;
        out[cp + 16] ^= 0xFF;
    }

    let err = OpenOptions::new()
        .with_max_decompressed_bytes(2 << 20)
        .open(&out)
        .expect_err("bad-CRC reads exceeding max_decompressed_bytes must fail");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert!(
        err.to_string().contains("decompressed"),
        "unexpected error: {err}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn docx_auxiliary_parts_propagate_max_xml_general_refs_errors() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rIdH"/></w:sectPr></w:body></w:document>"#;
    let noisy_rels = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><!-- {} --><Relationship Id="rIdH" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#,
        "&amp;".repeat(40)
    );
    let clean_hdr = r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>Hdr</w:t></w:r></w:p></w:hdr>"#;

    let bytes = docx_package(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", noisy_rels.as_bytes()),
        ("word/header1.xml", clean_hdr.as_bytes()),
    ]);
    let err = OpenOptions::new()
        .with_max_xml_general_refs(10)
        .open(&bytes)
        .expect_err("document.xml.rels exceeding max_xml_general_refs must fail");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert!(
        err.to_string().contains("entity/character references"),
        "unexpected error: {err}"
    );

    // Header part exceeding max_xml_general_refs must also propagate rather than
    // silently degrading to an UnreadablePart warning.
    let clean_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdH" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#;
    let noisy_hdr = format!(
        r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:hdr>"#,
        "&amp;".repeat(40)
    );
    let hdr_bytes = docx_package(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", clean_rels.as_bytes()),
        ("word/header1.xml", noisy_hdr.as_bytes()),
    ]);
    let hdr_err = OpenOptions::new()
        .with_max_xml_general_refs(10)
        .open(&hdr_bytes)
        .expect_err("header1.xml exceeding max_xml_general_refs must fail");
    assert!(hdr_err.is_limit_exceeded(), "unexpected error: {hdr_err}");
}

#[cfg(feature = "docx")]
#[test]
fn docx_max_text_bytes_counts_comments_and_deleted_revisions() {
    let big = "X".repeat(100 * 1024);

    // 100 KB comment must be rejected under max_text_bytes(1000).
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:commentRangeStart w:id="0"/><w:r><w:t>Hi</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p></w:body></w:document>"#;
    let comments_xml = format!(
        r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="0" w:author="Tester"><w:p><w:r><w:t>{big}</w:t></w:r></w:p></w:comment></w:comments>"#
    );
    let with_comment = docx_package(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/comments.xml", comments_xml.as_bytes()),
    ]);
    let err = OpenOptions::new()
        .with_max_text_bytes(1000)
        .open(&with_comment)
        .expect_err("100 KB comment must exceed max_text_bytes(1000)");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");

    let ok_comment = OpenOptions::new()
        .with_max_text_bytes(200 * 1024)
        .open(&with_comment)
        .expect("sufficient budget accepts comment");
    assert_eq!(ok_comment.comments().len(), 1);

    // 100 KB tracked deletion must be rejected under max_text_bytes(1000).
    let del_xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hi</w:t></w:r><w:del w:id="1" w:author="Tester"><w:r><w:delText>{big}</w:delText></w:r></w:del></w:p></w:body></w:document>"#
    );
    let with_deletion = docx_package(&[("word/document.xml", del_xml.as_bytes())]);
    let del_err = OpenOptions::new()
        .with_max_text_bytes(1000)
        .open(&with_deletion)
        .expect_err("100 KB deleted revision must exceed max_text_bytes(1000)");
    assert!(del_err.is_limit_exceeded(), "unexpected error: {del_err}");

    let ok_del = OpenOptions::new()
        .with_max_text_bytes(200 * 1024)
        .open(&with_deletion)
        .expect("sufficient budget accepts deleted revision");
    assert_eq!(ok_del.revisions().len(), 1);
}

#[cfg(feature = "docx")]
#[test]
fn docx_ref_field_amplification_aborts_before_large_allocation() {
    let bookmark_text = "B".repeat(1 << 20);
    let mut xml = String::with_capacity((1 << 20) + 32 * 1024);
    xml.push_str(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:bookmarkStart w:id="0" w:name="BIG"/><w:r><w:t>"#,
    );
    xml.push_str(&bookmark_text);
    xml.push_str(r#"</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#);
    for _ in 0..400 {
        xml.push_str(
            r#"<w:p><w:fldSimple w:instr=" REF BIG "><w:r><w:t>placeholder</w:t></w:r></w:fldSimple></w:p>"#,
        );
    }
    xml.push_str(r#"</w:body></w:document>"#);
    let bytes = docx_package(&[("word/document.xml", xml.as_bytes())]);

    let err = OpenOptions::new()
        .with_max_text_bytes(2 << 20)
        .open(&bytes)
        .expect_err("400x 1 MiB REF expansion must abort under max_text_bytes(2 MiB)");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert!(
        err.to_string().contains("extracted text exceeds limit"),
        "unexpected error: {err}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn non_inlineable_large_rgba_image_succeeds_in_bounded_export_and_wasm() {
    // Build a valid EMF containing a 4-bit paletted 2048x2100 DIB (~2.15 MiB raw,
    // ~5 KiB deflated in ZIP) whose extracted RGBA fallback is 17.2 MiB (> 16 MiB
    // WASM export limit). Because `image/x-rwml-rgba` is emitted as a short
    // placeholder rather than an inline base64 data URI, bounded export and WASM
    // must succeed cleanly.
    let width: u32 = 2048;
    let height: u32 = 2100;
    let row_bytes = (width as usize) / 2; // 4 bpp, already 4-byte aligned
    let bits_len = row_bytes * (height as usize);
    let bmi_len = 40 + 16 * 4; // BITMAPINFOHEADER + 16 RGBQUAD entries
    let mut dib = vec![0u8; bmi_len + bits_len];
    dib[0..4].copy_from_slice(&40u32.to_le_bytes()); // biSize
    dib[4..8].copy_from_slice(&(width as i32).to_le_bytes()); // biWidth
    dib[8..12].copy_from_slice(&(height as i32).to_le_bytes()); // biHeight
    dib[12..14].copy_from_slice(&1u16.to_le_bytes()); // biPlanes
    dib[14..16].copy_from_slice(&4u16.to_le_bytes()); // biBitCount
    dib[32..36].copy_from_slice(&16u32.to_le_bytes()); // biClrUsed

    let mut emf = vec![0u8; 88];
    emf[0..4].copy_from_slice(&1u32.to_le_bytes()); // EMR_HEADER
    emf[4..8].copy_from_slice(&88u32.to_le_bytes()); // nSize
    emf[16..20].copy_from_slice(&(width as i32 - 1).to_le_bytes()); // rclBounds.right
    emf[20..24].copy_from_slice(&(height as i32 - 1).to_le_bytes()); // rclBounds.bottom
    emf[40..44].copy_from_slice(b" EMF");
    emf[44..48].copy_from_slice(&0x0001_0000u32.to_le_bytes());

    let start = emf.len();
    let record_size = 76 + dib.len();
    emf.resize(start + record_size, 0);
    emf[start..start + 4].copy_from_slice(&80u32.to_le_bytes()); // EMR_SETDIBITSTODEVICE
    emf[start + 4..start + 8].copy_from_slice(&(record_size as u32).to_le_bytes());
    emf[start + 16..start + 20].copy_from_slice(&(width as i32 - 1).to_le_bytes());
    emf[start + 20..start + 24].copy_from_slice(&(height as i32 - 1).to_le_bytes());
    emf[start + 40..start + 44].copy_from_slice(&(width as i32).to_le_bytes());
    emf[start + 44..start + 48].copy_from_slice(&(height as i32).to_le_bytes());
    emf[start + 48..start + 52].copy_from_slice(&76u32.to_le_bytes()); // offBmiSrc
    emf[start + 52..start + 56].copy_from_slice(&(bmi_len as u32).to_le_bytes()); // cbBmiSrc
    emf[start + 56..start + 60].copy_from_slice(&((76 + bmi_len) as u32).to_le_bytes()); // offBitsSrc
    emf[start + 60..start + 64].copy_from_slice(&(bits_len as u32).to_le_bytes()); // cbBitsSrc
    emf[start + 72..start + 76].copy_from_slice(&height.to_le_bytes()); // cScans
    emf[start + 76..start + record_size].copy_from_slice(&dib);

    let eof_start = emf.len();
    emf.resize(eof_start + 20, 0);
    emf[eof_start..eof_start + 4].copy_from_slice(&14u32.to_le_bytes()); // EMR_EOF
    emf[eof_start + 4..eof_start + 8].copy_from_slice(&20u32.to_le_bytes());
    emf[eof_start + 16..eof_start + 20].copy_from_slice(&20u32.to_le_bytes());
    let emf_len = emf.len() as u32;
    emf[48..52].copy_from_slice(&emf_len.to_le_bytes());
    emf[52..56].copy_from_slice(&3u32.to_le_bytes());

    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><w:body><w:p><w:r><w:t>Before image</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><a:graphic><a:blip r:embed="rIdEmf"/></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#;
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdEmf" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/large.emf"/></Relationships>"#;
    let bytes = docx_package(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/media/large.emf", &emf),
    ]);

    let doc = Document::open(&bytes).expect("open docx with large raster EMF");
    let images = doc.images();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].mime.as_deref(), Some("image/x-rwml-rgba"));
    assert!(
        images[0].bytes.as_ref().unwrap().len() > rwml::wasm::MAX_EXPORT_OUTPUT_BYTES,
        "test fixture RGBA payload must exceed WASM 16 MiB export ceiling"
    );

    let md = doc
        .to_markdown_with_max_bytes(4096)
        .expect("non-inlineable RGBA image should succeed under tight markdown cap");
    assert!(md.contains("[image unavailable"), "unexpected md: {md}");

    let html = doc
        .to_html_with_max_bytes(4096)
        .expect("non-inlineable RGBA image should succeed under tight html cap");
    assert!(
        html.contains("[image unavailable"),
        "unexpected html: {html}"
    );

    let wasm_md = rwml::wasm::markdown(&bytes)
        .expect("wasm markdown must succeed for non-inlineable >16 MiB RGBA image");
    assert!(wasm_md.contains("[image unavailable"));

    let wasm_html = rwml::wasm::html(&bytes)
        .expect("wasm html must succeed for non-inlineable >16 MiB RGBA image");
    assert!(wasm_html.contains("[image unavailable"));
}

#[cfg(feature = "docx")]
#[test]
fn docx_skip_image_bytes_handles_nonstandard_paths_and_metafile_placeholders() {
    // 1. Image at non-`word/media/` path (`/media/a.png`, 3 MiB) must be skipped by
    //    relationship/content-type detection before decompression.
    let big_png = sample_png_with_padding(3 << 20);
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"><w:body><w:p><w:r><w:t>Nonstandard path</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><a:graphic><a:blip r:embed="rIdImg"/></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#;
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="/media/a.png"/></Relationships>"#;
    let bytes = docx_package(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("media/a.png", &big_png),
    ]);

    assert!(OpenOptions::new()
        .with_max_decompressed_bytes(1 << 20)
        .open(&bytes)
        .is_err());

    let doc = OpenOptions::new()
        .with_max_decompressed_bytes(1 << 20)
        .with_skip_image_bytes(true)
        .open(&bytes)
        .expect("skip_image_bytes must skip /media/a.png before decompression");
    assert_eq!(doc.text(), "Nonstandard path");
    assert!(doc.images().is_empty());
    assert_eq!(doc.report().stats.figures, 1);

    let save_err = doc
        .save()
        .expect_err("save must reject skipped-media package");
    assert!(
        save_err.to_string().contains("skip_image_bytes")
            && !save_err.to_string().contains("corrupt"),
        "unexpected save error: {save_err}"
    );

    // 2. EMF metafile drawing stays in model/stats as a placeholder under skip_image_bytes.
    let emf_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/figure1.emf"/></Relationships>"#;
    let emf_bytes = docx_package(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", emf_rels.as_bytes()),
        ("word/media/figure1.emf", b"not-even-decompressed-emf"),
    ]);
    let emf_doc = OpenOptions::new()
        .with_skip_image_bytes(true)
        .open(&emf_bytes)
        .expect("skip_image_bytes opens EMF doc");
    assert_eq!(emf_doc.report().stats.figures, 1);
    assert!(emf_doc.images().is_empty());
    assert!(
        emf_doc.to_markdown().contains("[image unavailable"),
        "EMF placeholder should appear in Markdown: {}",
        emf_doc.to_markdown()
    );
}

#[cfg(feature = "docx")]
#[test]
fn docx_text_boxes_do_not_double_charge_max_text_bytes() {
    let payload = "T".repeat(200);

    // 1. Body DrawingML text box (wps:txbx / w:txbxContent).
    let dml_xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape"><w:body><w:p><w:r><w:t>A</w:t></w:r><w:r><w:drawing><wp:inline><a:graphic><a:graphicData><wps:wsp><wps:txbx><w:txbxContent><w:p><w:r><w:t>{payload}</w:t></w:r></w:p></w:txbxContent></wps:txbx></wps:wsp></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#
    );
    let dml_bytes = docx_package(&[("word/document.xml", dml_xml.as_bytes())]);
    let dml_base = Document::open(&dml_bytes).unwrap();
    assert!(!dml_base.text_boxes().is_empty());
    let dml_len = dml_base.text().len();
    assert_eq!(
        OpenOptions::new()
            .with_max_text_bytes(dml_len)
            .open(&dml_bytes)
            .expect("exact max_text_bytes must accept body DrawingML text box")
            .text(),
        dml_base.text()
    );
    assert!(OpenOptions::new()
        .with_max_text_bytes(dml_len - 1)
        .open(&dml_bytes)
        .expect_err("1 byte below actual length must fail")
        .is_limit_exceeded());

    // 2. Body VML text box (w:pict / v:shape / v:textbox / w:txbxContent).
    let vml_xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml"><w:body><w:p><w:r><w:t>A</w:t></w:r><w:r><w:pict><v:shape id="s1"><v:textbox><w:txbxContent><w:p><w:r><w:t>{payload}</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p></w:body></w:document>"#
    );
    let vml_bytes = docx_package(&[("word/document.xml", vml_xml.as_bytes())]);
    let vml_base = Document::open(&vml_bytes).unwrap();
    assert!(!vml_base.text_boxes().is_empty());
    let vml_len = vml_base.text().len();
    assert_eq!(
        OpenOptions::new()
            .with_max_text_bytes(vml_len)
            .open(&vml_bytes)
            .expect("exact max_text_bytes must accept body VML text box")
            .text(),
        vml_base.text()
    );
    assert!(OpenOptions::new()
        .with_max_text_bytes(vml_len - 1)
        .open(&vml_bytes)
        .expect_err("1 byte below actual length must fail")
        .is_limit_exceeded());

    // 3. Header text box.
    let body_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rIdH"/></w:sectPr></w:body></w:document>"#;
    let rels_xml = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdH" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#;
    let hdr_xml = format!(
        r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml"><w:p><w:r><w:t>H</w:t></w:r><w:r><w:pict><v:shape id="hs1"><v:textbox><w:txbxContent><w:p><w:r><w:t>{payload}</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p></w:hdr>"#
    );
    let hdr_bytes = docx_package(&[
        ("word/document.xml", body_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels_xml.as_bytes()),
        ("word/header1.xml", hdr_xml.as_bytes()),
    ]);
    let hdr_base = Document::open(&hdr_bytes).unwrap();
    assert!(!hdr_base.text_boxes().is_empty());
    let hdr_len = hdr_base.text().len();
    assert_eq!(
        OpenOptions::new()
            .with_max_text_bytes(hdr_len)
            .open(&hdr_bytes)
            .expect("exact max_text_bytes must accept header text box")
            .text(),
        hdr_base.text()
    );
    assert!(OpenOptions::new()
        .with_max_text_bytes(hdr_len - 1)
        .open(&hdr_bytes)
        .expect_err("1 byte below actual header text box length must fail")
        .is_limit_exceeded());
}

#[cfg(feature = "docx")]
#[test]
fn docx_comment_ref_and_whitespace_bookmark_ref_amplification_abort_early() {
    // 1. 200 REF fields inside word/comments.xml referencing a 1 MiB body bookmark.
    let big_bookmark = "C".repeat(1 << 20);
    let body_xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:bookmarkStart w:id="0" w:name="BIG"/><w:r><w:t>{big_bookmark}</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p></w:body></w:document>"#
    );
    let mut comments_xml = String::with_capacity(32 * 1024);
    comments_xml.push_str(
        r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="0" w:author="Tester">"#,
    );
    for _ in 0..200 {
        comments_xml.push_str(
            r#"<w:p><w:fldSimple w:instr=" REF BIG "><w:r><w:t>x</w:t></w:r></w:fldSimple></w:p>"#,
        );
    }
    comments_xml.push_str(r#"</w:comment></w:comments>"#);
    let comment_bytes = docx_package(&[
        ("word/document.xml", body_xml.as_bytes()),
        ("word/comments.xml", comments_xml.as_bytes()),
    ]);
    let comment_err = OpenOptions::new()
        .with_max_text_bytes(2 << 20)
        .open(&comment_bytes)
        .expect_err("200 REF fields in comments.xml must abort before allocation");
    assert!(
        comment_err.is_limit_exceeded(),
        "unexpected error: {comment_err}"
    );

    // 2. 1,500 REF fields referencing a 1 MiB whitespace-only bookmark.
    let ws_bookmark = " ".repeat(1 << 20);
    let mut ws_xml = String::with_capacity((1 << 20) + 128 * 1024);
    ws_xml.push_str(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:bookmarkStart w:id="0" w:name="WS"/><w:r><w:t xml:space="preserve">"#,
    );
    ws_xml.push_str(&ws_bookmark);
    ws_xml.push_str(r#"</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>"#);
    for _ in 0..1500 {
        ws_xml.push_str(
            r#"<w:p><w:fldSimple w:instr=" REF WS "><w:r><w:t>x</w:t></w:r></w:fldSimple></w:p>"#,
        );
    }
    ws_xml.push_str(r#"</w:body></w:document>"#);
    let ws_bytes = docx_package(&[("word/document.xml", ws_xml.as_bytes())]);
    let ws_err = OpenOptions::new()
        .with_max_text_bytes(2 << 20)
        .open(&ws_bytes)
        .expect_err("1,500 whitespace-bookmark REF expansions must abort under raw ceiling");
    assert!(ws_err.is_limit_exceeded(), "unexpected error: {ws_err}");
}

#[cfg(feature = "docx")]
#[test]
fn docx_failed_edit_does_not_double_charge_deferred_part_budget_on_save() {
    // Regression for B2: a deferred part inflated during a failed staged edit
    // (`insert_body_paragraph` exceeding per-part save budget) must share its
    // `OnceLock` with the original `Package` so subsequent no-op `doc.save()`
    // does not double-charge `decompressed_total` and fail under a tight budget.
    let big_media = vec![b'M'; 1_400_000];
    let doc_xml = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>"#;
    let bytes = docx_package(&[
        ("word/media/big.bin", &big_media),
        ("word/document.xml", doc_xml),
    ]);
    let mut doc = OpenOptions::new()
        .with_max_part_bytes(2_000_000)
        .with_max_decompressed_bytes(2_000_000)
        .open(&bytes)
        .expect("package under 2 MB budget should open");

    let oversized = "Z".repeat(65 << 20);
    assert!(
        doc.insert_body_paragraph(0, &oversized).is_err(),
        "oversized edit must fail without mutating the document"
    );
    let saved = doc
        .save()
        .expect("no-op save() after failed edit must succeed without double-charging budget");
    assert!(!saved.is_empty());
}

#[cfg(feature = "docx")]
#[test]
fn docx_deleted_disguised_and_alternate_content_ref_fields_resolve_and_enforce_budget() {
    // Regression for B3: `<w:delInstrText>HYPERLINK</w:delInstrText>` before
    // `<w:instrText>REF</w:instrText>` inside `<w:del>` must resolve the REF
    // target and still enforce `max_text_bytes`.
    let del_disguised = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:bookmarkStart w:id="0" w:name="BigBm"/><w:r><w:t>SECRET_VAL</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>
        <w:p><w:del w:id="1" w:author="A">
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <w:r><w:delInstrText> HYPERLINK "https://example.com" </w:delInstrText></w:r>
            <w:r><w:instrText> REF BigBm </w:instrText></w:r>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:delText>stale</w:delText></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
        </w:del></w:p>
    </w:body></w:document>"#;
    let doc = rwml::Document::open(&docx_package(&[(
        "word/document.xml",
        del_disguised.as_bytes(),
    )]))
    .expect("open disguised deleted REF");
    assert_eq!(doc.revisions().len(), 1);
    assert_eq!(doc.revisions()[0].text, "SECRET_VAL");

    let bm120 = "R".repeat(120);
    let del_budget_xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:bookmarkStart w:id="0" w:name="BigBm"/><w:r><w:t>{bm120}</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>
            <w:p><w:del w:id="1" w:author="A">
                <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                <w:r><w:delInstrText> HYPERLINK "https://example.com" </w:delInstrText></w:r>
                <w:r><w:instrText> REF BigBm </w:instrText></w:r>
                <w:r><w:fldChar w:fldCharType="separate"/></w:r>
                <w:r><w:delText>stale</w:delText></w:r>
                <w:r><w:fldChar w:fldCharType="end"/></w:r>
            </w:del></w:p>
        </w:body></w:document>"#
    );
    let err = OpenOptions::new()
        .with_max_text_bytes(200)
        .open(&docx_package(&[(
            "word/document.xml",
            del_budget_xml.as_bytes(),
        )]))
        .expect_err("deleted disguised REF expansion must enforce max_text_bytes = 200");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");

    // Regression for B4: `<w:del>` containing `<w:fldChar begin/>` followed by
    // `<mc:AlternateContent><mc:Choice><w:instrText>REF` must resolve the REF target.
    let del_ac = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
        xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:p><w:bookmarkStart w:id="0" w:name="BmSecret"/><w:r><w:t>SECRET_AC</w:t></w:r><w:bookmarkEnd w:id="0"/></w:p>
        <w:p><w:del w:id="1" w:author="A">
            <w:r><w:fldChar w:fldCharType="begin"/></w:r>
            <mc:AlternateContent><mc:Choice Requires="w14">
                <w:r><w:instrText> REF BmSecret </w:instrText></w:r>
            </mc:Choice></mc:AlternateContent>
            <w:r><w:fldChar w:fldCharType="separate"/></w:r>
            <w:r><w:delText>stale_ac</w:delText></w:r>
            <w:r><w:fldChar w:fldCharType="end"/></w:r>
        </w:del></w:p>
    </w:body></w:document>"#;
    let doc_ac = rwml::Document::open(&docx_package(&[("word/document.xml", del_ac.as_bytes())]))
        .expect("open deleted AlternateContent REF");
    assert_eq!(doc_ac.revisions().len(), 1);
    assert_eq!(doc_ac.revisions()[0].text, "SECRET_AC");
}

#[cfg(feature = "docx")]
#[test]
fn docx_ppr_tabs_fields_and_anchors_match_full_scanners() {
    // Regression for B1: `<w:pPr>` must not be skipped in note-anchor,
    // floating-shape, comment-anchor, or field scans so `<w:pPr><w:tabs><w:tab/>`
    // and `<w:pPr>`-nested fields/anchors match the full scanners identically.
    let doc_xml = r#"<w:document
        xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
        xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing"
        xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>
        <w:p>
            <w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr>
            <w:r><w:t>NoteBody</w:t><w:footnoteReference w:id="1"/></w:r>
        </w:p>
        <w:p>
            <w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr>
            <w:r><w:drawing><wp:anchor><wp:docPr id="1" name="ShapeTab"/></wp:anchor></w:drawing></w:r>
            <w:r><w:t>AnchoredShape</w:t></w:r>
        </w:p>
        <w:commentRangeStart w:id="0"/>
        <w:p>
            <w:pPr><w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs></w:pPr>
            <w:r><w:t>Commented</w:t></w:r>
            <w:commentRangeEnd w:id="0"/>
            <w:r><w:commentReference w:id="0"/></w:r>
        </w:p>
        <w:p>
            <w:pPr>
                <w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple>
                <w:fldChar w:fldCharType="begin"/><w:instrText> PAGE </w:instrText>
                <w:fldChar w:fldCharType="separate"/><w:r><w:t>1</w:t></w:r>
                <w:fldChar w:fldCharType="end"/>
                <w:drawing><wp:anchor><wp:docPr id="2" name="ShapeInPPr"/></wp:anchor></w:drawing>
            </w:pPr>
            <w:r><w:t>x</w:t></w:r>
        </w:p>
    </w:body></w:document>"#;
    let footnotes_xml = r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:footnote w:id="1"><w:p><w:r><w:t>Footnote 1</w:t></w:r></w:p></w:footnote>
    </w:footnotes>"#;
    let comments_xml = r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:comment w:id="0" w:author="Tester"><w:p><w:r><w:t>Note</w:t></w:r></w:p></w:comment>
    </w:comments>"#;
    let bytes = docx_package(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/footnotes.xml", footnotes_xml.as_bytes()),
        ("word/comments.xml", comments_xml.as_bytes()),
    ]);
    let doc = rwml::Document::open(&bytes).expect("open pPr regression docx");

    assert_eq!(doc.notes().len(), 1);
    assert_eq!(
        doc.notes()[0].anchor.as_ref().map(|a| a.text.as_str()),
        Some("\tNoteBody")
    );
    assert_eq!(doc.comments().len(), 1);
    assert_eq!(
        doc.comments()[0].anchor.as_ref().map(|a| a.text.as_str()),
        Some("\tCommented")
    );
    assert_eq!(doc.fields().len(), 2);
    assert_eq!(doc.floating_shapes().len(), 2);
    assert_eq!(
        doc.floating_shapes()[0].anchor_text.as_deref(),
        Some("\tAnchoredShape")
    );
    assert_eq!(doc.floating_shapes()[1].name.as_deref(), Some("ShapeInPPr"));
}

#[cfg(feature = "docx")]
#[test]
fn docx_bookmark_docvariable_amplification_aborts_within_budget() {
    let payload = "A".repeat(1 << 20);
    let settings_xml = format!(
        r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docVars><w:docVar w:name="BIG" w:val="{payload}"/></w:docVars></w:settings>"#
    );
    let rels_xml = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdS" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/></Relationships>"#;

    let build_single_bm = |count: usize, with_ref: bool, complex: bool| -> Vec<u8> {
        let mut xml = String::new();
        xml.push_str(r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:bookmarkStart w:id="0" w:name="BM"/>"#);
        for _ in 0..count {
            if complex {
                xml.push_str(r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> DOCVARIABLE BIG </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>x</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#);
            } else {
                xml.push_str(r#"<w:fldSimple w:instr=" DOCVARIABLE BIG "><w:r><w:t>x</w:t></w:r></w:fldSimple>"#);
            }
        }
        xml.push_str(r#"<w:bookmarkEnd w:id="0"/></w:p>"#);
        if with_ref {
            xml.push_str(r#"<w:p><w:fldSimple w:instr=" REF BM "><w:r><w:t>r</w:t></w:r></w:fldSimple></w:p>"#);
        }
        xml.push_str(r#"</w:body></w:document>"#);
        docx_package(&[
            ("word/_rels/document.xml.rels", rels_xml),
            ("word/settings.xml", settings_xml.as_bytes()),
            ("word/document.xml", xml.as_bytes()),
        ])
    };

    for (count, with_ref, complex) in [
        (20, true, false),
        (20, false, false),
        (20, true, true),
        (100, true, false),
        (200, true, false),
        (200, true, true),
    ] {
        let bytes = build_single_bm(count, with_ref, complex);

        let tight_err = OpenOptions::new()
            .with_max_text_bytes(2 << 20)
            .open(&bytes)
            .expect_err("bookmark+DOCVARIABLE amplification must fail under tight max_text_bytes");
        assert!(
            tight_err.is_limit_exceeded(),
            "unexpected error: {tight_err}"
        );
        assert!(
            tight_err
                .to_string()
                .contains("extracted text exceeds limit"),
            "unexpected error: {tight_err}"
        );

        let default_err = Document::open(&bytes).expect_err(
            "20-200x 1 MiB DOCVARIABLE amplification must fail under default pre-expansion budget",
        );
        assert!(
            default_err.is_limit_exceeded(),
            "unexpected error: {default_err}"
        );
        assert!(
            default_err
                .to_string()
                .contains("field pre-expansion exceeds limit"),
            "unexpected error: {default_err}"
        );

        let fast_err = rwml::extract_text(&bytes)
            .expect_err("extract_text must match Document::open on DOCVARIABLE amplification");
        assert!(fast_err.is_limit_exceeded(), "unexpected error: {fast_err}");
    }

    // Legitimate small bookmark + DOCVARIABLE + REF still evaluates identically in open and extract_text.
    let small_settings = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docVars><w:docVar w:name="CLIENT" w:val="Acme Corp"/></w:docVars></w:settings>"#;
    let normal_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:bookmarkStart w:id="0" w:name="HeaderName"/><w:fldSimple w:instr=" DOCVARIABLE CLIENT "><w:r><w:t>stale</w:t></w:r></w:fldSimple><w:bookmarkEnd w:id="0"/></w:p><w:p><w:fldSimple w:instr=" REF HeaderName "><w:r><w:t>stale-ref</w:t></w:r></w:fldSimple></w:p></w:body></w:document>"#;
    let normal_bytes = docx_package(&[
        ("word/_rels/document.xml.rels", rels_xml),
        ("word/settings.xml", small_settings.as_bytes()),
        ("word/document.xml", normal_xml.as_bytes()),
    ]);
    let normal_doc = Document::open(&normal_bytes).expect("normal bookmark+DOCVARIABLE+REF opens");
    assert_eq!(normal_doc.text(), "Acme Corp\nAcme Corp");
    assert_eq!(
        rwml::extract_text(&normal_bytes).expect("normal extract_text parity"),
        normal_doc.text()
    );
}

#[cfg(feature = "docx")]
#[test]
fn docx_nested_sequential_chained_and_comment_docvariable_amplification_abort_early() {
    let payload = "B".repeat(1 << 20);
    let settings_xml = format!(
        r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:docVars><w:docVar w:name="BIG" w:val="{payload}"/></w:docVars></w:settings>"#
    );
    let rels_xml = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdS" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings" Target="settings.xml"/></Relationships>"#;

    // 1. Sequential bookmarks each wrapping 1 MiB DOCVARIABLE (must not trigger O(F*B) cloning).
    let mut seq_xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    for i in 0..40 {
        seq_xml.push_str(&format!(
            r#"<w:p><w:bookmarkStart w:id="{i}" w:name="S{i}"/><w:fldSimple w:instr=" DOCVARIABLE BIG "><w:r><w:t>x</w:t></w:r></w:fldSimple><w:bookmarkEnd w:id="{i}"/></w:p>"#
        ));
    }
    seq_xml.push_str(
        r#"<w:p><w:fldSimple w:instr=" REF S0 "><w:r><w:t>r</w:t></w:r></w:fldSimple></w:p></w:body></w:document>"#,
    );
    let seq_bytes = docx_package(&[
        ("word/_rels/document.xml.rels", rels_xml),
        ("word/settings.xml", settings_xml.as_bytes()),
        ("word/document.xml", seq_xml.as_bytes()),
    ]);
    let seq_err =
        Document::open(&seq_bytes).expect_err("sequential bookmark DOCVARIABLE must fail");
    assert!(seq_err.is_limit_exceeded(), "unexpected error: {seq_err}");

    // 2. 10 nested bookmarks wrapping 4 x 1 MiB DOCVARIABLE (40 MiB bookmark storage > 32 MiB cap,
    //    even though source DOCVARIABLE count is only 4 MiB < 16 MiB!).
    let mut nested_xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>"#,
    );
    for i in 0..10 {
        nested_xml.push_str(&format!(r#"<w:bookmarkStart w:id="{i}" w:name="N{i}"/>"#));
    }
    for _ in 0..4 {
        nested_xml.push_str(
            r#"<w:fldSimple w:instr=" DOCVARIABLE BIG "><w:r><w:t>x</w:t></w:r></w:fldSimple>"#,
        );
    }
    for i in (0..10).rev() {
        nested_xml.push_str(&format!(r#"<w:bookmarkEnd w:id="{i}"/>"#));
    }
    nested_xml.push_str(
        r#"</w:p><w:p><w:fldSimple w:instr=" REF N0 "><w:r><w:t>r</w:t></w:r></w:fldSimple></w:p></w:body></w:document>"#,
    );
    let nested_bytes = docx_package(&[
        ("word/_rels/document.xml.rels", rels_xml),
        ("word/settings.xml", settings_xml.as_bytes()),
        ("word/document.xml", nested_xml.as_bytes()),
    ]);
    let nested_err =
        Document::open(&nested_bytes).expect_err("nested bookmark amplification must fail");
    assert!(
        nested_err.is_limit_exceeded(),
        "unexpected error: {nested_err}"
    );
    assert!(
        nested_err
            .to_string()
            .contains("bookmark pre-expansion exceeds limit"),
        "unexpected error: {nested_err}"
    );

    // 3. Chained bookmarks C0 (1 MiB DOCVARIABLE) -> C1 (5x REF C0) -> C2 (5x REF C1) -> C3 (5x REF C2).
    let mut chain_xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:bookmarkStart w:id="0" w:name="C0"/><w:fldSimple w:instr=" DOCVARIABLE BIG "><w:r><w:t>x</w:t></w:r></w:fldSimple><w:bookmarkEnd w:id="0"/></w:p>"#,
    );
    for lvl in 1..=3 {
        chain_xml.push_str(&format!(
            r#"<w:p><w:bookmarkStart w:id="{lvl}" w:name="C{lvl}"/>"#
        ));
        for _ in 0..5 {
            chain_xml.push_str(&format!(
                r#"<w:fldSimple w:instr=" REF C{} "><w:r><w:t>x</w:t></w:r></w:fldSimple>"#,
                lvl - 1
            ));
        }
        chain_xml.push_str(&format!(r#"<w:bookmarkEnd w:id="{lvl}"/></w:p>"#));
    }
    chain_xml.push_str(r#"</w:body></w:document>"#);
    let chain_bytes = docx_package(&[
        ("word/_rels/document.xml.rels", rels_xml),
        ("word/settings.xml", settings_xml.as_bytes()),
        ("word/document.xml", chain_xml.as_bytes()),
    ]);
    let chain_err =
        Document::open(&chain_bytes).expect_err("chained bookmark REF amplification must fail");
    assert!(
        chain_err.is_limit_exceeded(),
        "unexpected error: {chain_err}"
    );

    // 4. Nested literal-text bookmark amplification (80 nested bookmarks over 1 MiB literal text).
    let mut lit_nested = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>"#,
    );
    for i in 0..80 {
        lit_nested.push_str(&format!(r#"<w:bookmarkStart w:id="{i}" w:name="L{i}"/>"#));
    }
    lit_nested.push_str("<w:r><w:t>");
    lit_nested.push_str(&payload);
    lit_nested.push_str("</w:t></w:r>");
    for i in (0..80).rev() {
        lit_nested.push_str(&format!(r#"<w:bookmarkEnd w:id="{i}"/>"#));
    }
    lit_nested.push_str(
        r#"</w:p><w:p><w:fldSimple w:instr=" REF L0 "><w:r><w:t>r</w:t></w:r></w:fldSimple></w:p></w:body></w:document>"#,
    );
    let lit_bytes = docx_package(&[("word/document.xml", lit_nested.as_bytes())]);
    let lit_err = Document::open(&lit_bytes)
        .expect_err("80x nested 1 MiB literal bookmarks must hit bookmark storage cap");
    assert!(lit_err.is_limit_exceeded(), "unexpected error: {lit_err}");

    // 5. Comments-only DOCVARIABLE amplification with fieldless body: fast_text must match open.
    let plain_body = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>"#;
    let mut comments_xml = String::from(
        r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="0" w:author="T">"#,
    );
    for _ in 0..20 {
        comments_xml.push_str(
            r#"<w:p><w:fldSimple w:instr=" DOCVARIABLE BIG "><w:r><w:t>x</w:t></w:r></w:fldSimple></w:p>"#,
        );
    }
    comments_xml.push_str(r#"</w:comment></w:comments>"#);
    let comments_bytes = docx_package(&[
        ("word/_rels/document.xml.rels", rels_xml),
        ("word/settings.xml", settings_xml.as_bytes()),
        ("word/document.xml", plain_body.as_bytes()),
        ("word/comments.xml", comments_xml.as_bytes()),
    ]);
    let open_err = Document::open(&comments_bytes)
        .expect_err("20x 1 MiB DOCVARIABLE in comments.xml must fail under default budget");
    assert!(open_err.is_limit_exceeded(), "unexpected error: {open_err}");
    let fast_err = rwml::extract_text(&comments_bytes)
        .expect_err("extract_text must match Document::open on comments.xml DOCVARIABLE bomb");
    assert!(fast_err.is_limit_exceeded(), "unexpected error: {fast_err}");
}
