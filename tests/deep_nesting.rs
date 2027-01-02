#![cfg(feature = "docx")]
//! Hostile nesting must end in a structured error or a content warning on a small
//! stack, never in a stack overflow, a hang, or silently missing text.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;
use std::time::Duration;

use rwml::{
    Block, Cell, ContentWarning, DocModel, Document, Error, FieldKind, FieldRole, Paragraph, Row,
    Run, Table,
};

const NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wps="http://schemas.microsoft.com/office/word/2010/wordprocessingShape" xmlns:wpg="http://schemas.microsoft.com/office/word/2010/wordprocessingGroup" xmlns:v="urn:schemas-microsoft-com:vml""#;
const P: &str = "<w:p><w:r><w:t>deep</w:t></w:r></w:p>";
const R: &str = "<w:r><w:t>deep</w:t></w:r>";
const TABLE: (&str, &str) = ("<w:tbl><w:tr><w:tc>", "</w:tc></w:tr></w:tbl>");
const SDT: (&str, &str) = ("<w:sdt><w:sdtContent>", "</w:sdtContent></w:sdt>");
const CHOICE: (&str, &str) = (
    r#"<mc:AlternateContent><mc:Choice Requires="wps">"#,
    "</mc:Choice></mc:AlternateContent>",
);

/// Unoptimized frames are several times larger; release builds get the 1 MiB that
/// Windows main threads and `wasm32` have.
const STACK: usize = if cfg!(debug_assertions) {
    2 * 1024 * 1024
} else {
    1024 * 1024
};

fn nest((open, close): (&str, &str), depth: usize, inner: &str) -> String {
    format!("{}{inner}{}", open.repeat(depth), close.repeat(depth))
}

fn para(inner: &str) -> String {
    format!("<w:p>{inner}</w:p>")
}

