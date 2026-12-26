#![cfg(feature = "docx")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rwml::Document;
use std::process::Command;

fn fixture() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("corpus/public/vendored/python-docx/having-images.docx")
}

fn decode_base64(encoded: &str) -> Vec<u8> {
    let mut decoded = Vec::new();
    let (mut accumulator, mut bits) = (0u32, 0);
    for byte in encoded.bytes().take_while(|byte| *byte != b'=') {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => panic!("invalid base64 byte"),
        };
        accumulator = (accumulator << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            decoded.push((accumulator >> bits) as u8);
        }
    }
    decoded
}

fn assert_embedded_images(markdown: &str, document: &Document) {
    assert!(!markdown.contains("![image]()"));
    let images = document.images();
    // Three unique PNG parts occur five times in the source document.
    assert_eq!(
        images.len(),
        5,
        "the issue's licensed real-producer fixture"
    );
    let payloads: Vec<_> = markdown
        .split("data:image/png;base64,")
        .skip(1)
        .map(|suffix| suffix.split([')', '"']).next().unwrap())
        .collect();
    assert_eq!(payloads.len(), images.len());
    for (payload, image) in payloads.iter().zip(images) {
        assert_eq!(decode_base64(payload), image.bytes.unwrap());
    }
}

#[test]
fn markdown_embeds_vendored_image_bytes_in_reading_order() {
    let document = Document::open(&std::fs::read(fixture()).unwrap()).unwrap();
    assert_embedded_images(&document.to_markdown(), &document);
}

#[test]
fn cli_markdown_preserves_embedded_image_bytes() {
    let output = Command::new(env!("CARGO_BIN_EXE_rwml"))
        .args(["convert", fixture().to_str().unwrap(), "md"])
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output.stderr);
    let document = Document::open(&std::fs::read(fixture()).unwrap()).unwrap();
    assert_embedded_images(&String::from_utf8(output.stdout).unwrap(), &document);
}
