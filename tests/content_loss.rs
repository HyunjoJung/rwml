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
    let has_even = sections
        .iter()
        .any(|refs| refs.iter().any(|(_, variant, _)| *variant == "even"));
    let mut files = vec![
        ("word/document.xml".to_string(), document(&body)),
        (
            "word/_rels/document.xml.rels".to_string(),
            format!(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}</Relationships>"#
            ),
        ),
    ];
    if has_even {
        files.push((
            "word/settings.xml".to_string(),
            format!(r#"<w:settings {W}><w:evenAndOddHeaders/></w:settings>"#),
        ));
    }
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
            "word/settings.xml",
            format!(r#"<w:settings {W}><w:evenAndOddHeaders/></w:settings>"#),
        ),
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

#[test]
fn intentionally_empty_header_and_footer_do_not_resurrect_previous_section() {
    let body = format!(
        concat!(
            r#"{s1}<w:p><w:pPr><w:sectPr>"#,
            r#"<w:headerReference w:type="default" r:id="rIdH1"/>"#,
            r#"<w:footerReference w:type="default" r:id="rIdF1"/>"#,
            r#"</w:sectPr></w:pPr></w:p>"#,
            r#"{s2}<w:p><w:pPr><w:sectPr>"#,
            r#"<w:headerReference w:type="default" r:id="rIdHEmpty"/>"#,
            r#"<w:footerReference w:type="default" r:id="rIdFEmpty"/>"#,
            r#"</w:sectPr></w:pPr></w:p>"#,
            r#"{s3}<w:sectPr/>"#,
        ),
        s1 = paragraph("Section One"),
        s2 = paragraph("Section Two"),
        s3 = paragraph("Section Three"),
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdH1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rIdF1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/><Relationship Id="rIdHEmpty" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header2.xml"/><Relationship Id="rIdFEmpty" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer2.xml"/></Relationships>"#;
    let source = package(&[
        ("word/document.xml", document(&body)),
        ("word/_rels/document.xml.rels", rels.to_string()),
        (
            "word/header1.xml",
            format!(r#"<w:hdr {W}><w:p><w:r><w:t>Sec1 Header</w:t></w:r></w:p></w:hdr>"#),
        ),
        (
            "word/footer1.xml",
            format!(r#"<w:ftr {W}><w:p><w:r><w:t>Sec1 Footer</w:t></w:r></w:p></w:ftr>"#),
        ),
        ("word/header2.xml", format!(r#"<w:hdr {W}><w:p/></w:hdr>"#)),
        ("word/footer2.xml", format!(r#"<w:ftr {W}><w:p/></w:ftr>"#)),
    ]);

    let doc = Document::open(&source).unwrap();
    assert_eq!(rwml::extract_text(&source).unwrap(), doc.text());
    assert_eq!(doc.header_text(), "Sec1 Header\nSec1 Footer");

    // Check section model before conversion: section 1 has header/footer, sections 2 & 3 are empty.
    let model = doc.model();
    let breaks: Vec<_> = model
        .blocks
        .iter()
        .filter_map(|b| match b {
            rwml::Block::SectionBreak(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(breaks.len(), 2);
    assert!(!breaks[0].header.is_empty());
    assert!(!breaks[0].footer.is_empty());
    assert!(breaks[1].header.is_empty());
    assert!(breaks[1].footer.is_empty());
    assert!(model.setup.header.is_empty());
    assert!(model.setup.footer.is_empty());

    // Round-trip through BOTH Document::to_docx() and rwml::write_docx(&model).
    for (label, saved) in [
        ("to_docx", doc.to_docx()),
        ("write_docx", rwml::write_docx(&model)),
    ] {
        let reopened = Document::open(&saved).unwrap();
        assert_eq!(
            rwml::extract_text(&saved).unwrap(),
            reopened.text(),
            "{label}: fast_text parity"
        );
        assert_eq!(reopened.header_text(), doc.header_text(), "{label}");
        assert_eq!(reopened.text(), doc.text(), "{label}");
        let reopened_model = reopened.model();
        let reopened_breaks: Vec<_> = reopened_model
            .blocks
            .iter()
            .filter_map(|b| match b {
                rwml::Block::SectionBreak(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(reopened_breaks.len(), 2, "{label}");
        assert!(!reopened_breaks[0].header.is_empty(), "{label}");
        assert!(!reopened_breaks[0].footer.is_empty(), "{label}");
        assert!(
            reopened_breaks[1].header.is_empty(),
            "{label}: section 2 header resurrected"
        );
        assert!(
            reopened_breaks[1].footer.is_empty(),
            "{label}: section 2 footer resurrected"
        );
        assert!(
            reopened_model.setup.header.is_empty(),
            "{label}: section 3 header resurrected"
        );
        assert!(
            reopened_model.setup.footer.is_empty(),
            "{label}: section 3 footer resurrected"
        );
    }

    // Conversely, genuinely omitting headerReference in section 2 MUST still inherit section 1.
    let inherited_bytes = sectioned_package(&[&[("header", "default", "headerA")], &[]]);
    let inherited_doc = Document::open(&inherited_bytes).unwrap();
    assert!(!inherited_doc.model().setup.header.is_empty());
    let inherited_reopened = Document::open(&inherited_doc.to_docx()).unwrap();
    assert!(!inherited_reopened.model().setup.header.is_empty());
}

#[test]
fn inherited_header_and_footer_together_do_not_repeat_extracted_text() {
    // 3 sections where Section 1 defines BOTH header and footer, and Sections 2 & 3 inherit both.
    let both_inherited = sectioned_package(&[
        &[
            ("header", "default", "headerA"),
            ("footer", "default", "footerA"),
        ],
        &[],
        &[],
    ]);
    let doc = Document::open(&both_inherited).unwrap();
    let fast = rwml::extract_text(&both_inherited).unwrap();
    assert_eq!(fast, doc.text());
    assert_eq!(
        doc.header_text().matches("headerA").count(),
        1,
        "header repeated: {:?}",
        doc.header_text()
    );
    assert_eq!(
        doc.header_text().matches("footerA").count(),
        1,
        "footer repeated: {:?}",
        doc.header_text()
    );
    assert_eq!(doc.text().matches("headerA").count(), 1, "{:?}", doc.text());
    assert_eq!(doc.text().matches("footerA").count(), 1, "{:?}", doc.text());

    let converted = doc.to_docx();
    let reopened = Document::open(&converted).unwrap();
    assert_eq!(rwml::extract_text(&converted).unwrap(), reopened.text());
    assert_eq!(reopened.text(), doc.text());
    assert_eq!(reopened.header_text(), doc.header_text());

    // Section 1 has H1 + F1, Section 2 changes header to H2 while inheriting F1,
    // Section 3 inherits H2 + F1 -> H1 once, H2 once, F1 once.
    let partial_change = sectioned_package(&[
        &[
            ("header", "default", "headerA"),
            ("footer", "default", "footerA"),
        ],
        &[("header", "default", "headerB")],
        &[],
    ]);
    let doc2 = Document::open(&partial_change).unwrap();
    assert_eq!(rwml::extract_text(&partial_change).unwrap(), doc2.text());
    assert_eq!(doc2.header_text().matches("headerA").count(), 1);
    assert_eq!(doc2.header_text().matches("headerB").count(), 1);
    assert_eq!(doc2.header_text().matches("footerA").count(), 1);
}

#[test]
fn intentionally_empty_first_and_even_headers_and_footers_do_not_resurrect() {
    let body = format!(
        concat!(
            r#"{s1}<w:p><w:pPr><w:sectPr>"#,
            r#"<w:headerReference w:type="first" r:id="rIdHF1"/>"#,
            r#"<w:headerReference w:type="even" r:id="rIdHE1"/>"#,
            r#"<w:footerReference w:type="first" r:id="rIdFF1"/>"#,
            r#"<w:footerReference w:type="even" r:id="rIdFE1"/>"#,
            r#"<w:titlePg/>"#,
            r#"</w:sectPr></w:pPr></w:p>"#,
            r#"{s2}<w:sectPr>"#,
            r#"<w:headerReference w:type="first" r:id="rIdHF2"/>"#,
            r#"<w:headerReference w:type="even" r:id="rIdHE2"/>"#,
            r#"<w:footerReference w:type="first" r:id="rIdFF2"/>"#,
            r#"<w:footerReference w:type="even" r:id="rIdFE2"/>"#,
            r#"<w:titlePg/>"#,
            r#"</w:sectPr>"#,
        ),
        s1 = paragraph("Section One"),
        s2 = paragraph("Section Two"),
    );
    let rels = concat!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        r#"<Relationship Id="rIdHF1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>"#,
        r#"<Relationship Id="rIdHE1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header2.xml"/>"#,
        r#"<Relationship Id="rIdFF1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/>"#,
        r#"<Relationship Id="rIdFE1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer2.xml"/>"#,
        r#"<Relationship Id="rIdHF2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header3.xml"/>"#,
        r#"<Relationship Id="rIdHE2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header4.xml"/>"#,
        r#"<Relationship Id="rIdFF2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer3.xml"/>"#,
        r#"<Relationship Id="rIdFE2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer4.xml"/>"#,
        r#"</Relationships>"#,
    );
    let source = package(&[
        ("word/document.xml", document(&body)),
        ("word/_rels/document.xml.rels", rels.to_string()),
        (
            "word/settings.xml",
            format!(r#"<w:settings {W}><w:evenAndOddHeaders/></w:settings>"#),
        ),
        (
            "word/header1.xml",
            format!(r#"<w:hdr {W}><w:p><w:r><w:t>First1</w:t></w:r></w:p></w:hdr>"#),
        ),
        (
            "word/header2.xml",
            format!(r#"<w:hdr {W}><w:p><w:r><w:t>Even1</w:t></w:r></w:p></w:hdr>"#),
        ),
        (
            "word/footer1.xml",
            format!(r#"<w:ftr {W}><w:p><w:r><w:t>FF1</w:t></w:r></w:p></w:ftr>"#),
        ),
        (
            "word/footer2.xml",
            format!(r#"<w:ftr {W}><w:p><w:r><w:t>EF1</w:t></w:r></w:p></w:ftr>"#),
        ),
        ("word/header3.xml", format!(r#"<w:hdr {W}><w:p/></w:hdr>"#)),
        ("word/header4.xml", format!(r#"<w:hdr {W}><w:p/></w:hdr>"#)),
        ("word/footer3.xml", format!(r#"<w:ftr {W}><w:p/></w:ftr>"#)),
        ("word/footer4.xml", format!(r#"<w:ftr {W}><w:p/></w:ftr>"#)),
    ]);

    let doc = Document::open(&source).unwrap();
    assert_eq!(rwml::extract_text(&source).unwrap(), doc.text());

    for (label, saved) in [
        ("to_docx", doc.to_docx()),
        ("write_docx", rwml::write_docx(&doc.model())),
    ] {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&saved)).unwrap();
        let mut doc_xml = String::new();
        std::io::Read::read_to_string(&mut zip.by_name("word/document.xml").unwrap(), &mut doc_xml)
            .unwrap();
        // Extract the final section's <w:sectPr>...</w:sectPr>.
        let last_sect = doc_xml
            .rsplit("<w:sectPr>")
            .next()
            .expect("final sectPr missing");
        assert!(
            last_sect.contains(r#"<w:headerReference w:type="first" "#),
            "{label}: section 2 missing explicit empty first header reset: {last_sect}"
        );
        assert!(
            last_sect.contains(r#"<w:headerReference w:type="even" "#),
            "{label}: section 2 missing explicit empty even header reset: {last_sect}"
        );
        assert!(
            last_sect.contains(r#"<w:footerReference w:type="first" "#),
            "{label}: section 2 missing explicit empty first footer reset: {last_sect}"
        );
        assert!(
            last_sect.contains(r#"<w:footerReference w:type="even" "#),
            "{label}: section 2 missing explicit empty even footer reset: {last_sect}"
        );

        let reopened = Document::open(&saved).unwrap();
        assert_eq!(rwml::extract_text(&saved).unwrap(), reopened.text());
        assert_eq!(reopened.text(), doc.text(), "{label}");
        assert_eq!(reopened.header_text(), doc.header_text(), "{label}");
        assert!(reopened.model().setup.first_header.is_empty(), "{label}");
        assert!(reopened.model().setup.even_header.is_empty(), "{label}");
        assert!(reopened.model().setup.first_footer.is_empty(), "{label}");
        assert!(reopened.model().setup.even_footer.is_empty(), "{label}");
        if label == "to_docx" {
            assert_eq!(reopened.to_docx(), saved, "to_docx idempotency");
        }
    }
}

fn valid_1x1_png() -> Vec<u8> {
    vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE, 0x00, 0x00, 0x00, 0x0C, b'I', b'D', b'A', b'T', 0x08, 0xD7, 0x63, 0xF8,
        0xCF, 0xC0, 0x00, 0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00,
        0x00, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
    ]
}

fn package_custom_raw(parts: &[(&str, &[u8])], method: zip::CompressionMethod) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default().compression_method(method);
    for (name, body) in parts {
        zip.start_file(*name, options).unwrap();
        zip.write_all(body).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn has_part_warning(doc: &Document, part_name: &str) -> bool {
    doc.content_warnings().iter().any(|w| match w {
        ContentWarning::TruncatedPart { part, .. }
        | ContentWarning::MalformedPart { part, .. }
        | ContentWarning::UnreadablePart { part, .. } => part == part_name,
        _ => false,
    })
}

#[test]
fn corrupt_rels_parts_report_their_exact_path_without_panicking() {
    let root_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let content_types = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let body = format!(
        r#"{}<w:p><w:r><w:footnoteReference w:id="1"/></w:r></w:p><w:p><w:r><w:endnoteReference w:id="1"/></w:r></w:p><w:sectPr><w:headerReference w:type="default" r:id="rIdH"/><w:footerReference w:type="default" r:id="rIdF"/></w:sectPr>"#,
        paragraph("Main body")
    );
    let doc_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdH" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rIdF" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/><Relationship Id="rIdLink" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com" TargetMode="External"/></Relationships>"#;
    let side_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdL" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/한글" TargetMode="External"/></Relationships>"#;
    let header_xml = format!("<w:hdr {W} {R}>{}</w:hdr>", paragraph("Header text"));
    let footer_xml = format!("<w:ftr {W} {R}>{}</w:ftr>", paragraph("Footer text"));
    let fn_xml = format!(
        r#"<w:footnotes {W} {R}><w:footnote w:id="1">{}</w:footnote></w:footnotes>"#,
        paragraph("Footnote text")
    );
    let en_xml = format!(
        r#"<w:endnotes {W} {R}><w:endnote w:id="1">{}</w:endnote></w:endnotes>"#,
        paragraph("Endnote text")
    );

    let clean_parts: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", content_types),
        ("_rels/.rels", root_rels),
        ("word/document.xml", body.as_bytes()),
        ("word/_rels/document.xml.rels", doc_rels.as_bytes()),
        ("word/header1.xml", header_xml.as_bytes()),
        ("word/_rels/header1.xml.rels", side_rels.as_bytes()),
        ("word/footer1.xml", footer_xml.as_bytes()),
        ("word/_rels/footer1.xml.rels", side_rels.as_bytes()),
        ("word/footnotes.xml", fn_xml.as_bytes()),
        ("word/_rels/footnotes.xml.rels", side_rels.as_bytes()),
        ("word/endnotes.xml", en_xml.as_bytes()),
        ("word/_rels/endnotes.xml.rels", side_rels.as_bytes()),
    ];
    let doc_xml = document(&body);
    let clean_parts: Vec<(&str, &[u8])> = clean_parts
        .into_iter()
        .map(|(k, v)| {
            if k == "word/document.xml" {
                (k, doc_xml.as_bytes())
            } else {
                (k, v)
            }
        })
        .collect();

    let clean_bytes = package_custom_raw(&clean_parts, zip::CompressionMethod::Deflated);
    let clean_doc = Document::open(&clean_bytes).unwrap();
    assert_eq!(clean_doc.content_warnings(), []);
    assert_eq!(rwml::extract_text(&clean_bytes).unwrap(), clean_doc.text());

    // Corrupt each `.rels` file individually (truncated, mid-UTF-8 cut, malformed, invalid UTF-8).
    for target_rels in [
        "_rels/.rels",
        "word/_rels/document.xml.rels",
        "word/_rels/header1.xml.rels",
        "word/_rels/footer1.xml.rels",
        "word/_rels/footnotes.xml.rels",
        "word/_rels/endnotes.xml.rels",
    ] {
        let orig = clean_parts
            .iter()
            .find(|(k, _)| *k == target_rels)
            .unwrap()
            .1;
        let variants: Vec<(&str, Vec<u8>)> = vec![
            ("truncated", orig[..orig.len() / 2].to_vec()),
            (
                "malformed",
                [orig, b"</Wrong>"]
                    .concat()
                    .replacen(b"</Relationships>", b"</Wrong>"),
            ),
            ("invalid_utf8", b"\xFF\xFE\x00\x01".to_vec()),
        ];
        for (kind, corrupt_payload) in variants {
            let mut mutated = clean_parts.clone();
            for (k, v) in &mut mutated {
                if *k == target_rels {
                    *v = corrupt_payload.as_slice();
                }
            }
            let bytes = package_custom_raw(&mutated, zip::CompressionMethod::Deflated);
            let doc = Document::open(&bytes).unwrap();
            assert!(
                doc.text().contains("Main body"),
                "{target_rels} ({kind}) lost main body"
            );
            assert!(
                has_part_warning(&doc, target_rels),
                "{target_rels} ({kind}) expected warning naming {target_rels}, got {:?}",
                doc.content_warnings()
            );
            assert_eq!(
                rwml::extract_text(&bytes).unwrap(),
                doc.text(),
                "{target_rels} ({kind}) fast_text parity"
            );
        }
    }

    // Mid-UTF-8 cut inside `word/_rels/document.xml.rels`: fast_text and open must stay equal.
    let utf8_rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdH" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rIdU" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/한글" TargetMode="External"/></Relationships>"#;
    let cut = utf8_rels.find('한').unwrap() + 1;
    let mut mutated = clean_parts.clone();
    for (k, v) in &mut mutated {
        if *k == "word/_rels/document.xml.rels" {
            *v = &utf8_rels.as_bytes()[..cut];
        }
    }
    let bytes = package_custom_raw(&mutated, zip::CompressionMethod::Deflated);
    let doc = Document::open(&bytes).unwrap();
    assert!(doc.text().contains("Header text"));
    assert!(has_part_warning(&doc, "word/_rels/document.xml.rels"));
    assert_eq!(rwml::extract_text(&bytes).unwrap(), doc.text());
}

trait ByteReplaceOnce {
    fn replacen(&self, from: &[u8], to: &[u8]) -> Vec<u8>;
}

impl ByteReplaceOnce for Vec<u8> {
    fn replacen(&self, from: &[u8], to: &[u8]) -> Vec<u8> {
        if let Some(pos) = self.windows(from.len()).position(|w| w == from) {
            let mut out = Vec::with_capacity(self.len() - from.len() + to.len());
            out.extend_from_slice(&self[..pos]);
            out.extend_from_slice(to);
            out.extend_from_slice(&self[pos + from.len()..]);
            out
        } else {
            self.clone()
        }
    }
}

#[test]
fn corrupt_styles_and_numbering_parts_are_reported_while_absent_parts_stay_clean() {
    let body = r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Title</w:t></w:r></w:p><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>Item</w:t></w:r></w:p>"#;
    let valid_styles = format!(
        r#"<w:styles {W}><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style></w:styles>"#
    );
    let valid_numbering = format!(
        r#"<w:numbering {W}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
    );

    // Absent optional styles.xml and numbering.xml -> zero warnings.
    let minimal = package(&[("word/document.xml", document(body))]);
    assert_eq!(Document::open(&minimal).unwrap().content_warnings(), []);

    // Valid styles.xml and numbering.xml -> zero warnings.
    let clean = package(&[
        ("word/document.xml", document(body)),
        ("word/styles.xml", valid_styles.clone()),
        ("word/numbering.xml", valid_numbering.clone()),
    ]);
    assert_eq!(Document::open(&clean).unwrap().content_warnings(), []);

    // Corrupt styles.xml (truncated, malformed, invalid UTF-8).
    for bad_styles in [
        valid_styles.as_bytes()[..valid_styles.len() / 2].to_vec(),
        valid_styles
            .replace("</w:styles>", "</w:wrong>")
            .into_bytes(),
        b"\xFF\xFE\x00".to_vec(),
    ] {
        let bytes = package_bytes(&[
            ("word/document.xml", document(body).as_bytes()),
            ("word/styles.xml", &bad_styles),
            ("word/numbering.xml", valid_numbering.as_bytes()),
        ]);
        let doc = Document::open(&bytes).unwrap();
        assert_eq!(doc.text(), "Title\nItem");
        assert!(
            has_part_warning(&doc, "word/styles.xml"),
            "expected word/styles.xml warning, got {:?}",
            doc.content_warnings()
        );
        assert!(!has_part_warning(&doc, "word/numbering.xml"));
        assert_eq!(rwml::extract_text(&bytes).unwrap(), doc.text());
    }

    // Corrupt numbering.xml (truncated, malformed, invalid UTF-8).
    for bad_num in [
        valid_numbering.as_bytes()[..valid_numbering.len() / 2].to_vec(),
        valid_numbering
            .replace("</w:numbering>", "</w:wrong>")
            .into_bytes(),
        b"\xFF\xFE\x00".to_vec(),
    ] {
        let bytes = package_bytes(&[
            ("word/document.xml", document(body).as_bytes()),
            ("word/styles.xml", valid_styles.as_bytes()),
            ("word/numbering.xml", &bad_num),
        ]);
        let doc = Document::open(&bytes).unwrap();
        assert_eq!(doc.text(), "Title\nItem");
        assert!(
            has_part_warning(&doc, "word/numbering.xml"),
            "expected word/numbering.xml warning, got {:?}",
            doc.content_warnings()
        );
        assert!(!has_part_warning(&doc, "word/styles.xml"));
        assert_eq!(rwml::extract_text(&bytes).unwrap(), doc.text());
    }
}

#[test]
fn missing_or_corrupt_chart_and_image_parts_are_reported_excluding_skip_image_bytes() {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart""#;
    let doc_xml = format!(
        r#"<w:document {ns}><w:body><w:p><w:r><w:t>Before</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><a:graphic><a:graphicData><c:chart r:id="rIdChart"/></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><a:graphic><a:blip r:embed="rIdImg"/></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#
    );
    let rels = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdChart" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/><Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#;
    let valid_chart = r#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>Sales</a:t></a:r></a:p></c:rich></c:tx></c:title><c:plotArea><c:barChart><c:barDir val="col"/><c:grouping val="clustered"/><c:ser><c:tx><c:v>S1</c:v></c:tx><c:cat><c:strLit><c:ptCount val="1"/><c:pt idx="0"><c:v>Q1</c:v></c:pt></c:strLit></c:cat><c:val><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>10</c:v></c:pt></c:numLit></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"#;
    let png = valid_1x1_png();

    // Clean document: zero warnings, both default open and skip_image_bytes = true.
    let clean = package_bytes(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/charts/chart1.xml", valid_chart.as_bytes()),
        ("word/media/image1.png", &png),
    ]);
    let clean_doc = Document::open(&clean).unwrap();
    assert_eq!(clean_doc.content_warnings(), []);
    let skipped_doc = rwml::OpenOptions::new()
        .with_skip_image_bytes(true)
        .open(&clean)
        .unwrap();
    assert_eq!(
        skipped_doc.content_warnings(),
        [],
        "skip_image_bytes=true must not produce false-positive image warnings"
    );

    // 1. Missing chart part.
    let missing_chart = package_bytes(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/media/image1.png", &png),
    ]);
    let doc = Document::open(&missing_chart).unwrap();
    assert!(doc.text().contains("Before"));
    assert_eq!(
        doc.content_warnings(),
        [ContentWarning::UnreadablePart {
            part: "word/charts/chart1.xml".into(),
            reason: "the part is missing from the file".into(),
        }]
    );

    // 2. Truncated chart part.
    let trunc_chart = package_bytes(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        (
            "word/charts/chart1.xml",
            &valid_chart.as_bytes()[..valid_chart.len() / 2],
        ),
        ("word/media/image1.png", &png),
    ]);
    let doc = Document::open(&trunc_chart).unwrap();
    assert!(has_part_warning(&doc, "word/charts/chart1.xml"));
    assert!(!has_part_warning(&doc, "word/media/image1.png"));

    // 3. Missing image part.
    let missing_img = package_bytes(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/charts/chart1.xml", valid_chart.as_bytes()),
    ]);
    let doc = Document::open(&missing_img).unwrap();
    assert_eq!(
        doc.content_warnings(),
        [ContentWarning::UnreadablePart {
            part: "word/media/image1.png".into(),
            reason: "the part is missing from the file".into(),
        }]
    );

    // 4. Corrupted image bytes (garbage and single-byte bit-flip inside IDAT).
    let mut flipped_png = png.clone();
    let idat_pos = flipped_png.windows(4).position(|w| w == b"IDAT").unwrap();
    flipped_png[idat_pos + 5] ^= 0xFF;
    for bad_png in [b"not-a-png".to_vec(), flipped_png] {
        let corrupt_img = package_bytes(&[
            ("word/document.xml", doc_xml.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
            ("word/charts/chart1.xml", valid_chart.as_bytes()),
            ("word/media/image1.png", &bad_png),
        ]);
        let doc = Document::open(&corrupt_img).unwrap();
        assert!(
            has_part_warning(&doc, "word/media/image1.png"),
            "expected word/media/image1.png warning, got {:?}",
            doc.content_warnings()
        );
    }
}

#[test]
fn missing_or_corrupt_referenced_footnotes_and_endnotes_are_reported_ignoring_separators() {
    // Separator-only references (-1, 0) with absent footnotes/endnotes parts -> zero warnings.
    let sep_only = document(
        r#"<w:p><w:r><w:t>Body</w:t><w:footnoteReference w:id="-1"/><w:footnoteReference w:id="0"/><w:endnoteReference w:id="-1"/><w:endnoteReference w:id="0"/></w:r></w:p>"#,
    );
    let sep_bytes = package(&[("word/document.xml", sep_only)]);
    assert_eq!(Document::open(&sep_bytes).unwrap().content_warnings(), []);

    // Referenced footnote + endnote with missing parts -> both reported with exact part paths.
    let with_refs = document(
        r#"<w:p><w:r><w:t>Body</w:t><w:footnoteReference w:id="1"/><w:endnoteReference w:id="2"/></w:r></w:p>"#,
    );
    let missing_both = package(&[("word/document.xml", with_refs.clone())]);
    let doc = Document::open(&missing_both).unwrap();
    assert_eq!(doc.text(), "Body");
    assert_eq!(
        doc.content_warnings(),
        [
            ContentWarning::UnreadablePart {
                part: "word/footnotes.xml".into(),
                reason: "the part is missing from the file".into(),
            },
            ContentWarning::UnreadablePart {
                part: "word/endnotes.xml".into(),
                reason: "the part is missing from the file".into(),
            },
        ]
    );
    assert_eq!(rwml::extract_text(&missing_both).unwrap(), doc.text());

    // Valid footnotes + missing endnotes -> only word/endnotes.xml reported.
    let valid_fn = format!(
        r#"<w:footnotes {W}><w:footnote w:id="1">{}</w:footnote></w:footnotes>"#,
        paragraph("Fn body")
    );
    let missing_en = package(&[
        ("word/document.xml", with_refs.clone()),
        ("word/footnotes.xml", valid_fn.clone()),
    ]);
    let doc = Document::open(&missing_en).unwrap();
    assert_eq!(doc.text(), "Body\nFn body");
    assert_eq!(
        doc.content_warnings(),
        [ContentWarning::UnreadablePart {
            part: "word/endnotes.xml".into(),
            reason: "the part is missing from the file".into(),
        }]
    );

    // Valid endnotes + missing footnotes -> only word/footnotes.xml reported.
    let valid_en = format!(
        r#"<w:endnotes {W}><w:endnote w:id="2">{}</w:endnote></w:endnotes>"#,
        paragraph("En body")
    );
    let missing_fn = package(&[
        ("word/document.xml", with_refs),
        ("word/endnotes.xml", valid_en),
    ]);
    let doc = Document::open(&missing_fn).unwrap();
    assert_eq!(doc.text(), "Body\nEn body");
    assert_eq!(
        doc.content_warnings(),
        [ContentWarning::UnreadablePart {
            part: "word/footnotes.xml".into(),
            reason: "the part is missing from the file".into(),
        }]
    );
}

#[test]
fn over_depth_rels_match_between_open_and_extract_text() {
    let ct = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let normal_root_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

    // 1. 520-deep `word/_rels/document.xml.rels`: header relationship must be dropped
    //    identically by both `Document::open` and `extract_text`.
    let deep_doc_rels = format!(
        r#"{}<Relationship Id="rIdH" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>{}"#,
        "<x>".repeat(520),
        "</x>".repeat(520)
    );
    let body_with_hdr = document(&format!(
        r#"{}<w:sectPr><w:headerReference w:type="default" r:id="rIdH"/></w:sectPr>"#,
        paragraph("BodyText")
    ));
    let header_xml = format!("<w:hdr {W}>{}</w:hdr>", paragraph("HeaderText"));
    let bytes_doc_rels = package_custom_raw(
        &[
            ("[Content_Types].xml", ct),
            ("_rels/.rels", normal_root_rels),
            ("word/document.xml", body_with_hdr.as_bytes()),
            ("word/_rels/document.xml.rels", deep_doc_rels.as_bytes()),
            ("word/header1.xml", header_xml.as_bytes()),
        ],
        zip::CompressionMethod::Deflated,
    );
    let doc = Document::open(&bytes_doc_rels).unwrap();
    assert_eq!(doc.text(), "BodyText");
    assert_eq!(rwml::extract_text(&bytes_doc_rels).unwrap(), doc.text());
    assert!(doc.content_warnings().iter().any(|w| matches!(
        w,
        ContentWarning::UnreadablePart { part, reason }
            if part == "word/_rels/document.xml.rels" && reason.contains("512")
    )));

    // 2. 520-deep `_rels/.rels` pointing to `word/doc2.xml`: both paths fall back to
    //    `word/document.xml` ("Doc1").
    let deep_root_rels = format!(
        r#"{}<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/doc2.xml"/>{}"#,
        "<x>".repeat(520),
        "</x>".repeat(520)
    );
    let doc1 = document(&paragraph("Doc1"));
    let doc2 = document(&paragraph("Doc2"));
    let bytes_root_rels = package_custom_raw(
        &[
            ("[Content_Types].xml", ct),
            ("_rels/.rels", deep_root_rels.as_bytes()),
            ("word/document.xml", doc1.as_bytes()),
            ("word/doc2.xml", doc2.as_bytes()),
        ],
        zip::CompressionMethod::Deflated,
    );
    let doc = Document::open(&bytes_root_rels).unwrap();
    assert_eq!(doc.text(), "Doc1");
    assert_eq!(rwml::extract_text(&bytes_root_rels).unwrap(), doc.text());
    assert!(doc.content_warnings().iter().any(|w| matches!(
        w,
        ContentWarning::UnreadablePart { part, reason }
            if part == "_rels/.rels" && reason.contains("512")
    )));
}

#[test]
fn numbering_over_depth_empty_leaf_and_trailing_nesting_are_rejected() {
    let body = document(&paragraph("Body"));

    // 1. 512 open elements containing a self-closing leaf (depth 513).
    let deep_leaf = format!("{}<leaf/>{}", "<a>".repeat(512), "</a>".repeat(512));
    let bytes_leaf = package(&[
        ("word/document.xml", body.clone()),
        ("word/numbering.xml", deep_leaf),
    ]);
    let err = Document::open(&bytes_leaf).unwrap_err().to_string();
    assert!(
        err.contains("word/numbering.xml") && err.contains("512"),
        "expected 512-depth rejection for 512+<leaf/>, got: {err}"
    );

    // 2. Self-closing root `<w:numbering/>` followed by 600-deep trailing markup.
    let trailing_deep = format!(
        r#"<w:numbering {W}/>{}{}"#,
        "<a>".repeat(600),
        "</a>".repeat(600)
    );
    let bytes_trailing = package(&[
        ("word/document.xml", body),
        ("word/numbering.xml", trailing_deep),
    ]);
    let err = Document::open(&bytes_trailing).unwrap_err().to_string();
    assert!(
        err.contains("word/numbering.xml") && err.contains("512"),
        "expected 512-depth rejection for trailing deep markup, got: {err}"
    );
}

#[test]
fn jpeg_validation_accepts_t81_fill_and_tem_and_rejects_exif_truncated_scan() {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing""#;
    let doc_xml = format!(
        r#"<w:document {ns}><w:body><w:p><w:r><w:t>Img</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><a:graphic><a:blip r:embed="rIdImg"/></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#
    );
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/photo.jpg"/></Relationships>"#;

    // 1. Valid baseline JPEG with ITU-T T.81 `0xFF` fill byte before APP0, byte-stuffed
    //    `0xFF 0x00` and `RST0` (`0xFF 0xD0`) inside scan, and valid `EOI` (`0xFF 0xD9`).
    let jpeg_with_fill: Vec<u8> = vec![
        0xFF, 0xD8, // SOI
        0xFF, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00, 0x01,
        0x00, 0x01, 0x00, 0x00, // APP0 preceded by legal 0xFF fill byte
        0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x04, 0x00, 0x05, 0x01, 0x01, 0x11,
        0x00, // SOF0 5x4
        0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, // SOS
        0x12, 0xFF, 0x00, 0x34, 0xFF, 0xD0, 0x56, // entropy data with stuffed FF and RST0
        0xFF, 0xD9, // EOI
    ];
    let bytes_fill = package_bytes(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels),
        ("word/media/photo.jpg", &jpeg_with_fill),
    ]);
    let doc = Document::open(&bytes_fill).unwrap();
    assert_eq!(doc.content_warnings(), []);
    let imgs = doc.images();
    assert_eq!(imgs.len(), 1);
    assert_eq!((imgs[0].width_px, imgs[0].height_px), (Some(5), Some(4)));

    // 2. Valid progressive JPEG with standalone `0xFF 0x01` (TEM) marker and `SOF2`.
    let jpeg_with_tem: Vec<u8> = vec![
        0xFF, 0xD8, // SOI
        0xFF, 0x01, // TEM (2-byte standalone marker)
        0xFF, 0xC2, 0x00, 0x0B, 0x08, 0x00, 0x06, 0x00, 0x07, 0x01, 0x01, 0x11,
        0x00, // SOF2 7x6
        0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, // SOS #1
        0xAA, 0xBB, // scan #1
        0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x01, 0x3F, 0x00, // SOS #2
        0xCC, 0xDD, // scan #2
        0xFF, 0xD9, // EOI
    ];
    let bytes_tem = package_bytes(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels),
        ("word/media/photo.jpg", &jpeg_with_tem),
    ]);
    let doc = Document::open(&bytes_tem).unwrap();
    assert_eq!(doc.content_warnings(), []);
    let imgs = doc.images();
    assert_eq!(imgs.len(), 1);
    assert_eq!((imgs[0].width_px, imgs[0].height_px), (Some(7), Some(6)));

    // 3. Truncated JPEG containing an embedded EXIF thumbnail `0xFF 0xD9` inside `APP1`,
    //    followed by `SOF0` + `SOS` + truncated scan data without a real top-level `EOI`.
    let jpeg_exif_truncated: Vec<u8> = vec![
        0xFF, 0xD8, // SOI
        0xFF, 0xE1, 0x00, 0x0C, b'E', b'x', b'i', b'f', 0x00, 0x00, 0xFF, 0xD8, 0xFF,
        0xD9, // APP1 containing thumbnail SOI+EOI
        0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x04, 0x00, 0x05, 0x01, 0x01, 0x11, 0x00, // SOF0
        0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, // SOS
        0x12, 0xFF, 0x00, 0xD9, 0x34, // truncated scan (no real EOI)
    ];
    let bytes_trunc = package_bytes(&[
        ("word/document.xml", doc_xml.as_bytes()),
        ("word/_rels/document.xml.rels", rels),
        ("word/media/photo.jpg", &jpeg_exif_truncated),
    ]);
    let doc = Document::open(&bytes_trunc).unwrap();
    assert_eq!(
        doc.content_warnings(),
        [ContentWarning::UnreadablePart {
            part: "word/media/photo.jpg".into(),
            reason: "corrupt or undecodable image data".into(),
        }]
    );
}

#[test]
fn nested_altchunk_part_over_max_part_bytes_propagates_limit_error() {
    let big_numbering = format!(
        r#"<w:numbering {W}><!-- {} --></w:numbering>"#,
        "x".repeat(4096)
    );
    let inner_docx = package(&[
        ("word/document.xml", document(&paragraph("Inner"))),
        ("word/numbering.xml", big_numbering),
    ]);
    let outer_ct = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/chunk.docx" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document"/></Types>"#;
    let outer_root_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let outer_doc =
        document(r#"<w:p><w:r><w:t>Outer</w:t></w:r></w:p><w:altChunk r:id="rIdAlt"/>"#);
    let outer_rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdAlt" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="chunk.docx"/></Relationships>"#;
    let outer_bytes = package_custom_raw(
        &[
            ("[Content_Types].xml", outer_ct),
            ("_rels/.rels", outer_root_rels),
            ("word/document.xml", outer_doc.as_bytes()),
            ("word/_rels/document.xml.rels", outer_rels),
            ("word/chunk.docx", &inner_docx),
        ],
        zip::CompressionMethod::Deflated,
    );

    let limits = rwml::DocumentLimits::new().with_max_part_bytes(2048);
    let err = Document::open_with_limits(&outer_bytes, &limits)
        .expect_err("nested altChunk part exceeding max_part_bytes must return Err, not warning");
    assert!(err.is_limit_exceeded(), "expected limit error, got: {err}");
}

#[test]
fn corrupt_crc_deferred_svg_emits_unreadable_part_unless_skip_image_bytes() {
    let ns = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing""#;
    let doc_xml = format!(
        r#"<w:document {ns}><w:body><w:p><w:r><w:t>Svg</w:t></w:r></w:p><w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><a:graphic><a:blip r:embed="rIdSvg"/></a:graphic></wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#
    );
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdSvg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/diagram.svg"/></Relationships>"#;
    let svg = br#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="10" height="10"/></svg>"#;

    let clean = package_with(
        &[
            ("word/document.xml", doc_xml.as_bytes()),
            ("word/_rels/document.xml.rels", rels),
            ("word/media/diagram.svg", svg),
        ],
        zip::CompressionMethod::Stored,
    );
    assert_eq!(Document::open(&clean).unwrap().content_warnings(), []);

    // Flip 1 byte in the stored SVG entry payload to invalidate its ZIP CRC-32.
    let mut corrupt = clean.clone();
    let pos = corrupt
        .windows(svg.len())
        .position(|w| w == svg)
        .expect("stored SVG payload");
    corrupt[pos + 1] ^= 0x01;

    let doc = Document::open(&corrupt).unwrap();
    assert!(
        doc.content_warnings().iter().any(|w| matches!(
            w,
            ContentWarning::UnreadablePart { part, .. } if part == "word/media/diagram.svg"
        )),
        "expected UnreadablePart for CRC-corrupted deferred SVG, got {:?}",
        doc.content_warnings()
    );

    // With skip_image_bytes = true, the SVG part is intentionally skipped without warning.
    let skipped = rwml::OpenOptions::new()
        .with_skip_image_bytes(true)
        .open(&corrupt)
        .unwrap();
    assert_eq!(skipped.content_warnings(), []);
}