/// A package with `body` plus optional `(part, relationship type, xml)` parts.
fn package(body: &str, parts: &[(&str, &str, String)]) -> Vec<u8> {
    let relationships: String = parts
        .iter()
        .enumerate()
        .map(|(index, (part, kind, _))| {
            format!(r#"<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{part}"/>"#, index + 1)
        })
        .collect();
    let overrides: String = parts
        .iter()
        .map(|(part, kind, _)| {
            format!(r#"<Override PartName="/word/{part}" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.{kind}+xml"/>"#)
        })
        .collect();
    let mut files = vec![
        ("[Content_Types].xml".to_string(), format!(r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>{overrides}</Types>"#)),
        ("_rels/.rels".to_string(), r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string()),
        ("word/_rels/document.xml.rels".to_string(), format!(r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{relationships}</Relationships>"#)),
        ("word/document.xml".to_string(), format!("<w:document {NS}><w:body>{body}<w:p><w:r><w:t>after</w:t></w:r></w:p></w:body></w:document>")),
    ];
    for (part, _, xml) in parts {
        files.push((format!("word/{part}"), xml.clone()));
    }
    let mut out = Vec::new();
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
    for (name, xml) in files {
        zip.start_file(
            name,
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
        zip.write_all(xml.as_bytes()).unwrap();
    }
    zip.finish().unwrap();
    out
}

fn on_small_stack<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(run)
        .unwrap()
        .join()
        .expect("must not panic")
}

/// Opening `bytes` fails with exactly `message`, and an ordinary document still reads.
fn assert_rejected(label: &str, bytes: Vec<u8>, message: &str) {
    let error = on_small_stack(move || Document::open(&bytes).err());
    assert!(
        matches!(&error, Some(Error::Docx(text)) if text == message),
        "{label}: {error:?}"
    );
    let good = on_small_stack(|| rwml::extract_text(&package("", &[])).unwrap());
    assert_eq!(good, "after", "{label}");
}

/// Open `bytes` on a small stack and return the whole text with the parts that
/// warn about content nested too deep.
fn text_and_warnings(bytes: Vec<u8>) -> (String, Vec<String>) {
    on_small_stack(move || {
        let document = Document::open(&bytes).unwrap();
        let parts = document
            .content_warnings()
            .into_iter()
            .map(|warning| match warning {
                ContentWarning::TooDeepPart { part } => part,
                other => panic!("unexpected warning {other:?}"),
            })
            .collect();
        (document.text(), parts)
    })
}

/// Every construct with its own reader recursion, repeated `n` times around text.
/// `known fields` show their computed result, so only the others can lose "deep".
fn shapes(n: usize) -> Vec<(&'static str, String)> {
    let field = |instruction: &str| {
        let open = format!(r#"<w:fldSimple w:instr="{instruction}">"#);
        para(&nest((&open, "</w:fldSimple>"), n, R))
    };
    vec![
        ("tables", nest(TABLE, n, P)),
        ("block content controls", nest(SDT, n, P)),
        ("run content controls", para(&nest(SDT, n, R))),
        (
            "custom XML",
            nest(("<w:customXml>", "</w:customXml>"), n, P),
        ),
        (
            "hyperlinks",
            para(&nest(
                (r#"<w:hyperlink w:anchor="a">"#, "</w:hyperlink>"),
                n,
                R,
            )),
        ),
        (
            "insertions",
            para(&nest(
                (r#"<w:ins w:id="1" w:author="a">"#, "</w:ins>"),
                n,
                R,
            )),
        ),
        ("known fields", field("QUOTE deep")),
        ("unknown fields", field("ZZZ x")),
        (
            "DrawingML text boxes",
            nest(
                (
                    "<w:p><w:r><w:drawing><wp:anchor><wps:txbx><w:txbxContent>",
                    "</w:txbxContent></wps:txbx></wp:anchor></w:drawing></w:r></w:p>",
                ),
                n,
                P,
            ),
        ),
        (
            "VML text boxes",
            nest(
                (
                    "<w:p><w:r><w:pict><v:shape><v:textbox><w:txbxContent>",
                    "</w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>",
                ),
                n,
                P,
            ),
        ),
        (
            "group shapes",
            para(&format!(
                "<w:r><w:drawing><wp:anchor>{}</wp:anchor></w:drawing></w:r>",
                nest(
                    ("<wpg:grpSp>", "</wpg:grpSp>"),
                    n,
                    &format!("<wps:wsp><w:txbxContent>{P}</w:txbxContent></wps:wsp>")
                )
            )),
        ),
        ("block alternate content", nest(CHOICE, n, P)),
        (
            "run alternate content",
            para(&format!(
                "<w:r>{}</w:r>",
                nest(CHOICE, n, "<w:t>deep</w:t>")
            )),
        ),
    ]
}

/// The same recursion hazard in formatting-only markup.
fn property_shapes(n: usize) -> Vec<(&'static str, String)> {
    let table = |properties: &str, row: &str| {
        format!("<w:tbl><w:tblPr>{properties}</w:tblPr><w:tr>{row}<w:tc>{P}</w:tc></w:tr></w:tbl>")
    };
    vec![
        (
            "run properties",
            para(&format!(
                "<w:r><w:rPr>{}</w:rPr><w:t>deep</w:t></w:r>",
                nest(CHOICE, n, "<w:b/>")
            )),
        ),
        (
            "table borders",
            table(
                &format!(
                    "<w:tblBorders>{}</w:tblBorders>",
                    nest(CHOICE, n, r#"<w:top w:val="single"/>"#)
                ),
                "",
            ),
        ),
        (
            "row properties",
            table(
                "",
                &format!("<w:trPr>{}</w:trPr>", nest(CHOICE, n, "<w:cantSplit/>")),
            ),
        ),
        (
            "control properties",
            format!(
                "<w:sdt><w:sdtPr>{}</w:sdtPr><w:sdtContent>{P}</w:sdtContent></w:sdt>",
                nest(CHOICE, n, r#"<w:tag w:val="t"/>"#)
            ),
        ),
        (
            "section properties",
            para(&format!(
                "<w:pPr><w:sectPr>{}</w:sectPr></w:pPr>{R}",
                nest(CHOICE, n, r#"<w:cols w:num="2"/>"#)
            )),
        ),
    ]
}

#[test]
fn hostile_nesting_is_a_structured_error_in_every_construct() {
    for depth in [600, 20_000] {
        for (label, body) in shapes(depth).into_iter().chain(property_shapes(depth)) {
            assert_rejected(
                label,
                package(&body, &[]),
                "word/document.xml: XML nesting exceeds 512 elements",
            );
        }
    }
}

#[test]
fn content_below_the_reader_depth_is_reported_not_dropped_silently() {
    // Below the XML bound but past the structural reader's own depth. Released
    // versions returned only "after" here, without any warning.
    let (boxes, others): (Vec<_>, Vec<_>) = shapes(150)
        .into_iter()
        .partition(|(label, _)| label.contains("boxes"));
    assert_eq!(boxes.len(), 2);
    let boxes = shapes(80)
        .into_iter()
        .filter(|(label, _)| label.contains("boxes"));
    let mut warned = 0;
    for (label, body) in others.into_iter().chain(boxes) {
        let (text, parts) = text_and_warnings(package(&body, &[]));
        assert!(text.ends_with("after"), "{label}: {text:?}");
        if label != "known fields" && !text.contains("deep") {
            assert_eq!(parts, ["word/document.xml"], "{label}: silent loss");
        }
        warned += usize::from(!parts.is_empty());
    }
    assert!(warned >= 8, "only {warned} constructs reached the limit");
}

#[test]
fn over_depth_content_other_than_text_is_reported_too() {
    for content in [
        "<w:t>x</w:t>",
        "<w:br/>",
        "<w:cr/>",
        "<w:tab/>",
        "<w:tab></w:tab>",
        "<w:noBreakHyphen/>",
        r#"<w:footnoteReference w:id="1"/>"#,
        r#"<w:endnoteReference w:id="1"/>"#,
    ] {
        let extra: Vec<(&str, &str, String)> = match content {
            r#"<w:footnoteReference w:id="1"/>"# => vec![(
                "footnotes.xml",
                "footnotes",
                format!(
                    r#"<w:footnotes {NS}><w:footnote w:id="1"><w:p/></w:footnote></w:footnotes>"#
                ),
            )],
            r#"<w:endnoteReference w:id="1"/>"# => vec![(
                "endnotes.xml",
                "endnotes",
                format!(r#"<w:endnotes {NS}><w:endnote w:id="1"><w:p/></w:endnote></w:endnotes>"#),
            )],
            _ => Vec::new(),
        };
        let run = |n| para(&format!("<w:r>{}</w:r>", nest(CHOICE, n, content)));
        let (_, parts) = text_and_warnings(package(&run(20), &extra));
        assert!(parts.is_empty(), "{content}");
        let (text, parts) = text_and_warnings(package(&run(150), &extra));
        assert_eq!(text.trim(), "after", "{content}");
        assert_eq!(parts, ["word/document.xml"], "{content}");
    }
    // Formatting is not content: a tab stop past the limit is not worth a warning.
    let tab_stop = para(&nest(SDT, 150, "<w:pPr><w:tabs><w:tab/></w:tabs></w:pPr>"));
    assert!(text_and_warnings(package(&tab_stop, &[])).1.is_empty());
}

#[test]
fn sixty_four_nested_tables_read_whole_and_the_next_one_is_reported() {
    let link = para(&format!(r#"<w:hyperlink w:anchor="a">{R}</w:hyperlink>"#));
    for inner in [P.to_string(), link, nest(SDT, 1, P)] {
        let read = |n| {
            let bytes = package(&nest(TABLE, n, &inner), &[]);
            let (text, parts) = text_and_warnings(bytes.clone());
            let tables =
                on_small_stack(move || Document::open(&bytes).unwrap().report().stats.tables);
            (text, parts, tables)
        };
        assert_eq!(read(64), ("deep\nafter".to_string(), vec![], 64));
        let (text, parts, tables) = read(65);
        assert_eq!((text.trim(), tables), ("after", 64));
        assert_eq!(parts, ["word/document.xml"]);
    }
}

#[test]
fn generous_real_world_nesting_still_works_on_every_path() {
    for (label, body) in shapes(20).into_iter().chain(property_shapes(120)) {
        on_small_stack(move || {
            let bytes = package(&body, &[]);
            let mut document = Document::open(&bytes).unwrap_or_else(|e| panic!("{label}: {e}"));
            assert!(document.text().contains("deep"), "{label}: text lost");
            let _ = (
                document.to_markdown(),
                document.to_html(),
                document.report().to_json(),
            );
            assert_eq!(
                document.save().unwrap(),
                Document::open(&bytes).unwrap().save().unwrap()
            );
            Document::open(&rwml::try_write_docx(&document.model()).unwrap()).unwrap();
            #[cfg(feature = "render")]
            assert!(document.try_to_pdf().unwrap().starts_with(b"%PDF"));
            document.replace_body_text("after", "AFTER").unwrap();
        });
    }
}

#[test]
fn parts_the_body_depends_on_refuse_deep_markup() {
    let choices = nest(CHOICE, 2_000, "<w:b/>");
    for (part, kind, xml) in [
        (
            "numbering.xml",
            "numbering",
            format!("<w:numbering {NS}>{choices}</w:numbering>"),
        ),
        (
            "settings.xml",
            "settings",
            format!("<w:settings {NS}>{choices}</w:settings>"),
        ),
        (
            "commentsExtended.xml",
            "commentsExtended",
            format!("<w:commentsEx {NS}>{choices}</w:commentsEx>"),
        ),
        (
            "styles.xml",
            "styles",
            format!(
                r#"<w:styles {NS}><w:style w:type="paragraph" w:styleId="A"><w:rPr>{choices}</w:rPr></w:style></w:styles>"#
            ),
        ),
    ] {
        let message = format!("word/{part}: XML nesting exceeds 512 elements");
        assert_rejected(part, package("", &[(part, kind, xml)]), &message);
    }
}

#[test]
fn deep_markup_in_other_story_parts_leaves_the_body_readable() {
    let tables = nest(TABLE, 2_000, P);
    let header_ref = r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rId1"/></w:sectPr></w:pPr></w:p>"#;
    let footer_ref = &header_ref.replace("header", "footer");
    for (part, kind, body, xml) in [
        (
            "footnotes.xml",
            "footnotes",
            "",
            format!(
                r#"<w:footnotes {NS}><w:footnote w:id="1">{tables}</w:footnote></w:footnotes>"#
            ),
        ),
        (
            "endnotes.xml",
            "endnotes",
            "",
            format!(r#"<w:endnotes {NS}><w:endnote w:id="1">{tables}</w:endnote></w:endnotes>"#),
        ),
        (
            "comments.xml",
            "comments",
            "",
            format!(r#"<w:comments {NS}><w:comment w:id="1">{tables}</w:comment></w:comments>"#),
        ),
        (
            "header1.xml",
            "header",
            &header_ref.repeat(2), // two sections, one warning
            format!("<w:hdr {NS}>{tables}</w:hdr>"),
        ),
        (
            "footer1.xml",
            "footer",
            footer_ref,
            format!("<w:ftr {NS}>{tables}</w:ftr>"),
        ),
    ] {
        let bytes = package(body, &[(part, kind, xml)]);
        on_small_stack(move || {
            let mut document = Document::open(&bytes).unwrap();
            let warnings = document.content_warnings();
            assert_eq!(
                warnings,
                [ContentWarning::UnreadablePart {
                    part: format!("word/{part}"),
                    reason: "XML nesting exceeds 512 elements".into(),
                }]
            );
            assert!(warnings[0].to_string().contains("nesting"), "{part}");
            let text = document.text();
            assert!(text.contains("after") && !text.contains("deep"), "{part}");
            // Nothing else may follow the part's nesting, or damage it on save.
            assert_eq!(document.report().stats.tables, 0);
            document.replace_body_text("after", "AFTER").unwrap();
            let _ = document.replace_note_text("deep", "x");
            let _ = document.replace_header_footer_text("deep", "x");
            let _ = document.accept_all_revisions();
            let saved = Document::open(&document.save().unwrap()).unwrap();
            assert!(saved.text().contains("AFTER"), "{part}");
            assert_eq!(saved.content_warnings(), warnings, "{part}");
            assert!(Document::open(&document.to_docx()).is_ok(), "{part}");
            #[cfg(feature = "render")]
            assert!(document.try_to_pdf().unwrap().starts_with(b"%PDF"));
        });
    }
}

#[test]
fn over_depth_content_is_reported_for_every_part() {
    let tables = nest(TABLE, 70, P);
    let header_ref = r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rId1"/></w:sectPr></w:pPr></w:p>"#;
    let footer_ref = &header_ref.replace("header", "footer");
    for (part, kind, body, xml) in [
        (
            "footnotes.xml",
            "footnotes",
            "",
            format!(
                r#"<w:footnotes {NS}><w:footnote w:id="1">{tables}</w:footnote></w:footnotes>"#
            ),
        ),
        (
            "endnotes.xml",
            "endnotes",
            "",
            format!(r#"<w:endnotes {NS}><w:endnote w:id="1">{tables}</w:endnote></w:endnotes>"#),
        ),
        (
            "header1.xml",
            "header",
            &header_ref.repeat(2), // two sections, one warning
            format!("<w:hdr {NS}>{tables}</w:hdr>"),
        ),
        (
            "footer1.xml",
            "footer",
            footer_ref,
            format!("<w:ftr {NS}>{tables}</w:ftr>"),
        ),
    ] {
        let (text, parts) = text_and_warnings(package(body, &[(part, kind, xml)]));
        assert!(text.contains("after") && !text.contains("deep"), "{part}");
        assert_eq!(parts, [format!("word/{part}")]);
    }
    // Comment text is collected without recursion, so nothing is lost there.
    let comments =
        format!(r#"<w:comments {NS}><w:comment w:id="1">{tables}</w:comment></w:comments>"#);
    on_small_stack(move || {
        let document =
            Document::open(&package("", &[("comments.xml", "comments", comments)])).unwrap();
        assert_eq!(document.comments()[0].text.trim(), "deep");
        assert!(document.content_warnings().is_empty());
    });
}

#[test]
fn over_depth_warning_reaches_the_json_report() {
    let bytes = package(&nest(TABLE, 70, P), &[]);
    let json = on_small_stack(move || {
        let document = Document::open(&bytes).unwrap();
        document
            .report()
            .to_json_with_content_warnings(&document.content_warnings())
    });
    assert!(
        json.contains(r#""kind":"TooDeepPart""#) && json.contains(r#""part":"word/document.xml""#),
        "{json}"
    );
}

#[test]
fn many_unclosed_tags_count_as_nesting() {
    // Each missing end tag leaves one more element open for the rest of the part.
    let unclosed = |n: usize| "<w:p><w:r><w:t>line</w:t><w:br></w:r></w:p>".repeat(n);
    for n in [100, 300] {
        let bytes = package(&unclosed(n), &[]);
        let (lines, warnings) = on_small_stack(move || {
            let document = Document::open(&bytes).unwrap();
            let lines = document.text().matches("line").count();
            (lines, document.content_warnings())
        });
        assert!(lines >= n / 2, "{n}: {lines}");
        assert!(
            matches!(warnings[0], ContentWarning::MalformedPart { .. }),
            "{n}: {warnings:?}"
        );
    }
    assert_rejected(
        "unclosed tags",
        package(&unclosed(600), &[]),
        "word/document.xml: XML nesting exceeds 512 elements",
    );
}

#[test]
fn mismatched_end_tags_do_not_hide_later_nesting() {
    let body = format!("<w:p></w:q>{}", nest(TABLE, 20_000, P));
    assert_rejected(
        "mismatched end tag",
        package(&body, &[]),
        "word/document.xml: XML nesting exceeds 512 elements",
    );
}

#[test]
fn deep_field_expressions_keep_the_cached_result_and_are_reported() {
    let wrap =
        |open: &str, inner: &str, n: usize| format!("{}{inner}{}", open.repeat(n), ")".repeat(n));
    // A literal ")" on every level must not hide the nesting from the limit.
    let instructions = |n: usize| {
        vec![
            format!("= {}", wrap("(", "1", n)),
            format!("= {}", wrap("DEFINED(", "1", n)),
            format!("= {}", wrap("SUM(", "1", n)),
            format!("EQ {}", wrap(r"\x(", "1", n)),
            format!("EQ {}", wrap(r"\r(", "1", n)),
            format!("EQ {}", wrap(r"\a(", "1", n)),
            format!("EQ {}", wrap(r"\o(", "1", n)),
            format!("EQ {}", wrap(r"\b(", "1", n)),
            format!("EQ {}", wrap(r"\i(1,2,", "1", n)),
            format!("EQ {}", wrap(r"\d \fo2(", "1", n)),
            format!("EQ {}", wrap(r"\l(\),", "1", n)),
            format!("EQ {}", wrap(r"\l(&quot;)&quot;,", "1", n)),
            format!("EQ {}", wrap(r"\f(\),", "1", n)),
            format!("EQ {}", wrap(r"\s\up2(", "1", n)),
        ]
    };
    let read = |instruction: &str| {
        let field = format!(r#"<w:fldSimple w:instr="{instruction}">{R}</w:fldSimple>"#);
        let body = format!("<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", para(&field));
        on_small_stack(move || {
            let document = Document::open(&package(&body, &[])).unwrap();
            let unsupported = document.report().features.unsupported_field_kinds;
            (
                document.text(),
                unsupported.iter().map(|kind| kind.count).sum::<usize>(),
            )
        })
    };
    for instruction in instructions(3).into_iter().chain(instructions(64)) {
        let (text, unsupported) = read(&instruction);
        assert_ne!(text, "deep\nafter", "{instruction}: not evaluated");
        assert_eq!(unsupported, 0, "{instruction}");
    }
    for n in [65, 2_000] {
        for instruction in instructions(n) {
            let label = instruction.chars().take(24).collect::<String>();
            assert_eq!(
                read(&instruction),
                ("deep\nafter".to_string(), 1),
                "{label}"
            );
        }
    }
}

#[test]
fn literal_parentheses_do_not_count_as_eq_nesting() {
    let list = format!(r"EQ \l({})", vec![r"\("; 200].join(","));
    let body = para(&format!(
        r#"<w:fldSimple w:instr="{list}">{R}</w:fldSimple>"#
    ));
    let text = on_small_stack(move || rwml::extract_text(&package(&body, &[])).unwrap());
    assert_eq!(text.matches('(').count(), 200, "{text}");
}

#[test]
fn long_operator_chains_evaluate_without_recursion() {
    for (instruction, expected) in [
        (format!("= {}7", "-".repeat(50_000)), "7"),
        (format!("= 3{}", "^1".repeat(50_000)), "3"),
        ("= 2^3^2".to_string(), "512"),
        ("= -2^2".to_string(), "4"),
        (format!("= {}5{}", "(".repeat(64), ")".repeat(64)), "5"),
    ] {
        let body = para(&format!(
            r#"<w:fldSimple w:instr="{instruction}">{R}</w:fldSimple>"#
        ));
        let text = on_small_stack(move || rwml::extract_text(&package(&body, &[])).unwrap());
        assert_eq!(text, format!("{expected}\nafter"));
    }
}

#[test]
fn failing_nested_table_formulas_are_not_exponential() {
    // Each level used to be evaluated two or three times when its argument failed.
    // The work runs in its own thread so that a regression fails instead of hanging.
    for (open, close) in [("SUM(", ")"), ("IF(", ",1,1)")] {
        let expression = format!("{}nope{}", open.repeat(40), close.repeat(40));
        let field = format!(r#"<w:fldSimple w:instr="= {expression}">{R}</w:fldSimple>"#);
        let body = format!("<w:tbl><w:tr><w:tc>{}</w:tc></w:tr></w:tbl>", para(&field));
        let (done, result) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let document = Document::open(&package(&body, &[])).unwrap();
            let _ = done.send(document.fields()[0].kind.clone());
        });
        let kind = result
            .recv_timeout(Duration::from_secs(60))
            .unwrap_or_else(|error| panic!("{open}: {error}"));
        assert_eq!(kind, FieldKind::Dynamic("=".into()));
    }
}

#[test]
fn long_formulas_take_linear_time_at_every_depth() {
    // `DEFINED` used to read its argument again at each level, and a table formula
    // did so once more per level. The work runs in its own thread so that a
    // regression fails instead of hanging.
    let long = "1+".repeat(12_000) + "1";
    for (expression, expected) in [
        (nest(("DEFINED(", ")"), 60, "1+1"), "1"),
        (nest(("DEFINED(", ")"), 20, &long), "1"),
        // Too much text to read at every level, so the stored result stays.
        (nest(("DEFINED(", ")"), 60, &long), "deep"),
        (nest(("DEFINED(", ")"), 60, &format!("{long}+LEFT")), "deep"),
        (nest(("DEFINED(", ")"), 20_000, "1"), "deep"),
        ("DEFINED(".repeat(20_000), "deep"),
    ] {
        let field = format!(r#"<w:fldSimple w:instr="= {expression}">{R}</w:fldSimple>"#);
        for body in [para(&field), nest(TABLE, 1, &para(&field))] {
            let bytes = package(&body, &[]);
            let (done, result) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let _ = done.send(rwml::extract_text(&bytes).unwrap());
            });
            let text = result
                .recv_timeout(Duration::from_secs(60))
                .unwrap_or_else(|error| panic!("{} characters: {error}", expression.len()));
            assert_eq!(text, format!("{expected}\nafter"), "{}", expression.len());
        }
    }
}

/// `depth` nested tables around one paragraph with a link inside a content control.
fn nested_model(depth: usize) -> DocModel {
    let mut run = Run {
        text: "deep".into(),
        field: FieldRole::Hyperlink {
            url: "https://example.com/".into(),
        },
        ..Run::default()
    };
    run.content_control = Some(rwml::AuthoredContentControl {
        tag: Some("t".into()),
        ..Default::default()
    });
    let mut blocks = vec![Block::Paragraph(Paragraph {
        runs: vec![run],
        ..Paragraph::default()
    })];
    for _ in 0..depth {
        let cell = Cell {
            blocks,
            ..Cell::default()
        };
        blocks = vec![Block::Table(Table {
            rows: vec![Row { cells: vec![cell] }],
            ..Table::default()
        })];
    }
    DocModel {
        blocks,
        ..DocModel::default()
    }
}

#[test]
fn every_model_the_writer_accepts_reads_back_whole() {
    on_small_stack(|| {
        let written = rwml::try_write_docx(&nested_model(64)).unwrap();
        let document = Document::open(&written).unwrap();
        assert_eq!(document.text(), "deep");
        assert_eq!(document.report().stats.tables, 64);
        assert!(document.content_warnings().is_empty());
        // And once more from the model that was read.
        let again = rwml::try_write_docx(&document.model()).unwrap();
        assert_eq!(rwml::extract_text(&again).unwrap(), "deep");
    });
}

#[test]
fn models_built_too_deep_are_refused_by_the_writers() {
    on_small_stack(|| {
        let error = rwml::try_write_docx(&nested_model(65)).unwrap_err();
        assert!(
            matches!(&error, Error::Docx(text) if text == "document model: table nesting exceeds 64 levels")
        );
        assert!(rwml::write_docx(&nested_model(65)).is_empty());
        #[cfg(feature = "render")]
        {
            assert!(rwml::try_render_pdf(&nested_model(64)).is_ok());
            let error = rwml::try_render_pdf(&nested_model(65)).unwrap_err();
            assert!(
                matches!(&error, Error::Render(text) if text == "document model: table nesting exceeds 64 levels")
            );
        }
    });
}
