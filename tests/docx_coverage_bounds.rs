#![cfg(feature = "docx")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};

use rwml::{ContentWarning, DocBuilder, Document, DocumentLimits, OpenOptions};

fn zip_parts(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(Cursor::new(&mut out));
        let opt = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, bytes) in parts {
            zw.start_file(*name, opt).unwrap();
            zw.write_all(bytes).unwrap();
        }
        zw.finish().unwrap();
    }
    out
}

fn unzip_parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut za = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut map = BTreeMap::new();
    for i in 0..za.len() {
        let mut f = za.by_index(i).unwrap();
        if f.is_dir() {
            continue;
        }
        let mut buf = Vec::new();
        f.read_to_end(&mut buf).unwrap();
        map.insert(f.name().unwrap().into_owned(), buf);
    }
    map
}

#[test]
fn alternate_document_path_opens_preserves_bytes_and_edits() {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document2.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="/word/document2.xml"/></Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="/word/styles.xml"/></Relationships>"#;
    let styles = br#"<?xml version="1.0" encoding="utf-8"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style></w:styles>"#;
    let doc2 = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Alternate Title</w:t></w:r></w:p><w:p><w:r><w:t>Body text</w:t></w:r></w:p></w:body></w:document>"#;

    let orig = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document2.xml.rels", doc_rels),
        ("word/document2.xml", doc2),
        ("word/styles.xml", styles),
    ]);

    let mut doc = Document::open(&orig).expect("alternate document path opens");
    assert_eq!(doc.text(), "Alternate Title\nBody text");
    assert_eq!(doc.main_text(), "Alternate Title\nBody text");
    assert!(doc.to_markdown().contains("# Alternate Title"));

    // No-op save preserves every single ZIP part payload byte-for-byte.
    let saved_noop = doc.save().expect("no-op save succeeds");
    assert_eq!(unzip_parts(&orig), unzip_parts(&saved_noop));

    // Package-preserving edit via edit_session mutates word/document2.xml and
    // leaves every untouched part byte-for-byte identical.
    {
        let mut session = doc.edit_session().expect("edit_session opens");
        let changed = session
            .replace_body_text("Body text", "Updated text")
            .expect("replace_body_text succeeds");
        assert_eq!(changed, 1);
        session.commit().expect("edit_session commits");
    }
    assert_eq!(doc.edited_parts(), vec!["word/document2.xml".to_string()]);
    assert_eq!(doc.text(), "Alternate Title\nUpdated text");

    let saved_edited = doc.save().expect("edited save succeeds");
    let before = unzip_parts(&orig);
    let after = unzip_parts(&saved_edited);
    for (name, bytes) in &before {
        if name != "word/document2.xml" {
            assert_eq!(
                after.get(name),
                Some(bytes),
                "untouched part {name} changed"
            );
        }
    }
    let reopened = Document::open(&saved_edited).expect("reopen edited alternate path");
    assert_eq!(reopened.text(), "Alternate Title\nUpdated text");
}

#[test]
fn strict_ooxml_office_document_relationship_and_case_insensitive_lookup_work() {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/custom/Main.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument" Target="custom/main.xml"/></Relationships>"#;
    let main_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/styles" Target="styles.xml"/></Relationships>"#;
    let styles = br#"<?xml version="1.0" encoding="utf-8"?><w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:style w:type="paragraph" w:styleId="H2"><w:name w:val="Heading 2"/></w:style></w:styles>"#;
    let main = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="H2"/></w:pPr><w:r><w:t>Strict Heading</w:t></w:r></w:p></w:body></w:document>"#;

    let orig = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("custom/_rels/Main.xml.rels", main_rels),
        ("custom/Main.xml", main),
        ("custom/styles.xml", styles),
    ]);

    let doc = Document::open(&orig).expect("strict OOXML alternate path opens");
    assert_eq!(doc.text(), "Strict Heading");
    assert!(doc.to_markdown().contains("## Strict Heading"));
    assert_eq!(unzip_parts(&orig), unzip_parts(&doc.save().unwrap()));
}

#[test]
fn path_traversal_in_office_document_relationship_falls_back_safely() {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="../outside.xml"/></Relationships>"#;
    let doc_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>Fallback body</w:t></w:r></w:p></w:body></w:document>"#;

    let orig = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        (
            "outside.xml",
            b"<w:document><w:body><w:p><w:r><w:t>Escaped</w:t></w:r></w:p></w:body></w:document>",
        ),
        ("word/document.xml", doc_xml),
    ]);

    let doc = Document::open(&orig).expect("falls back to word/document.xml");
    assert_eq!(doc.text(), "Fallback body");
}

