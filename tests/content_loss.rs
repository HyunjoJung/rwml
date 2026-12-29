#![cfg(feature = "docx")]
//! Content that is present in the document must reach the output, or be reported.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;

use rwml::{ContentWarning, Document, HeaderFooterKind};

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

/// `(header|footer, type, part)` references of one section.
type SectionRefs<'a> = &'a [(&'a str, &'a str, &'a str)];

/// A document with one section per entry.
/// Parts named `header*`/`footer*` hold their name and a `PAGE` field, except
/// that `headerX` and `headerY` hold the same words.
fn sectioned_package(sections: &[SectionRefs<'_>]) -> Vec<u8> {
    let mut parts = std::collections::BTreeMap::new();
    let mut body = String::new();
    for (index, refs) in sections.iter().enumerate() {
        let refs: String = refs
            .iter()
            .map(|(kind, variant, part)| {
                parts.insert(part.to_string(), kind.to_string());
                format!(r#"<w:{kind}Reference w:type="{variant}" r:id="{part}"/>"#)
            })
            .collect();
        let sect_pr = format!("<w:sectPr>{refs}<w:titlePg/></w:sectPr>");
        body.push_str(&paragraph(&format!("Body {index}")));
        if index + 1 == sections.len() {
            body.push_str(&sect_pr);
        } else {
            body.push_str(&format!("<w:p><w:pPr>{sect_pr}</w:pPr></w:p>"));
        }
    }
    let rels: String = parts
        .iter()
        .map(|(part, kind)| {
            format!(
                r#"<Relationship Id="{part}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{part}.xml"/>"#
            )
        })
        .collect();
    let mut files = vec![
        ("word/document.xml".to_string(), document(&body)),
        (
            "word/_rels/document.xml.rels".to_string(),
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#
            ),
        ),
    ];
    for (part, kind) in &parts {
        let root = if kind == "header" { "hdr" } else { "ftr" };
        let words = part.trim_end_matches(['X', 'Y']);
        files.push((
            format!("word/{part}.xml"),
            format!(
                r#"<w:{root} {W}><w:p><w:r><w:t xml:space="preserve">{words} </w:t></w:r><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p></w:{root}>"#
            ),
        ));
    }
    let files: Vec<(&str, String)> = files
        .iter()
        .map(|(name, xml)| (name.as_str(), xml.clone()))
        .collect();
    package(&files)
}

fn running_part_count(bytes: &[u8]) -> usize {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .filter(|&index| {
            let file = zip.by_index(index).unwrap();
            let name = file.name().unwrap();
            name.starts_with("word/header") || name.starts_with("word/footer")
        })
        .count()
}

#[test]
fn saved_docx_reads_back_the_same_header_and_footer_text() {
    let h = |variant, part| ("header", variant, part);
    let f = |variant, part| ("footer", variant, part);
    // Section references and the number of distinct parts they name.
    let cases: &[(&[SectionRefs<'_>], usize)] = &[
        // Inherited by the next sections.
        (&[&[h("default", "headerA")], &[], &[]], 1),
        (&[&[f("default", "footerA")], &[]], 1),
        // Referenced again, also after another part and as another variant.
        (
            &[
                &[h("default", "headerA")],
                &[h("default", "headerB")],
                &[h("default", "headerA")],
            ],
            2,
        ),
        (&[&[h("default", "headerA"), h("first", "headerA")]], 1),
        // Separate parts stay separate even when their text is equal.
        (&[&[h("default", "headerX")], &[h("default", "headerY")]], 2),
        // Every variant, with the default surfaces inherited.
        (
            &[
                &[
                    h("default", "headerA"),
                    h("first", "headerB"),
                    h("even", "headerC"),
                    f("default", "footerA"),
                    f("first", "footerB"),
                    f("even", "footerC"),
                ],
                &[],
            ],
            6,
        ),
    ];
    for (sections, parts) in cases {
        let doc = Document::open(&sectioned_package(sections)).unwrap();
        let saved = doc.to_docx();
        let reopened = Document::open(&saved).unwrap();
        assert_eq!(reopened.text(), doc.text(), "{sections:?}");
        assert_eq!(reopened.header_text(), doc.header_text(), "{sections:?}");
        assert_eq!(running_part_count(&saved), *parts, "{sections:?}");
        // The writer spells out the default margins; everything else is unchanged.
        let (mut setup, saved_setup) = (doc.model().setup, reopened.model().setup);
        setup.page = saved_setup.page;
        assert_eq!(saved_setup, setup, "{sections:?}");
        let page_fields = |doc: &Document| {
            doc.fields()
                .iter()
                .filter(|field| field.instruction.trim() == "PAGE")
                .count()
        };
        assert!(page_fields(&reopened) >= *parts, "{sections:?}");
        assert_eq!(
            Document::open(&doc.save().unwrap()).unwrap().text(),
            doc.text()
        );
    }
}

#[test]
fn edited_docx_saves_an_inherited_header_once() {
    let bytes = sectioned_package(&[&[("header", "default", "headerA")], &[]]);
    let mut doc = Document::open(&bytes).unwrap();
    assert_eq!(
        doc.replace_header_footer_text("headerA ", "Edited ")
            .unwrap(),
        1
    );
    let expected = "Body 0\nBody 1\nEdited 1";
    assert_eq!(
        Document::open(&doc.save().unwrap()).unwrap().text(),
        expected
    );
    doc.refresh_read_view().unwrap();
    assert_eq!(Document::open(&doc.to_docx()).unwrap().text(), expected);
}

#[test]
fn public_documents_read_back_the_same_text_after_saving() {
    fn collect(dir: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                collect(&path, files);
            } else if path.extension().is_some_and(|e| e == "doc" || e == "docx") {
                files.push(path);
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus/public");
    let mut files = Vec::new();
    collect(&root, &mut files);
    assert!(files.len() >= 24, "{files:?}");
    for path in files {
        let doc = Document::open(&std::fs::read(&path).unwrap()).unwrap();
        let reopened = Document::open(&doc.to_docx()).unwrap();
        assert_eq!(reopened.text(), doc.text(), "{}", path.display());
    }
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
            "not a Word document: the input is empty or is neither a .doc (OLE2/CFB), \
             .docx (ZIP), nor .rtf file"
        );
    }
}

fn warnings(doc: &Document) -> Vec<String> {
    doc.content_warnings()
        .iter()
        .map(ToString::to_string)
        .collect()
}

fn truncated(part: &str, offset: usize) -> String {
    format!("{part} cannot be read past byte {offset}; anything after that point is missing")
}

fn malformed(part: &str, offset: usize) -> String {
    format!(
        "{part} has a markup error at byte {offset}; \
         content after that point may be missing or out of place"
    )
}

#[test]
fn a_cut_body_is_read_as_far_as_possible_and_reported() {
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
        assert_eq!(warnings(&doc), [truncated("word/document.xml", offset)]);
        assert!(doc
            .report()
            .to_json_with_content_warnings(&doc.content_warnings())
            .ends_with(&format!(
                r#"{{"kind":"TruncatedPart","part":"word/document.xml","byte_offset":{offset}}}]}}"#
            )));
    }
    assert_eq!(
        warnings(&open(b"").unwrap()),
        [truncated("word/document.xml", 0)]
    );
}

#[test]
fn a_mismatched_tag_does_not_claim_that_the_rest_is_missing() {
    let complete = document(&["A", "B", "C", "D"].map(paragraph).concat());
    let open = |xml: &str| Document::open(&package(&[("word/document.xml", xml.into())])).unwrap();
    let error = complete.find("B</w:t>").unwrap() + "B</w:t>".len();
    let mismatched = format!(
        "{}</w:x>{}",
        &complete[..error],
        &complete[error + "</w:r>".len()..]
    );
    let doc = open(&mismatched);
    assert_eq!(doc.text(), "A\nB\nC\nD");
    assert_eq!(warnings(&doc), [malformed("word/document.xml", error)]);
    assert!(doc
        .report()
        .to_json_with_content_warnings(&doc.content_warnings())
        .ends_with(&format!(
            r#"{{"kind":"MalformedPart","part":"word/document.xml","byte_offset":{error}}}]}}"#
        )));

    // An end tag left out makes every later end tag mismatch; it is one error.
    let unclosed = format!(
        "{}{}",
        &complete[..error],
        &complete[error + "</w:r>".len()..]
    );
    assert_eq!(
        warnings(&open(&unclosed)),
        [malformed("word/document.xml", error)]
    );

    // Cut later on as well: both facts are reported, each with its own place.
    let cut = mismatched.find("D</w:t>").unwrap();
    let doc = open(&mismatched[..cut]);
    assert_eq!(doc.text(), "A\nB\nC");
    assert_eq!(
        warnings(&doc),
        [
            malformed("word/document.xml", error),
            truncated("word/document.xml", cut)
        ]
    );
}

const SIDE_PARTS: [(&str, &str, &str); 5] = [
    ("word/header1.xml", "hdr", ""),
    ("word/footer1.xml", "ftr", ""),
    ("word/footnotes.xml", "footnotes", "footnote"),
    ("word/endnotes.xml", "endnotes", "endnote"),
    ("word/comments.xml", "comments", "comment"),
];

/// Two paragraphs, or two notes, in a header, footer, note or comment part.
fn side_part(root: &str, entry: &str) -> String {
    let content: String = ["첫째", "둘째"]
        .iter()
        .enumerate()
        .map(|(id, text)| match entry {
            "" => paragraph(text),
            _ => format!(r#"<w:{entry} w:id="{id}">{}</w:{entry}>"#, paragraph(text)),
        })
        .collect();
    format!("<w:{root} {W}>{content}</w:{root}>")
}

fn with_side_parts(sections: usize, damage: impl Fn(&str, Vec<u8>) -> Option<Vec<u8>>) -> Document {
    const REFERENCES: &str = r#"<w:sectPr><w:headerReference w:type="default" r:id="h"/><w:footerReference w:type="default" r:id="f"/></w:sectPr>"#;
    let section = format!("<w:p><w:pPr>{REFERENCES}</w:pPr></w:p>");
    let body = format!(
        "{}{}{REFERENCES}",
        paragraph("Body"),
        section.repeat(sections - 1)
    );
    let relationship = |id: &str, kind: &str| {
        format!(
            r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{kind}1.xml"/>"#
        )
    };
    let mut parts = vec![
        ("word/document.xml", document(&body).into_bytes()),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}{}</Relationships>"#,
                relationship("h", "header"),
                relationship("f", "footer")
            )
            .into_bytes(),
        ),
    ];
    for (name, root, entry) in SIDE_PARTS {
        if let Some(bytes) = damage(name, side_part(root, entry).into_bytes()) {
            parts.push((name, bytes));
        }
    }
    let parts: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(name, bytes)| (*name, bytes.as_slice()))
        .collect();
    Document::open(&package_bytes(&parts)).unwrap()
}

