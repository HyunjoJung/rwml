use super::{
    custom_xml_item_id, normalize_part, parse_compatibility_mode, parse_default_tab_stop_pt,
    parse_document_id, parse_rels, toggle_on, COMPATIBILITY_MODE_URI, MAX_REL_RECORDS,
};
use super::{running_surface_distances_by_model_section, SectionHeaderFooter};
use crate::model::{Block, RunningSurfaceDistanceHints, SectionSetup};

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
