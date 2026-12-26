#![cfg(all(feature = "docx", feature = "render"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;

use rwml::Document;

fn docx_fixture(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let cursor = std::io::Cursor::new(&mut out);
        let mut zip = zip::ZipWriter::new(cursor);
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in parts {
            zip.start_file(*name, options).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }
    out
}

fn note_pagination_docx(seed_line_twips: u32, note_properties: &str, note_text: &str) -> Vec<u8> {
    let footnotes = format!(
        r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
            <w:footnote w:id="1"><w:p><w:pPr>{note_properties}<w:spacing w:line="200" w:lineRule="exact"/></w:pPr>
                <w:r>{note_text}</w:r>
            </w:p></w:footnote>
        </w:footnotes>"#
    );
    docx_fixture(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdFoot" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            &format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:pPr><w:spacing w:line="{seed_line_twips}" w:lineRule="exact"/></w:pPr><w:r><w:t>seed</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="2000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
            </w:body></w:document>"#
            ),
        ),
        ("word/footnotes.xml", &footnotes),
    ])
}

fn note_boundary_docx(body: &str, notes: &str) -> Vec<u8> {
    let document = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            {body}
            <w:sectPr><w:pgSz w:w="4400" w:h="2000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
        </w:body></w:document>"#
    );
    let footnotes = format!(
        r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            {notes}
        </w:footnotes>"#
    );
    docx_fixture(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdFoot" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#,
        ),
        ("word/document.xml", &document),
        ("word/footnotes.xml", &footnotes),
    ])
}

fn protected_note_table_xml(
    nested: bool,
    keep_lines: bool,
    cant_split: bool,
    line_spacing: &str,
) -> String {
    let pagination = if keep_lines {
        "<w:keepLines/>"
    } else {
        r#"<w:keepLines w:val="off"/>"#
    };
    let row_pagination = if cant_split {
        "<w:trPr><w:cantSplit/></w:trPr>"
    } else {
        r#"<w:trPr><w:cantSplit w:val="off"/></w:trPr>"#
    };
    let protected_table = format!(
        r#"<w:tbl><w:tr>{row_pagination}<w:tc>
            <w:p><w:pPr>{pagination}<w:widowControl w:val="off"/>{line_spacing}</w:pPr>
                <w:r><w:t>one</w:t><w:br/><w:t>two</w:t><w:br/><w:t>three</w:t></w:r>
            </w:p>
        </w:tc></w:tr></w:tbl>"#
    );
    if nested {
        format!(r#"<w:tbl><w:tr><w:tc>{protected_table}<w:p/></w:tc></w:tr></w:tbl>"#)
    } else {
        protected_table
    }
}

fn note_table_pagination_docx(
    nested: bool,
    keep_lines: bool,
    cant_split: bool,
    line_spacing: &str,
) -> Vec<u8> {
    let table = protected_note_table_xml(nested, keep_lines, cant_split, line_spacing);
    let footnotes = format!(
        r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote>
            <w:footnote w:id="1">{table}
                <w:p><w:pPr><w:widowControl w:val="off"/></w:pPr><w:r><w:t>after</w:t></w:r></w:p>
            </w:footnote>
        </w:footnotes>"#
    );
    docx_fixture(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdFoot" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:pPr><w:spacing w:line="480"/></w:pPr><w:r><w:t>seed</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="2000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
            </w:body></w:document>"#,
        ),
        ("word/footnotes.xml", &footnotes),
    ])
}

fn mixed_endnote_table_pagination_docx(keep_lines: bool, cant_split: bool) -> Vec<u8> {
    // Keep the seed at 11pt so this fixture isolates note-table sidecar alignment
    // from the font metrics used by automatic line spacing.
    let table = protected_note_table_xml(false, keep_lines, cant_split, "");
    let footnotes = r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:footnote w:id="1"><w:p><w:r><w:t>footnote prefix</w:t></w:r></w:p></w:footnote>
    </w:footnotes>"#;
    let endnotes = format!(
        r#"<w:endnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:endnote w:id="2">{table}
                <w:p><w:pPr><w:widowControl w:val="off"/></w:pPr><w:r><w:t>after</w:t></w:r></w:p>
            </w:endnote>
        </w:endnotes>"#
    );
    docx_fixture(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/><Override PartName="/word/endnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdFoot" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/><Relationship Id="rIdEnd" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes" Target="endnotes.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:pPr><w:spacing w:line="220" w:lineRule="exact"/></w:pPr><w:r><w:t>seed</w:t></w:r><w:r><w:footnoteReference w:id="1"/><w:endnoteReference w:id="2"/></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="2000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
            </w:body></w:document>"#,
        ),
        ("word/footnotes.xml", footnotes),
        ("word/endnotes.xml", &endnotes),
    ])
}