#[test]
fn altchunk_html_plain_text_nested_docx_and_rtf_extract_and_preserve_bytes() {
    let nested_docx =
        rwml::write_docx(&DocBuilder::new().paragraph("Nested DOCX paragraph").build());
    let html_chunk = "\u{FEFF}<!DOCTYPE html><html><head><title>Ignored</title><style>body { color: red; }</style></head><body><h1>Milj&ouml;bilaga</h1><p>Spec &amp; <strong>krav</strong> &ndash; &aring;&auml;&ouml;<br/>Line&nbsp;2</p><table><tr><td>Cell A</td><td>Cell B</td></tr></table></body></html>";
    let txt_chunk = "Plain line one\r\nPlain line two\n";
    let rtf_chunk = br"{\rtf1\ansi{\fonttbl\f0 Arial;}\pard Embedded RTF chunk\par}";

    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="htm" ContentType="text/html"/><Default Extension="txt" ContentType="text/plain"/><Default Extension="docx" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document"/><Default Extension="rtf" ContentType="application/rtf"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="cHtml" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="/word/chunk.htm"/><Relationship Id="cTxt" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="chunk.txt"/><Relationship Id="cDocx" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="nested.docx"/><Relationship Id="cRtf" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="chunk.rtf"/></Relationships>"#;
    let doc_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:altChunk r:id="cHtml"/><w:altChunk r:id="cTxt"/><w:altChunk r:id="cDocx"/><w:altChunk r:id="cRtf"/></w:body></w:document>"#;

    let orig = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/document.xml", doc_xml),
        ("word/chunk.htm", html_chunk.as_bytes()),
        ("word/chunk.txt", txt_chunk.as_bytes()),
        ("word/nested.docx", &nested_docx),
        ("word/chunk.rtf", rtf_chunk),
    ]);

    let doc = Document::open(&orig).expect("multi-format altChunk opens");
    let text = doc.text();
    assert!(
        text.contains("Miljöbilaga"),
        "decoded HTML heading missing: {text}"
    );
    assert!(
        text.contains("Spec & krav – åäö"),
        "decoded HTML entities missing: {text}"
    );
    assert!(
        text.contains("Cell A\tCell B"),
        "HTML table missing: {text}"
    );
    assert!(!text.contains("color: red"), "CSS leaked into text: {text}");
    assert!(
        !text.contains("Ignored"),
        "head title leaked into text: {text}"
    );
    assert!(
        text.contains("Plain line one\nPlain line two"),
        "plain text missing: {text}"
    );
    assert!(
        text.contains("Nested DOCX paragraph"),
        "nested docx missing: {text}"
    );
    assert!(
        text.contains("Embedded RTF chunk"),
        "rtf chunk missing: {text}"
    );

    let md = doc.to_markdown();
    assert!(
        md.contains("# Miljöbilaga"),
        "markdown heading missing: {md}"
    );
    assert!(md.contains("**krav**"), "markdown bold missing: {md}");

    let html = doc.to_html();
    assert!(
        html.contains("<h1>Miljöbilaga</h1>"),
        "html heading missing: {html}"
    );
    assert!(html.contains("<table>"), "html table missing: {html}");

    assert_eq!(rwml::extract_text(&orig).unwrap(), text);
    assert_eq!(unzip_parts(&orig), unzip_parts(&doc.save().unwrap()));
    assert!(
        doc.content_warnings().is_empty(),
        "{:?}",
        doc.content_warnings()
    );
}

