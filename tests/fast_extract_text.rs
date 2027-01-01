#![cfg(feature = "docx")]
//! Integration regression tests for lightweight streaming `.docx` text extraction
//! (`rwml::extract_text` and `OpenOptions::extract_text`) verifying 100% parity
//! with `Document::open` / `Document::open_with_options` across direct fast-path,
//! conservative fallback, and resource-limit / hostile-input scenarios.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::Write;
use std::path::Path;

use rwml::{Document, DocumentLimits, Error, OpenOptions};

const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
const R_NS: &str =
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const MC_NS: &str = r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

fn zip_parts(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
        let opt = zip::write::SimpleFileOptions::default();
        for (name, data) in parts {
            zw.start_file(*name, opt).unwrap();
            zw.write_all(data).unwrap();
        }
        zw.finish().unwrap();
    }
    out
}

fn docx_with(doc_xml: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
    let ct = br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let root_rels = br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let mut parts: Vec<(&str, &[u8])> = vec![
        ("[Content_Types].xml", ct),
        ("_rels/.rels", root_rels),
        ("word/document.xml", doc_xml.as_bytes()),
    ];
    parts.extend_from_slice(extra);
    zip_parts(&parts)
}

fn assert_parity_with_options(bytes: &[u8], opts: &OpenOptions) {
    let fast = opts.extract_text(bytes);
    let expected = Document::open_with_options(bytes, opts).and_then(|doc| {
        let t = doc.text();
        if t.chars()
            .any(|c| c.is_alphanumeric() || ('가'..='힣').contains(&c))
        {
            Ok(t)
        } else {
            Err(Error::NoText)
        }
    });
    match (fast, expected) {
        (Ok(a), Ok(b)) => assert_eq!(a, b),
        (Err(ae), Err(be)) => {
            assert_eq!(matches!(ae, Error::NoText), matches!(be, Error::NoText));
            assert_eq!(
                ae.is_limit_exceeded(),
                be.is_limit_exceeded(),
                "limit flag mismatch: fast={ae:?} vs open={be:?}"
            );
        }
        (a, b) => panic!("Ok/Err mismatch: fast={a:?} vs open={b:?}"),
    }
}

#[test]
fn public_corpus_docx_extract_text_matches_document_open_byte_for_byte() {
    fn collect(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                collect(&p, out);
            } else if p.extension().and_then(|s| s.to_str()).is_some_and(|e| {
                matches!(e.to_ascii_lowercase().as_str(), "docx" | "docm" | "dotx")
            }) {
                out.push(p);
            }
        }
    }

    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("corpus/public");
    let mut files = Vec::new();
    collect(&root, &mut files);
    files.sort();
    assert!(!files.is_empty(), "expected public .docx fixtures");

    let regimes = [
        OpenOptions::new(),
        OpenOptions::new().with_skip_image_bytes(true),
        OpenOptions::new().with_max_text_bytes(128),
        OpenOptions::new().with_max_decompressed_bytes(32 * 1024),
        OpenOptions::new().with_max_xml_general_refs(32),
    ];

    for path in &files {
        let bytes = std::fs::read(path).unwrap();
        let fast_default = rwml::extract_text(&bytes);
        let opts_default = OpenOptions::new().extract_text(&bytes);
        assert_eq!(fast_default.is_ok(), opts_default.is_ok(), "{path:?}");
        if let (Ok(a), Ok(b)) = (fast_default, opts_default) {
            assert_eq!(a, b, "{path:?}");
        }
        for opts in &regimes {
            assert_parity_with_options(&bytes, opts);
        }
    }
}