fn mixed_note_boundary_docx() -> Vec<u8> {
    docx_fixture(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/footnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml"/><Override PartName="/word/endnotes.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdDoc" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdFoot" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/><Relationship Id="rIdEnd" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes" Target="endnotes.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:pPr><w:spacing w:line="600" w:lineRule="exact"/></w:pPr><w:r><w:t>seed</w:t><w:footnoteReference w:id="1"/><w:endnoteReference w:id="2"/></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="2000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
            </w:body></w:document>"#,
        ),
        (
            "word/footnotes.xml",
            r#"<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:id="1"><w:p><w:pPr><w:keepNext/><w:spacing w:line="200" w:lineRule="exact"/><w:widowControl w:val="off"/></w:pPr><w:r><w:t>footnote</w:t></w:r></w:p></w:footnote></w:footnotes>"#,
        ),
        (
            "word/endnotes.xml",
            r#"<w:endnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:endnote w:id="2"><w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/><w:widowControl w:val="off"/></w:pPr><w:r><w:t>endnote</w:t></w:r></w:p></w:endnote></w:endnotes>"#,
        ),
    ])
}

#[test]
fn opened_docx_render_applies_keep_next_within_one_note() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let body = r#"<w:p><w:pPr><w:spacing w:line="800" w:lineRule="exact"/></w:pPr>
        <w:r><w:t>seed</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r>
    </w:p>"#;
    let baseline_notes = r#"<w:footnote w:id="1">
        <w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/><w:widowControl w:val="off"/></w:pPr><w:r><w:t>heading</w:t></w:r></w:p>
        <w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/><w:widowControl w:val="off"/></w:pPr><w:r><w:t>detail</w:t></w:r></w:p>
    </w:footnote>"#;
    let kept_notes = baseline_notes.replacen(
        r#"<w:spacing w:line="200" w:lineRule="exact"/>"#,
        r#"<w:keepNext/><w:spacing w:line="200" w:lineRule="exact"/>"#,
        1,
    );
    let baseline = Document::open(&note_boundary_docx(body, baseline_notes))
        .expect("baseline note fixture opens");
    let kept =
        Document::open(&note_boundary_docx(body, &kept_notes)).expect("kept note fixture opens");

    assert_eq!(baseline.model(), kept.model());
    let baseline_layout = baseline
        .layout_pages_with_fonts(&fonts)
        .expect("baseline note layout succeeds");
    let kept_layout = kept
        .layout_pages_with_fonts(&fonts)
        .expect("kept note layout succeeds");
    assert_eq!(baseline_layout.block_pages, vec![Some(1), Some(1), Some(2)]);
    assert_eq!(kept_layout.block_pages, vec![Some(1), Some(2), Some(2)]);
    assert_eq!(kept_layout.pages, 2);
}

#[test]
fn opened_docx_render_stops_body_keep_next_at_the_note_boundary() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let body = r#"<w:p><w:pPr><w:spacing w:line="600" w:lineRule="exact"/></w:pPr><w:r><w:t>intro</w:t></w:r></w:p>
        <w:p><w:pPr><w:keepNext/><w:spacing w:line="200" w:lineRule="exact"/><w:widowControl w:val="off"/></w:pPr>
            <w:r><w:t>anchor</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r>
        </w:p>"#;
    let notes = r#"<w:footnote w:id="1"><w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/><w:widowControl w:val="off"/></w:pPr><w:r><w:t>note</w:t></w:r></w:p></w:footnote>"#;
    let document = Document::open(&note_boundary_docx(body, notes)).expect("note fixture opens");

    let layout = document
        .layout_pages_with_fonts(&fonts)
        .expect("note layout succeeds");
    assert_eq!(layout.block_pages, vec![Some(1), Some(1), Some(2)]);
    assert_eq!(layout.pages, 2);
}

