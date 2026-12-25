#![cfg(feature = "docx")]
//! Content that is present in the document must reach the output, or be reported.

use std::io::Write;

use rwml::{ContentWarning, Document};

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const R: &str = r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

fn package(parts: &[(&str, String)]) -> Vec<u8> {
    let parts: Vec<_> = parts
        .iter()
        .map(|(name, body)| (*name, body.as_bytes()))
        .collect();
    package_bytes(&parts)
}

fn package_bytes(parts: &[(&str, &[u8])]) -> Vec<u8> {
    package_with(parts, zip::CompressionMethod::Deflated)
}

fn package_with(parts: &[(&str, &[u8])], method: zip::CompressionMethod) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(method);
    let fixed: [(&str, &[u8]); 2] = [
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
    ];
    for (name, body) in fixed.iter().chain(parts) {
        zip.start_file(*name, options).unwrap();
        zip.write_all(body).unwrap();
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

#[test]
fn a_cut_or_malformed_body_is_read_as_far_as_possible_and_reported() {
    let complete = document(&["첫째", "둘째", "셋째"].map(paragraph).concat());
    let open = |xml: &[u8]| Document::open(&package_bytes(&[("word/document.xml", xml)]));

    let between = complete.find("셋째").unwrap();
    let inside_character = between + 1;
    let inside_tag = complete.rfind("<w:p>").unwrap() + 2;
    for (cut, text, offset) in [
        (between, "첫째\n둘째", between),
        (inside_character, "첫째\n둘째", between),
        (inside_tag, "첫째\n둘째", inside_tag - 2),
    ] {
        let doc = open(&complete.as_bytes()[..cut]).unwrap();
        assert_eq!(doc.text(), text, "cut at {cut}");
        let warnings = doc.content_warnings();
        let [ContentWarning::IncompleteBody { byte_offset }] = warnings[..] else {
            panic!("cut at {cut}: {warnings:?}");
        };
        assert_eq!(byte_offset, offset, "cut at {cut}");
        assert!(doc
            .report()
            .to_json_with_content_warnings(&warnings)
            .ends_with(&format!(
                r#"{{"kind":"IncompleteBody","byte_offset":{offset}}}]}}"#
            )));
    }

    let mismatched = complete.replacen("</w:r>", "</w:x>", 1);
    assert_eq!(
        open(mismatched.as_bytes())
            .unwrap()
            .content_warnings()
            .len(),
        1
    );
    assert_eq!(open(b"").unwrap().content_warnings().len(), 1);
}

#[test]
fn a_fully_read_body_has_no_content_warning() {
    let complete = document(&paragraph("Whole"));
    let after_body = complete.replace("</w:document>", "<w:broken");
    let self_closed = format!("<w:document {W}/>");
    for xml in [complete.as_str(), &after_body, &self_closed] {
        let doc = Document::open(&package(&[("word/document.xml", xml.to_string())])).unwrap();
        assert_eq!(doc.content_warnings(), []);
    }
}

#[test]
fn main_part_errors_name_the_actual_cause() {
    let error = |bytes: &[u8]| Document::open(bytes).unwrap_err().to_string();
    assert!(error(&package(&[])).ends_with("missing word/document.xml"));

    let utf16: Vec<u8> = "\u{FEFF}<w:document/>"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let message = error(&package_bytes(&[("word/document.xml", &utf16)]));
    assert!(message.ends_with("cannot read word/document.xml: invalid UTF-8 at byte 0"));

    let large = vec![b' '; (64 << 20) + 1];
    let message = error(&package_bytes(&[("word/document.xml", &large)]));
    assert!(message.contains("word/document.xml is too large: 67108865 bytes"));

    // A stored entry whose bytes no longer match its checksum.
    let mut damaged = package_with(
        &[(
            "word/document.xml",
            document(&paragraph("Original")).as_bytes(),
        )],
        zip::CompressionMethod::Stored,
    );
    let at = damaged
        .windows(8)
        .position(|window| window == b"Original")
        .unwrap();
    damaged[at] = b'o';
    let message = error(&damaged);
    assert!(
        message.contains("cannot read word/document.xml: ") && !message.contains("missing"),
        "{message}"
    );
}
