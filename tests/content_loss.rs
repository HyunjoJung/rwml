#![cfg(feature = "docx")]
//! Content that is present in the document must reach the output, or be reported.

use std::io::Write;

use rwml::Document;

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const R: &str = r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

fn package(parts: &[(&str, String)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default();
    let fixed = [
        (
            "[Content_Types].xml",
            r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_string(),
        ),
        (
            "_rels/.rels",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string(),
        ),
    ];
    for (name, body) in fixed.iter().chain(parts) {
        zip.start_file(*name, options).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn document(body: &str) -> String {
    format!("<w:document {W} {R}><w:body>{body}</w:body></w:document>")
}

fn paragraph(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

#[test]
fn text_keeps_repeated_paragraphs_and_single_column_rows() {
    let rows: String = ["Yes", "Yes", "No", "No"]
        .map(|text| format!("<w:tr><w:tc>{}</w:tc></w:tr>", paragraph(text)))
        .concat();
    let body = format!(
        "{}{}<w:tbl>{rows}</w:tbl>",
        paragraph("Same"),
        paragraph("Same")
    );
    let bytes = package(&[("word/document.xml", document(&body))]);
    let expected = "Same\nSame\nYes\nYes\nNo\nNo";
    assert_eq!(rwml::extract_text(&bytes).unwrap(), expected);
    let doc = Document::open(&bytes).unwrap();
    assert_eq!(doc.text(), expected);
    assert_eq!(doc.main_text(), expected);
}

#[test]
fn inherited_header_part_is_read_once_but_equal_parts_are_kept() {
    let header = |text: &str| format!("<w:hdr {W}>{}</w:hdr>", paragraph(text));
    let section = |reference: &str| {
        format!(
            "<w:p><w:pPr><w:sectPr>{reference}</w:sectPr></w:pPr><w:r><w:t>Body</w:t></w:r></w:p>"
        )
    };
    let reference = |id: &str| format!(r#"<w:headerReference w:type="default" r:id="{id}"/>"#);
    // Sections 1-3 show header1 (explicit, inherited, re-referenced); section 4
    // stores its own header with the same words.
    let body = format!(
        "{}{}{}<w:sectPr>{}</w:sectPr>",
        section(&reference("h1")),
        section(""),
        section(&reference("h1")),
        reference("h2"),
    );
    let relationship = |id: &str, target: &str| {
        format!(
            r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="{target}"/>"#
        )
    };
    let bytes = package(&[
        ("word/document.xml", document(&body)),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}{}</Relationships>"#,
                relationship("h1", "header1.xml"),
                relationship("h2", "header2.xml")
            ),
        ),
        ("word/header1.xml", header("Confidential")),
        ("word/header2.xml", header("Confidential")),
    ]);
    let doc = Document::open(&bytes).unwrap();
    assert_eq!(doc.header_text(), "Confidential\nConfidential");
    assert_eq!(doc.text(), "Body\nBody\nBody\nConfidential\nConfidential");
}

#[test]
fn legacy_doc_main_text_separates_paragraphs_and_cells() {
    let doc = Document::open(include_bytes!(
        "../corpus/public/benchmark/sample/nested_tables.doc"
    ))
    .unwrap();
    let main = doc.main_text();
    assert!(
        !main.contains("Outer cell textInner cell text"),
        "cells are glued together: {main:?}"
    );
    let words = |text: &str| {
        text.split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(words(&main), words(&doc.text()));
}

#[test]
fn unrecognized_input_error_names_both_word_formats() {
    for bytes in [&b""[..], b"just some plain text"] {
        let message = Document::open(bytes).unwrap_err().to_string();
        assert_eq!(
            message,
            "not a Word document: the input is empty or is neither a .doc (OLE2/CFB) \
             nor a .docx (ZIP) file"
        );
    }
}