#[test]
fn altchunk_enforces_limits_cycle_and_unsupported_warnings() {
    // 1. Oversize altChunk exceeds max_part_bytes / max_text_bytes.
    let big_html = format!("<p>{}</p>", "A".repeat(4096));
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="htm" ContentType="text/html"/><Default Extension="mht" ContentType="message/rfc822"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="c1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="big.htm"/></Relationships>"#;
    let doc_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:altChunk r:id="c1"/></w:body></w:document>"#;

    let big_pkg = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/document.xml", doc_xml),
        ("word/big.htm", big_html.as_bytes()),
    ]);

    let part_err =
        Document::open_with_limits(&big_pkg, &DocumentLimits::new().with_max_part_bytes(1024))
            .expect_err("oversize altChunk rejected by max_part_bytes");
    assert!(part_err.is_limit_exceeded(), "unexpected error: {part_err}");

    let text_err = OpenOptions::new()
        .with_max_text_bytes(512)
        .open(&big_pkg)
        .expect_err("oversize altChunk rejected by max_text_bytes");
    assert!(text_err.is_limit_exceeded(), "unexpected error: {text_err}");

    // 2. Unsupported MHTML + circular self-reference emit ContentWarning::UnreadablePart.
    let warn_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="cMht" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="clip.mht"/><Relationship Id="cLoop" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="/word/document.xml"/></Relationships>"#;
    let warn_doc = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Safe body</w:t></w:r></w:p><w:altChunk r:id="cMht"/><w:altChunk r:id="cLoop"/></w:body></w:document>"#;
    let warn_pkg = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", warn_rels),
        ("word/document.xml", warn_doc),
        (
            "word/clip.mht",
            b"MIME-Version: 1.0\r\nContent-Type: multipart/related\r\n",
        ),
    ]);

    let doc = Document::open(&warn_pkg).expect("unsupported/circular altChunk opens safely");
    assert_eq!(doc.text(), "Safe body");
    let warnings = doc.content_warnings();
    assert!(
        warnings.iter().any(
            |w| matches!(w, ContentWarning::UnreadablePart { part, .. } if part == "word/clip.mht")
        ),
        "missing unsupported MHTML warning: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| matches!(w, ContentWarning::UnreadablePart { part, .. } if part == "word/document.xml")),
        "missing circular altChunk warning: {warnings:?}"
    );

    // 3. Repeated altChunk references still enforce max_text_bytes.
    let small_html = format!("<p>{}</p>", "B".repeat(300));
    let repeated_doc = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>{}</w:body></w:document>"#,
        r#"<w:altChunk r:id="c1"/>"#.repeat(10)
    );
    let repeated_pkg = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/document.xml", repeated_doc.as_bytes()),
        ("word/big.htm", small_html.as_bytes()),
    ]);
    let repeat_err = OpenOptions::new()
        .with_max_text_bytes(1000)
        .open(&repeated_pkg)
        .expect_err("repeated altChunk expansion rejected by max_text_bytes");
    assert!(
        repeat_err.is_limit_exceeded(),
        "unexpected error: {repeat_err}"
    );

    // 4. Nested .docx altChunk exceeding depth cap emits warning without recursing forever.
    let mut inner = rwml::write_docx(&DocBuilder::new().paragraph("Leaf").build());
    let docx_ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="docx" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document"/></Types>"#;
    let docx_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="c1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="inner.docx"/></Relationships>"#;
    for _ in 0..6 {
        inner = zip_parts(&[
            ("[Content_Types].xml", docx_ct),
            ("_rels/.rels", root_rels),
            ("word/_rels/document.xml.rels", docx_rels),
            ("word/document.xml", doc_xml),
            ("word/inner.docx", &inner),
        ]);
    }
    let deep_doc = Document::open(&inner).expect("deep nested altChunk opens with warning");
    assert!(
        deep_doc.content_warnings().iter().any(|w| matches!(
            w,
            ContentWarning::UnreadablePart { reason, .. } if reason.contains("nesting depth")
        )),
        "expected nesting depth warning: {:?}",
        deep_doc.content_warnings()
    );
}

#[test]
fn formula_backed_chart_extracts_text_preserves_bytes_and_keeps_unsupported_report() {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/></Relationships>"#;
    let doc_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><w:body><w:p><w:r><w:drawing><wp:inline><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId4"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#;
    let chart_xml = br#"<?xml version="1.0" encoding="utf-8"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>Quarterly Revenue</a:t></a:r></a:p></c:rich></c:tx></c:title><c:plotArea><c:barChart><c:barDir val="bar"/><c:grouping val="clustered"/><c:ser><c:tx><c:strRef><c:f>Sheet1!$B$1</c:f><c:strCache><c:pt idx="0"><c:v>Series 1</c:v></c:pt></c:strCache></c:strRef></c:tx><c:cat><c:strRef><c:f>Sheet1!$A$2:$A$3</c:f><c:strCache><c:pt idx="0"><c:v>Q1</c:v></c:pt><c:pt idx="1"><c:v>Q2</c:v></c:pt></c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>Sheet1!$B$2:$B$3</c:f><c:numCache><c:formatCode>General</c:formatCode><c:pt idx="0"><c:v>4.3</c:v></c:pt><c:pt idx="1"><c:v>2.5</c:v></c:pt></c:numCache></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;

    let orig = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/document.xml", doc_xml),
        ("word/charts/chart1.xml", chart_xml),
    ]);

    let doc = Document::open(&orig).expect("chart-only docx opens");
    let text = doc.text();
    assert_eq!(text, "Quarterly Revenue\nSeries 1\nQ1\nQ2\n4.3\n2.5");
    assert_eq!(rwml::extract_text(&orig).unwrap(), text);
    assert!(
        !text.contains("Sheet1!"),
        "formula reference leaked: {text}"
    );
    assert!(!text.contains("General"), "formatCode leaked: {text}");
    assert_eq!(doc.report().features.charts, 1);
    assert_eq!(doc.report().features.unsupported_charts, 1);
    assert_eq!(unzip_parts(&orig), unzip_parts(&doc.save().unwrap()));

    // Tight max_text_bytes rejects over-budget chart text.
    let err = OpenOptions::new()
        .with_max_text_bytes(8)
        .open(&orig)
        .expect_err("tight max_text_bytes rejects chart text");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
}

