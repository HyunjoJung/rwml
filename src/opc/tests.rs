use super::*;

fn nested_metadata(root: &str, namespace: &str, depth: usize) -> String {
    assert!(depth > 0);
    let mut xml = format!(r#"<{root} xmlns="{namespace}">"#);
    for level in 1..depth {
        if level == 1 {
            xml.push_str(r#"<x:n xmlns:x="urn:rwml:test">"#);
        } else {
            xml.push_str("<x:n>");
        }
    }
    for _ in 1..depth {
        xml.push_str("</x:n>");
    }
    xml.push_str(&format!("</{root}>"));
    xml
}

#[test]
fn namespace_declaration_flood_is_bounded() {
    fn flooded_root(name: &str, namespace: &str) -> String {
        let mut xml = format!(r#"<{name} xmlns="{namespace}""#);
        for index in 0..MAX_NAMESPACE_DECLARATIONS_PER_ELEMENT {
            xml.push_str(&format!(r#" xmlns:n{index}="urn:n{index}""#));
        }
        xml.push_str("/>");
        xml
    }

    let content_types = flooded_root("Types", CT_NS);
    let content_types_error = parse_content_types(content_types.as_bytes())
        .expect_err("namespace declaration flood must be rejected")
        .to_string();
    assert!(
        content_types_error.contains("namespace bindings"),
        "unexpected content-types error: {content_types_error}"
    );

    let relationships = flooded_root("Relationships", REL_NS);
    let relationships_error = parse_rels(relationships.as_bytes())
        .expect_err("namespace declaration flood must be rejected")
        .to_string();
    assert!(
        relationships_error.contains("namespace bindings"),
        "unexpected relationships error: {relationships_error}"
    );
}

#[test]
fn opc_xml_depth_cap_accepts_exact_limit_and_rejects_next_level() {
    let content_types_at_cap = nested_metadata("Types", CT_NS, MAX_OPC_XML_DEPTH);
    let content_types_at_cap_result = parse_content_types(content_types_at_cap.as_bytes());
    assert!(
        content_types_at_cap_result.is_ok(),
        "[Content_Types].xml at the exact depth cap must parse: {content_types_at_cap_result:?}"
    );
    let content_types_over_cap = nested_metadata("Types", CT_NS, MAX_OPC_XML_DEPTH + 1);
    let content_types_error = parse_content_types(content_types_over_cap.as_bytes())
        .expect_err("[Content_Types].xml over the depth cap must be rejected")
        .to_string();
    assert!(
        content_types_error.contains("XML nesting exceeds 128 elements"),
        "unexpected content-types depth error: {content_types_error}"
    );

    let relationships_at_cap = nested_metadata("Relationships", REL_NS, MAX_OPC_XML_DEPTH);
    let relationships_at_cap_result = parse_rels(relationships_at_cap.as_bytes());
    assert!(
        relationships_at_cap_result.is_ok(),
        ".rels at the exact depth cap must parse: {relationships_at_cap_result:?}"
    );
    let relationships_over_cap = nested_metadata("Relationships", REL_NS, MAX_OPC_XML_DEPTH + 1);
    let relationships_error = parse_rels(relationships_over_cap.as_bytes())
        .expect_err(".rels over the depth cap must be rejected")
        .to_string();
    assert!(
        relationships_error.contains("XML nesting exceeds 128 elements"),
        "unexpected relationships depth error: {relationships_error}"
    );
}

#[test]
fn over_depth_metadata_is_read_only_and_no_op_preserved() {
    let content_types = nested_metadata("Types", CT_NS, MAX_OPC_XML_DEPTH + 1);
    let relationships = nested_metadata("Relationships", REL_NS, MAX_OPC_XML_DEPTH + 1);
    let zip = build_zip(&[
        (CONTENT_TYPES, content_types.as_bytes()),
        ("_rels/.rels", relationships.as_bytes()),
    ]);

    let package = Package::from_zip(&zip)
        .expect("over-depth metadata must remain readable for raw passthrough");
    assert!(
        package.is_meta_lossy(),
        "over-depth metadata must make the package read-only"
    );
    let saved = package
        .to_zip()
        .expect("a no-op save must preserve over-depth metadata");
    let saved_parts = part_set(&saved);
    assert_eq!(
        saved_parts.get(CONTENT_TYPES).map(Vec::as_slice),
        Some(content_types.as_bytes()),
        "no-op save changed raw [Content_Types].xml bytes"
    );
    assert_eq!(
        saved_parts.get("_rels/.rels").map(Vec::as_slice),
        Some(relationships.as_bytes()),
        "no-op save changed raw .rels bytes"
    );
}

/// A `.rels` / `[Content_Types].xml` packing more records than the cap
/// is rejected rather than amplified into the heap. (Cap lowered for the test;
/// production uses `MAX_META_RECORDS`.)
#[test]
fn oversized_opc_metadata_is_rejected() {
    set_test_max_meta(4);
    let mut rels = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for i in 0..6 {
        rels.push_str(&format!(
            r#"<Relationship Id="rId{i}" Type="t" Target="x"/>"#
        ));
    }
    rels.push_str("</Relationships>");
    let rels_res = parse_rels(rels.as_bytes());

    let mut ct = String::from(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    );
    for i in 0..6 {
        ct.push_str(&format!(r#"<Override PartName="/p{i}" ContentType="x"/>"#));
    }
    ct.push_str("</Types>");
    let ct_res = parse_content_types(ct.as_bytes());

    // Exactly the cap (4) must parse — only cap+1 is rejected.
    let mut exact = String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    for i in 0..4 {
        exact.push_str(&format!(
            r#"<Relationship Id="rId{i}" Type="t" Target="x"/>"#
        ));
    }
    exact.push_str("</Relationships>");
    let exact_res = parse_rels(exact.as_bytes());
    set_test_max_meta(MAX_META_RECORDS);

    assert!(rels_res.is_err(), "oversized .rels not rejected");
    assert!(ct_res.is_err(), "oversized [Content_Types] not rejected");
    assert_eq!(
        exact_res.map(|v| v.len()).ok(),
        Some(4),
        "exactly-the-cap records must parse"
    );
}

/// A real package from the crate's own writer, used as a round-trip fixture.
fn sample_docx() -> Vec<u8> {
    use crate::model::{Block, DocModel, ParaProps, Paragraph, Run};
    let model = DocModel {
        blocks: vec![Block::Paragraph(Paragraph {
            props: ParaProps {
                heading_level: Some(1),
                ..ParaProps::default()
            },
            runs: vec![Run {
                text: "본문 hello".to_string(),
                ..Run::default()
            }],
        })],
        ..DocModel::default()
    };
    crate::write_docx(&model)
}

fn part_set(bytes: &[u8]) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut z = ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut m = std::collections::BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let n = f.name().unwrap().into_owned();
        let mut b = Vec::new();
        f.read_to_end(&mut b).unwrap();
        m.insert(n, b);
    }
    m
}

#[test]
fn roundtrip_preserves_every_part_byte_for_byte() {
    let orig = sample_docx();
    let pkg = Package::from_zip(&orig).expect("open");
    let out = pkg.to_zip().expect("save");
    let a = part_set(&orig);
    let b = part_set(&out);
    assert_eq!(
        a.keys().collect::<Vec<_>>(),
        b.keys().collect::<Vec<_>>(),
        "part set changed"
    );
    for (name, abytes) in &a {
        assert_eq!(
            abytes, &b[name],
            "part {name} not byte-stable on no-op round-trip"
        );
    }
}

#[test]
fn parses_content_types_and_rels_and_seeds_allocator() {
    let pkg = Package::from_zip(&sample_docx()).unwrap();
    assert!(pkg.part("word/document.xml").is_some());
    assert!(pkg.part("[Content_Types].xml").is_some());
    // The document part is related to the package root.
    assert!(
        !pkg.rels_for("").is_empty() || !pkg.rels_for("word/document.xml").is_empty(),
        "no rels parsed"
    );
    // Allocator never collides with an existing id.
    let mut pkg = pkg;
    let existing: std::collections::HashSet<String> = pkg
        .rels
        .values()
        .flat_map(|v| v.iter().map(|r| r.id.clone()))
        .collect();
    for _ in 0..5 {
        let id = pkg.alloc_rid();
        assert!(!existing.contains(&id), "alloc collided with {id}");
    }
}

#[test]
fn set_part_reuses_matching_default_and_survives_roundtrip() {
    let mut pkg = Package::from_zip(&sample_docx()).unwrap();
    pkg.set_part("word/custom.xml", b"<x/>".to_vec(), Some("application/xml"));
    let out = pkg.to_zip().unwrap();
    let reopened = Package::from_zip(&out).unwrap();
    assert_eq!(
        reopened.part("word/custom.xml").as_deref(),
        Some(&b"<x/>"[..])
    );
    assert!(reopened.part_has_content_type("word/custom.xml"));
    assert!(
        !reopened
            .part("[Content_Types].xml")
            .map(|b| String::from_utf8_lossy(&b).contains("/word/custom.xml"))
            .unwrap_or(false),
        "matching Default should avoid a redundant Override"
    );
}

#[test]
fn add_related_part_allocates_rid_and_rels() {
    let mut pkg = Package::from_zip(&sample_docx()).unwrap();
    let before = pkg.rels_for("word/document.xml").len();
    let rid = pkg.add_related_part(
        "word/document.xml",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
        "word/media/imageZ.png",
        Some("image/png"),
        vec![1, 2, 3],
    );
    assert!(rid.starts_with("rId"));
    let after = pkg.rels_for("word/document.xml");
    assert_eq!(after.len(), before + 1);
    assert!(after
        .iter()
        .any(|r| r.id == rid && r.target == "media/imageZ.png"));
}

#[test]
fn garbage_bytes_error_not_panic() {
    assert!(Package::from_zip(&[1, 2, 3, 4]).is_err());
    assert!(Package::from_zip(b"PK\x03\x04not a zip").is_err());
}

/// Malformed OPC metadata attributes (duplicate names) are rejected,
/// not silently parsed as a partial graph.
#[test]
fn malformed_metadata_attributes_rejected() {
    let dup_ct = r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" Extension="xml" ContentType="application/xml"/></Types>"#;
    assert!(parse_content_types(dup_ct.as_bytes()).is_err());
    let dup_rel = r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Id="r1" Type="t" Target="x"/></Relationships>"#;
    assert!(parse_rels(dup_rel.as_bytes()).is_err());
    // The well-formed controls still parse (with the mandatory `rels` Default present).
    assert!(parse_content_types(
        br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#
    )
    .is_ok());
    assert!(parse_rels(
        br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="r1" Type="t" Target="x"/></Relationships>"#
    )
    .is_ok());
}

#[test]
fn metadata_record_elements_must_be_empty() {
    let ct_child = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/xml"><Foreign/></Override></Types>"#;
    assert!(
        parse_content_types(ct_child).is_err(),
        "non-empty Override must make content types read-only"
    );
    let rel_child = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="t" Target="x"><Foreign/></Relationship></Relationships>"#;
    assert!(
        parse_rels(rel_child).is_err(),
        "non-empty Relationship must make rels read-only"
    );
    let ct_decl = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"><?xml version="1.0"?></Default></Types>"#;
    assert!(
        parse_content_types(ct_decl).is_err(),
        "XML declaration inside Default must make content types read-only"
    );
    let rel_decl = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="t" Target="x"><?xml version="1.0"?></Relationship></Relationships>"#;
    assert!(
        parse_rels(rel_decl).is_err(),
        "XML declaration inside Relationship must make rels read-only"
    );
    assert!(parse_content_types(
        br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#
    )
    .is_ok());
    assert!(parse_rels(
        br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="t" Target="x"/></Relationships>"#
    )
    .is_ok());
}

/// CRC-32 (IEEE) for hand-building ZIP fixtures.
fn zip_crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= u32::from(b);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (!(crc & 1)).wrapping_add(1));
        }
    }
    !crc
}

/// Build a minimal stored-method ZIP from `(name, data)` entries, in order, with
/// correct CRCs/sizes — including duplicate names, which `ZipWriter` refuses to emit.
fn build_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut local, mut cd, mut offs) = (Vec::new(), Vec::new(), Vec::new());
    for (name, data) in entries {
        offs.push(local.len() as u32);
        let crc = zip_crc32(data);
        local.extend_from_slice(&[0x50, 0x4b, 0x03, 0x04]);
        local.extend_from_slice(&20u16.to_le_bytes());
        local.extend_from_slice(&[0u8; 8]); // flags, method, time, date
        local.extend_from_slice(&crc.to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(data.len() as u32).to_le_bytes());
        local.extend_from_slice(&(name.len() as u16).to_le_bytes());
        local.extend_from_slice(&0u16.to_le_bytes());
        local.extend_from_slice(name.as_bytes());
        local.extend_from_slice(data);
    }
    let cd_off = local.len() as u32;
    for ((name, data), off) in entries.iter().zip(&offs) {
        cd.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&20u16.to_le_bytes());
        cd.extend_from_slice(&[0u8; 8]); // flags, method, time, date
        cd.extend_from_slice(&zip_crc32(data).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(data.len() as u32).to_le_bytes());
        cd.extend_from_slice(&(name.len() as u16).to_le_bytes());
        cd.extend_from_slice(&[0u8; 8]); // extra, comment, disk, internal-attrs
        cd.extend_from_slice(&0u32.to_le_bytes()); // external attrs
        cd.extend_from_slice(&off.to_le_bytes());
        cd.extend_from_slice(name.as_bytes());
    }
    let (cd_size, n) = (cd.len() as u32, entries.len() as u16);
    let mut out = local;
    out.extend_from_slice(&cd);
    out.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
    out.extend_from_slice(&[0u8; 4]); // disk numbers
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(&cd_size.to_le_bytes());
    out.extend_from_slice(&cd_off.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes()); // comment len
    out
}