#[test]
fn open_options_extract_text_enforces_comments_and_auxiliary_ref_budgets() {
    let doc = format!(
        r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>ShortBody</w:t></w:r></w:p></w:body></w:document>"#
    );
    let comments = format!(
        r#"<w:comments {W_NS}><w:comment w:id="1"><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:comment></w:comments>"#,
        "C".repeat(200)
    );
    let bytes = docx_with(&doc, &[("word/comments.xml", comments.as_bytes())]);

    // Combined body + comments exceeds 100 bytes; both open() and extract_text() reject.
    assert_parity_with_options(&bytes, &OpenOptions::new().with_max_text_bytes(100));
    let err = OpenOptions::new()
        .with_max_text_bytes(100)
        .extract_text(&bytes)
        .expect_err("comments + body must enforce max_text_bytes");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");

    // Lowered max_xml_general_refs inside unread auxiliary part (styles.xml) is still enforced.
    let styles = format!(
        r#"<w:styles {W_NS}><w:style w:type="paragraph" w:styleId="S"><w:name w:val="{}"/></w:style></w:styles>"#,
        "&amp;".repeat(40)
    );
    let bytes_refs = docx_with(&doc, &[("word/styles.xml", styles.as_bytes())]);
    assert_parity_with_options(
        &bytes_refs,
        &OpenOptions::new().with_max_xml_general_refs(10),
    );
    let err = OpenOptions::new()
        .with_max_xml_general_refs(10)
        .extract_text(&bytes_refs)
        .expect_err("auxiliary styles.xml exceeding lowered ref limit must fail");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
}

#[test]
fn extract_text_handles_unclosed_giant_text_and_deep_referenced_parts() {
    // 1. Unclosed <w:t> with huge text under tight max_text_bytes aborts cleanly.
    let unclosed = format!(
        r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>{}"#,
        "X".repeat(256 * 1024)
    );
    let bytes = docx_with(&unclosed, &[]);
    let err = OpenOptions::new()
        .with_max_text_bytes(1024)
        .extract_text(&bytes)
        .expect_err("unclosed giant text must fail max_text_bytes");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");

    // 2. Deep >512 nesting inside a referenced footnote part skips only the footnote,
    // keeping body text readable — identical to Document::open.
    let deep = format!(
        "<w:footnotes {W_NS}><w:footnote w:id=\"1\">{}{}{}</w:footnote></w:footnotes>",
        "<w:tbl><w:tr><w:tc>".repeat(260),
        "<w:p><w:r><w:t>TooDeep</w:t></w:r></w:p>",
        "</w:tc></w:tr></w:tbl>".repeat(260)
    );
    let doc = format!(
        r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>ReadableBody</w:t></w:r></w:p></w:body></w:document>"#
    );
    let bytes_deep_fn = docx_with(&doc, &[("word/footnotes.xml", deep.as_bytes())]);
    assert_parity_with_options(&bytes_deep_fn, &OpenOptions::new());
    assert_eq!(rwml::extract_text(&bytes_deep_fn).unwrap(), "ReadableBody");
}

#[test]
fn extract_text_forged_tiny_declared_size_with_large_deflate_payload_is_bounded() {
    // Craft a deflated word/document.xml whose actual decompressed size is 64 KiB,
    // then patch its ZIP declared_size to 16 bytes so declared-size checks alone
    // would miss it; DecompressionBudget must still reject under max_part_bytes = 4 KiB.
    let xml = format!(
        r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:body></w:document>"#,
        "Z".repeat(64 * 1024)
    );
    let mut bytes = Vec::new();
    {
        let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut bytes));
        let opt = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);
        zw.start_file("word/document.xml", opt).unwrap();
        zw.write_all(xml.as_bytes()).unwrap();
        zw.finish().unwrap();
    }
    // Patch uncompressed size in both local header (+22) and central header (+24) to 16.
    if bytes.starts_with(b"PK\x03\x04") {
        bytes[22..26].copy_from_slice(&16u32.to_le_bytes());
    }
    if let Some(cd) = bytes.windows(4).position(|w| w == b"PK\x01\x02") {
        bytes[cd + 24..cd + 28].copy_from_slice(&16u32.to_le_bytes());
    }

    let opts = OpenOptions::new().with_limits(
        DocumentLimits::new()
            .with_max_part_bytes(4096)
            .with_max_decompressed_bytes(8192),
    );
    let err = opts
        .extract_text(&bytes)
        .expect_err("forged tiny declared_size with 64 KiB actual payload must fail");
    assert!(
        err.is_limit_exceeded()
            || err
                .to_string()
                .contains("larger than its declared uncompressed size"),
        "unexpected error: {err}"
    );
    assert_parity_with_options(&bytes, &opts);

    // Also verify forged huge declared_size bomb (4 GiB - 1) is rejected as a limit
    // error without attempting a multi-gigabyte allocation.
    let mut forged_huge = bytes;
    if let Some(cd) = forged_huge.windows(4).position(|w| w == b"PK\x01\x02") {
        forged_huge[cd + 24..cd + 28].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
    }
    let huge_err =
        rwml::extract_text(&forged_huge).expect_err("forged huge declared_size bomb must fail");
    assert!(huge_err.is_limit_exceeded(), "unexpected error: {huge_err}");
    assert_parity_with_options(&forged_huge, &OpenOptions::new());
}