#[test]
fn comment_only_docx_exposes_annotation_text_and_preserves_roundtrip_contract() {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/></Relationships>"#;
    let doc_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:commentReference w:id="0"/></w:r></w:p></w:body></w:document>"#;
    let comments_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="0" w:author="Reviewer"><w:p><w:r><w:t>This is the first line</w:t></w:r></w:p><w:p><w:r><w:t>This is the second line</w:t></w:r></w:p></w:comment></w:comments>"#;

    let orig = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/document.xml", doc_xml),
        ("word/comments.xml", comments_xml),
    ]);

    let doc = Document::open(&orig).expect("comment-only docx opens");
    assert_eq!(doc.main_text(), "");
    assert_eq!(doc.text(), "");
    assert_eq!(
        doc.annotation_text(),
        "This is the first line\nThis is the second line"
    );
    assert_eq!(doc.comments().len(), 1);
    assert_eq!(doc.comments()[0].author.as_deref(), Some("Reviewer"));
    assert_eq!(
        Document::open(&doc.to_docx()).unwrap().text(),
        doc.text(),
        "to_docx roundtrip text contract preserved"
    );
    assert_eq!(unzip_parts(&orig), unzip_parts(&doc.save().unwrap()));
}

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4,
    0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0,
    0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45,
    0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
];

fn wrap_html_altchunk(html: &str) -> Vec<u8> {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="htm" ContentType="text/html"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="c1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="chunk.htm"/></Relationships>"#;
    let doc_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:altChunk r:id="c1"/></w:body></w:document>"#;
    zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/document.xml", doc_xml),
        ("word/chunk.htm", html.as_bytes()),
    ])
}

#[test]
fn b1_html_altchunk_entity_decoder_is_linear_and_enforces_budget_early() {
    let hostile = format!("<p>{}</p>", "&".repeat(200_000));
    let pkg = wrap_html_altchunk(&hostile);

    let start = std::time::Instant::now();
    let err = OpenOptions::new()
        .with_max_text_bytes(100)
        .open(&pkg)
        .expect_err("200k ampersands must be rejected by max_text_bytes");
    let elapsed = start.elapsed();
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert!(
        elapsed < std::time::Duration::from_secs(2),
        "entity decode should be linear and fail fast, took {elapsed:?}"
    );

    // Also verify linear decoding when within budget.
    let valid_amps = format!("<p>{}</p>", "&".repeat(50_000));
    let valid_pkg = wrap_html_altchunk(&valid_amps);
    let start_valid = std::time::Instant::now();
    let doc = OpenOptions::new()
        .with_max_text_bytes(200_000)
        .open(&valid_pkg)
        .expect("50k ampersands within budget succeeds");
    assert_eq!(doc.text().len(), 50_000);
    assert!(
        start_valid.elapsed() < std::time::Duration::from_secs(2),
        "50k ampersands decoded slowly: {:?}",
        start_valid.elapsed()
    );
}

#[test]
fn b2_nested_docx_altchunk_shares_parent_decompression_budget_across_siblings_and_tree() {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="docx" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

    // 1. 20 sibling nested .docx parts, each decompressing 1.5 MiB XML comment.
    let sibling_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><!--{}--><w:p><w:r><w:t>x</w:t></w:r></w:p></w:body></w:document>"#,
        "A".repeat(1_500_000)
    );
    let inner_sibling = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/document.xml", sibling_xml.as_bytes()),
    ]);

    let mut rels = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut body = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>"#,
    );
    let mut owned_names = Vec::new();
    for i in 0..20 {
        rels.push_str(&format!(
            r#"<Relationship Id="c{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="inner{i}.docx"/>"#
        ));
        body.push_str(&format!(r#"<w:altChunk r:id="c{i}"/>"#));
        owned_names.push(format!("word/inner{i}.docx"));
    }
    rels.push_str("</Relationships>");
    body.push_str("</w:body></w:document>");

    let mut sibling_parts: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/document.xml", body.as_bytes()),
    ];
    for name in &owned_names {
        sibling_parts.push((name.as_str(), &inner_sibling));
    }
    let siblings_pkg = zip_parts(&sibling_parts);

    let err = OpenOptions::new()
        .with_max_decompressed_bytes(2 << 20)
        .open(&siblings_pkg)
        .expect_err("20 x 1.5 MiB sibling nested .docx must exceed 2 MiB decompression budget");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");

    // 2. 4-level tree (4 children per level, leaf has 500 KiB XML comment).
    let leaf_xml = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><!--{}--><w:p><w:r><w:t>leaf</w:t></w:r></w:p></w:body></w:document>"#,
        "B".repeat(500_000)
    );
    let mut level_docx = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/document.xml", leaf_xml.as_bytes()),
    ]);
    let tree_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="c0" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="child0.docx"/><Relationship Id="c1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="child1.docx"/><Relationship Id="c2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="child2.docx"/><Relationship Id="c3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="child3.docx"/></Relationships>"#;
    let tree_doc = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:altChunk r:id="c0"/><w:altChunk r:id="c1"/><w:altChunk r:id="c2"/><w:altChunk r:id="c3"/></w:body></w:document>"#;
    for _ in 0..3 {
        let child = level_docx;
        level_docx = zip_parts(&[
            ("[Content_Types].xml", ct),
            ("_rels/.rels", root_rels),
            ("word/_rels/document.xml.rels", tree_rels),
            ("word/document.xml", tree_doc),
            ("word/child0.docx", &child),
            ("word/child1.docx", &child),
            ("word/child2.docx", &child),
            ("word/child3.docx", &child),
        ]);
    }
    let tree_err = OpenOptions::new()
        .with_max_decompressed_bytes(2 << 20)
        .open(&level_docx)
        .expect_err("4-level nested .docx tree must exceed 2 MiB decompression budget");
    assert!(tree_err.is_limit_exceeded(), "unexpected error: {tree_err}");
}