/// Duplicate part names (invalid OPC, not constructible via ZipWriter)
/// collapse to a single deterministic entry — the one the ZIP reader exposes (the
/// `zip` crate keeps the last value for a duplicate name) — both on open and re-emit.
#[test]
fn duplicate_part_names_collapse_deterministically() {
    let ct = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;
    let zip = build_zip(&[
        ("[Content_Types].xml", ct),
        ("word/document.xml", b"FIRST"),
        ("word/document.xml", b"SECOND"),
    ]);
    let pkg = Package::from_zip(&zip).unwrap();
    assert!(!pkg.is_meta_lossy());
    // The `zip` crate collapses a duplicate name to its LAST central-directory value;
    // the package keeps exactly that one and re-emits a single matching entry. (Pinned
    // to current `zip` semantics so a future change in dedup behavior is caught.)
    let kept = pkg.part("word/document.xml").unwrap();
    assert_eq!(
        kept, b"SECOND",
        "duplicate name should resolve to the last value"
    );
    let out = pkg.to_zip().unwrap();
    let parts = part_set(&out);
    assert_eq!(
        parts.get("word/document.xml").map(|v| v.as_slice()),
        Some(kept.as_slice()),
        "re-emit must keep exactly the opened occurrence"
    );
    // And it is a SINGLE entry (the duplicate is collapsed, not re-emitted twice).
    let mut z = ZipArchive::new(std::io::Cursor::new(out)).unwrap();
    let count = (0..z.len())
        .filter(|&i| z.by_index(i).unwrap().name().unwrap() == "word/document.xml")
        .count();
    assert_eq!(count, 1, "duplicate part re-emitted more than once");
}

