//! Generate repository-owned DOC/DOCX fixtures and independent native expectations.

use std::io::{Cursor, Write};

fn korean_doc() -> Vec<u8> {
    // MS-DOC 2.2.1 (FIB), 2.9.38 (Clx), 2.9.177 (PlcPcd): one compressed
    // Windows-949 piece selected by Korean FibBase.lid. No private input files.
    let (encoded, _, replaced) = encoding_rs::EUC_KR.encode("한글 문서 테스트");
    assert!(!replaced);
    let mut word = vec![0u8; 1024];
    word[0..2].copy_from_slice(&0xA5ECu16.to_le_bytes());
    word[2..4].copy_from_slice(&0x00C1u16.to_le_bytes());
    word[0x0A..0x0C].copy_from_slice(&0x0200u16.to_le_bytes());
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

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::path::PathBuf::from(
        std::env::args()
            .nth(1)
            .ok_or("pass a fresh output directory")?,
    );
    std::fs::create_dir(&output)?;
    let legacy = korean_doc();
    let document = rwml::Document::open(&legacy)?;
    assert_eq!(document.model().meta.codepage, 949);
    assert_eq!(document.text(), "한글 문서 테스트");
    let modern = rwml::write_docx(
        &rwml::DocBuilder::new()
            .paragraph("한글 문서 테스트")
            .build(),
    );
    let rtf = korean_rtf();
    let rtf_doc = rwml::Document::open(&rtf)?;
    assert_eq!(rtf_doc.model().meta.codepage, 949);
    assert_eq!(rtf_doc.text(), "한글 문서 테스트");
    for (name, bytes) in [
        ("korean-cp949.doc", legacy),
        ("korean.docx", modern),
        ("korean-cp949.rtf", rtf),
    ] {
        std::fs::write(output.join(name), &bytes)?;
        for (suffix, value) in [
            ("txt", rwml::wasm::extract_text(&bytes)?),
            ("md", rwml::wasm::markdown(&bytes)?),
            ("html", rwml::wasm::html(&bytes)?),
            ("report.json", rwml::wasm::report_json(&bytes)?),
        ] {
            std::fs::write(output.join(format!("{name}.{suffix}")), value)?;
        }
    }
    Ok(())
}
