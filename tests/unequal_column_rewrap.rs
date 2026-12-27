#![cfg(all(feature = "docx", feature = "render"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;

use rwml::Document;

fn unequal_column_docx() -> Vec<u8> {
    docx_with_columns(
        r#"<w:p><w:r><w:t>seed</w:t><w:br w:type="column"/></w:r></w:p>
        <w:p><w:r><w:t>alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu</w:t></w:r></w:p>"#,
    )
}

fn docx_with_columns(paragraphs: &str) -> Vec<u8> {
    let document_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        PARAGRAPHS
        <w:sectPr>
            <w:pgSz w:w="4400" w:h="2400"/>
            <w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/>
            <w:cols w:num="2" w:equalWidth="0">
                <w:col w:w="1200" w:space="400"/>
                <w:col w:w="2000"/>
            </w:cols>
        </w:sectPr>
    </w:body></w:document>"#
        .replace("PARAGRAPHS", paragraphs);
    let mut out = Vec::new();
    {
        let cursor = std::io::Cursor::new(&mut out);
        let mut zip = zip::ZipWriter::new(cursor);
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in [
            (
                "[Content_Types].xml",
                r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
            ),
            (
                "_rels/.rels",
                r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
            ),
            (
                "word/_rels/document.xml.rels",
                r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#,
            ),
            ("word/document.xml", document_xml.as_str()),
        ] {
            zip.start_file(name, options).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
    out
}

#[test]
fn opened_docx_rewraps_a_paragraph_for_its_wider_target_column() {
    let document = Document::open(&unequal_column_docx()).expect("fixture opens");
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    let layout = document
        .layout_pages_with_fonts(&fonts)
        .expect("fixture lays out");
    let pdf = document
        .try_to_pdf_with_fonts(&fonts)
        .expect("fixture renders");

    assert_eq!(layout.pages, 1);
    assert_eq!(layout.block_pages, [Some(1), Some(1)]);
    assert!(pdf.starts_with(b"%PDF-"));
    assert_eq!(
        pdf,
        document
            .try_to_pdf_with_fonts(&fonts)
            .expect("rerender is deterministic")
    );
}

/// Without widow control a paragraph is wrapped again where it enters the wider
/// column. A dropped empty paragraph above it does not change that.
#[test]
fn an_empty_paragraph_above_does_not_stop_the_rewrap() {
    const LOOSE: &str = r#"<w:pPr><w:widowControl w:val="0"/></w:pPr>"#;
    let render = |blank: &str| {
        let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi \
                    omicron pi rho sigma tau upsilon phi chi psi omega";
        let docx = docx_with_columns(&format!(
            "<w:p>{LOOSE}<w:r><w:t>seed</w:t></w:r></w:p>{blank}<w:p>{LOOSE}<w:r><w:t>{text}</w:t></w:r></w:p>"
        ));
        let fonts = [rwml_fonts::noto_sans_kr_subset().to_vec()];
        let document = Document::open(&docx).expect("fixture opens");
        document
            .try_to_pdf_with_fonts(&fonts)
            .expect("fixture renders")
    };
    let expected = render("");
    assert_eq!(render("<w:p/>"), expected);
    assert_eq!(render(&format!("<w:p>{LOOSE}</w:p>")), expected);
}

#[test]
fn fixed_font_pdf_preserves_opened_unequal_column_hints() {
    let document = Document::open(&unequal_column_docx()).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let rendered = document
        .try_to_pdf_with_fixed_fonts_and_report(&fonts)
        .unwrap();
    let model_only =
        rwml::try_render_pdf_with_fixed_fonts_and_report(&document.model(), &fonts).unwrap();

    assert_eq!(rendered.report.pages, 1);
    assert_eq!(
        rendered.report.pages,
        document.layout_pages_with_fonts(&fonts).unwrap().pages
    );
    assert_ne!(
        rendered.pdf, model_only.pdf,
        "source-only column hints must reach PDF layout"
    );
    assert_eq!(
        rendered.pdf,
        document
            .try_to_pdf_with_fixed_fonts_and_report(&fonts)
            .unwrap()
            .pdf
    );
}
