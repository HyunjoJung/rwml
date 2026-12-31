use super::{
    custom_xml_item_id, normalize_part, open, open_with_limits, parse_compatibility_mode,
    parse_default_tab_stop_pt, parse_document_id, parse_rels, toggle_on, COMPATIBILITY_MODE_URI,
    MAX_REL_RECORDS,
};
use super::{running_surface_distances_by_model_section, SectionHeaderFooter};
use crate::model::{Block, RunningSurfaceDistanceHints, SectionSetup};
use crate::DocumentLimits;

#[test]
fn part_lookup_matches_decoded_cp437_entry_names() {
    use std::io::Write;

    // zip 9 matches `by_name` on raw name bytes. A non-UTF-8 name decodes as
    // CP437, which is how `opc::Package::from_zip` keys the part, so the reader
    // must find the entry by that decoded name too.
    let mut zw = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    zw.start_file(
        "word/media/cafX.png",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zw.write_all(b"png").unwrap();
    let mut bytes = zw.finish().unwrap().into_inner();
    // Swap the placeholder for raw CP437 0x82 (U+00E9) in both headers; the name
    // stays without the UTF-8 flag because the original was ASCII.
    let needle = b"cafX.png";
    let positions: Vec<usize> = bytes
        .windows(needle.len())
        .enumerate()
        .filter(|(_, window)| *window == needle)
        .map(|(at, _)| at)
        .collect();
    assert_eq!(positions.len(), 2, "local and central header names");
    for at in positions {
        bytes[at + 3] = 0x82;
    }

    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes.as_slice())).unwrap();
    assert_eq!(
        zip.name_for_index(0).unwrap().unwrap(),
        "word/media/caf\u{e9}.png"
    );
    assert_eq!(
        super::part_bytes(&mut zip, "word/media/caf\u{e9}.png").as_deref(),
        Some(&b"png"[..])
    );
    assert_eq!(super::part_bytes(&mut zip, "word/media/cafe.png"), None);
    assert_eq!(
        super::part_bytes(&mut zip, "word/media/caf\u{e8}.png"),
        None
    );
}