#[test]
fn opened_docx_render_stops_keep_next_between_note_entries() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let body = r#"<w:p><w:pPr><w:spacing w:line="800" w:lineRule="exact"/></w:pPr>
        <w:r><w:t>seed</w:t></w:r><w:r><w:footnoteReference w:id="1"/><w:footnoteReference w:id="2"/></w:r>
    </w:p>"#;
    let notes = r#"<w:footnote w:id="1"><w:p><w:pPr><w:keepNext/><w:spacing w:line="200" w:lineRule="exact"/><w:widowControl w:val="off"/></w:pPr><w:r><w:t>first</w:t></w:r></w:p></w:footnote>
        <w:footnote w:id="2"><w:p><w:pPr><w:spacing w:line="200" w:lineRule="exact"/><w:widowControl w:val="off"/></w:pPr><w:r><w:t>second</w:t></w:r></w:p></w:footnote>"#;
    let document = Document::open(&note_boundary_docx(body, notes)).expect("note fixture opens");

    let layout = document
        .layout_pages_with_fonts(&fonts)
        .expect("note layout succeeds");
    assert_eq!(layout.block_pages, vec![Some(1), Some(1), Some(2)]);
    assert_eq!(layout.pages, 2);
}

#[test]
fn opened_docx_render_stops_keep_next_between_footnotes_and_endnotes() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let document = Document::open(&mixed_note_boundary_docx()).expect("mixed note fixture opens");

    let layout = document
        .layout_pages_with_fonts(&fonts)
        .expect("mixed note layout succeeds");
    assert_eq!(layout.block_pages, vec![Some(1), Some(1), Some(2)]);
    assert_eq!(layout.pages, 2);
}

#[test]
fn opened_docx_render_consumes_real_note_keep_lines() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let note_text = "<w:t>one</w:t><w:br/><w:t>two</w:t><w:br/><w:t>three</w:t>";
    let baseline = Document::open(&note_pagination_docx(
        800,
        r#"<w:widowControl w:val="off"/>"#,
        note_text,
    ))
    .expect("baseline note fixture opens");
    let kept = Document::open(&note_pagination_docx(
        800,
        r#"<w:keepLines/><w:widowControl w:val="off"/>"#,
        note_text,
    ))
    .expect("keep-lines note fixture opens");

    assert_eq!(
        baseline.model(),
        kept.model(),
        "note pagination controls must remain outside the public model"
    );
    let baseline_layout = baseline
        .layout_pages_with_fonts(&fonts)
        .expect("baseline note layout succeeds");
    let kept_layout = kept
        .layout_pages_with_fonts(&fonts)
        .expect("keep-lines note layout succeeds");

    assert_eq!(baseline_layout.block_pages, vec![Some(1), Some(1)]);
    assert_eq!(kept_layout.block_pages, vec![Some(1), Some(2)]);
    assert_eq!(kept_layout.pages, 2);
    let kept_pdf = kept
        .try_to_pdf_with_fonts(&fonts)
        .expect("keep-lines note PDF renders");
    assert_ne!(
        baseline
            .try_to_pdf_with_fonts(&fonts)
            .expect("baseline note PDF renders"),
        kept_pdf
    );
    assert_eq!(
        kept_pdf,
        kept.try_to_pdf_with_fonts(&fonts)
            .expect("keep-lines note PDF rerenders")
    );
}

#[test]
fn opened_docx_render_consumes_real_note_widow_control() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let note_text =
        "<w:t>one</w:t><w:br/><w:t>two</w:t><w:br/><w:t>three</w:t><w:br/><w:t>four</w:t>";
    let disabled = Document::open(&note_pagination_docx(
        360,
        r#"<w:widowControl w:val="off"/>"#,
        note_text,
    ))
    .expect("widow-off note fixture opens");
    let enabled = Document::open(&note_pagination_docx(360, "<w:widowControl/>", note_text))
        .expect("widow-on note fixture opens");

    assert_eq!(
        disabled.model(),
        enabled.model(),
        "note widow control must remain outside the public model"
    );
    let disabled_layout = disabled
        .layout_pages_with_fonts(&fonts)
        .expect("widow-off note layout succeeds");
    let enabled_layout = enabled
        .layout_pages_with_fonts(&fonts)
        .expect("widow-on note layout succeeds");
    assert_eq!(disabled_layout.block_pages, vec![Some(1), Some(1)]);
    assert_eq!(enabled_layout.block_pages, vec![Some(1), Some(1)]);
    assert_eq!(disabled_layout.pages, 2);
    assert_eq!(enabled_layout.pages, 2);

    let disabled_pdf = disabled
        .try_to_pdf_with_fonts(&fonts)
        .expect("widow-off note PDF renders");
    let enabled_pdf = enabled
        .try_to_pdf_with_fonts(&fonts)
        .expect("widow-on note PDF renders");
    assert_ne!(disabled_pdf, enabled_pdf);
    assert_eq!(
        enabled_pdf,
        enabled
            .try_to_pdf_with_fonts(&fonts)
            .expect("widow-on note PDF rerenders")
    );
}

