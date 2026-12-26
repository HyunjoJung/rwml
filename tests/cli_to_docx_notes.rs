#![cfg(feature = "docx")]
//! `rwml to-docx` keeps footnotes, endnotes, comments, text boxes and header
//! stories no section uses at the end of the body, with their pictures, links
//! and formatting. Header stories a section uses are saved as headers only.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Cursor, Read, Write};
use std::process::Command;

const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1F, 0x15, 0xC4, 0x89, 0, 0, 0, 0x0D, b'I', b'D', b'A', b'T',
    0x78, 0x9C, 0x63, 0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0, 5, 0, 1, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0, 0,
    0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82,
];

fn to_docx(name: &str, input: &[u8]) -> Vec<u8> {
    let dir = std::env::temp_dir();
    let id = std::process::id();
    let source = dir.join(format!("rwml-notes-{id}-{name}"));
    let target = dir.join(format!("rwml-notes-{id}-{name}.out.docx"));
    std::fs::write(&source, input).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_rwml"))
        .arg("to-docx")
        .args([&source, &target])
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    let bytes = std::fs::read(&target).unwrap();
    std::fs::remove_file(source).unwrap();
    std::fs::remove_file(target).unwrap();
    bytes
}

fn part(docx: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(docx)).unwrap();
    let mut file = zip.by_name(name).ok()?;
    let mut text = String::new();
    file.read_to_string(&mut text).unwrap();
    Some(text)
}

/// Visible paragraphs of a part, without empty ones.
fn paragraphs(xml: &str) -> Vec<String> {
    xml.split("</w:p>")
        .map(|p| {
            p.split("<w:t")
                .skip(1)
                .filter(|t| t.starts_with('>') || t.starts_with(' '))
                .map(|t| {
                    let text = &t[t.find('>').unwrap() + 1..];
                    &text[..text.find("</w:t>").unwrap()]
                })
                .collect::<String>()
                .trim()
                .to_string()
        })
        .filter(|p| !p.is_empty())
        .collect()
}

/// (pictures, links, bold runs, italic runs, tables) in the saved body.
fn body_content(docx: &[u8]) -> [usize; 5] {
    let xml = part(docx, "word/document.xml").unwrap();
    assert!(part(docx, "word/footnotes.xml").is_none());
    assert!(part(docx, "word/endnotes.xml").is_none());
    assert!(!xml.contains("noteReference"), "{xml}");
    let rels = part(docx, "word/_rels/document.xml.rels").unwrap_or_default();
    let count = |needle: &str| xml.matches(needle).count();
    let links = xml
        .split("<w:hyperlink r:id=\"")
        .skip(1)
        .filter(|rest| {
            let id = rest.split('"').next().unwrap();
            rels.split("<Relationship ")
                .any(|rel| rel.contains(&format!("Id=\"{id}\"")) && rel.contains("https://"))
        })
        .count();
    [
        count("<a:blip r:embed="),
        links,
        count("<w:b/>"),
        count("<w:i/>"),
        count("<w:tbl>"),
    ]
}

/// The subdocuments of a synthetic Word 97 file. U+0001 is a picture, U+0002 in
/// `main` a footnote reference, U+0003 an endnote reference, and `*` toggles bold.
#[derive(Default)]
struct Doc<'a> {
    main: &'a str,
    footnotes: &'a str,
    /// Six stories per section: even/odd header, even/odd footer, first header/footer.
    headers: &'a [&'a str],
    comments: &'a str,
    endnotes: &'a str,
    text_boxes: &'a str,
}

