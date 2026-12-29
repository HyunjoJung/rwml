#![no_main]

use libfuzzer_sys::fuzz_target;
use rwml::{Document, OpenOptions};

fuzz_target!(|data: &[u8]| {
    // Exercise both raw inputs (which may already contain an RTF header or BOM)
    // and inputs forced into the RTF reader via a leading `{\rtf1` prefix.
    exercise_rtf(data);

    let mut prefixed = Vec::with_capacity(6usize.saturating_add(data.len()));
    prefixed.extend_from_slice(b"{\\rtf1");
    prefixed.extend_from_slice(data);
    exercise_rtf(&prefixed);
});

fn exercise_rtf(bytes: &[u8]) {
    let options = OpenOptions::new()
        .with_max_text_bytes(1 << 20)
        .with_max_total_media_bytes(1 << 20);
    if let Ok(doc) = options.open(bytes) {
        let _ = doc.text();
        let _ = doc.to_markdown_with_max_bytes(1 << 20);
        let _ = doc.to_html_with_max_bytes(1 << 20);
        let _ = doc.to_docx();
        let _ = doc.report().to_json();
        let _ = doc.content_warnings();
        let _ = doc.fields();
        let _ = doc.core_properties();
    }
    if let Ok(doc) = OpenOptions::new()
        .with_max_text_bytes(64 << 10)
        .with_skip_image_bytes(true)
        .open(bytes)
    {
        let _ = doc.report();
        let _ = doc.content_warnings();
    }
    let _ = Document::open(bytes).map(|doc| doc.char_count());
}
