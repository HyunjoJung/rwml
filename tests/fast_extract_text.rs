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