/// Semantically-malformed metadata (conflicting duplicate content-type
/// records, a `rels` Default with the wrong type, duplicate relationship Ids) is
/// rejected by the parser (→ `meta_lossy`, read-only) — not treated as editable.
#[test]
fn conflicting_or_duplicate_metadata_rejected() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    const RL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    // Conflicting Default (same extension, different content type).
    assert!(parse_content_types(
        format!(r#"<Types xmlns="{CT}"><Default Extension="png" ContentType="image/png"/><Default Extension="png" ContentType="image/jpeg"/></Types>"#).as_bytes()
    ).is_err());
    // Conflicting Override (same part, different content type).
    assert!(parse_content_types(
        format!(r#"<Types xmlns="{CT}"><Override PartName="/a.xml" ContentType="application/xml"/><Override PartName="/a.xml" ContentType="text/xml"/></Types>"#).as_bytes()
    ).is_err());
    // `rels` Default with the wrong content type.
    assert!(parse_content_types(
        format!(
            r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="text/plain"/></Types>"#
        )
        .as_bytes()
    )
    .is_err());
    // Duplicate relationship Id.
    assert!(parse_rels(
        format!(r#"<Relationships xmlns="{RL}"><Relationship Id="rId1" Type="t" Target="a"/><Relationship Id="rId1" Type="t" Target="b"/></Relationships>"#).as_bytes()
    ).is_err());
    // Identical-duplicate Default (same ext AND type) is harmless — still parses
    // (with the mandatory `rels` Default present).
    assert!(parse_content_types(
        format!(r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="png" ContentType="image/png"/><Default Extension="png" ContentType="image/png"/></Types>"#).as_bytes()
    ).is_ok());
}

#[test]
fn content_type_part_and_extension_identity_is_ascii_case_insensitive() {
    const MAIN: &str =
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    let ct = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Override PartName="/word/Document.xml" ContentType="{MAIN}"/></Types>"#
    );
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", br#"<w:document/>"#),
        ("word/media/Image1.png", b"png"),
    ]);

    let mut pkg = Package::from_zip(&zip).unwrap();
    pkg.ensure_content_type("word/document.xml", MAIN);
    let out = String::from_utf8(pkg.part(CONTENT_TYPES).unwrap()).unwrap();
    assert_eq!(
        out.to_ascii_lowercase()
            .matches(r#"partname="/word/document.xml""#)
            .count(),
        1,
        "case-variant Override was duplicated: {out}"
    );
    assert!(
        pkg.has_part("word/media/image1.png"),
        "case-variant media part should collide"
    );

    let mut pkg = Package::from_zip(&zip).unwrap();
    pkg.set_part(
        "word/document.xml",
        b"<w:document/>".to_vec(),
        Some("application/xml"),
    );
    let out = String::from_utf8(pkg.part(CONTENT_TYPES).unwrap()).unwrap();
    assert_eq!(
        out.to_ascii_lowercase()
            .matches(r#"partname="/word/document.xml""#)
            .count(),
        1,
        "set_part duplicated a case-variant Override: {out}"
    );
    assert!(
        out.contains(r#"ContentType="application/xml""#),
        "set_part did not update the existing Override: {out}"
    );

    let conflicting = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Override PartName="/word/Document.xml" ContentType="{MAIN}"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#
    );
    assert!(
        parse_content_types(conflicting.as_bytes()).is_err(),
        "case-variant conflicting Overrides must be read-only metadata"
    );
}

#[test]
fn identical_default_extensions_dedup_case_insensitively() {
    let ct = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="PNG" ContentType="image/png"/><Default Extension="png" ContentType="image/png"/></Types>"#
    );

    let parsed = parse_content_types(ct.as_bytes()).unwrap();

    assert_eq!(
        parsed
            .defaults
            .iter()
            .filter(|d| d.extension.eq_ignore_ascii_case("png") && d.content_type == "image/png")
            .count(),
        1,
        "case-variant identical Defaults must collapse"
    );
}

#[test]
fn metadata_records_must_be_direct_children() {
    let nested_ct = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><wrap><Override PartName="/word/document.xml" ContentType="application/xml"/></wrap></Types>"#
    );
    assert!(
        parse_content_types(nested_ct.as_bytes()).is_err(),
        "nested Override must not be folded as a real content type"
    );

    let nested_rel = format!(
        r#"<Relationships xmlns="{REL_NS}"><wrap><Relationship Id="rId1" Type="t" Target="x"/></wrap></Relationships>"#
    );
    assert!(
        parse_rels(nested_rel.as_bytes()).is_err(),
        "nested Relationship must not be folded as a real relationship"
    );

    let foreign = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><x:wrap xmlns:x="urn:x"><x:Future Value="ok"/></x:wrap></Types>"#
    );
    assert!(
        parse_content_types(foreign.as_bytes()).is_ok(),
        "foreign non-record extension elements remain forward-compatible"
    );
}

#[test]
fn metadata_attribute_cap_uses_test_budget() {
    set_test_max_meta(2);
    let ct = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}" Extra="x"/></Types>"#
    );
    let res = parse_content_types(ct.as_bytes());
    set_test_max_meta(MAX_META_RECORDS);

    assert!(res.is_err(), "metadata attributes ignored the lowered cap");
}

#[test]
fn to_zip_rechecks_regenerated_metadata_record_cap() {
    let ct = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#
    );
    set_test_max_meta(3);
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
    ]);
    let mut pkg = Package::from_zip(&zip).unwrap();
    pkg.set_part("word/media/image1.png", b"png".to_vec(), Some("image/png"));
    let ct_res = pkg.to_zip();
    set_test_max_meta(MAX_META_RECORDS);
    assert!(
        ct_res.is_err(),
        "save emitted [Content_Types].xml past the reopen cap"
    );

    let mut rels = format!(r#"<Relationships xmlns="{REL_NS}">"#);
    for i in 0..10 {
        rels.push_str(&format!(
            r#"<Relationship Id="rId{i}" Type="t" Target="x{i}"/>"#
        ));
    }
    rels.push_str("</Relationships>");
    let ct = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#
    );
    set_test_max_meta(10);
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
    ]);
    let mut pkg = Package::from_zip(&zip).unwrap();
    pkg.add_related_part(
        "word/document.xml",
        "urn:image",
        "word/media/image1.png",
        None,
        b"png".to_vec(),
    );
    let rels_res = pkg.to_zip();
    set_test_max_meta(MAX_META_RECORDS);
    assert!(rels_res.is_err(), "save emitted .rels past the reopen cap");
}

#[test]
fn to_zip_rejects_touched_internal_relationship_to_missing_part() {
    let ct = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#
    );
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
    ]);
    let mut pkg = Package::from_zip(&zip).unwrap();

    pkg.ensure_relationship("word/document.xml", "urn:missing", "word/missing.xml");

    let save = pkg.to_zip();
    assert!(
        save.is_err(),
        "save emitted a touched .rels part targeting a missing package part"
    );
}

#[test]
fn to_zip_rejects_touched_root_relationship_to_missing_part() {
    let ct = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#
    );
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
    ]);
    let mut pkg = Package::from_zip(&zip).unwrap();

    pkg.ensure_relationship("", "urn:missing-root", "docProps/missing.xml");

    let save = pkg.to_zip();
    assert!(
        save.is_err(),
        "save emitted a touched root .rels part targeting a missing package part"
    );
}