#[test]
fn extract_text_fallback_parity_on_alternate_content_revisions_and_no_text() {
    // Empty / whitespace-only document yields Error::NoText identically.
    let blank = docx_with(
        &format!(
            r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>   </w:t></w:r></w:p></w:body></w:document>"#
        ),
        &[],
    );
    assert!(matches!(rwml::extract_text(&blank), Err(Error::NoText)));
    assert_parity_with_options(&blank, &OpenOptions::new());

    // Complex AlternateContent + moveFrom + moveTo + field parity.
    let rich = docx_with(
        &format!(
            r#"<w:document {W_NS} {MC_NS}><w:body>
                <w:p>
                    <w:moveFrom w:id="1"><w:r><w:t>MovedAway</w:t></w:r></w:moveFrom>
                    <w:moveTo w:id="2"><w:r><w:t>MovedHere</w:t></w:r></w:moveTo>
                </w:p>
                <mc:AlternateContent>
                    <mc:Choice Requires="w14"><w:p><w:r><w:t>ChoiceWin</w:t></w:r></w:p></mc:Choice>
                    <mc:Fallback><w:p><w:r><w:t>FallbackLose</w:t></w:r></w:p></mc:Fallback>
                </mc:AlternateContent>
            </w:body></w:document>"#
        ),
        &[],
    );
    assert_parity_with_options(&rich, &OpenOptions::new());
    assert_eq!(rwml::extract_text(&rich).unwrap(), "MovedHere\nChoiceWin");
}