#[cfg(feature = "render")]
#[test]
fn render_note_views_require_resolvable_part_ids() {
    use std::io::Write;

    let note = r#"<w:footnote w:id="9"><w:p><w:r><w:footnoteRef/><w:t>Note</w:t></w:r></w:p></w:footnote>"#;
    for (reference, notes, needed) in [
        ("", note.to_string(), false),
        (r#"<w:footnoteReference w:id="9"/>"#, String::new(), false),
        (r#"<w:footnoteReference w:id="9"/>"#, note.repeat(2), false),
        (r#"<w:footnoteReference w:id="9"/>"#, note.to_string(), true),
    ] {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, xml) in [
            ("word/document.xml", format!("<w:document><w:body><w:p><w:r><w:t>Body</w:t>{reference}</w:r></w:p></w:body></w:document>")),
            ("word/footnotes.xml", format!("<w:footnotes>{notes}</w:footnotes>")),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(xml.as_bytes()).unwrap();
        }
        let bytes = zip.finish().unwrap().into_inner();
        let document = super::open(&bytes).unwrap();
        assert_eq!(document.render_body.is_some(), needed);
        assert_eq!(document.render_notes.is_some(), needed);
    }
}

#[test]
fn toggle_on_accepts_case_insensitive_off_values() {
    assert!(!toggle_on(Some("FALSE".to_string())));
    assert!(!toggle_on(Some(" Off ".to_string())));
    assert!(!toggle_on(Some("0".to_string())));
    assert!(toggle_on(None));
    assert!(toggle_on(Some("true".to_string())));
}

/// The lenient reader path bounds how many relationships it collects
/// from one part, so a size-capped but record-stuffed `.rels` can't amplify memory.
#[test]
fn reader_rels_parse_is_bounded() {
    let mut s = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for i in 0..(MAX_REL_RECORDS + 1000) {
        s.push_str(&format!(r#"<Relationship Id="r{i}" Target="t{i}"/>"#));
    }
    s.push_str("</Relationships>");
    assert!(
        parse_rels(&s).len() <= MAX_REL_RECORDS,
        "reader rels not bounded"
    );
}

#[test]
fn reader_rels_trims_ooxml_values() {
    let rels = parse_rels(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id=" rLink " Target=" https://example.com/ " TargetMode=" External "/>
        </Relationships>"#,
    );
    assert_eq!(
        rels.get("rLink")
            .map(|(target, external)| (target.as_str(), *external)),
        Some(("https://example.com/", true))
    );
}

#[test]
fn parse_document_id_trims_ooxml_value() {
    let xml = r#"<w:settings xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml">
        <w14:docId w14:val=" 6ECD4467 "/>
    </w:settings>"#;
    assert_eq!(parse_document_id(xml).as_deref(), Some("6ECD4467"));

    let alternate_prefix =
        r#"<settings><m:docId xmlns:m="urn:any" m:val=" 6ECD4467 "/></settings>"#;
    assert_eq!(
        parse_document_id(alternate_prefix).as_deref(),
        Some("6ECD4467")
    );
}

#[test]
fn parse_compatibility_mode_defaults_to_word_2007() {
    let settings = |inner: &str| format!("<w:settings><w:compat>{inner}</w:compat></w:settings>");
    let with_uri = |uri: &str, value: &str| {
        format!(r#"<w:compatSetting w:name="compatibilityMode"{uri} w:val="{value}"/>"#)
    };
    let word = format!(r#" w:uri="{COMPATIBILITY_MODE_URI}""#);
    let mode = |value: &str| with_uri(&word, value);
    let other = r#"<w:compatSetting w:name="enableOpenTypeFeatures" w:val="1"/>"#;
    assert_eq!(
        parse_compatibility_mode(&settings(&format!("{other}{}", mode("15")))),
        15
    );
    assert_eq!(parse_compatibility_mode(&settings(&mode("14"))), 14);
    for missing in [
        settings(""),
        settings(other),
        settings(&mode("x")),
        settings(&mode(" 15 ")),
    ] {
        assert_eq!(parse_compatibility_mode(&missing), 12);
    }
    // Word ignores the setting without its own URI.
    for uri in ["", r#" w:uri="urn:other""#] {
        let foreign = with_uri(uri, "15");
        assert_eq!(parse_compatibility_mode(&settings(&foreign)), 12, "{uri}");
        let both = foreign + &mode("14");
        assert_eq!(parse_compatibility_mode(&settings(&both)), 14, "{uri}");
    }
}

#[test]
fn parse_default_tab_stop_pt_reads_positive_twips() {
    let xml = r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:defaultTabStop w:val=" 1440 "/></w:settings>"#;
    assert_eq!(parse_default_tab_stop_pt(xml), Some(72.0));
    assert_eq!(
        parse_default_tab_stop_pt(
            r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:defaultTabStop w:val="0"/></w:settings>"#
        ),
        None
    );
}

#[test]
fn running_surface_distances_align_break_sections_and_final_section() {
    let blocks = vec![
        Block::SectionBreak(SectionSetup::default()),
        Block::SectionBreak(SectionSetup::default()),
    ];
    let distances = |header_pt, footer_pt| SectionHeaderFooter {
        distances: RunningSurfaceDistanceHints {
            header_pt: Some(header_pt),
            footer_pt: Some(footer_pt),
        },
        ..SectionHeaderFooter::default()
    };
    let sections = vec![
        distances(10.0, 11.0),
        distances(20.0, 21.0),
        distances(30.0, 31.0),
    ];

    assert_eq!(
        running_surface_distances_by_model_section(&blocks, &sections),
        vec![
            RunningSurfaceDistanceHints {
                header_pt: Some(10.0),
                footer_pt: Some(11.0),
            },
            RunningSurfaceDistanceHints {
                header_pt: Some(20.0),
                footer_pt: Some(21.0),
            },
            RunningSurfaceDistanceHints {
                header_pt: Some(30.0),
                footer_pt: Some(31.0),
            },
        ]
    );
}

#[test]
fn custom_xml_item_id_trims_ooxml_value() {
    let xml = r#"<ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID=" {11111111-2222-3333-4444-555555555555} ">
        <ds:schemaRefs/>
    </ds:datastoreItem>"#;
    assert_eq!(
        custom_xml_item_id(xml).as_deref(),
        Some("{11111111-2222-3333-4444-555555555555}")
    );

    let blank = r#"<ds:datastoreItem xmlns:ds="http://schemas.openxmlformats.org/officeDocument/2006/customXml" ds:itemID=" "/>"#;
    assert_eq!(custom_xml_item_id(blank), None);
}

/// Relationship targets resolve relative to `word/` with `.`/`..`/
/// leading-`/` normalized per OPC URI rules (the reader was missing dot-segment ones).
#[test]
fn normalize_part_resolves_dot_segments() {
    assert_eq!(normalize_part("media/image1.png"), "word/media/image1.png");
    assert_eq!(
        normalize_part("/word/media/image1.png"),
        "word/media/image1.png"
    );
    assert_eq!(
        normalize_part("./media/image1.png"),
        "word/media/image1.png"
    );
    assert_eq!(
        normalize_part("../customXml/item1.xml"),
        "customXml/item1.xml"
    );
    assert_eq!(normalize_part("header1.xml"), "word/header1.xml");
}

fn minimal_docx_with_document_xml(document_xml: &str) -> Vec<u8> {
    use std::io::Write;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("[Content_Types].xml", options).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#,
        )
        .unwrap();
        zw.start_file("_rels/.rels", options).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
        )
        .unwrap();
        zw.start_file("word/document.xml", options).unwrap();
        zw.write_all(document_xml.as_bytes()).unwrap();
        zw.start_file("word/styles.xml", options).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1">
<w:name w:val="heading 1"/>
  </w:style>
</w:styles>"#,
        )
        .unwrap();
        zw.finish().unwrap();
    }
    cursor.into_inner()
}

#[test]
fn open_resolves_fields_with_deleted_and_fallback_markup_and_enforces_text_budget() {
    // Case 1: Deleted instrText inside active REF and STYLEREF fields.
    let del_instr_doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>SecretHeading</w:t></w:r></w:p>
<w:p>
  <w:bookmarkStart w:id="1" w:name="BmSecret"/>
  <w:r><w:t>SecretBookmarkValue</w:t></w:r>
  <w:bookmarkEnd w:id="1"/>
</w:p>
<w:p>
  <w:r><w:fldChar w:fldCharType="begin"/></w:r>
  <w:del w:id="2"><w:r><w:instrText>TITLE </w:instrText></w:r></w:del>
  <w:r><w:instrText>REF BmSecret</w:instrText></w:r>
  <w:r><w:fldChar w:fldCharType="separate"/></w:r>
  <w:r><w:t>stale_ref</w:t></w:r>
  <w:r><w:fldChar w:fldCharType="end"/></w:r>
</w:p>
<w:p>
  <w:r><w:fldChar w:fldCharType="begin"/></w:r>
  <w:del w:id="3"><w:r><w:instrText>HYPERLINK </w:instrText></w:r></w:del>
  <w:r><w:instrText>STYLEREF "Heading 1"</w:instrText></w:r>
  <w:r><w:fldChar w:fldCharType="separate"/></w:r>
  <w:r><w:t>stale_styleref</w:t></w:r>
  <w:r><w:fldChar w:fldCharType="end"/></w:r>
</w:p>
  </w:body>
</w:document>"#;
    let state = open(&minimal_docx_with_document_xml(del_instr_doc)).unwrap();
    assert_eq!(
        state.text,
        "SecretHeading\nSecretBookmarkValue\nSecretBookmarkValue\nSecretHeading"
    );
    assert_eq!(
        state.fields[0].computed_result.as_deref(),
        Some("SecretBookmarkValue")
    );
    assert_eq!(
        state.fields[1].computed_result.as_deref(),
        Some("SecretHeading")
    );

    // Case 2: Unselected mc:Fallback instrText inside an active REF field.
    let fallback_instr_doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
  <w:body>
<w:p>
  <w:bookmarkStart w:id="1" w:name="BmAlt"/>
  <w:r><w:t>AltBookmarkValue</w:t></w:r>
  <w:bookmarkEnd w:id="1"/>
</w:p>
<w:p>
  <w:r><w:fldChar w:fldCharType="begin"/></w:r>
  <mc:AlternateContent>
    <mc:Choice Requires="w14"/>
    <mc:Fallback><w:r><w:instrText>TITLE </w:instrText></w:r></mc:Fallback>
  </mc:AlternateContent>
  <w:r><w:instrText>REF BmAlt</w:instrText></w:r>
  <w:r><w:fldChar w:fldCharType="separate"/></w:r>
  <w:r><w:t>stale_alt</w:t></w:r>
  <w:r><w:fldChar w:fldCharType="end"/></w:r>
</w:p>
  </w:body>
</w:document>"#;
    let state = open(&minimal_docx_with_document_xml(fallback_instr_doc)).unwrap();
    assert_eq!(
        state.fields[0].computed_result.as_deref(),
        Some("AltBookmarkValue")
    );

    // Case 3: Deleted fldChar separate inside an active REF field.
    let del_sep_doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
<w:p>
  <w:bookmarkStart w:id="1" w:name="BmSep"/>
  <w:r><w:t>SepBookmarkValue</w:t></w:r>
  <w:bookmarkEnd w:id="1"/>
</w:p>
<w:p>
  <w:r><w:fldChar w:fldCharType="begin"/></w:r>
  <w:del w:id="2"><w:r><w:instrText>TITLE</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r></w:del>
  <w:r><w:instrText>REF BmSep</w:instrText></w:r>
  <w:r><w:fldChar w:fldCharType="separate"/></w:r>
  <w:r><w:t>stale_sep</w:t></w:r>
  <w:r><w:fldChar w:fldCharType="end"/></w:r>
</w:p>
  </w:body>
</w:document>"#;
    let state = open(&minimal_docx_with_document_xml(del_sep_doc)).unwrap();
    assert_eq!(state.text, "SepBookmarkValue\nSepBookmarkValue");
    assert_eq!(
        state.fields[0].computed_result.as_deref(),
        Some("SepBookmarkValue")
    );

    // Case 4: Standalone REF field inside `<w:del>` still resolves in revisions.
    let del_standalone_doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
<w:p>
  <w:bookmarkStart w:id="1" w:name="BmRev"/>
  <w:r><w:t>RevBookmarkValue</w:t></w:r>
  <w:bookmarkEnd w:id="1"/>
</w:p>
<w:p>
  <w:del w:id="2">
    <w:r><w:fldChar w:fldCharType="begin"/></w:r>
    <w:r><w:instrText>REF BmRev</w:instrText></w:r>
    <w:r><w:fldChar w:fldCharType="separate"/></w:r>
    <w:r><w:t>stale_rev</w:t></w:r>
    <w:r><w:fldChar w:fldCharType="end"/></w:r>
  </w:del>
</w:p>
  </w:body>
</w:document>"#;
    let state = open(&minimal_docx_with_document_xml(del_standalone_doc)).unwrap();
    assert_eq!(state.revisions.len(), 1);
    assert_eq!(state.revisions[0].text, "RevBookmarkValue");

    // Case 5: max_text_bytes REF expansion budget remains enforced when `<w:del>`
    // contains an earlier instrText inside the field.
    let payload = "X".repeat(80);
    let mut budget_doc = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
  <w:p><w:bookmarkStart w:id="1" w:name="HugeBm"/><w:r><w:t>{payload}</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>"#
    );
    for _ in 0..10 {
        budget_doc.push_str(
            r#"<w:p>
  <w:r><w:fldChar w:fldCharType="begin"/></w:r>
  <w:del w:id="2"><w:r><w:instrText>TITLE </w:instrText></w:r></w:del>
  <w:r><w:instrText>REF HugeBm</w:instrText></w:r>
  <w:r><w:fldChar w:fldCharType="separate"/></w:r>
  <w:r><w:t>a</w:t></w:r>
  <w:r><w:fldChar w:fldCharType="end"/></w:r>
</w:p>"#,
        );
    }
    budget_doc.push_str("</w:body></w:document>");
    let limits = DocumentLimits::for_default_open().with_max_text_bytes(200);
    let err = open_with_limits(&minimal_docx_with_document_xml(&budget_doc), &limits)
        .expect_err("REF expansion budget must reject oversized expansion");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
}

#[test]
fn open_ignores_deleted_alternate_content_sect_pr_page_size() {
    let doc_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
  <w:body>
<w:del w:id="1">
  <mc:AlternateContent>
    <mc:Choice Requires="w14"><w:p><w:pPr><w:sectPr><w:pgSz w:w="10000" w:h="10000"/></w:sectPr></w:pPr></w:p></mc:Choice>
    <mc:Fallback><w:p><w:pPr><w:sectPr><w:pgSz w:w="20000" w:h="20000"/></w:sectPr></w:pPr></w:p></mc:Fallback>
  </mc:AlternateContent>
</w:del>
<w:p><w:r><w:t>Body</w:t></w:r></w:p>
  </w:body>
</w:document>"#;
    let state = open(&minimal_docx_with_document_xml(doc_xml)).unwrap();
    assert_eq!(state.model.setup.page, crate::model::PageSetup::default());
}

#[test]
fn duplicate_xml_attributes_follow_first_wins_consistently() {
    use super::local;
    use quick_xml::events::Event;
    use quick_xml::Reader;
    let xml = r#"<w:root xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
        <w:elem w:val="first" w:val="second" w:num="12" w:num="99" w:flag="0" w:flag="1"/>
        <w:rFonts w:eastAsia="" w:eastAsia="SecondFont" w:ascii="FirstAscii" w:ascii="SecondAscii"/>
        <w:ind w:left="bad" w:left="720" w:right="240" w:right="960"/>
    </w:root>"#;
    let mut r = Reader::from_str(xml);
    let mut checked = 0usize;
    loop {
        match r.read_event() {
            Ok(Event::Empty(e)) => match local(e.name().as_ref()) {
                b"elem" => {
                    assert_eq!(super::attr_local_cow(&e, b"val").as_deref(), Some("first"));
                    assert_eq!(super::attr_local(&e, b"val").as_deref(), Some("first"));
                    assert_eq!(super::attr_u16(&e, b"num"), Some(12));
                    assert!(!super::attr_toggle(&e, b"flag"));
                    checked += 1;
                }
                b"rFonts" => {
                    let mut props = super::styles::RunProps::default();
                    super::styles::apply_run_props_child(&mut props, &e);
                    let mut cp = crate::model::CharProps::default();
                    props.apply_to(&mut cp);
                    // First `eastAsia=""` is empty -> falls back to first `ascii="FirstAscii"`.
                    assert_eq!(cp.font.as_deref(), Some("FirstAscii"));
                    checked += 1;
                }
                b"ind" => {
                    let mut layout = super::styles::ParagraphLayoutProps::default();
                    super::styles::apply_paragraph_layout_child(&mut layout, &e);
                    assert_eq!(super::attr_local_cow(&e, b"left").as_deref(), Some("bad"));
                    assert_eq!(super::attr_local_cow(&e, b"right").as_deref(), Some("240"));
                    checked += 1;
                }
                _ => {}
            },
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    assert_eq!(checked, 3);
}

#[test]
fn single_pass_package_preserves_noop_save_and_honors_skip_image_bytes() {
    use std::io::Write;
    // Minimal 1x1 PNG + padded media payload.
    let mut png = vec![
        0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90,
        0x77, 0x53, 0xDE,
    ];
    png.resize(32 * 1024, 0u8);
    let extra_part = b"<custom>preserve-exact-bytes</custom>";

    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        let opt = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("[Content_Types].xml", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Default Extension="png" ContentType="image/png"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
</Types>"#,
        )
        .unwrap();
        zw.start_file("_rels/.rels", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
        )
        .unwrap();
        zw.start_file("word/_rels/document.xml.rels", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdImg" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/>
</Relationships>"#,
        )
        .unwrap();
        zw.start_file("word/document.xml", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"
xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"
xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture">
  <w:body>
<w:p>
  <w:r><w:t>WithImage</w:t></w:r>
  <w:r><w:drawing><pic:blipFill><a:blip r:embed="rIdImg"/></pic:blipFill></w:drawing></w:r>
</w:p>
  </w:body>
</w:document>"#,
        )
        .unwrap();
        zw.start_file("word/media/image1.png", opt).unwrap();
        zw.write_all(&png).unwrap();
        zw.start_file("word/extra/custom.xml", opt).unwrap();
        zw.write_all(extra_part).unwrap();
        zw.finish().unwrap();
    }
    let docx_bytes = cursor.into_inner();

    // 1. Default open retains every part byte-exact on no-op save().
    let doc = crate::Document::open(&docx_bytes).unwrap();
    assert_eq!(doc.text(), "WithImage");
    let saved = doc.save().unwrap();
    let pkg_before = crate::opc::Package::from_zip(&docx_bytes).unwrap();
    let pkg_after = crate::opc::Package::from_zip(&saved).unwrap();
    for part in [
        "[Content_Types].xml",
        "_rels/.rels",
        "word/_rels/document.xml.rels",
        "word/document.xml",
        "word/media/image1.png",
        "word/extra/custom.xml",
    ] {
        assert_eq!(pkg_before.part(part), pkg_after.part(part), "part {part}");
    }

    // 2. skip_image_bytes(true) under tight max_decompressed_bytes skips media
    // decompression, preserves the image placeholder, and refuses save().
    let tight = crate::OpenOptions::new()
        .with_max_decompressed_bytes(8 * 1024)
        .with_skip_image_bytes(true)
        .open(&docx_bytes)
        .expect("skip_image_bytes must succeed under tight decompression budget");
    assert_eq!(tight.text(), "WithImage");
    let save_err = tight
        .save()
        .expect_err("save must fail when image bytes were skipped");
    assert!(save_err.to_string().contains("skip_image_bytes"));
}

#[test]
fn case_collision_zip_entries_deterministically_select_first_entry() {
    use std::io::Write;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        let opt = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("[Content_Types].xml", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
</Types>"#,
        )
        .unwrap();
        zw.start_file("_rels/.rels", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
        )
        .unwrap();
        zw.start_file("WORD/DOCUMENT.XML", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>FIRST_ENTRY</w:t></w:r></w:p></w:body>
</w:document>"#,
        )
        .unwrap();
        zw.start_file("Word/Document.xml", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body><w:p><w:r><w:t>SECOND_ENTRY</w:t></w:r></w:p></w:body>
</w:document>"#,
        )
        .unwrap();
        zw.finish().unwrap();
    }
    let docx_bytes = cursor.into_inner();
    for _ in 0..20 {
        let pkg = crate::opc::Package::from_zip(&docx_bytes).unwrap();
        assert_eq!(
            pkg.canonical_part_name_ref("word/document.xml"),
            Some("WORD/DOCUMENT.XML")
        );
        let doc = crate::Document::open(&docx_bytes).unwrap();
        assert_eq!(doc.text(), "FIRST_ENTRY");
    }
}

#[test]
fn skip_image_bytes_never_skips_main_document_or_xml_targeted_by_rel_image() {
    use std::io::Write;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut zw = zip::ZipWriter::new(&mut cursor);
        let opt = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("[Content_Types].xml", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"#,
        )
        .unwrap();
        zw.start_file("_rels/.rels", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"#,
        )
        .unwrap();
        zw.start_file("word/_rels/document.xml.rels", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rIdStyles" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
  <Relationship Id="rIdBad1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="document.xml"/>
  <Relationship Id="rIdBad2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="styles.xml"/>
</Relationships>"#,
        )
        .unwrap();
        zw.start_file("word/styles.xml", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style>
</w:styles>"#,
        )
        .unwrap();
        zw.start_file("word/document.xml", opt).unwrap();
        zw.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
<w:p>
  <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
  <w:r><w:t>Hello</w:t></w:r>
</w:p>
  </w:body>
</w:document>"#,
        )
        .unwrap();
        zw.finish().unwrap();
    }
    let docx_bytes = cursor.into_inner();
    let doc = crate::OpenOptions::new()
        .with_skip_image_bytes(true)
        .open(&docx_bytes)
        .expect("skip_image_bytes must never skip document.xml or styles.xml");
    assert_eq!(doc.text(), "Hello");
    assert!(doc.to_markdown().contains("# Hello"));
}
