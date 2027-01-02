//! Limits on content that the model holds once per use although the package stores it
//! once: headers and footers shared by sections, pictures and charts. Also the limit on the
//! cells that table formulas read.

use std::io::{Read, Write};

use super::pictures::TEST_MAX_TOTAL_MEDIA;
use crate::model::{for_each_image_mut, RepeatLimits, SectionSetup, TEST_REPEAT_LIMITS};
use crate::tests::tiny_png as png;
use crate::util::work::{during, Work};
use crate::{Block, Chart, ChartSeries, ContentWarning, DocModel, Document};

const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const NAMESPACES: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing""#;

fn paragraph(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn picture(id: &str) -> String {
    format!(
        r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/><a:graphic><a:blip r:embed="{id}"/></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}

fn section(references: &str) -> String {
    format!("<w:p><w:pPr><w:sectPr>{references}</w:sectPr></w:pPr></w:p>")
}

fn relationships(items: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut xml = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for (id, kind, target) in items {
        xml.push_str(&format!(
            r#"<Relationship Id="{id}" Type="{RELATIONSHIPS}/{kind}" Target="{target}"/>"#
        ));
    }
    xml.push_str("</Relationships>");
    xml.into_bytes()
}

fn package(body: &str, rels: &[(&str, &str, &str)], parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let types = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let document = format!("<w:document {NAMESPACES}><w:body>{body}</w:body></w:document>");
    let fixed = [
        ("[Content_Types].xml", types.as_bytes().to_vec()),
        (
            "_rels/.rels",
            relationships(&[("rId1", "officeDocument", "word/document.xml")]),
        ),
        ("word/document.xml", document.into_bytes()),
        ("word/_rels/document.xml.rels", relationships(rels)),
    ];
    for (name, bytes) in fixed.iter().chain(parts) {
        zip.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn header(content: &str) -> Vec<u8> {
    format!("<w:hdr {NAMESPACES}>{content}</w:hdr>").into_bytes()
}

/// `sections` sections that all refer to one header part holding a line and a logo.
fn letters(sections: usize) -> Vec<u8> {
    let reference = r#"<w:headerReference w:type="default" r:id="rIdH"/>"#;
    let body: String = (0..sections)
        .map(|index| paragraph(&format!("Letter {index}")) + &section(reference))
        .collect();
    package(
        &(body + &paragraph("End")),
        &[("rIdH", "header", "header1.xml")],
        &[
            (
                "word/header1.xml",
                header(&(paragraph("Letterhead") + &picture("rIdP"))),
            ),
            (
                "word/_rels/header1.xml.rels",
                relationships(&[("rIdP", "image", "media/logo.png")]),
            ),
            ("word/media/logo.png", png()),
        ],
    )
}

fn section_headers(model: &DocModel) -> Vec<&[Block]> {
    model
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::SectionBreak(SectionSetup { header, .. }) => Some(header.as_slice()),
            _ => None,
        })
        .collect()
}

/// Whether each picture of `blocks` has its bytes.
fn filled_pictures(blocks: &[Block]) -> Vec<bool> {
    let mut filled = Vec::new();
    for_each_image_mut(&mut blocks.to_vec(), &mut |image| {
        if let Some(bytes) = &image.bytes {
            assert_eq!(*bytes, png());
        }
        filled.push(image.bytes.is_some());
    });
    filled
}

fn with_limits<T>(header_footer: usize, pictures: usize, run: impl FnOnce() -> T) -> T {
    let before = TEST_REPEAT_LIMITS.replace(RepeatLimits {
        header_footer,
        pictures,
        charts: usize::MAX,
    });
    let result = run();
    TEST_REPEAT_LIMITS.set(before);
    result
}

fn json(document: &Document) -> String {
    document
        .report()
        .to_json_with_content_warnings(&document.content_warnings())
}

/// The converted file opens and says the same as `document`, with a note in place of each
/// picture that has no bytes.
fn assert_converts(document: &Document, missing_pictures: usize) {
    let text = Document::open(&document.to_docx()).unwrap().main_text();
    let note = "[rwml image placeholder: bytes unavailable]";
    assert_eq!(text.matches(note).count(), missing_pictures);
    assert_eq!(text.replace(note, "").trim(), document.main_text().trim());
    #[cfg(feature = "render")]
    assert!(document.try_to_pdf().unwrap().starts_with(b"%PDF"));
}

#[test]
fn a_missing_picture_has_the_same_note_in_a_header_as_in_the_body() {
    let mut model = Document::open(&letters(1)).unwrap().model();
    let Block::SectionBreak(setup) = &mut model.blocks[1] else {
        panic!("a section break follows the letter");
    };
    for_each_image_mut(&mut setup.header, &mut |image| image.bytes = None);
    let shown = setup.header.clone();
    model.blocks.extend(shown);
    let converted = Document::open(&crate::write_docx(&model)).unwrap();
    let note = "[rwml image placeholder: bytes unavailable]";
    assert_eq!(converted.main_text().matches(note).count(), 1);
    assert_eq!(converted.header_text().matches(note).count(), 1);
}

#[test]
fn sections_that_share_a_header_part_read_it_once() {
    let bytes = letters(20);
    let (read, document) = during(Work::HeaderFooterParts, || Document::open(&bytes).unwrap());
    assert_eq!(read, 1);
    let model = document.model();
    let headers = section_headers(&model);
    assert_eq!(headers.len(), 20);
    assert!(!headers[0].is_empty());
    assert!(headers.iter().all(|header| *header == headers[0]));
}

#[test]
fn a_large_mail_merge_keeps_every_header_and_logo() {
    let document = Document::open(&letters(600)).unwrap();
    assert_eq!(document.content_warnings(), []);
    let model = document.model();
    let headers = section_headers(&model);
    assert_eq!(headers.len(), 600);
    assert!(headers
        .iter()
        .all(|header| filled_pictures(header) == [true]));
}

#[test]
fn sections_over_the_header_limit_are_reported() {
    let bytes = letters(6);
    let unlimited = Document::open(&bytes).unwrap();
    let document = with_limits(0, usize::MAX, || Document::open(&bytes).unwrap());

    let model = document.model();
    let headers = section_headers(&model);
    assert_eq!(headers[0], section_headers(&unlimited.model())[0]);
    assert!(headers[1..].iter().all(|header| header.is_empty()));
    // Five more sections that end in a break, and the last one of the document.
    let warning = ContentWarning::OmittedRepeatedHeadersFooters { sections: 6 };
    assert!(warning
        .to_string()
        .starts_with("6 section(s) lack a header"));
    assert_eq!(document.content_warnings(), [warning]);
    assert!(json(&document).contains(r#""kind":"OmittedRepeatedHeadersFooters","sections":6"#));
    assert_eq!(document.main_text(), unlimited.main_text());
    assert_converts(&document, 0);
}

#[test]
fn pictures_over_the_repeat_limit_are_reported() {
    let bytes = package(
        &(picture("rIdP").repeat(5) + &paragraph("text")),
        &[("rIdP", "image", "media/logo.png")],
        &[("word/media/logo.png", png())],
    );
    let size = png().len();

    let (copied, document) = during(Work::PictureBytes, || Document::open(&bytes).unwrap());
    assert_eq!(copied, 5 * size);
    assert_eq!(filled_pictures(&document.model().blocks), [true; 5]);
    assert_eq!(document.content_warnings(), []);

    let (copied, document) = during(Work::PictureBytes, || {
        with_limits(usize::MAX, 2 * size + 1, || Document::open(&bytes).unwrap())
    });
    assert_eq!(copied, 3 * size);
    assert_eq!(
        filled_pictures(&document.model().blocks),
        [true, true, true, false, false]
    );
    let warning = ContentWarning::OmittedPictures { count: 2 };
    assert!(warning.to_string().starts_with("2 picture(s) are missing"));
    assert_eq!(document.content_warnings(), [warning]);
    assert!(json(&document).contains(r#""kind":"OmittedPictures","count":2"#));
    assert_converts(&document, 2);
}

#[test]
fn pictures_over_the_document_total_are_reported() {
    let rels: Vec<_> = ["rId1", "rId2"]
        .into_iter()
        .zip(["media/a.png", "media/b.png"])
        .map(|(id, target)| (id, "image", target))
        .collect();
    let bytes = package(
        &(picture("rId1") + &picture("rId2")),
        &rels,
        &[("word/media/a.png", png()), ("word/media/b.png", png())],
    );
    let before = TEST_MAX_TOTAL_MEDIA.replace(png().len() as u64);
    let document = Document::open(&bytes).unwrap();
    TEST_MAX_TOTAL_MEDIA.set(before);
    assert_eq!(filled_pictures(&document.model().blocks), [true, false]);
    assert_eq!(
        document.content_warnings(),
        [ContentWarning::OmittedPictures { count: 1 }]
    );
    assert_converts(&document, 1);
}

#[test]
fn pictures_after_the_document_total_are_told_apart() {
    let targets = ["a.png", "b.png", "c.png", "d.png", "e.wmf"];
    let targets = targets.map(|name| format!("media/{name}"));
    let ids = ["rId1", "rId2", "rId3", "rId4", "rId5"];
    let rels: Vec<_> = (ids.iter().zip(&targets))
        .map(|(id, target)| (*id, "image", target.as_str()))
        .collect();
    // `c.png` is not in the package and `e.wmf` holds no picture rwml can read.
    let parts = [0, 1, 3, 4].map(|index| {
        let bytes = if index == 4 { b"none".to_vec() } else { png() };
        (format!("word/{}", targets[index]), bytes)
    });
    let parts = parts
        .each_ref()
        .map(|(name, bytes)| (name.as_str(), bytes.clone()));
    let bytes = package(&ids.map(picture).concat(), &rels, &parts);

    let model = Document::open(&bytes).unwrap().model();
    assert_eq!(filled_pictures(&model.blocks), [true; 3]);

    let before = TEST_MAX_TOTAL_MEDIA.replace(png().len() as u64);
    let document = Document::open(&bytes).unwrap();
    TEST_MAX_TOTAL_MEDIA.set(before);
    assert_eq!(
        document.content_warnings(),
        [
            ContentWarning::UnreadablePart {
                part: "word/media/c.png".into(),
                reason: "the part is missing from the file".into(),
            },
            ContentWarning::UnreadablePart {
                part: "word/media/e.wmf".into(),
                reason: "corrupt or undecodable metafile data".into(),
            },
            ContentWarning::OmittedPictures { count: 2 },
        ]
    );
    let mut described = model.blocks.clone();
    for (index, (block, limited)) in described
        .iter_mut()
        .zip(document.model().blocks)
        .enumerate()
    {
        if index > 0 {
            for_each_image_mut(std::slice::from_mut(block), &mut |image| image.bytes = None);
        }
        assert_eq!(*block, limited, "only the bytes are missing");
    }
}

/// A body, two footnotes and an endnote that show the same picture, and a header shared by
/// all sections.
fn notes_with_pictures() -> Vec<u8> {
    let run = |id: &str| picture(id).replace("<w:p>", "").replace("</w:p>", "");
    let reference = |kind: &str, id: usize| {
        format!(
            r#"<w:p><w:r><w:t>See</w:t></w:r><w:r><w:{kind}Reference w:id="{id}"/></w:r></w:p>"#
        )
    };
    let notes = |kind: &str, count: usize| {
        let notes: String = (1..=count)
            .map(|id| {
                format!(
                    r#"<w:{kind} w:id="{id}"><w:p><w:r><w:{kind}Ref/></w:r><w:r><w:t>Note {id}</w:t></w:r>{}</w:p></w:{kind}>"#,
                    run("rIdN")
                )
            })
            .collect();
        format!("<w:{kind}s {NAMESPACES}>{notes}</w:{kind}s>").into_bytes()
    };
    let shared = r#"<w:headerReference w:type="default" r:id="rIdH"/>"#;
    let body = [
        picture("rIdP"),
        reference("footnote", 1),
        section(shared),
        reference("footnote", 2),
        picture("rIdP"),
        section(shared),
        reference("endnote", 1),
    ]
    .concat();
    let logo = |id| relationships(&[(id, "image", "media/logo.png")]);
    package(
        &body,
        &[
            ("rIdP", "image", "media/logo.png"),
            ("rIdH", "header", "header1.xml"),
            ("rIdF", "footnotes", "footnotes.xml"),
            ("rIdE", "endnotes", "endnotes.xml"),
        ],
        &[
            ("word/header1.xml", header(&picture("rIdL"))),
            ("word/_rels/header1.xml.rels", logo("rIdL")),
            ("word/footnotes.xml", notes("footnote", 2)),
            ("word/_rels/footnotes.xml.rels", logo("rIdN")),
            ("word/endnotes.xml", notes("endnote", 1)),
            ("word/_rels/endnotes.xml.rels", logo("rIdN")),
            ("word/media/logo.png", png()),
        ],
    )
}

#[test]
fn the_versions_of_a_document_with_notes_share_one_copy_of_each_picture() {
    let bytes = notes_with_pictures();
    let size = png().len();
    let (copied, document) = during(Work::PictureBytes, || Document::open(&bytes).unwrap());
    // Two in the body, one per note, and one per section, the last one included.
    assert_eq!(copied, (2 + 3 + 3) * size);
    assert_eq!(document.content_warnings(), []);

    let media = |bytes: &[u8]| {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
        let mut media = 0;
        for index in 0..zip.len() {
            let mut file = zip.by_index(index).unwrap();
            if file.name().unwrap().starts_with("word/media/") {
                let mut content = Vec::new();
                file.read_to_end(&mut content).unwrap();
                assert_eq!(content, png());
                media += 1;
            }
        }
        media
    };
    let converted = document.to_docx();
    // The converted sections share one header part again.
    assert_eq!(media(&converted), 2 + 3 + 1);
    let converted = Document::open(&converted).unwrap();
    assert_eq!(converted.notes().len(), 3);
    assert_eq!(converted.main_text(), document.main_text());

    #[cfg(feature = "render")]
    {
        let Some((body, notes)) = document.docx_render_blocks() else {
            panic!("not a .docx");
        };
        assert_eq!(filled_pictures(&body), [true; 2]);
        assert_eq!(filled_pictures(&notes), [true; 3]);
        let sections = |blocks: &[Block]| {
            let sections = blocks
                .iter()
                .filter(|block| matches!(block, Block::SectionBreak(_)));
            sections.cloned().collect::<Vec<_>>()
        };
        assert_eq!(sections(&body), sections(&document.model().blocks));
        assert!(document.try_to_pdf().unwrap().starts_with(b"%PDF"));
    }

    let limited = with_limits(usize::MAX, 3 * size, || Document::open(&bytes).unwrap());
    assert_eq!(
        limited.content_warnings(),
        [ContentWarning::OmittedPictures { count: 4 }]
    );
    assert_eq!(media(&limited.to_docx()), 4);
    #[cfg(feature = "render")]
    assert!(limited.try_to_pdf().unwrap().starts_with(b"%PDF"));
}

#[test]
fn charts_over_the_repeat_limit_are_reported() {
    let chart = Chart {
        title: Some("Sales".to_string()),
        categories: vec!["North".to_string(), "South".to_string()],
        series: vec![ChartSeries {
            name: "2026".to_string(),
            values: vec![1.0, 2.0],
            ..ChartSeries::default()
        }],
        ..Chart::default()
    };
    let part = {
        let model = DocModel {
            blocks: vec![Block::Chart(chart)],
            ..DocModel::default()
        };
        let mut zip =
            zip::ZipArchive::new(std::io::Cursor::new(crate::write_docx(&model))).unwrap();
        let mut part = Vec::new();
        let mut file = zip.by_name("word/charts/chart1.xml").unwrap();
        file.read_to_end(&mut part).unwrap();
        part
    };
    let drawing = |alt: usize| {
        format!(
            r#"<w:p><w:r><w:drawing><wp:inline><wp:extent cx="952500" cy="952500"/><wp:docPr id="1" name="c" descr="chart {alt}"/><a:graphic><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="rIdC{}"/></a:graphic></wp:inline></w:drawing></w:r></w:p>"#,
            alt % 2
        )
    };
    let bytes = package(
        &((0..5).map(drawing).collect::<String>() + &paragraph("text")),
        &[
            ("rIdC0", "chart", "charts/chart1.xml"),
            ("rIdC1", "chart", "charts/chart1.xml"),
        ],
        &[("word/charts/chart1.xml", part)],
    );
    let charts = |document: &Document| {
        let blocks = document.model().blocks;
        let charts = blocks.into_iter().filter_map(|block| match block {
            Block::Chart(chart) => Some(chart),
            _ => None,
        });
        charts.collect::<Vec<_>>()
    };

    let document = Document::open(&bytes).unwrap();
    assert_eq!(document.content_warnings(), []);
    let all = charts(&document);
    assert_eq!(all.len(), 5);
    for (index, chart) in all.iter().enumerate() {
        assert_eq!(chart.title.as_deref(), Some("Sales"));
        assert_eq!(chart.categories, ["North", "South"]);
        assert_eq!(chart.series, all[0].series);
        assert_eq!(chart.alt, Some(format!("chart {index}")));
        assert_eq!(chart.width_px, Some(100));
    }

    let size = crate::util::debug_size(&Chart {
        width_px: None,
        height_px: None,
        alt: None,
        ..all[0].clone()
    });
    let before = TEST_REPEAT_LIMITS.get();
    TEST_REPEAT_LIMITS.set(RepeatLimits {
        charts: 2 * size,
        ..before
    });
    let document = Document::open(&bytes).unwrap();
    TEST_REPEAT_LIMITS.set(before);
    let limited = charts(&document);
    assert_eq!(limited[..3], all[..3]);
    for (limited, chart) in limited[3..].iter().zip(&all[3..]) {
        let without_data = Chart {
            title: None,
            categories: Vec::new(),
            series: Vec::new(),
            ..chart.clone()
        };
        assert_eq!(*limited, without_data);
    }
    let warning = ContentWarning::OmittedCharts { count: 2 };
    assert!(warning
        .to_string()
        .starts_with("2 chart(s) lack their data"));
    assert_eq!(document.content_warnings(), [warning]);
    assert!(json(&document).contains(r#""kind":"OmittedCharts","count":2"#));
    assert_converts(&document, 0);
}

#[test]
fn a_formula_over_the_cell_limit_keeps_its_stored_result() {
    let sums = vec!["SUM(A1:ALL1)"; 1_100].join("+");
    let field = |instruction: &str, complex: bool| {
        let stored = "<w:r><w:t>stored</w:t></w:r>";
        if complex {
            let mark = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
            format!(
                "{}<w:r><w:instrText>{instruction}</w:instrText></w:r>{}{stored}{}",
                mark("begin"),
                mark("separate"),
                mark("end")
            )
        } else {
            format!(r#"<w:fldSimple w:instr="{instruction}">{stored}</w:fldSimple>"#)
        }
    };
    let cell = |content: &str| format!("<w:tc><w:p>{content}</w:p></w:tc>");
    let numbers = cell("<w:r><w:t>1</w:t></w:r>").repeat(1_000);
    for complex in [false, true] {
        let formulas = cell(&field(&format!("= DEFINED({sums})"), complex))
            + &cell(&field("= DEFINED(SUM(A1:B1))", complex));
        let body = format!("<w:tbl><w:tr>{numbers}</w:tr><w:tr>{formulas}</w:tr></w:tbl>");
        let document = Document::open(&package(&body, &[], &[])).unwrap();
        assert!(
            document.main_text().trim_end().ends_with("stored\t1"),
            "{complex}"
        );
        let report = json(&document);
        assert!(
            report.contains(r#""kind":"UnsupportedFieldEvaluation""#),
            "{report}"
        );
        let fields = document.fields();
        assert_eq!(fields[0].result, "stored");
        assert_eq!(fields[0].computed_result, None);
        assert_eq!(fields[1].computed_result.as_deref(), Some("1"));

        // The same table in a shape.
        let shape = format!(
            r#"<w:p><w:r><w:drawing><wp:anchor><wp:extent cx="9525" cy="9525"/><a:graphic><w:txbxContent>{body}</w:txbxContent></a:graphic></wp:anchor></w:drawing></w:r></w:p>"#
        );
        let document = Document::open(&package(&shape, &[], &[])).unwrap();
        let shapes = document.floating_shapes();
        let text = shapes[0].text.as_deref().unwrap().trim_end();
        assert!(
            text.ends_with("stored\n1"),
            "{complex}: {}",
            &text[text.len() - 20..]
        );
    }
}
