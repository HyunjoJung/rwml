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