fn side_text(doc: &Document, name: &str) -> String {
    let running = |kind| {
        let parts = doc.header_footers();
        parts
            .into_iter()
            .find(|part| part.kind == kind)
            .unwrap()
            .text
    };
    match name {
        "word/header1.xml" => running(HeaderFooterKind::Header),
        "word/footer1.xml" => running(HeaderFooterKind::Footer),
        "word/footnotes.xml" => doc.footnote_text(),
        "word/endnotes.xml" => doc.endnote_text(),
        _ => doc
            .comments()
            .iter()
            .map(|comment| comment.text.trim())
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

#[test]
fn damaged_header_footer_note_and_comment_parts_are_reported() {
    assert_eq!(warnings(&with_side_parts(3, |_, xml| Some(xml))), [""; 0]);

    for (damaged, root, entry) in SIDE_PARTS {
        let xml = side_part(root, entry);
        let replaced = |bytes: &[u8]| {
            with_side_parts(3, |name, xml| {
                Some(if name == damaged { bytes.to_vec() } else { xml })
            })
        };

        let second = xml.find("둘째").unwrap();
        for cut in [second, second + 1] {
            let doc = replaced(&xml.as_bytes()[..cut]);
            assert_eq!(side_text(&doc, damaged), "첫째", "{damaged} cut at {cut}");
            assert!(doc.text().contains("Body"));
            assert_eq!(warnings(&doc), [truncated(damaged, second)]);
        }

        let error = xml.find("</w:r>").unwrap();
        let doc = replaced(xml.replacen("</w:r>", "</w:x>", 1).as_bytes());
        assert_eq!(side_text(&doc, damaged), "첫째\n둘째", "{damaged}");
        assert_eq!(warnings(&doc), [malformed(damaged, error)]);

        assert_eq!(
            warnings(&replaced(b"\xFF\xFE<\0")),
            [format!(
                "{damaged} could not be read and its content is missing: invalid UTF-8 at byte 0"
            )]
        );
    }
}

#[test]
fn an_absent_part_is_reported_only_when_the_document_refers_to_it() {
    let doc = with_side_parts(2, |_, _| None);
    let absent = |part: &str| {
        format!(
            "{part} could not be read and its content is missing: \
             the part is missing from the file"
        )
    };
    assert_eq!(
        warnings(&doc),
        [absent("word/header1.xml"), absent("word/footer1.xml")]
    );
    assert!(doc
        .report()
        .to_json_with_content_warnings(&doc.content_warnings())
        .ends_with(r#"{"kind":"UnreadablePart","part":"word/footer1.xml","reason":"the part is missing from the file"}]}"#));

    // A damaged header that no section uses changes no output.
    let doc = Document::open(&package(&[
        ("word/document.xml", document(&paragraph("Body"))),
        ("word/header1.xml", format!("<w:hdr {W}><w:p>")),
    ]))
    .unwrap();
    assert_eq!(warnings(&doc), [""; 0]);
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
    assert!(message.contains("cannot read word/document.xml: too large: 67108865 bytes"));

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

fn bullet_document(levels: &[(&str, &str)], body_after: &str) -> Vec<u8> {
    let definitions: String = levels
        .iter()
        .enumerate()
        .map(|(index, (font, text))| {
            let fonts = if font.is_empty() {
                String::new()
            } else {
                format!(r#"<w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}" w:hint="default"/></w:rPr>"#)
            };
            format!(r#"<w:lvl w:ilvl="{index}"><w:start w:val="1"/><w:numFmt w:val="bullet"/><w:lvlText w:val="{text}"/>{fonts}</w:lvl>"#)
        })
        .collect();
    let items: String = (0..levels.len())
        .map(|index| {
            format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="{index}"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Item</w:t></w:r></w:p>"#)
        })
        .collect();
    package(&[
        (
            "word/document.xml",
            document(&format!("{items}{body_after}")),
        ),
        (
            "word/numbering.xml",
            format!(
                r#"<w:numbering {W}><w:abstractNum w:abstractNumId="0">{definitions}</w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
            ),
        ),
    ])
}

fn list_labels(doc: &Document) -> Vec<String> {
    doc.model()
        .blocks
        .iter()
        .filter_map(|block| match block {
            rwml::Block::Paragraph(paragraph) => paragraph.props.list.as_ref(),
            _ => None,
        })
        .map(|list| list.label.clone())
        .collect()
}

#[test]
fn symbol_font_bullets_become_unicode() {
    let bytes = bullet_document(
        &[
            ("Symbol", "\u{F0B7}"),
            ("Courier New", "o"),
            ("Wingdings", "\u{F0A7}"),
            ("Wingdings", "v"),
            ("", "\u{F0B7}"),
        ],
        "",
    );
    let doc = Document::open(&bytes).unwrap();
    assert_eq!(list_labels(&doc), ["•", "o", "▪", "❖", "•"]);
    assert_eq!(doc.content_warnings(), []);
}

#[test]
fn unmapped_symbol_characters_are_counted_once_each() {
    let run = |font: &str, text: &str| {
        format!(
            r#"<w:p><w:r><w:rPr><w:rFonts w:ascii="{font}" w:hAnsi="{font}"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let body = [
        run("Wingdings", "\u{F0FC}"),   // mapped
        run("Wingdings 2", "\u{F050}"), // no table
        r#"<w:p><w:r><w:sym w:font="Webdings" w:char="F061"/></w:r></w:p>"#.to_string(),
        r#"<w:p><w:r><w:sym w:font="Wingdings" w:char="F0FE"/></w:r></w:p>"#.to_string(),
    ]
    .concat();
    let doc = Document::open(&bullet_document(&[("Wingdings 3", "}")], &body)).unwrap();
    assert_eq!(list_labels(&doc), ["\u{F07D}"]);
    assert!(doc.text().contains('☑'));
    let warnings = doc.content_warnings();
    assert!(
        matches!(
            warnings[..],
            [ContentWarning::UnmappedSymbolCharacters { count: 3 }]
        ),
        "{warnings:?}"
    );
    assert!(doc
        .report()
        .to_json_with_content_warnings(&warnings)
        .ends_with(r#"{"kind":"UnmappedSymbolCharacters","count":3}]}"#));
}

#[test]
fn unmapped_symbols_in_headers_footers_and_notes_are_counted_once_per_surface() {
    // Each place holds a different power of two, so the total names any place that is
    // left out or counted twice.
    let lost = |count: usize| paragraph(&"\u{F0B7}".repeat(count));
    let part = |root: &str, count| format!("<w:{root} {W}>{}</w:{root}>", lost(count));
    let relationships: String = ["header1", "header2", "header3", "header4", "footer1", "footnotes"]
        .iter()
        .map(|name| {
            let kind = name.trim_end_matches(|ch: char| ch.is_ascii_digit());
            format!(
                r#"<Relationship Id="{name}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{name}.xml"/>"#
            )
        })
        .collect();
    let body = format!(
        r#"{}<w:p><w:r><w:footnoteReference w:id="2"/></w:r></w:p><w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="header1"/><w:headerReference w:type="first" r:id="header3"/><w:headerReference w:type="even" r:id="header4"/><w:titlePg/></w:sectPr></w:pPr></w:p>{}<w:sectPr><w:headerReference w:type="default" r:id="header2"/><w:footerReference w:type="default" r:id="footer1"/></w:sectPr>"#,
        lost(1),
        paragraph("Second section"),
    );
    let doc = Document::open(&package(&[
        ("word/document.xml", document(&body)),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{relationships}</Relationships>"#
            ),
        ),
        // Both sections show an equal default header.
        ("word/header1.xml", part("hdr", 2)),
        ("word/header2.xml", part("hdr", 2)),
        // Only the first section has these two, and they are equal.
        ("word/header3.xml", part("hdr", 8)),
        ("word/header4.xml", part("hdr", 8)),
        // Only the last section has a footer.
        ("word/footer1.xml", part("ftr", 4)),
        (
            "word/footnotes.xml",
            format!(
                r#"<w:footnotes {W}><w:footnote w:id="2">{}</w:footnote></w:footnotes>"#,
                lost(16)
            ),
        ),
    ]))
    .unwrap();
    let warnings = doc.content_warnings();
    assert!(
        matches!(
            warnings[..],
            [ContentWarning::UnmappedSymbolCharacters { count: 31 }]
        ),
        "{warnings:?}"
    );
}
