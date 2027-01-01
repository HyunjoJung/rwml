//! Generate native Rust parity fixtures and expectations for `bindings/python` tests.
//!
//! Emits synthetic Korean CP949 `.doc`, Korean `.docx`, Korean CP949 `.rtf`,
//! `.doc`-named RTF, an encrypted `.doc`, and native Rust outputs for every
//! public corpus document under `corpus/public/`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::json;

fn korean_doc(encrypted: bool) -> Vec<u8> {
    let (encoded, _, replaced) = encoding_rs::EUC_KR.encode("한글 문서 테스트");
    assert!(!replaced);
    let mut word = vec![0u8; 1024];
    word[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
    word[2..4].copy_from_slice(&0x00C1u16.to_le_bytes());
    let flags: u16 = if encrypted { 0x0200 | 0x0100 } else { 0x0200 };
    word[0x0A..0x0C].copy_from_slice(&flags.to_le_bytes());
    word[0x14..0x16].copy_from_slice(&0x0412u16.to_le_bytes());
    word[32..34].copy_from_slice(&14u16.to_le_bytes());
    word[62..64].copy_from_slice(&22u16.to_le_bytes());
    word[76..80].copy_from_slice(&(encoded.len() as u32).to_le_bytes());
    word[152..154].copy_from_slice(&75u16.to_le_bytes());
    let offset = word.len() as u32;
    word.extend_from_slice(&encoded);
    let mut table = vec![0x02];
    table.extend_from_slice(&16u32.to_le_bytes());
    table.extend_from_slice(&0u32.to_le_bytes());
    table.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
    table.extend_from_slice(&0u16.to_le_bytes());
    table.extend_from_slice(&(0x4000_0000 | (offset * 2)).to_le_bytes());
    table.extend_from_slice(&0u16.to_le_bytes());
    let clx_pair = 154 + 33 * 8;
    word[clx_pair + 4..clx_pair + 8].copy_from_slice(&(table.len() as u32).to_le_bytes());
    let mut compound = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    compound
        .create_stream("WordDocument")
        .unwrap()
        .write_all(&word)
        .unwrap();
    compound
        .create_stream("1Table")
        .unwrap()
        .write_all(&table)
        .unwrap();
    compound.into_inner().into_inner()
}

fn korean_rtf() -> Vec<u8> {
    concat!(
        r"{\rtf1\ansi\ansicpg949\deff0",
        r"{\fonttbl{\f0\fcharset129 Batang;}}",
        r"\pard\f0 \'c7\'d1\'b1\'db \'b9\'ae\'bc\'ad \'c5\'d7\'bd\'ba\'c6\'ae\par}"
    )
    .as_bytes()
    .to_vec()
}

fn zip_part_hashes(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut map = BTreeMap::new();
    for idx in 0..archive.len() {
        let mut entry = archive.by_index(idx).unwrap();
        if entry.is_dir() {
            continue;
        }
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        let name = entry.name().unwrap().into_owned();
        map.insert(name, data);
    }
    map
}

fn collect_public_corpus(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    for sub in [
        "corpus/public/synthetic",
        "corpus/public/vendored/python-docx",
        "corpus/public/benchmark/sample",
    ] {
        let dir = root.join(sub);
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_file() {
                    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                        if matches!(ext, "docx" | "doc" | "rtf") {
                            files.push(path);
                        }
                    }
                }
            }
        }
    }
    files.sort();
    files
}

fn write_expectations(
    output_dir: &Path,
    name: &str,
    bytes: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    let doc = rwml::Document::open(bytes)?;
    let report = doc
        .report()
        .to_json_with_content_warnings(&doc.content_warnings());
    let docx_bytes = doc.to_docx();
    let stem = output_dir.join(name);
    std::fs::write(&stem, bytes)?;
    std::fs::write(output_dir.join(format!("{name}.txt")), doc.text())?;
    std::fs::write(output_dir.join(format!("{name}.main.txt")), doc.main_text())?;
    std::fs::write(
        output_dir.join(format!("{name}.ann.txt")),
        doc.annotation_text(),
    )?;
    std::fs::write(output_dir.join(format!("{name}.md")), doc.to_markdown())?;
    std::fs::write(output_dir.join(format!("{name}.html")), doc.to_html())?;
    std::fs::write(output_dir.join(format!("{name}.report.json")), report)?;
    std::fs::write(output_dir.join(format!("{name}.to_docx.bin")), docx_bytes)?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("usage: parity-fixtures <output-dir>")?,
    );
    if output.exists() {
        std::fs::remove_dir_all(&output)?;
    }
    std::fs::create_dir_all(&output)?;

    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .ok_or("failed to locate repository root")?;

    // Synthetic fixtures
    let legacy = korean_doc(false);
    let encrypted = korean_doc(true);
    let modern = rwml::try_write_docx(
        &rwml::DocBuilder::new()
            .title("Korean Sample")
            .paragraph("한글 문서 테스트")
            .paragraph("Editable line: Draft")
            .table([["Key", "Value"], ["Status", "Pending"]])
            .build(),
    )?;
    let rtf = korean_rtf();

    std::fs::write(output.join("encrypted.doc"), &encrypted)?;

    let mut manifest_entries = Vec::new();
    for (name, bytes) in [
        ("korean-cp949.doc", legacy),
        ("korean.docx", modern.clone()),
        ("korean-cp949.rtf", rtf.clone()),
        ("rtf-disguised-as-doc.doc", rtf),
    ] {
        write_expectations(&output, name, &bytes)?;
        manifest_entries.push(name.to_owned());
    }

    // Native Rust package-preserving edit reference on `having-images.docx`
    let images_docx = repo_root.join("corpus/public/vendored/python-docx/having-images.docx");
    if images_docx.is_file() {
        let orig_bytes = std::fs::read(&images_docx)?;
        let mut doc = rwml::Document::open(&orig_bytes)?;
        let mut session = doc.edit_session()?;
        session.set_core_property(rwml::CoreProperty::Title, "Parity Edited Title")?;
        session.commit()?;
        let edited_bytes = doc.save()?;
        let orig_parts = zip_part_hashes(&orig_bytes);
        let edited_parts = zip_part_hashes(&edited_bytes);
        let untouched: Vec<String> = orig_parts
            .iter()
            .filter_map(|(k, v)| {
                if edited_parts.get(k) == Some(v) {
                    Some(k.clone())
                } else {
                    None
                }
            })
            .collect();
        std::fs::write(output.join("having-images-edited-rust.docx"), &edited_bytes)?;
        std::fs::write(
            output.join("having-images-untouched.json"),
            json!({ "untouched_parts": untouched }).to_string(),
        )?;
    }

    // Public corpus parity fixtures
    for path in collect_public_corpus(repo_root) {
        let rel = path
            .strip_prefix(repo_root)?
            .to_string_lossy()
            .replace('\\', "/");
        let safe_name = rel.replace('/', "__");
        let bytes = std::fs::read(&path)?;
        write_expectations(&output, &safe_name, &bytes)?;
        manifest_entries.push(safe_name);
    }

    std::fs::write(
        output.join("manifest.json"),
        json!({ "fixtures": manifest_entries }).to_string(),
    )?;

    Ok(())
}