#[test]
fn opened_docx_render_consumes_note_table_cell_keep_lines() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let baseline = Document::open(&note_table_pagination_docx(false, false, false, ""))
        .expect("baseline note-table fixture opens");
    let kept = Document::open(&note_table_pagination_docx(false, true, false, ""))
        .expect("keep-lines note-table fixture opens");

    assert_eq!(baseline.model(), kept.model());
    let baseline_pages = baseline
        .layout_pages_with_fonts(&fonts)
        .expect("baseline note table lays out")
        .pages;
    let kept_pages = kept
        .layout_pages_with_fonts(&fonts)
        .expect("kept note table lays out")
        .pages;
    assert_eq!((baseline_pages, kept_pages), (2, 3));
}

#[test]
fn opened_docx_render_consumes_note_table_row_cant_split() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let baseline = Document::open(&note_table_pagination_docx(false, false, false, ""))
        .expect("baseline note-table fixture opens");
    let kept = Document::open(&note_table_pagination_docx(false, false, true, ""))
        .expect("cant-split note-table fixture opens");

    assert_eq!(baseline.model(), kept.model());
    let baseline_pages = baseline
        .layout_pages_with_fonts(&fonts)
        .expect("baseline note table lays out")
        .pages;
    let kept_pages = kept
        .layout_pages_with_fonts(&fonts)
        .expect("cant-split note table lays out")
        .pages;
    assert_eq!((baseline_pages, kept_pages), (2, 3));
}

#[test]
fn opened_docx_render_consumes_nested_note_table_pagination() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let baseline = Document::open(&note_table_pagination_docx(true, false, false, ""))
        .expect("baseline nested note-table fixture opens");
    let kept = Document::open(&note_table_pagination_docx(true, true, false, ""))
        .expect("keep-lines nested note-table fixture opens");
    let unsplit = Document::open(&note_table_pagination_docx(true, false, true, ""))
        .expect("cant-split nested note-table fixture opens");

    assert_eq!(baseline.model(), kept.model());
    assert_eq!(baseline.model(), unsplit.model());
    let pages = |document: &Document| {
        document
            .layout_pages_with_fonts(&fonts)
            .expect("nested note table lays out")
            .pages
    };
    assert_eq!((pages(&baseline), pages(&kept), pages(&unsplit)), (2, 3, 3));
}

#[test]
fn opened_docx_render_keeps_endnote_table_sidecars_aligned_after_footnotes() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let baseline = Document::open(&mixed_endnote_table_pagination_docx(false, false))
        .expect("mixed baseline fixture opens");
    let kept = Document::open(&mixed_endnote_table_pagination_docx(true, false))
        .expect("mixed keep-lines fixture opens");
    let unsplit = Document::open(&mixed_endnote_table_pagination_docx(false, true))
        .expect("mixed cant-split fixture opens");

    assert_eq!(baseline.model(), kept.model());
    assert_eq!(baseline.model(), unsplit.model());
    let pages = |document: &Document| {
        document
            .layout_pages_with_fonts(&fonts)
            .expect("mixed note fixture lays out")
            .pages
    };
    assert_eq!((pages(&baseline), pages(&kept), pages(&unsplit)), (2, 3, 3));
    let render = |document: &Document| {
        document
            .try_to_pdf_with_fonts(&fonts)
            .expect("mixed note fixture renders")
    };
    let baseline_pdf = render(&baseline);
    assert_ne!(baseline_pdf, render(&kept));
    assert_ne!(baseline_pdf, render(&unsplit));
}

#[test]
fn opened_docx_render_consumes_note_table_cell_absolute_line_spacing() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let baseline = Document::open(&note_table_pagination_docx(false, false, false, ""))
        .expect("baseline note-table fixture opens");
    let exact = Document::open(&note_table_pagination_docx(
        false,
        false,
        false,
        r#"<w:spacing w:line="100" w:lineRule="exact"/>"#,
    ))
    .expect("exact-spacing note-table fixture opens");

    assert_eq!(baseline.model(), exact.model());
    let baseline_pdf = baseline
        .try_to_pdf_with_fonts(&fonts)
        .expect("baseline note table renders");
    let exact_pdf = exact
        .try_to_pdf_with_fonts(&fonts)
        .expect("exact-spacing note table renders");
    assert_ne!(baseline_pdf, exact_pdf);
    assert_eq!(
        exact_pdf,
        exact
            .try_to_pdf_with_fonts(&fonts)
            .expect("exact-spacing note table rerenders")
    );
}