fn legacy_doc(doc: &Doc<'_>) -> Vec<u8> {
    const FIB_LONGS: usize = 64;
    const FIB_TABLES: usize = FIB_LONGS + 22 * 4 + 2;
    let le = |values: &[u32]| -> Vec<u8> { values.iter().flat_map(|v| v.to_le_bytes()).collect() };

    // Text, character counts, note references and character runs (end, properties).
    let headers = doc.headers.concat();
    let stories = [
        doc.main,
        doc.footnotes,
        &headers,
        doc.comments,
        doc.endnotes,
        doc.text_boxes,
    ];
    let (mut text, mut counts) = (Vec::<u16>::new(), [0u32; 6]);
    let mut references = [Vec::new(), Vec::new()];
    let (mut runs, mut bold) = (Vec::<(u32, Vec<u8>)>::new(), false);
    for (story, count) in stories.iter().zip(&mut counts) {
        let start = text.len();
        for ch in story.encode_utf16() {
            let cp = text.len() as u32;
            let mut push = |properties: Vec<u8>| runs.push((cp + 1, properties));
            match ch {
                0x2A => {
                    bold = !bold;
                    continue;
                }
                1 => push(vec![0x55, 0x08, 1, 0x03, 0x6A, 0, 0, 0, 0]),
                _ if bold => push(vec![0x35, 0x08, 1]),
                _ => push(Vec::new()),
            }
            if start == 0 && (ch == 2 || ch == 3) {
                references[usize::from(ch == 3)].push(cp);
            }
            text.push(if ch == 3 { 2 } else { ch });
        }
        *count = (text.len() - start) as u32;
    }
    runs.dedup_by(|next, run| {
        let same = next.1 == run.1;
        if same {
            run.0 = next.0;
        }
        same
    });

    let mut word = vec![0u8; FIB_TABLES + 75 * 8];
    word[..4].copy_from_slice(&[0xEC, 0xA5, 0xC1, 0]);
    word[0x0B] = 2; // use the 1Table stream
    word[32] = 14;
    word[62] = 22;
    for (slot, count) in [3, 4, 5, 7, 8, 9].into_iter().zip(counts) {
        let at = FIB_LONGS + slot * 4;
        word[at..at + 4].copy_from_slice(&count.to_le_bytes());
    }
    let text_at = word.len() as u32;
    word.extend(text.iter().flat_map(|unit| unit.to_le_bytes()));
    let end = text.len() as u32;

    // One page of character properties.
    word.resize(word.len().div_ceil(512) * 512, 0);
    let page_number = (word.len() / 512) as u32;
    let mut page = [0u8; 512];
    page[..4].copy_from_slice(&text_at.to_le_bytes());
    let mut at = (4 * (runs.len() + 1) + runs.len() + 1) & !1;
    for (index, (limit, properties)) in runs.iter().enumerate() {
        let limit = text_at + limit * 2;
        page[4 * (index + 1)..4 * (index + 2)].copy_from_slice(&limit.to_le_bytes());
        if !properties.is_empty() {
            page[4 * (runs.len() + 1) + index] = (at / 2) as u8;
            page[at] = properties.len() as u8;
            page[at + 1..at + 1 + properties.len()].copy_from_slice(properties);
            at = (at + 2 + properties.len()) & !1;
        }
    }
    page[511] = runs.len() as u8;
    word.extend_from_slice(&page);

    // Table stream: piece table, then the tables the FIB points at.
    let mut table = vec![2u8];
    table.extend(le(&[16, 0, end]));
    table.extend([0, 0]);
    table.extend(le(&[text_at]));
    table.extend([0, 0]);
    let piece_table_len = table.len() as u32;
    let mut tables = vec![(33, 0, piece_table_len)];
    let mut add = |slot: usize, bytes: Vec<u8>| {
        tables.push((slot, table.len() as u32, bytes.len() as u32));
        table.extend(bytes);
    };
    add(12, le(&[text_at, text_at + end * 2, page_number]));
    for (slot, cps) in [2, 46].into_iter().zip(&references) {
        if !cps.is_empty() {
            let mut bytes = le(cps);
            bytes.extend(le(&[counts[0]]));
            bytes.resize(bytes.len() + cps.len() * 2, 0);
            add(slot, bytes);
        }
    }
    if !doc.headers.is_empty() {
        let (mut cps, mut cp) = (vec![0u32; 6], 0);
        for story in doc.headers {
            cps.push(cp);
            cp += story.encode_utf16().count() as u32;
        }
        cps.extend([cp, cp]);
        add(11, le(&cps));
    }
    for (slot, offset, len) in tables {
        let at = FIB_TABLES + slot * 8;
        word[at..at + 8].copy_from_slice(&le(&[offset, len]));
    }

    // A picture with an empty 68-byte header and a 33-byte record prefix.
    let mut data = le(&[(68 + 33 + PNG.len()) as u32]);
    data.extend([68, 0]);
    data.resize(68 + 33, 0);
    data.extend_from_slice(PNG);

    let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    for (name, bytes) in [("WordDocument", word), ("1Table", table), ("Data", data)] {
        file.create_stream(name).unwrap().write_all(&bytes).unwrap();
    }
    file.flush().unwrap();
    file.into_inner().into_inner()
}

const LINK: &str = "\u{13} HYPERLINK \"https://example.com/survey\" \u{14}the survey\u{15}";

#[test]
fn legacy_notes_keep_formatting_links_and_pictures() {
    let footnotes = format!("\u{2} See *Bold Title* in {LINK}\r\u{2} Chart \u{1} here\r");
    let endnotes = format!("\u{2} End *bold* {LINK}\r");
    let bytes = legacy_doc(&Doc {
        main: "Sales in 2020\u{2} rose by 15\u{2} overall\u{3}.\r",
        footnotes: &footnotes,
        endnotes: &endnotes,
        ..Doc::default()
    });
    let saved = to_docx("notes.doc", &bytes);
    assert_eq!(body_content(&saved), [1, 2, 2, 0, 0]);
    assert_eq!(
        paragraphs(&part(&saved, "word/document.xml").unwrap()),
        [
            "Sales in 2020 rose by 15 overall.",
            "See Bold Title in the survey",
            "Chart  here",
            "End bold the survey",
        ]
    );
}

#[test]
fn legacy_text_box_and_comment_pictures_stay_next_to_notes() {
    for (name, comments, text_boxes) in [
        ("comment.doc", "\u{1}\r", ""),
        ("textbox.doc", "", "\u{1}\r\r"),
    ] {
        let bytes = legacy_doc(&Doc {
            main: "Body\u{2} text.\r",
            footnotes: "\u{2} Note *one*\r",
            comments,
            text_boxes,
            ..Doc::default()
        });
        let saved = to_docx(name, &bytes);
        assert_eq!(body_content(&saved), [1, 0, 1, 0, 0], "{name}");
        assert_eq!(
            paragraphs(&part(&saved, "word/document.xml").unwrap()),
            ["Body text.", "Note one"],
            "{name}"
        );
    }
}