#[test]
fn b3_altchunk_empty_table_href_repeated_charts_and_aliased_rids_enforce_budgets() {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="htm" ContentType="text/html"/><Default Extension="docx" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let single_html_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="c1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="chunk.htm"/></Relationships>"#;

    // 1. Empty HTML table (500 rows x 1 col) repeated 2,000x under max_text_bytes = 1_024.
    let empty_table_html = format!("<table>{}</table>", "<tr><td></td></tr>".repeat(500));
    let repeated_doc = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>{}</w:body></w:document>"#,
        r#"<w:altChunk r:id="c1"/>"#.repeat(2_000)
    );
    let table_pkg = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", single_html_rels),
        ("word/document.xml", repeated_doc.as_bytes()),
        ("word/chunk.htm", empty_table_html.as_bytes()),
    ]);
    let table_err = OpenOptions::new()
        .with_max_text_bytes(1_024)
        .open(&table_pkg)
        .expect_err("repeated empty HTML table must trip text budget");
    assert!(
        table_err.is_limit_exceeded(),
        "unexpected error: {table_err}"
    );

    // 2. <a href="100KiB"> wrapping 500 alternating styled runs.
    let href_html = format!(
        r#"<p><a href="https://example.com/{}">{}</a></p>"#,
        "x".repeat(100_000),
        "<b>a</b><i>b</i>".repeat(500)
    );
    let href_pkg = wrap_html_altchunk(&href_html);
    let href_err = OpenOptions::new()
        .with_max_text_bytes(4_096)
        .open(&href_pkg)
        .expect_err("amplified href URL must trip text budget");
    assert!(href_err.is_limit_exceeded(), "unexpected error: {href_err}");

    // 3. Nested .docx containing a chart repeated 500x must honor max_repeated_chart_bytes.
    let mut inner_model = DocBuilder::new().paragraph("Chart host").build();
    inner_model.blocks.push(rwml::Block::Chart(rwml::Chart {
        kind: rwml::ChartKind::Column,
        title: Some("Sales".to_string()),
        categories: (0..20).map(|i| format!("Cat-{i}")).collect(),
        series: vec![rwml::ChartSeries {
            name: "FY26".to_string(),
            values: (0..20).map(|i| i as f64).collect(),
            bubble_sizes: Vec::new(),
        }],
        ..rwml::Chart::default()
    }));
    let inner_chart_docx = rwml::write_docx(&inner_model);
    let docx_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="c1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="inner.docx"/></Relationships>"#;
    let repeated_500_doc = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>{}</w:body></w:document>"#,
        r#"<w:altChunk r:id="c1"/>"#.repeat(500)
    );
    let repeated_chart_pkg = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", docx_rels),
        ("word/document.xml", repeated_500_doc.as_bytes()),
        ("word/inner.docx", &inner_chart_docx),
    ]);
    let chart_doc = OpenOptions::new()
        .with_max_repeated_chart_bytes(10_000)
        .open(&repeated_chart_pkg)
        .expect("repeated nested chart opens with omission warning");
    assert!(
        chart_doc
            .content_warnings()
            .iter()
            .any(|w| matches!(w, ContentWarning::OmittedCharts { count } if *count > 0)),
        "expected OmittedCharts warning: {:?}",
        chart_doc.content_warnings()
    );

    // 4. 64 distinct r:ids pointing to the same 200 KiB HTML altChunk.
    let big_chunk = format!("<p>{}</p>", "Q".repeat(200_000));
    let mut alias_rels = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut alias_doc = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body>"#,
    );
    for i in 0..64 {
        alias_rels.push_str(&format!(
            r#"<Relationship Id="c{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="same.htm"/>"#
        ));
        alias_doc.push_str(&format!(r#"<w:altChunk r:id="c{i}"/>"#));
    }
    alias_rels.push_str("</Relationships>");
    alias_doc.push_str("</w:body></w:document>");
    let alias_html_pkg = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", alias_rels.as_bytes()),
        ("word/document.xml", alias_doc.as_bytes()),
        ("word/same.htm", big_chunk.as_bytes()),
    ]);
    let alias_html_err = OpenOptions::new()
        .with_max_text_bytes(250_000)
        .open(&alias_html_pkg)
        .expect_err("64 aliased altChunk rIds must be rejected early");
    assert!(
        alias_html_err.is_limit_exceeded(),
        "unexpected error: {alias_html_err}"
    );

    // 5. 64 distinct r:ids pointing to the same 200 KiB chart part.
    let big_chart = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>{}</a:t></a:r></a:p></c:rich></c:tx></c:title></c:chart></c:chartSpace>"#,
        "Z".repeat(200_000)
    );
    let mut ch_rels = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut ch_doc = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><w:body>"#,
    );
    for i in 0..64 {
        ch_rels.push_str(&format!(
            r#"<Relationship Id="ch{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/>"#
        ));
        ch_doc.push_str(&format!(
            r#"<w:p><w:r><w:drawing><wp:inline><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="ch{i}"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        ));
    }
    ch_rels.push_str("</Relationships>");
    ch_doc.push_str("</w:body></w:document>");
    let alias_chart_pkg = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", ch_rels.as_bytes()),
        ("word/document.xml", ch_doc.as_bytes()),
        ("word/charts/chart1.xml", big_chart.as_bytes()),
    ]);
    let alias_chart_err = OpenOptions::new()
        .with_max_text_bytes(250_000)
        .open(&alias_chart_pkg)
        .expect_err("64 aliased chart rIds must be rejected early");
    assert!(
        alias_chart_err.is_limit_exceeded(),
        "unexpected error: {alias_chart_err}"
    );
}