/// `[Content_Types].xml` missing the mandatory `rels` Default is injected
/// into the in-memory view (not refused — real `.docx` files omit it), AND an edit that
/// writes a new `.rels` part regenerates `[Content_Types].xml` so the injected default
/// is serialized. The trap this guards: a *stale image Override* means `set_part` skips
/// regenerating content types for the media part, so without the `regen_rels` hook the
/// new `.rels` would be emitted untyped (no `Default Extension="rels"` on disk).
#[test]
fn missing_rels_default_typed_via_regen_on_edit() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    // No `Default Extension="rels"`, but an `xml` Default and a stale image Override.
    let ct = format!(
        r#"<Types xmlns="{CT}"><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/media/image1.png" ContentType="image/png"/></Types>"#
    );
    let zip = build_zip(&[
        ("[Content_Types].xml", ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
    ]);
    let mut pkg = Package::from_zip(&zip).expect("missing rels Default is injected, not fatal");
    // Editable (not meta_lossy): the missing default is injected + tracked, not refused.
    assert!(!pkg.is_meta_lossy());
    // An edit that writes a NEW `.rels` part (the source had none), while the stale
    // image Override means the media part itself is already typed (the trap).
    pkg.add_related_part(
        "word/document.xml",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
        "word/media/image1.png",
        Some("image/png"),
        b"PNGDATA".to_vec(),
    );
    let out = pkg.to_zip().unwrap();
    let reopened = Package::from_zip(&out).unwrap();
    let ct_out = reopened.part(CONTENT_TYPES).unwrap();
    assert!(
        String::from_utf8_lossy(&ct_out).contains(r#"Extension="rels""#),
        "edit writing a .rels must regenerate [Content_Types].xml with the rels Default"
    );
    // The new `.rels` part exists and now resolves to the relationships content type.
    assert!(reopened.part("word/_rels/document.xml.rels").is_some());
    assert!(reopened.part_has_content_type("word/_rels/document.xml.rels"));
}

/// OPC metadata SHAPE is validated, not just namespaced children. A
/// wrong-namespace (here: unnamespaced) `[Content_Types].xml` reads as an empty graph
/// under the namespace-strict parser; it must be `meta_lossy` (read-only) so an edit
/// can't regenerate it and silently drop the real styles/numbering/etc. types — and a
/// no-op save must preserve the original raw bytes verbatim.
#[test]
fn wrong_namespace_metadata_is_read_only_not_regenerated() {
    let ct = r#"<Types><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#;
    let zip = build_zip(&[
        ("[Content_Types].xml", ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
    ]);
    let pkg = Package::from_zip(&zip).expect("malformed metadata must still open (lenient)");
    assert!(
        pkg.is_meta_lossy(),
        "wrong-namespace [Content_Types].xml must be read-only, not an editable empty graph"
    );
    let out = pkg.to_zip().unwrap();
    let reopened_ct = Package::from_zip(&out)
        .unwrap()
        .part(CONTENT_TYPES)
        .unwrap();
    assert_eq!(
        reopened_ct,
        ct.as_bytes(),
        "no-op save must preserve the raw [Content_Types].xml, never regenerate it"
    );
}

/// Identical-duplicate `<Override>` records (accepted as non-conflicting)
/// must not strand a stale duplicate when an edit repairs the part's type. They are
/// deduplicated at parse, so a content-type repair rewrites the single record and the
/// saved package reopens cleanly (no conflicting duplicates). FAILS without the dedup.
#[test]
fn identical_duplicate_overrides_deduped_so_edit_does_not_strand_one() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    const RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";
    const WML_MAIN: &str =
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    // Two byte-identical stale overrides for the same part.
    let ct = format!(
        r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="{RELS}"/><Override PartName="/word/document.xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#
    );
    let zip = build_zip(&[
        ("[Content_Types].xml", ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
    ]);
    let mut pkg = Package::from_zip(&zip).expect("identical duplicates are not a conflict");
    assert!(!pkg.is_meta_lossy());
    // The edit's content-type repair (as `replace_body_text`/`add_image_png` perform).
    pkg.ensure_content_type("word/document.xml", WML_MAIN);
    let out = pkg.to_zip().unwrap();
    // Must reopen WITHOUT tripping the conflicting-duplicate check.
    let reopened =
        Package::from_zip(&out).expect("saved package must reopen (no conflicting overrides)");
    assert!(
        !reopened.is_meta_lossy(),
        "stranded a duplicate override → saved [Content_Types].xml is self-conflicting"
    );
    let ct_out = String::from_utf8_lossy(&reopened.part(CONTENT_TYPES).unwrap()).into_owned();
    assert_eq!(
        ct_out.matches(r#"PartName="/word/document.xml""#).count(),
        1,
        "exactly one override should remain for the part"
    );
    assert!(
        ct_out.contains(WML_MAIN),
        "the override must carry the repaired type"
    );
}

/// The metadata parsers reject every malformed *shape* — wrong/absent
/// root namespace, wrong root element name, a correct-namespace record missing required
/// attributes, and no root at all — while still accepting a correct (even empty) root.
#[test]
fn malformed_opc_metadata_shape_rejected() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    const RL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    // Wrong/absent root namespace.
    assert!(
        parse_content_types(br#"<Types><Default Extension="rels" ContentType="x"/></Types>"#)
            .is_err()
    );
    assert!(parse_rels(
        br#"<Relationships><Relationship Id="r" Type="t" Target="x"/></Relationships>"#
    )
    .is_err());
    // Right namespace, wrong root element name.
    assert!(parse_content_types(format!(r#"<NotTypes xmlns="{CT}"/>"#).as_bytes()).is_err());
    assert!(parse_rels(format!(r#"<NotRels xmlns="{RL}"/>"#).as_bytes()).is_err());
    // Correct-namespace record missing a required attribute.
    assert!(parse_content_types(
        format!(r#"<Types xmlns="{CT}"><Default Extension="rels"/></Types>"#).as_bytes()
    )
    .is_err());
    assert!(parse_content_types(
        format!(
            r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/a"/></Types>"#
        )
        .as_bytes()
    )
    .is_err());
    // Correct-namespace Override with malformed PartName values. These must be
    // read-only metadata, not editable partial graphs.
    for bad_part_name in [
        "",
        "word/document.xml",
        "/",
        "/word//document.xml",
        "/word/../document.xml",
    ] {
        assert!(
            parse_content_types(
                format!(
                    r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="{bad_part_name}" ContentType="application/xml"/></Types>"#
                )
                .as_bytes()
            )
            .is_err(),
            "malformed Override PartName {bad_part_name:?} must be rejected"
        );
    }
    assert!(parse_rels(
        format!(r#"<Relationships xmlns="{RL}"><Relationship Id="r" Type="t"/></Relationships>"#)
            .as_bytes()
    )
    .is_err());
    // No root element at all.
    assert!(parse_content_types(br#"<?xml version="1.0"?>"#).is_err());
    assert!(parse_rels(br#"<?xml version="1.0"?>"#).is_err());
    // More than one root element.
    assert!(parse_content_types(
        format!(r#"<Types xmlns="{CT}"/><Types xmlns="{CT}"/>"#).as_bytes()
    )
    .is_err());
    assert!(parse_rels(
        format!(r#"<Relationships xmlns="{RL}"/><Relationships xmlns="{RL}"/>"#).as_bytes()
    )
    .is_err());
    // Non-whitespace character data / CDATA outside the root, and doctypes, make the
    // metadata lossy to regenerate. They must be rejected rather than parsed as editable
    // metadata whose regeneration silently drops the extra content.
    for ct in [
        format!(r#"junk<Types xmlns="{CT}"/>"#),
        format!(r#"<Types xmlns="{CT}"/>junk"#),
        format!(r#"<![CDATA[junk]]><Types xmlns="{CT}"/>"#),
        format!(r#"<!DOCTYPE Types><Types xmlns="{CT}"/>"#),
    ] {
        assert!(
            parse_content_types(ct.as_bytes()).is_err(),
            "malformed top-level content type metadata was accepted: {ct}"
        );
    }
    for rels in [
        format!(r#"junk<Relationships xmlns="{RL}"/>"#),
        format!(r#"<Relationships xmlns="{RL}"/>junk"#),
        format!(r#"<![CDATA[junk]]><Relationships xmlns="{RL}"/>"#),
        format!(r#"<!DOCTYPE Relationships><Relationships xmlns="{RL}"/>"#),
    ] {
        assert!(
            parse_rels(rels.as_bytes()).is_err(),
            "malformed top-level relationship metadata was accepted: {rels}"
        );
    }
    assert!(
        parse_content_types(
            format!(
                "\n<Types xmlns=\"{CT}\"><Default Extension=\"rels\" ContentType=\"{CT_RELS}\"/></Types>\n"
            )
            .as_bytes()
        )
        .is_ok(),
        "top-level whitespace around metadata root must remain accepted"
    );
    assert!(
        parse_rels(format!("\n<Relationships xmlns=\"{RL}\"/>\n").as_bytes()).is_ok(),
        "top-level whitespace around rels root must remain accepted"
    );
    // A correct-namespace record name in NO namespace (xmlns="") is rejected, not dropped.
    assert!(parse_content_types(
        format!(r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override xmlns="" PartName="/a.xml" ContentType="application/xml"/></Types>"#).as_bytes()
    )
    .is_err());
    assert!(parse_rels(
        format!(r#"<Relationships xmlns="{RL}"><Relationship xmlns="" Id="r" Type="t" Target="x"/></Relationships>"#).as_bytes()
    )
    .is_err());
    // An invalid `TargetMode` (closed OPC enum) is rejected, not coerced to internal and
    // then regenerated without TargetMode — `Internal`/`External`/absent are accepted.
    assert!(parse_rels(
        format!(r#"<Relationships xmlns="{RL}"><Relationship Id="r" Type="t" Target="http://x" TargetMode="external"/></Relationships>"#).as_bytes()
    )
    .is_err());
    assert!(parse_rels(
        format!(r#"<Relationships xmlns="{RL}"><Relationship Id="r" Type="t" Target="http://x" TargetMode="External"/></Relationships>"#).as_bytes()
    )
    .is_ok());
    assert!(parse_rels(
        format!(r#"<Relationships xmlns="{RL}"><Relationship Id="r" Type="t" Target="x" TargetMode="Internal"/></Relationships>"#).as_bytes()
    )
    .is_ok());
    // A correct, even self-closing/empty, root is accepted.
    assert!(parse_content_types(
        format!(r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>"#).as_bytes()
    )
    .is_ok());
    assert!(parse_rels(format!(r#"<Relationships xmlns="{RL}"/>"#).as_bytes()).is_ok());
}

#[test]
fn malformed_content_type_values_are_read_only() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    const RELS_DEFAULT: &str = r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#;

    for bad in [
        "",
        "  ",
        "garbage",
        "application/",
        "/xml",
        "application/x/y",
    ] {
        assert!(
            parse_content_types(
                format!(
                    r#"<Types xmlns="{CT}">{RELS_DEFAULT}<Override PartName="/word/document.xml" ContentType="{bad}"/></Types>"#
                )
                .as_bytes()
            )
            .is_err(),
            "malformed Override ContentType {bad:?} must be rejected"
        );
        assert!(
            parse_content_types(
                format!(
                    r#"<Types xmlns="{CT}"><Default Extension="xml" ContentType="{bad}"/>{RELS_DEFAULT}</Types>"#
                )
                .as_bytes()
            )
            .is_err(),
            "malformed Default ContentType {bad:?} must be rejected"
        );
    }

    assert!(
        parse_content_types(
            format!(
                r#"<Types xmlns="{CT}">{RELS_DEFAULT}<Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml; charset=UTF-8"/></Types>"#
            )
            .as_bytes()
        )
        .is_ok(),
        "valid +xml media type with parameters must stay accepted"
    );

    let ct = format!(
        r#"<Types xmlns="{CT}">{RELS_DEFAULT}<Override PartName="/word/document.xml" ContentType="application/xml"/><Override PartName="/word/styles.xml" ContentType=""/></Types>"#
    );
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
        ("word/styles.xml", b"<w:styles/>"),
    ]);
    let pkg = Package::from_zip(&zip).expect("malformed metadata still opens for passthrough");
    assert!(
        pkg.is_meta_lossy(),
        "empty content type must make package read-only"
    );
    assert_eq!(
        pkg.part(CONTENT_TYPES).as_deref(),
        Some(ct.as_bytes()),
        "no-op save must preserve malformed [Content_Types].xml"
    );
}

#[test]
fn malformed_default_extensions_are_read_only() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    const RELS_DEFAULT: &str = r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#;

    for bad in ["", "x/y", r"x\y", "x.y", "x y", "x\t"] {
        assert!(
            parse_content_types(
                format!(
                    r#"<Types xmlns="{CT}"><Default Extension="{bad}" ContentType="application/xml"/>{RELS_DEFAULT}</Types>"#
                )
                .as_bytes()
            )
            .is_err(),
            "malformed Default Extension {bad:?} must be rejected"
        );
    }

    let ct = format!(
        r#"<Types xmlns="{CT}"><Default Extension="x/y" ContentType="application/xml"/>{RELS_DEFAULT}</Types>"#
    );
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
    ]);
    let pkg = Package::from_zip(&zip).expect("malformed metadata still opens for passthrough");
    assert!(
        pkg.is_meta_lossy(),
        "invalid Default Extension must make package read-only"
    );
    assert_eq!(pkg.part(CONTENT_TYPES).as_deref(), Some(ct.as_bytes()));
}

#[test]
fn malformed_override_part_name_edges_are_read_only() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    const RELS_DEFAULT: &str = r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#;

    for bad_part_name in [
        "/[Content_Types].xml",
        "/[content_types].xml",
        "/word/a%zz.xml",
        "/word/a%.xml",
        "/word/a%2.xml",
    ] {
        assert!(
            parse_content_types(
                format!(
                    r#"<Types xmlns="{CT}">{RELS_DEFAULT}<Override PartName="{bad_part_name}" ContentType="application/xml"/></Types>"#
                )
                .as_bytes()
            )
            .is_err(),
            "malformed Override PartName {bad_part_name:?} must be rejected"
        );
    }

    assert!(
        parse_content_types(
            format!(
                r#"<Types xmlns="{CT}">{RELS_DEFAULT}<Override PartName="/word/a%20b.xml" ContentType="application/xml"/></Types>"#
            )
            .as_bytes()
        )
        .is_ok(),
        "well-formed percent escapes must stay accepted"
    );
}

#[test]
fn malformed_relationship_values_are_rejected() {
    const RL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

    for bad_id in ["", "1abc", "r d", "r:id"] {
        assert!(
            parse_rels(
                format!(
                    r#"<Relationships xmlns="{RL}"><Relationship Id="{bad_id}" Type="urn:t" Target="x.xml"/></Relationships>"#
                )
                .as_bytes()
            )
            .is_err(),
            "malformed Relationship Id {bad_id:?} must be rejected"
        );
    }
    assert!(
        parse_rels(
            format!(
                r#"<Relationships xmlns="{RL}"><Relationship Id="rId007" Type="urn:t" Target="x.xml"/></Relationships>"#
            )
            .as_bytes()
        )
        .is_ok(),
        "valid NCName ids with leading-zero suffixes must stay accepted"
    );

    for rel in [
        r#"<Relationship Id="rId1" Type="" Target="x.xml"/>"#,
        r#"<Relationship Id="rId1" Type="  " Target="x.xml"/>"#,
        r#"<Relationship Id="rId1" Type="urn:t" Target=""/>"#,
        r#"<Relationship Id="rId1" Type="urn:t" Target="" TargetMode="External"/>"#,
    ] {
        assert!(
            parse_rels(format!(r#"<Relationships xmlns="{RL}">{rel}</Relationships>"#).as_bytes())
                .is_err(),
            "empty Relationship Type/Target must be rejected: {rel}"
        );
    }
}

#[test]
fn illegal_xml_controls_in_metadata_values_are_rejected() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    const RL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

    assert!(
        parse_content_types(
            format!(
                r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="{CT_RELS}"/><Override PartName="/word/styles.xml" ContentType="application/xml&#1;"/></Types>"#
            )
            .as_bytes()
        )
        .is_err(),
        "character references to XML-illegal controls must not become editable metadata"
    );
    assert!(
        parse_rels(
            format!(
                r#"<Relationships xmlns="{RL}"><Relationship Id="rId1" Type="urn:t" Target="x&#1;.xml"/></Relationships>"#
            )
            .as_bytes()
        )
        .is_err(),
        "Relationship attrs with XML-illegal controls must be rejected"
    );
    assert!(
        parse_content_types(
            format!(
                r#"<Types xmlns="{CT}"><Default Extension="x{}" ContentType="application/xml"/><Default Extension="rels" ContentType="{CT_RELS}"/></Types>"#,
                '\u{FFFF}'
            )
            .as_bytes()
        )
        .is_err(),
        "raw XML-forbidden scalars in metadata attrs must be rejected"
    );
    assert!(
        parse_rels(
            format!(
                r#"<Relationships xmlns="{RL}"><Relationship Id="rId1" Type="urn:t" Target="x{}.xml"/></Relationships>"#,
                '\u{FFFF}'
            )
            .as_bytes()
        )
        .is_err(),
        "raw XML-forbidden scalars in relationship attrs must be rejected"
    );
}

#[test]
fn case_colliding_zip_part_names_are_read_only() {
    let ct = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#;
    let zip = build_zip(&[
        (CONTENT_TYPES, ct),
        ("word/document.xml", b"A"),
        ("word/Document.xml", b"B"),
    ]);

    let pkg = Package::from_zip(&zip).expect("case-colliding package still opens");

    assert!(
        pkg.is_meta_lossy(),
        "case-colliding part identities must make package read-only"
    );
    let out = pkg.to_zip().unwrap();
    let parts = part_set(&out);
    assert_eq!(
        parts.get("word/document.xml").map(Vec::as_slice),
        Some(&b"A"[..])
    );
    assert_eq!(
        parts.get("word/Document.xml").map(Vec::as_slice),
        Some(&b"B"[..])
    );
}

fn assert_meta_lossy_noop_preserves(zip: &[u8], expected: &[(&str, &[u8])]) {
    let pkg = Package::from_zip(zip).expect("lossy metadata package still opens");
    assert!(
        pkg.is_meta_lossy(),
        "foreign/unmodeled metadata attributes must make the package read-only"
    );
    let saved = pkg.to_zip().expect("no-op save should still be allowed");
    let parts = part_set(&saved);
    for (name, bytes) in expected {
        assert_eq!(
            parts.get(*name).map(Vec::as_slice),
            Some(*bytes),
            "no-op save changed raw bytes for {name}"
        );
    }
}

#[test]
fn foreign_metadata_record_attributes_make_package_read_only() {
    let ct = format!(
        r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="xml" ContentType="application/xml" data-keep="ct"/><Override PartName="/word/document.xml" ContentType="application/xml" data-keep="override"/></Types>"#
    );
    let rels = format!(
        r#"<Relationships xmlns="{REL_NS}"><Relationship Id="rId1" Type="urn:styles" Target="styles.xml" data-keep="rel"/></Relationships>"#
    );
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
    ]);

    assert_meta_lossy_noop_preserves(
        &zip,
        &[
            (CONTENT_TYPES, ct.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
        ],
    );
}

#[test]
fn foreign_metadata_root_attributes_make_package_read_only() {
    let ct = format!(
        r#"<Types xmlns="{CT_NS}" data-root="ct"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="xml" ContentType="application/xml"/></Types>"#
    );
    let rels = format!(
        r#"<Relationships xmlns="{REL_NS}" xmlns:x="urn:x"><Relationship Id="rId1" Type="urn:styles" Target="styles.xml"/></Relationships>"#
    );
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
    ]);

    assert_meta_lossy_noop_preserves(
        &zip,
        &[
            (CONTENT_TYPES, ct.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
        ],
    );
}

#[test]
fn invalid_metadata_attribute_names_make_package_read_only() {
    for bad_attr in ["a/b", "1bad", ".x"] {
        let ct = format!(
            r#"<Types xmlns="{CT_NS}"><Default Extension="rels" ContentType="{CT_RELS}"/><Default Extension="xml" ContentType="application/xml" {bad_attr}="ct"/></Types>"#
        );
        let zip = build_zip(&[
            (CONTENT_TYPES, ct.as_bytes()),
            ("word/document.xml", b"<w:document/>"),
        ]);

        assert_meta_lossy_noop_preserves(&zip, &[(CONTENT_TYPES, ct.as_bytes())]);
    }
}

#[test]
fn malformed_override_part_name_makes_package_read_only() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    let ct = format!(
        r#"<Types xmlns="{CT}"><Default Extension="rels" ContentType="{CT_RELS}"/><Override PartName="word/document.xml" ContentType="application/xml"/></Types>"#
    );
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
    ]);

    let pkg = Package::from_zip(&zip).expect("malformed metadata still opens for passthrough");

    assert!(
        pkg.is_meta_lossy(),
        "bad Override PartName must make metadata read-only"
    );
    assert_eq!(
        pkg.part(CONTENT_TYPES).as_deref(),
        Some(ct.as_bytes()),
        "no-op save path must preserve malformed metadata bytes"
    );
}

/// A package with up to the entry cap opens AND no-op-saves (to_zip must
/// count emitted entries, not the overlapping `order` + `parts` which would double it);
/// cap+1 is rejected on open.
#[test]
fn entry_count_open_save_no_double_count() {
    let ct = br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#;
    set_test_max_entries(3);
    let zip3 = build_zip(&[
        ("[Content_Types].xml", ct),
        ("a.xml", b"A"),
        ("b.xml", b"B"),
    ]);
    let pkg = Package::from_zip(&zip3).expect("at-cap package should open");
    assert!(
        pkg.to_zip().is_ok(),
        "no-op save must not double-count entries"
    );
    let zip4 = build_zip(&[
        ("[Content_Types].xml", ct),
        ("a.xml", b"A"),
        ("b.xml", b"B"),
        ("c.xml", b"C"),
    ]);
    let over = Package::from_zip(&zip4);
    reset_test_max_entries();
    assert!(over.is_err(), "over-cap package must be rejected on open");
}

/// OPC metadata is namespace-aware — a foreign-namespace
/// `<x:Override>`/`<x:Relationship>` is NOT treated as real metadata (else a foreign
/// override could fool `ensure_content_type` into leaving a part mistyped).
#[test]
fn foreign_namespace_opc_records_are_rejected() {
    const CT: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
    const RL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
    const RELS_DEFAULT: &str = r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#;
    // A foreign-namespace `<x:Override>` has the OPC *local* name but a non-OPC namespace.
    // It must NOT be silently dropped (which would leave the media part untyped and let a
    // later edit regenerate `[Content_Types].xml` without it) — it is rejected, so the
    // package is `meta_lossy` (read-only). Round-20's security intent (a foreign override
    // never fools `ensure_content_type`) holds the same way: a read-only package is never edited.
    assert!(parse_content_types(
        format!(r#"<Types xmlns="{CT}">{RELS_DEFAULT}<x:Override xmlns:x="urn:foo" PartName="/word/media/image1.png" ContentType="image/png"/></Types>"#).as_bytes()
    ).is_err());
    // Correct-namespace Override: accepted (and resolves).
    let ct_ok = parse_content_types(
        format!(r#"<Types xmlns="{CT}">{RELS_DEFAULT}<Override PartName="/word/media/image1.png" ContentType="image/png"/></Types>"#).as_bytes()
    ).unwrap();
    assert!(ct_ok.resolves("word/media/image1.png"));
    // A genuinely foreign element (a DIFFERENT local name) is still ignored — real OPC
    // forward-compatibility is preserved; only an OPC-record local name in the wrong
    // namespace is rejected.
    assert!(parse_content_types(
        format!(
            r#"<Types xmlns="{CT}">{RELS_DEFAULT}<x:Whatever xmlns:x="urn:foo" foo="bar"/></Types>"#
        )
        .as_bytes()
    )
    .is_ok());
    // Foreign-namespace Relationship: rejected; correct-namespace: parsed.
    assert!(parse_rels(
        format!(r#"<Relationships xmlns="{RL}"><x:Relationship xmlns:x="urn:foo" Id="rIdX" Type="t" Target="x"/></Relationships>"#).as_bytes()
    ).is_err());
    let rels_ok = parse_rels(
        format!(r#"<Relationships xmlns="{RL}"><Relationship Id="rId1" Type="t" Target="x"/></Relationships>"#).as_bytes()
    ).unwrap();
    assert_eq!(rels_ok.len(), 1);
}

/// A ZIP64 EOCD declaring a huge entry count is rejected by the cheap
/// preflight before `ZipArchive::new` allocates per-entry state.
#[test]
fn eocd_preflight_rejects_huge_zip64_entry_count() {
    // A real archive's count reads back small.
    let real = eocd_entry_count(&sample_docx()).unwrap();
    assert!(real > 0 && real <= MAX_ENTRIES as u64);

    // Minimal forged structure: ZIP64 EOCD (huge total) + locator + EOCD (0xFFFF).
    let mut b = vec![0u8; 56]; // ZIP64 EOCD at offset 0
    b[0..4].copy_from_slice(&[0x50, 0x4b, 0x06, 0x06]);
    b[32..40].copy_from_slice(&u64::MAX.to_le_bytes()); // total entries
    let mut loc = vec![0u8; 20];
    loc[0..4].copy_from_slice(&[0x50, 0x4b, 0x06, 0x07]);
    loc[8..16].copy_from_slice(&0u64.to_le_bytes()); // ZIP64 EOCD at offset 0
    b.extend_from_slice(&loc);
    let mut eocd = vec![0u8; 22];
    eocd[0..4].copy_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
    eocd[10..12].copy_from_slice(&0xFFFFu16.to_le_bytes());
    b.extend_from_slice(&eocd);

    assert_eq!(eocd_entry_count(&b), Some(u64::MAX));
    assert!(Package::from_zip(&b).is_err());
}

/// OPC metadata that is malformed beyond duplicate attrs — an unclosed
/// root or a bad entity reference in a value — is also rejected (not parsed partially).
#[test]
fn malformed_metadata_unclosed_or_bad_entity_rejected() {
    const CT_NS_DECL: &str =
        r#"xmlns="http://schemas.openxmlformats.org/package/2006/content-types""#;
    const REL_NS_DECL: &str =
        r#"xmlns="http://schemas.openxmlformats.org/package/2006/relationships""#;
    // Unclosed root element.
    assert!(parse_content_types(format!("<Types {CT_NS_DECL}>").as_bytes()).is_err());
    assert!(parse_rels(format!("<Relationships {REL_NS_DECL}>").as_bytes()).is_err());
    // Bad entity reference in an attribute value.
    assert!(parse_content_types(
        format!(r#"<Types {CT_NS_DECL}><Override PartName="/a" ContentType="x&bogus;"/></Types>"#)
            .as_bytes()
    )
    .is_err());
    assert!(parse_rels(
        format!(r#"<Relationships {REL_NS_DECL}><Relationship Id="r" Type="t" Target="x&bogus;"/></Relationships>"#).as_bytes()
    )
    .is_err());
}

/// A fully-readable package is `complete`; one missing an entry is not
/// (and `Document::save` refuses the latter — wired via `is_complete`).
#[test]
fn completeness_tracks_retained_parts() {
    let pkg = Package::from_zip(&sample_docx()).unwrap();
    assert!(pkg.is_complete(), "clean package should be complete");
    // Simulate an open that had to drop an unreadable entry.
    let mut incomplete = pkg;
    incomplete.complete = false;
    assert!(!incomplete.is_complete());
}

#[test]
fn namespace_prefixed_opc_roots_make_package_read_only() {
    let ct = format!(
        r#"<ct:Types xmlns:ct="{CT_NS}"><ct:Default Extension="rels" ContentType="{CT_RELS}"/><ct:Override PartName="/word/document.xml" ContentType="application/xml"/></ct:Types>"#
    );
    let rels = format!(
        r#"<pr:Relationships xmlns:pr="{REL_NS}"><pr:Relationship Id="rId7" Type="urn:styles" Target="styles.xml"/></pr:Relationships>"#
    );
    let zip = build_zip(&[
        (CONTENT_TYPES, ct.as_bytes()),
        ("word/_rels/document.xml.rels", rels.as_bytes()),
        ("word/document.xml", b"<w:document/>"),
    ]);

    assert_meta_lossy_noop_preserves(
        &zip,
        &[
            (CONTENT_TYPES, ct.as_bytes()),
            ("word/_rels/document.xml.rels", rels.as_bytes()),
        ],
    );
}

#[test]
fn safe_zip_capacity_hint_defends_against_forged_uncompressed_size_headers() {
    // Forged 100 MiB declared size on a 100-byte compressed entry stays bounded to 6,400 B.
    assert_eq!(safe_zip_capacity_hint(100 << 20, 100, 64 << 20), 6_400);
    // Zero compressed size uses the 4 KiB floor.
    assert_eq!(safe_zip_capacity_hint(60 << 20, 0, 64 << 20), 4_096);
    // Legitimate high-ratio XML (e.g. 464 KB compressed -> 12.6 MB uncompressed) preallocates exact size.
    assert_eq!(
        safe_zip_capacity_hint(12_600_000, 464_000, 64 << 20),
        12_600_000
    );
    // Read cap and 16 MiB ceiling are both respected.
    assert_eq!(
        safe_zip_capacity_hint(32 << 20, 1 << 20, 64 << 20),
        16 << 20
    );
    assert_eq!(safe_zip_capacity_hint(1 << 20, 512 << 10, 8_192), 8_192);

    // Construct a real deflated ZIP with a tiny payload (~100 B compressed) whose
    // local & central-directory uncompressed-size fields are forged to 60 MiB
    // (under the 64 MiB per-part limit) and verify `from_zip_with_limits` completes
    // cleanly without pre-allocating 16-60 MiB.
    let mut raw = Vec::new();
    {
        let mut zw = ZipWriter::new(std::io::Cursor::new(&mut raw));
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("word/document.xml", opt).unwrap();
        zw.write_all(
            b"<w:document><w:body><w:p><w:r><w:t>tiny</w:t></w:r></w:p></w:body></w:document>",
        )
        .unwrap();
        zw.finish().unwrap();
    }
    let forged_size: u32 = 60 << 20;
    let local_off = raw
        .windows(4)
        .position(|w| w == b"PK\x03\x04")
        .expect("local header");
    let central_off = raw
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .expect("central directory header");
    raw[local_off + 22..local_off + 26].copy_from_slice(&forged_size.to_le_bytes());
    raw[central_off + 24..central_off + 28].copy_from_slice(&forged_size.to_le_bytes());

    let limits = DocumentLimits::for_default_open();
    let pkg = Package::from_zip_with_limits(&raw, &limits).unwrap();
    assert!(pkg.decompressed_bytes() < 1024);
    if let Some(Part::Raw(buf)) = pkg.parts.get("word/document.xml") {
        assert!(
            buf.capacity() <= 8_192,
            "forged 60 MiB header must not trigger large Vec pre-allocation (cap={})",
            buf.capacity()
        );
    }
}

#[test]
fn deferred_unused_part_is_not_inflated_on_open_and_survives_save() {
    let big_payload = vec![b'Z'; 256 * 1024];
    let mut raw = Vec::new();
    {
        let mut zw = ZipWriter::new(std::io::Cursor::new(&mut raw));
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("[Content_Types].xml", opt).unwrap();
        zw.write_all(br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/><Default Extension="bin" ContentType="application/octet-stream"/></Types>"#).unwrap();
        zw.start_file("_rels/.rels", opt).unwrap();
        zw.write_all(br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#).unwrap();
        zw.start_file("word/document.xml", opt).unwrap();
        zw.write_all(
            b"<w:document><w:body><w:p><w:r><w:t>hi</w:t></w:r></w:p></w:body></w:document>",
        )
        .unwrap();
        zw.start_file("word/media/big.bin", opt).unwrap();
        zw.write_all(&big_payload).unwrap();
        zw.finish().unwrap();
    }
    let limits = DocumentLimits::for_default_open();
    let pkg = Package::from_zip_with_limits(&raw, &limits).unwrap();
    // Only eager metadata (`[Content_Types].xml` and `_rels/.rels`) is inflated on open.
    assert!(
        pkg.decompressed_bytes() < 4096,
        "unused deferred part must not be inflated on open (got {} B)",
        pkg.decompressed_bytes()
    );

    // Saving without ever reading `big.bin` must preserve its exact bytes.
    let saved = pkg.to_zip().unwrap();
    let reloaded = Package::from_zip_with_limits(&saved, &limits).unwrap();
    assert_eq!(
        reloaded.part("word/media/big.bin"),
        Some(big_payload.clone())
    );
    assert!(reloaded.decompressed_bytes() >= big_payload.len() as u64);
}

#[test]
fn deferred_bad_crc_fails_lazy_read_and_refuses_save() {
    let mut raw = Vec::new();
    {
        let mut zw = ZipWriter::new(std::io::Cursor::new(&mut raw));
        let deflated =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let stored =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        zw.start_file("[Content_Types].xml", deflated).unwrap();
        zw.write_all(br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#).unwrap();
        zw.start_file("word/bad_deflated.bin", deflated).unwrap();
        zw.write_all(b"deflated payload with corrupted crc32")
            .unwrap();
        zw.start_file("word/bad_stored.bin", stored).unwrap();
        zw.write_all(b"stored payload with corrupted crc32")
            .unwrap();
        zw.finish().unwrap();
    }
    // Corrupt CRC32 in both local headers and central directory headers for the two bad parts.
    for name in [
        b"word/bad_deflated.bin".as_slice(),
        b"word/bad_stored.bin".as_slice(),
    ] {
        let mut search = 0usize;
        while let Some(rel) = raw[search..].windows(name.len()).position(|w| w == name) {
            let pos = search + rel;
            if pos >= 30 && &raw[pos - 30..pos - 26] == b"PK\x03\x04" {
                raw[pos - 16] ^= 0xFF;
            } else if pos >= 46 && &raw[pos - 46..pos - 42] == b"PK\x01\x02" {
                raw[pos - 30] ^= 0xFF;
            }
            search = pos + name.len();
        }
    }
    let limits = DocumentLimits::for_default_open();
    let pkg = Package::from_zip_with_limits(&raw, &limits).unwrap();
    assert!(matches!(
        pkg.load_part("word/bad_deflated.bin"),
        PartLoad::ReadError(_)
    ));
    assert!(matches!(
        pkg.load_part("word/bad_stored.bin"),
        PartLoad::ReadError(_)
    ));
    assert!(pkg.part("word/bad_deflated.bin").is_none());
    assert!(
        pkg.to_zip().is_err(),
        "save() must fail when a deferred part has a bad CRC"
    );
}

#[test]
fn deferred_forged_small_header_still_enforces_decompression_budget() {
    // Compress a 16 KiB payload, then forge its declared uncompressed size down to 64 B
    // so `from_zip_with_limits` defers it under a 4 KiB budget; lazy `load_part` must
    // still enforce the real decompressed budget and return `LimitError`.
    let payload = vec![b'A'; 16 * 1024];
    let mut raw = Vec::new();
    {
        let mut zw = ZipWriter::new(std::io::Cursor::new(&mut raw));
        let opt = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("[Content_Types].xml", opt).unwrap();
        zw.write_all(br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#).unwrap();
        zw.start_file("word/document.xml", opt).unwrap();
        zw.write_all(&payload).unwrap();
        zw.finish().unwrap();
    }
    let name = b"word/document.xml";
    let forged: u32 = 64;
    let mut search = 0usize;
    while let Some(rel) = raw[search..].windows(name.len()).position(|w| w == name) {
        let pos = search + rel;
        if pos >= 30 && &raw[pos - 30..pos - 26] == b"PK\x03\x04" {
            raw[pos - 8..pos - 4].copy_from_slice(&forged.to_le_bytes());
        } else if pos >= 46 && &raw[pos - 46..pos - 42] == b"PK\x01\x02" {
            raw[pos - 22..pos - 18].copy_from_slice(&forged.to_le_bytes());
        }
        search = pos + name.len();
    }
    let mut limits = DocumentLimits::for_default_open();
    limits.max_part_bytes = 4096;
    limits.max_decompressed_bytes = 8192;
    let pkg = Package::from_zip_with_limits(&raw, &limits).unwrap();
    assert!(matches!(
        pkg.load_part("word/document.xml"),
        PartLoad::LimitError(_)
    ));
}

#[test]
fn deferred_forged_uncompressed_size_mismatch_rejects_save() {
    // 100 KB real payload with a valid CRC32 for the 100 KB bytes, but both local
    // and central-directory `uncompressed_size` headers forged down to 100 B (under
    // the default 64 MiB budget). `load_part` must detect the size mismatch as a
    // `ReadError` and `to_zip()` must reject saving the corrupt package.
    let payload = vec![b'M'; 100 * 1024];
    let mut raw = Vec::new();
    {
        let mut zw = ZipWriter::new(std::io::Cursor::new(&mut raw));
        let deflated =
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("[Content_Types].xml", deflated).unwrap();
        zw.write_all(br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#).unwrap();
        zw.start_file("word/media/forged100k.bin", deflated)
            .unwrap();
        zw.write_all(&payload).unwrap();
        zw.finish().unwrap();
    }
    let name = b"word/media/forged100k.bin";
    let forged: u32 = 100;
    let mut search = 0usize;
    while let Some(rel) = raw[search..].windows(name.len()).position(|w| w == name) {
        let pos = search + rel;
        if pos >= 30 && &raw[pos - 30..pos - 26] == b"PK\x03\x04" {
            raw[pos - 8..pos - 4].copy_from_slice(&forged.to_le_bytes());
        } else if pos >= 46 && &raw[pos - 46..pos - 42] == b"PK\x01\x02" {
            raw[pos - 22..pos - 18].copy_from_slice(&forged.to_le_bytes());
        }
        search = pos + name.len();
    }
    let limits = DocumentLimits::for_default_open();
    let pkg = Package::from_zip_with_limits(&raw, &limits).unwrap();
    assert!(
        matches!(
            pkg.load_part("word/media/forged100k.bin"),
            PartLoad::ReadError(_)
        ),
        "size-mismatched deferred deflated entry must fail with ReadError"
    );
    assert!(
        pkg.to_zip().is_err(),
        "save() must refuse package with size-mismatched deferred entry"
    );
}

// Note: a duplicate-part-name `.docx` (invalid OPC, e.g. the corpus'
// `unicode-path.docx`) is normalized first-occurrence-wins by `from_zip`. It
// can't be unit-constructed because `ZipWriter::start_file` itself dedups names;
// the behavior is covered by the corpus passthrough validation.