#[test]
fn b1_repeated_header_footer_enforces_text_budget_and_default_repeat_limit() {
    fn build_sectpr_docx(sections: usize, hdr_bytes: usize) -> Vec<u8> {
        let mut body = String::with_capacity(sections * 140 + 512);
        body.push_str(&format!("<w:document {W_NS} {R_NS}><w:body>"));
        // Alternate two distinct header parts across sections so every section
        // introduces a non-inherited header change (testing the text/repeat
        // budgets without relying on inherited-slot duplication).
        for idx in 0..sections {
            let hdr_rid = if idx.is_multiple_of(2) {
                "rIdH1"
            } else {
                "rIdH2"
            };
            body.push_str(&format!(
                r#"<w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="{hdr_rid}"/><w:footerReference w:type="default" r:id="rIdF1"/></w:sectPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>"#,
            ));
        }
        let final_hdr_rid = if sections.is_multiple_of(2) {
            "rIdH1"
        } else {
            "rIdH2"
        };
        body.push_str(&format!(
            r#"<w:sectPr><w:headerReference w:type="default" r:id="{final_hdr_rid}"/><w:footerReference w:type="default" r:id="rIdF1"/></w:sectPr></w:body></w:document>"#,
        ));
        let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdH1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/><Relationship Id="rIdH2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header2.xml"/><Relationship Id="rIdF1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#;
        let hdr1 = format!(
            r#"<w:hdr {W_NS}><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:hdr>"#,
            "H".repeat(hdr_bytes)
        );
        let hdr2 = format!(
            r#"<w:hdr {W_NS}><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:hdr>"#,
            "h".repeat(hdr_bytes)
        );
        let ftr = format!(r#"<w:ftr {W_NS}><w:p><w:r><w:t>F</w:t></w:r></w:p></w:ftr>"#);
        docx_with(
            &body,
            &[
                ("word/_rels/document.xml.rels", rels),
                ("word/header1.xml", hdr1.as_bytes()),
                ("word/header2.xml", hdr2.as_bytes()),
                ("word/footer1.xml", ftr.as_bytes()),
            ],
        )
    }

    // B1-a: 5k sectPr x 10 KiB header + 1 B footer under max_text_bytes = 64 KiB
    // must reject incrementally before allocating hundreds of MiB.
    let bytes_10k = build_sectpr_docx(5000, 10 * 1024);
    let opts_64k = OpenOptions::new().with_max_text_bytes(64 * 1024);
    let err = opts_64k
        .extract_text(&bytes_10k)
        .expect_err("5k x 10 KiB repeated header must fail 64 KiB max_text_bytes");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert_parity_with_options(&bytes_10k, &opts_64k);

    // B1-b: 500 sectPr x 300 KiB header + 1 B footer (= 150 MiB raw > 128 MiB default
    // DEFAULT_MAX_REPEATED_HEADER_FOOTER_BYTES) under default OpenOptions must
    // match Document::open byte-for-byte without bypassing the 128 MiB repeat cap.
    let bytes_default_repeat = build_sectpr_docx(500, 300 * 1024);
    let fast_text = OpenOptions::new()
        .extract_text(&bytes_default_repeat)
        .expect("default limits should truncate repeated H/F cleanly");
    let oracle_text = Document::open(&bytes_default_repeat)
        .expect("oracle Document::open")
        .text();
    assert_eq!(fast_text.len(), oracle_text.len());
    assert_eq!(fast_text, oracle_text);
    assert!(
        fast_text.len() < 140 * 1024 * 1024,
        "expected default 128 MiB repeated H/F limit to cap output, got {} bytes",
        fast_text.len()
    );
}

#[test]
fn b2_default_max_xml_general_refs_enforced_on_unread_styles_xml() {
    let doc = format!(
        r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Hello World</w:t></w:r></w:p></w:body></w:document>"#
    );
    let mut styles = String::with_capacity(1_048_700);
    styles.push_str(&format!("<w:styles {W_NS}><!--"));
    styles.push_str(&"&".repeat(1_048_600));
    styles.push_str("--></w:styles>");
    let bytes = docx_with(&doc, &[("word/styles.xml", styles.as_bytes())]);

    let err = rwml::extract_text(&bytes)
        .expect_err("styles.xml with 1,048,600 '&' must fail default max_xml_general_refs");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert_parity_with_options(&bytes, &OpenOptions::new());
}

#[test]
fn b3_comments_ref_field_amplification_enforces_max_text_bytes() {
    let big = "B".repeat(500);
    let doc = format!(
        r#"<w:document {W_NS}><w:body><w:p><w:bookmarkStart w:id="1" w:name="BIG"/><w:r><w:t>{big}</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p></w:body></w:document>"#
    );
    let comments = format!(
        r#"<w:comments {W_NS}><w:comment w:id="1"><w:p><w:fldSimple w:instr="REF BIG"/><w:fldSimple w:instr="REF BIG"/><w:fldSimple w:instr="REF BIG"/></w:p></w:comment></w:comments>"#
    );
    assert!(comments.len() < 300, "comments XML itself must be small");
    let bytes = docx_with(&doc, &[("word/comments.xml", comments.as_bytes())]);

    let opts = OpenOptions::new().with_max_text_bytes(1000);
    let err = opts
        .extract_text(&bytes)
        .expect_err("comments REF amplification (500 + 3x500 > 1000) must fail max_text_bytes");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert_parity_with_options(&bytes, &opts);
}

#[test]
fn b4_skip_image_bytes_enforces_limits_on_non_image_and_protected_media_parts() {
    let doc = format!(
        r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Hello World</w:t></w:r></w:p></w:body></w:document>"#
    );
    let payload_2m = vec![0x42u8; 2 * 1024 * 1024];
    let opts = OpenOptions::new()
        .with_skip_image_bytes(true)
        .with_max_part_bytes(1024 * 1024);

    // B4-a: custom/bomb.png outside word/media/ without image/* CT or REL_IMAGE.
    let bytes_custom = docx_with(&doc, &[("custom/bomb.png", &payload_2m)]);
    let err = opts
        .extract_text(&bytes_custom)
        .expect_err("custom/bomb.png must not bypass max_part_bytes under skip_image_bytes");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert_parity_with_options(&bytes_custom, &opts);

    // B4-b: word/media/huge.png protected by a non-image customXml relationship.
    let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/customXml" Target="media/huge.png"/></Relationships>"#;
    let bytes_protected = docx_with(
        &doc,
        &[
            ("word/_rels/document.xml.rels", rels),
            ("word/media/huge.png", &payload_2m),
        ],
    );
    let err = opts
        .extract_text(&bytes_protected)
        .expect_err("customXml-referenced word/media/huge.png must not bypass max_part_bytes");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert_parity_with_options(&bytes_protected, &opts);

    // B4-c: genuine unprotected word/media/photo.png is still skipped cleanly.
    let bytes_real_img = docx_with(&doc, &[("word/media/photo.png", &payload_2m)]);
    assert_eq!(opts.extract_text(&bytes_real_img).unwrap(), "Hello World");
    assert_parity_with_options(&bytes_real_img, &opts);
}

#[test]
fn b5_empty_mc_choice_matches_document_open_across_all_seven_contexts() {
    // 1. Body blocks
    let body_ctx = docx_with(
        &format!(
            r#"<w:document {W_NS} {MC_NS}><w:body><mc:AlternateContent><mc:Choice Requires="w14"/><mc:Fallback><w:p><w:r><w:t>BodyFallbackText</w:t></w:r></w:p></mc:Fallback></mc:AlternateContent></w:body></w:document>"#
        ),
        &[],
    );
    assert_eq!(rwml::extract_text(&body_ctx).unwrap(), "BodyFallbackText");
    assert_parity_with_options(&body_ctx, &OpenOptions::new());

    // 2. Paragraph runs
    let para_ctx = docx_with(
        &format!(
            r#"<w:document {W_NS} {MC_NS}><w:body><w:p><mc:AlternateContent><mc:Choice Requires="w14"/><mc:Fallback><w:r><w:t>ParaRunFallback</w:t></w:r></mc:Fallback></mc:AlternateContent></w:p></w:body></w:document>"#
        ),
        &[],
    );
    assert_eq!(rwml::extract_text(&para_ctx).unwrap(), "ParaRunFallback");
    assert_parity_with_options(&para_ctx, &OpenOptions::new());

    // 3. Inside <w:r>
    let run_ctx = docx_with(
        &format!(
            r#"<w:document {W_NS} {MC_NS}><w:body><w:p><w:r><mc:AlternateContent><mc:Choice Requires="w14"/><mc:Fallback><w:t>InRunFallback</w:t></w:Fallback></mc:AlternateContent></w:r></w:p></w:body></w:document>"#
        ),
        &[],
    );
    assert_eq!(rwml::extract_text(&run_ctx).unwrap(), "InRunFallback");
    assert_parity_with_options(&run_ctx, &OpenOptions::new());

    // 4. Inside <w:drawing>
    let drawing_ctx = docx_with(
        &format!(
            r#"<w:document {W_NS} {MC_NS}><w:body><w:p><w:r><w:drawing><mc:AlternateContent><mc:Choice Requires="w14"/><mc:Fallback><w:txbxContent><w:p><w:r><w:t>DrawingFallback</w:t></w:r></w:p></w:txbxContent></mc:Fallback></mc:AlternateContent></w:drawing></w:r></w:p></w:body></w:document>"#
        ),
        &[],
    );
    assert_eq!(rwml::extract_text(&drawing_ctx).unwrap(), "DrawingFallback");
    assert_parity_with_options(&drawing_ctx, &OpenOptions::new());

    // 5. Inside <w:sdt>
    let sdt_ctx = docx_with(
        &format!(
            r#"<w:document {W_NS} {MC_NS}><w:body><w:sdt><mc:AlternateContent><mc:Choice Requires="w14"/><mc:Fallback><w:sdtContent><w:p><w:r><w:t>SdtFallback</w:t></w:r></w:p></w:sdtContent></mc:Fallback></mc:AlternateContent></w:sdt></w:body></w:document>"#
        ),
        &[],
    );
    assert_eq!(rwml::extract_text(&sdt_ctx).unwrap(), "SdtFallback");
    assert_parity_with_options(&sdt_ctx, &OpenOptions::new());

    // 6. Inside <w:sectPr>
    let sectpr_ctx = docx_with(
        &format!(
            r#"<w:document {W_NS} {R_NS} {MC_NS}><w:body><w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><mc:AlternateContent><mc:Choice Requires="w14"/><mc:Fallback><w:headerReference w:type="default" r:id="rIdH1"/></mc:Fallback></mc:AlternateContent></w:sectPr></w:body></w:document>"#
        ),
        &[
            (
                "word/_rels/document.xml.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdH1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#,
            ),
            (
                "word/header1.xml",
                format!(r#"<w:hdr {W_NS}><w:p><w:r><w:t>SectPrFallbackHdr</w:t></w:r></w:p></w:hdr>"#)
                    .as_bytes(),
            ),
        ],
    );
    assert_eq!(
        rwml::extract_text(&sectpr_ctx).unwrap(),
        "Body\nSectPrFallbackHdr"
    );
    assert_parity_with_options(&sectpr_ctx, &OpenOptions::new());

    // 7. Inside word/footnotes.xml
    let fn_ctx = docx_with(
        &format!(
            r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Base</w:t></w:r></w:p></w:body></w:document>"#
        ),
        &[(
            "word/footnotes.xml",
            format!(
                r#"<w:footnotes {W_NS} {MC_NS}><mc:AlternateContent><mc:Choice Requires="w14"/><mc:Fallback><w:footnote w:id="1"><w:p><w:r><w:t>FnFallback</w:t></w:r></w:p></w:footnote></mc:Fallback></mc:AlternateContent></w:footnotes>"#
            )
            .as_bytes(),
        )],
    );
    assert_eq!(rwml::extract_text(&fn_ctx).unwrap(), "Base\nFnFallback");
    assert_parity_with_options(&fn_ctx, &OpenOptions::new());
}

#[test]
fn b6_streaming_wt_text_budget_and_hidden_vanish_whitespace_parity() {
    let opts = OpenOptions::new().with_max_text_bytes(1024);

    // B6-a: Single closed 10 MiB <w:t> rejected incrementally.
    let closed_10m = docx_with(
        &format!(
            r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>{}</w:t></w:r></w:p></w:body></w:document>"#,
            "A".repeat(10 * 1024 * 1024)
        ),
        &[],
    );
    let err = opts
        .extract_text(&closed_10m)
        .expect_err("single 10 MiB <w:t> must fail max_text_bytes");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert_parity_with_options(&closed_10m, &opts);

    // B6-b: Unclosed 10 MiB <w:t> rejected incrementally without falling back.
    let unclosed_10m = docx_with(
        &format!(
            r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>{}"#,
            "A".repeat(10 * 1024 * 1024)
        ),
        &[],
    );
    let err = opts
        .extract_text(&unclosed_10m)
        .expect_err("unclosed 10 MiB <w:t> must fail max_text_bytes");
    assert!(err.is_limit_exceeded(), "unexpected error: {err}");
    assert_parity_with_options(&unclosed_10m, &opts);

    // B6-c: Direct <w:vanish/> with 70,000 spaces does not trip raw_ceiling.
    let hidden_direct = docx_with(
        &format!(
            r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Keep</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>{}</w:t></w:r></w:p></w:body></w:document>"#,
            " ".repeat(70_000)
        ),
        &[],
    );
    assert_eq!(opts.extract_text(&hidden_direct).unwrap(), "Keep");
    assert_parity_with_options(&hidden_direct, &opts);

    // B6-d: Style-inherited <w:vanish/> in styles.xml with 70,000 spaces.
    let styles_vanish = format!(
        r#"<w:styles {W_NS}><w:style w:type="character" w:styleId="HideMe"><w:rPr><w:vanish/></w:rPr></w:style></w:styles>"#
    );
    let hidden_style = docx_with(
        &format!(
            r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Keep</w:t></w:r><w:r><w:rPr><w:rStyle w:val="HideMe"/></w:rPr><w:t>{}</w:t></w:r></w:p></w:body></w:document>"#,
            " ".repeat(70_000)
        ),
        &[("word/styles.xml", styles_vanish.as_bytes())],
    );
    assert_eq!(opts.extract_text(&hidden_style).unwrap(), "Keep");
    assert_parity_with_options(&hidden_style, &opts);
}