#[test]
fn b4_nested_docx_altchunk_preserves_images_and_charts_through_parent_placer() {
    // Build nested .docx with a PNG image AND a chart whose last category is "0"
    // (specifically guarding against key-index collision with parent chart 0).
    let mut inner_model = DocBuilder::new().paragraph("Inner text").build();
    inner_model.blocks.push(rwml::Block::Image(rwml::Image {
        mime: Some("image/png".to_string()),
        bytes: Some(TINY_PNG.to_vec()),
        width_px: Some(1),
        height_px: Some(1),
        ..rwml::Image::default()
    }));
    inner_model.blocks.push(rwml::Block::Chart(rwml::Chart {
        kind: rwml::ChartKind::Column,
        title: Some("Nested Revenue".to_string()),
        categories: vec!["Alpha".to_string(), "Beta".to_string(), "0".to_string()],
        series: vec![rwml::ChartSeries {
            name: "NestedSeries".to_string(),
            values: vec![10.0, 20.0, 30.0],
            bubble_sizes: Vec::new(),
        }],
        ..rwml::Chart::default()
    }));
    let inner_docx = rwml::write_docx(&inner_model);

    // Build parent .docx that ALSO has its own chart (index 0 in parent store) and
    // references inner.docx via <w:altChunk>.
    let mut parent_model = DocBuilder::new().paragraph("Parent text").build();
    parent_model.blocks.push(rwml::Block::Chart(rwml::Chart {
        kind: rwml::ChartKind::Bar,
        title: Some("Parent Chart".to_string()),
        categories: vec!["P1".to_string(), "P2".to_string()],
        series: vec![rwml::ChartSeries {
            name: "ParentSeries".to_string(),
            values: vec![1.0, 2.0],
            bubble_sizes: Vec::new(),
        }],
        ..rwml::Chart::default()
    }));
    let base_parent = rwml::write_docx(&parent_model);
    let mut parts = unzip_parts(&base_parent);

    // Inject inner.docx + relationship + <w:altChunk> into parent package.
    parts.insert("word/inner.docx".to_string(), inner_docx);
    let ct_xml = String::from_utf8(parts.get("[Content_Types].xml").unwrap().clone()).unwrap();
    let ct_xml = ct_xml.replace(
        "</Types>",
        r#"<Default Extension="docx" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document"/></Types>"#,
    );
    parts.insert("[Content_Types].xml".to_string(), ct_xml.into_bytes());

    let doc_rels =
        String::from_utf8(parts.get("word/_rels/document.xml.rels").unwrap().clone()).unwrap();
    let doc_rels = doc_rels.replace(
        "</Relationships>",
        r#"<Relationship Id="rIdNested" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="inner.docx"/></Relationships>"#,
    );
    parts.insert(
        "word/_rels/document.xml.rels".to_string(),
        doc_rels.into_bytes(),
    );

    let doc_xml = String::from_utf8(parts.get("word/document.xml").unwrap().clone()).unwrap();
    let doc_xml = doc_xml.replace("</w:body>", r#"<w:altChunk r:id="rIdNested"/></w:body>"#);
    parts.insert("word/document.xml".to_string(), doc_xml.into_bytes());

    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    let outer_docx = zip_parts(&refs);

    let doc = Document::open(&outer_docx).expect("outer docx with nested image+chart opens");
    assert!(
        doc.content_warnings().is_empty(),
        "unexpected warnings (must not emit false OmittedPictures/OmittedCharts): {:?}",
        doc.content_warnings()
    );

    let images = doc.images();
    assert_eq!(images.len(), 1, "nested image must be present");
    assert_eq!(
        images[0].bytes.as_deref(),
        Some(TINY_PNG),
        "nested PNG bytes must be preserved 100%"
    );

    let model = doc.model();
    let charts: Vec<&rwml::Chart> = model
        .blocks
        .iter()
        .filter_map(|b| match b {
            rwml::Block::Chart(c) => Some(c),
            _ => None,
        })
        .collect();
    assert_eq!(charts.len(), 2, "both parent and nested charts must exist");
    assert_eq!(charts[0].title.as_deref(), Some("Parent Chart"));
    assert_eq!(charts[0].categories, vec!["P1", "P2"]);
    assert_eq!(charts[1].title.as_deref(), Some("Nested Revenue"));
    assert_eq!(
        charts[1].categories,
        vec!["Alpha", "Beta", "0"],
        "nested chart categories must not be popped or overwritten by parent chart 0"
    );
    assert_eq!(charts[1].series.len(), 1);
    assert_eq!(charts[1].series[0].values, vec![10.0, 20.0, 30.0]);
}

#[test]
fn b5_html_altchunk_rawtext_script_style_title_prevents_leaks_and_body_loss() {
    let cases = [
        (
            r#"<script>var css = "</style>"; alert("SECRET_JS_LEAK");</script><p>AfterScript</p>"#,
            "AfterScript",
            "SECRET_JS_LEAK",
        ),
        (
            r#"<style>/* </title> */ .SECRET_CSS_LEAK { color: red; }</style><p>AfterStyle</p>"#,
            "AfterStyle",
            "SECRET_CSS_LEAK",
        ),
        (
            r#"<script>if (a < b) { alert("SECRET_LT"); }</script><p>VisibleAfterLt</p>"#,
            "VisibleAfterLt",
            "SECRET_LT",
        ),
        (
            r#"<script>var s = "<style>";</script><p>VisibleAfterNestedSkip</p>"#,
            "VisibleAfterNestedSkip",
            "var s",
        ),
        (
            r#"<html><head><title>SECRET_TITLE <script>ignored</title></head><body><noscript><p>SECRET_NOSCRIPT</p></noscript><template><p>SECRET_TEMPLATE</p></template><p>VisibleBody</p></body></html>"#,
            "VisibleBody",
            "SECRET_",
        ),
    ];

    for (html, expected, forbidden) in cases {
        let pkg = wrap_html_altchunk(html);
        let doc = Document::open(&pkg).expect("html altChunk opens");
        let text = doc.text();
        assert!(
            text.contains(expected),
            "expected {expected:?} in extracted text {text:?} for HTML {html:?}"
        );
        assert!(
            !text.contains(forbidden),
            "forbidden {forbidden:?} leaked into extracted text {text:?} for HTML {html:?}"
        );
    }
}

#[test]
fn b6_chart_extract_text_enforces_budget_on_unclosed_tags() {
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/></Relationships>"#;
    let doc_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><w:body><w:p><w:r><w:drawing><wp:inline><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="rId4"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#;

    // 1. Unclosed <a:p><a:r><a:t> with 2 MiB text.
    let unclosed_ap = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>{}"#,
        "A".repeat(2 << 20)
    );
    let pkg_ap = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/document.xml", doc_xml),
        ("word/charts/chart1.xml", unclosed_ap.as_bytes()),
    ]);
    let err_ap = OpenOptions::new()
        .with_max_text_bytes(1_024)
        .open(&pkg_ap)
        .expect_err("unclosed <a:p> 2 MiB chart text must be rejected");
    assert!(err_ap.is_limit_exceeded(), "unexpected error: {err_ap}");

    // 2. Unclosed <c:cat><c:strCache><c:pt><c:v> with 2 MiB text.
    let unclosed_cat = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart><c:plotArea><c:barChart><c:ser><c:cat><c:strRef><c:strCache><c:pt idx="0"><c:v>{}"#,
        "B".repeat(2 << 20)
    );
    let pkg_cat = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/document.xml", doc_xml),
        ("word/charts/chart1.xml", unclosed_cat.as_bytes()),
    ]);
    let err_cat = OpenOptions::new()
        .with_max_text_bytes(1_024)
        .open(&pkg_cat)
        .expect_err("unclosed <c:cat> 2 MiB chart text must be rejected");
    assert!(err_cat.is_limit_exceeded(), "unexpected error: {err_cat}");
}