#[test]
fn legacy_headers_no_section_uses_stay_in_the_body() {
    let bytes = legacy_doc(&Doc {
        main: "Body\u{2} text.\r",
        footnotes: "\u{2} Note one\r",
        // One section, but header stories for two.
        headers: &[
            "",
            "HeaderOne\r",
            "",
            "FooterOne\r",
            "",
            "",
            "",
            "HeaderTwo \u{1}\r",
            "",
            "*FooterTwo*\r",
            "",
            "",
        ],
        ..Doc::default()
    });
    let saved = to_docx("headers.doc", &bytes);
    assert_eq!(body_content(&saved), [1, 0, 1, 0, 0]);
    assert_eq!(
        paragraphs(&part(&saved, "word/document.xml").unwrap()),
        ["Body text.", "Note one", "HeaderTwo", "FooterTwo"]
    );
    let header = part(&saved, "word/header1.xml").unwrap();
    let footer = part(&saved, "word/footer1.xml").unwrap();
    assert_eq!(paragraphs(&header), ["HeaderOne"]);
    assert_eq!(paragraphs(&footer), ["FooterOne"]);
}

#[test]
fn docx_notes_with_fields_keep_links_pictures_and_tables() {
    const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture""#;
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PICTURE: &str = r#"<w:r><w:drawing><wp:inline><wp:extent cx="381000" cy="190500"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic><pic:blipFill><a:blip r:embed="rImage"/></pic:blipFill></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r>"#;
    let run = |text: &str, properties: &str| {
        format!(r#"<w:r><w:rPr>{properties}</w:rPr><w:t xml:space="preserve">{text}</w:t></w:r>"#)
    };
    let note = |kind: &str| {
        format!(
            r#"<w:{kind}s {NS}><w:{kind} w:id="1"><w:p><w:r><w:{kind}Ref/></w:r>{}{}<w:hyperlink r:id="rLink">{}</w:hyperlink><w:fldSimple w:instr=" PAGEREF mark \h ">{}</w:fldSimple>{PICTURE}</w:p><w:tbl><w:tr><w:tc><w:p>{}</w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/></w:{kind}></w:{kind}s>"#,
            run(&format!("{kind} "), "<w:i/>"),
            run("bold ", "<w:b/>"),
            run("link ", ""),
            run("7", ""),
            run("cell", ""),
        )
    };
    let note_rels = format!(
        r#"<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rLink" Type="{OFFICE}/hyperlink" Target="https://example.com/note" TargetMode="External"/><Relationship Id="rImage" Type="{OFFICE}/image" Target="media/note.png"/></Relationships>"#
    );
    let parts: Vec<(&str, Vec<u8>)> = vec![
        (
            "[Content_Types].xml",
            format!(r#"<Types xmlns="{PACKAGE}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/></Types>"#).into(),
        ),
        (
            "_rels/.rels",
            format!(r#"<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rId1" Type="{OFFICE}/officeDocument" Target="word/document.xml"/></Relationships>"#).into(),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {NS}><w:body><w:p><w:bookmarkStart w:id="0" w:name="mark"/><w:bookmarkEnd w:id="0"/>{}<w:r><w:footnoteReference w:id="1"/></w:r>{}<w:r><w:endnoteReference w:id="1"/></w:r></w:p><w:sectPr/></w:body></w:document>"#,
                run("Sales in 2020", ""),
                run(" rose by 15", ""),
            )
            .into(),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(r#"<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rId1" Type="{OFFICE}/footnotes" Target="footnotes.xml"/><Relationship Id="rId2" Type="{OFFICE}/endnotes" Target="endnotes.xml"/></Relationships>"#).into(),
        ),
        ("word/footnotes.xml", note("footnote").into()),
        ("word/endnotes.xml", note("endnote").into()),
        ("word/_rels/footnotes.xml.rels", note_rels.clone().into()),
        ("word/_rels/endnotes.xml.rels", note_rels.into()),
        ("word/media/note.png", PNG.to_vec()),
    ];
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, body) in &parts {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(body).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();

    let saved = to_docx("notes.docx", &bytes);
    assert_eq!(body_content(&saved), [2, 2, 2, 2, 2]);
    let xml = part(&saved, "word/document.xml").unwrap();
    assert_eq!(
        paragraphs(&xml),
        [
            "Sales in 2020 rose by 15",
            "footnote bold link 7",
            "cell",
            "endnote bold link 7",
            "cell",
        ]
    );
    // Without shared headers or source layout settings, the body is exactly what
    // the model-only writer produces.
    let model = rwml::Document::open(&bytes).unwrap().model();
    assert_eq!(
        Some(xml),
        part(&rwml::write_docx(&model), "word/document.xml")
    );
}
