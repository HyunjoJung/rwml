//! Integration tests for caller-configurable resource limits, export/WASM output
//! guards, ZIP compression pre-validation, report `schema_version`, and CLI guards.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;

use rwml::{
    Document, DocumentLimits, OpenOptions, DEFAULT_EXPORT_MAX_BYTES,
    DEFAULT_MAX_DECOMPRESSED_BYTES, DEFAULT_MAX_TEXT_BYTES, DEFAULT_MAX_XML_GENERAL_REFS,
    REPORT_SCHEMA_VERSION,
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
    assert_eq!(DEFAULT_EXPORT_MAX_BYTES, 256 << 20);
    assert_eq!(REPORT_SCHEMA_VERSION, 1);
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
        .max_text_bytes(text_len)
        .open(&bytes)
        .expect("exact text byte limit should succeed");
    assert_eq!(at_limit.text(), baseline.text());

    let over_limit = OpenOptions::new().max_text_bytes(text_len - 1).open(&bytes);
    let err = over_limit.expect_err("text exceeding max_text_bytes must fail");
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
        .skip_image_bytes(true)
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
        .max_decompressed_bytes(1024)
        .open(&bytes)
        .expect_err("decompressed bytes over limit must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("decompressed") || msg.contains("size budget"),
        "unexpected error: {msg}"
    );

    let doc = OpenOptions::new()
        .max_decompressed_bytes(64 << 10)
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
        .max_text_bytes(exact)
        .open(&bytes)
        .expect("exact global text limit succeeds");
    assert_eq!(ok.text(), "Hello\nHeaderText");

    let err = OpenOptions::new()
        .max_text_bytes(exact - 1)
        .open(&bytes)
        .expect_err("body + header text exceeding max_text_bytes must fail");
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
        .max_xml_general_refs(10)
        .open(&bytes)
        .expect_err("XML exceeding max_xml_general_refs must fail");
    assert!(
        err.to_string().contains("entity/character references"),
        "unexpected error: {err}"
    );

    let ok = OpenOptions::new()
        .max_xml_general_refs(50)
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
        .max_decompressed_bytes(8 * 1024)
        .open(&bytes)
        .is_err());

    // With skip_image_bytes, image media is not decompressed or retained, so the tight
    // decompression budget succeeds cleanly and preserves text/structure.
    let doc = OpenOptions::new()
        .max_decompressed_bytes(8 * 1024)
        .skip_image_bytes(true)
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

    // Also verify on a real-producer corpus fixture that contains embedded images.
    let corpus_path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("corpus/public/vendored/python-docx/having-images.docx");
    let corpus_bytes = std::fs::read(corpus_path).expect("read having-images.docx");
    let full = Document::open(&corpus_bytes).expect("open full");
    let light = OpenOptions::new()
        .skip_image_bytes(true)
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
    assert!(doc.to_markdown_with_max_bytes(md.len() - 1).is_err());

    assert_eq!(doc.to_html_with_max_bytes(html.len()).unwrap(), html);
    assert!(doc.to_html_with_max_bytes(html.len() - 1).is_err());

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
    assert_eq!(report.schema_version(), REPORT_SCHEMA_VERSION);
    let json = report.to_json();
    assert!(json.starts_with(r#"{"schema_version":1,"format":"docx","#));
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn render_options_enforces_page_pdf_byte_and_table_depth_limits() {
    use rwml::{DocBuilder, RenderOptions};

    let bytes = simple_docx("Render limits test");
    let doc = Document::open(&bytes).unwrap();

    let default_rendered = doc
        .to_pdf_with_options_and_report(&RenderOptions::default())
        .expect("default render options succeed");
    assert!(default_rendered.pdf.starts_with(b"%PDF"));
    assert_eq!(
        default_rendered.report.schema_version(),
        REPORT_SCHEMA_VERSION
    );
    assert!(default_rendered
        .report
        .to_json()
        .starts_with(r#"{"schema_version":1,"pages":"#));

    let page_err = doc
        .to_pdf_with_options(&RenderOptions::new().with_max_pages(0))
        .expect_err("max_pages=0 must reject 1-page document");
    assert!(
        page_err.to_string().contains("rendered page count"),
        "unexpected error: {page_err}"
    );

    let size_err = doc
        .to_pdf_with_options(&RenderOptions::new().with_max_pdf_bytes(16))
        .expect_err("tiny max_pdf_bytes must reject PDF output");
    assert!(
        size_err.to_string().contains("PDF output"),
        "unexpected error: {size_err}"
    );

    let model = DocBuilder::new().table([["cell"]]).build();
    let depth_err =
        rwml::render_pdf_with_options(&model, &RenderOptions::new().with_max_table_depth(0))
            .expect_err("max_table_depth=0 must reject model containing a table");
    assert!(
        depth_err.to_string().contains("table nesting exceeds"),
        "unexpected error: {depth_err}"
    );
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