#[test]
fn nb1_nb2_nb3_alternate_footnotes_case_insensitive_external_and_cap_warnings() {
    // NB1: Alternate main path with relationship-resolved footnotes.
    let ct = br#"<?xml version="1.0" encoding="utf-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="htm" ContentType="text/html"/></Types>"#;
    let root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="custom/body.xml"/></Relationships>"#;
    let body_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdFn" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="my_footnotes.xml"/><Relationship Id="rIdExt" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="secret.htm" TargetMode="external"/></Relationships>"#;
    let body_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:p><w:r><w:t>Body</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p><w:altChunk r:id="rIdExt"/></w:body></w:document>"#;
    let footnotes_xml = br#"<?xml version="1.0" encoding="utf-8"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="1"><w:p><w:r><w:t>Custom Footnote Text</w:t></w:r></w:p></w:footnote></w:footnotes>"#;
    let pkg = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("custom/_rels/body.xml.rels", body_rels),
        ("custom/body.xml", body_xml),
        ("custom/my_footnotes.xml", footnotes_xml),
        ("custom/secret.htm", b"<p>SHOULD_NOT_LOAD_EXTERNAL</p>"),
    ]);

    let doc = Document::open(&pkg).expect("custom body + footnotes + external altChunk opens");
    assert!(
        doc.text().contains("Custom Footnote Text"),
        "relationship-resolved footnote missing: {}",
        doc.text()
    );
    // NB3: lowercase TargetMode="external" must NOT load local custom/secret.htm.
    assert!(
        !doc.text().contains("SHOULD_NOT_LOAD_EXTERNAL"),
        "lowercase TargetMode=external leaked local part: {}",
        doc.text()
    );
    assert!(
        doc.content_warnings().iter().any(|w| matches!(
            w,
            ContentWarning::UnreadablePart { reason, .. } if reason.contains("external")
        )),
        "expected external altChunk warning: {:?}",
        doc.content_warnings()
    );

    // NB2: >256 unique altChunk rIds and >256 unique chart rIds emit warnings.
    let mut cap_rels = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    let mut cap_doc = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><w:body>"#,
    );
    for i in 0..260 {
        cap_rels.push_str(&format!(
            r#"<Relationship Id="a{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="tiny.htm"/>"#
        ));
        cap_rels.push_str(&format!(
            r#"<Relationship Id="c{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/>"#
        ));
        cap_doc.push_str(&format!(
            r#"<w:altChunk r:id="a{i}"/><w:p><w:r><w:drawing><wp:inline><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/chart"><c:chart r:id="c{i}"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
        ));
    }
    cap_rels.push_str("</Relationships>");
    cap_doc.push_str("</w:body></w:document>");
    let tiny_chart = br#"<?xml version="1.0" encoding="utf-8"?><c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"/>"#;
    let std_root_rels = br#"<?xml version="1.0" encoding="utf-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let cap_pkg = zip_parts(&[
        ("[Content_Types].xml", ct),
        ("_rels/.rels", std_root_rels),
        ("word/_rels/document.xml.rels", cap_rels.as_bytes()),
        ("word/document.xml", cap_doc.as_bytes()),
        ("word/tiny.htm", b"<p>ok</p>"),
        ("word/charts/chart1.xml", tiny_chart),
    ]);
    let cap_doc_opened = Document::open(&cap_pkg).expect("story exceeding 256 caps opens");
    let warnings = cap_doc_opened.content_warnings();
    assert!(
        warnings.iter().any(|w| matches!(
            w,
            ContentWarning::UnreadablePart { reason, .. } if reason.contains("altChunk")
        )),
        "expected altChunk cap warning: {warnings:?}"
    );
    assert!(
        warnings.iter().any(|w| matches!(
            w,
            ContentWarning::UnreadablePart { reason, .. } if reason.contains("chart")
        )),
        "expected chart cap warning: {warnings:?}"
    );
}
