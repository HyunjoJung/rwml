#![no_main]
//! Fuzz the `.docx` preservation edit surface on arbitrary bytes: if the input
//! opens, exercise `EditSession` (commit and rollback), direct edits, read-view
//! refresh, and a `save -> reopen -> save` round-trip. Every edit may fail on
//! malformed input; the invariant is no panic, abort, OOM, or hang while
//! exercising XmlTree promotion/serialization and rollback paths.
//!
//! ```text
//! cargo +nightly fuzz run edit
//! ```

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;

const MAX_OPS: u8 = 12;
const MAX_STR_BYTES: usize = 128;

const MINIMAL_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x08, 0x02, 0x00, 0x00, 0x00, 0x36, 0x88, 0x49,
    0xD6, 0x00, 0x00, 0x00, 0x0B, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0x60, 0xC0, 0x02, 0x00,
    0x00, 0x15, 0x00, 0x01, 0x39, 0xC1, 0xE0, 0x23, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

fn bounded_string(u: &mut Unstructured<'_>) -> String {
    let mut s = String::arbitrary(u).unwrap_or_default();
    if s.len() > MAX_STR_BYTES {
        let mut end = MAX_STR_BYTES;
        while end > 0 && !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    s
}

fn arbitrary_core_property(u: &mut Unstructured<'_>) -> rwml::CoreProperty {
    match u.int_in_range(0u8..=12).unwrap_or(0) {
        0 => rwml::CoreProperty::Title,
        1 => rwml::CoreProperty::Subject,
        2 => rwml::CoreProperty::Creator,
        3 => rwml::CoreProperty::Description,
        4 => rwml::CoreProperty::Keywords,
        5 => rwml::CoreProperty::LastModifiedBy,
        6 => rwml::CoreProperty::Category,
        7 => rwml::CoreProperty::ContentStatus,
        8 => rwml::CoreProperty::Created,
        9 => rwml::CoreProperty::Modified,
        10 => rwml::CoreProperty::LastPrinted,
        11 => rwml::CoreProperty::Revision,
        _ => rwml::CoreProperty::Version,
    }
}

fn apply_one_edit(doc: &mut rwml::Document, u: &mut Unstructured<'_>) {
    match u.int_in_range(0u8..=15).unwrap_or(0) {
        0 => {
            let prop = arbitrary_core_property(u);
            let value = bounded_string(u);
            let _ = doc.set_core_property(prop, &value);
        }
        1 => {
            let needle = bounded_string(u);
            let text = bounded_string(u);
            let author = bounded_string(u);
            let _ = doc.add_comment_on_text(&needle, &text, &author);
        }
        2 => {
            let needle = bounded_string(u);
            let text = bounded_string(u);
            let _ = doc.add_footnote_on_text(&needle, &text);
        }
        3 => {
            let needle = bounded_string(u);
            let text = bounded_string(u);
            let _ = doc.add_endnote_on_text(&needle, &text);
        }
        4 => {
            let table = u.int_in_range(0usize..=4).unwrap_or(0);
            let row = u.int_in_range(0usize..=8).unwrap_or(0);
            let col = u.int_in_range(0usize..=8).unwrap_or(0);
            let text = bounded_string(u);
            let _ = doc.set_table_cell_text(table, row, col, &text);
        }
        5 => {
            let index = u.int_in_range(0usize..=4).unwrap_or(0);
            let target = bounded_string(u);
            let _ = doc.set_hyperlink_target(index, &target);
        }
        6 => {
            let id = bounded_string(u);
            let text = bounded_string(u);
            let _ = doc.set_comment_text(&id, &text);
        }
        7 => {
            let needle = bounded_string(u);
            let replacement = bounded_string(u);
            let _ = doc.replace_note_text(&needle, &replacement);
        }
        8 => {
            let needle = bounded_string(u);
            let replacement = bounded_string(u);
            let _ = doc.replace_header_footer_text(&needle, &replacement);
        }
        9 => {
            let needle = bounded_string(u);
            let replacement = bounded_string(u);
            let _ = doc.replace_text_in_part("word/document.xml", &needle, &replacement);
        }
        10 => {
            let needle = bounded_string(u);
            let replacement = bounded_string(u);
            let _ = doc.replace_body_text(&needle, &replacement);
        }
        11 => {
            let index = u.int_in_range(0usize..=4).unwrap_or(0);
            let text = bounded_string(u);
            let _ = doc.set_field_result(index, &text);
        }
        12 => {
            let tag = bounded_string(u);
            let value = bounded_string(u);
            let _ = doc.fill_content_control_by_tag(&tag, &value);
        }
        13 => {
            let key = bounded_string(u);
            let value = bounded_string(u);
            let _ = doc.fill_template_fields([(key.as_str(), value.as_str())]);
        }
        14 => {
            let _ = doc.add_image_png(MINIMAL_PNG, "f.png");
        }
        _ => {
            if bool::arbitrary(u).unwrap_or(false) {
                let _ = doc.accept_all_revisions();
            } else {
                let _ = doc.reject_all_revisions();
            }
        }
    }
}

fuzz_target!(|data: &[u8]| {
    let Ok(mut doc) = rwml::Document::open(data) else {
        return;
    };

    let _ = doc.edit_capability();
    let _ = doc.edited_parts();

    let mut u = Unstructured::new(&data[..data.len().min(4_096)]);

    // Exercise transactional EditSession: commit, rollback, or drop.
    if let Ok(mut session) = doc.edit_session() {
        let session_ops = u.int_in_range(1u8..=4).unwrap_or(1);
        for _ in 0..session_ops {
            if u.is_empty() {
                break;
            }
            apply_one_edit(&mut session, &mut u);
        }
        match u.int_in_range(0u8..=2).unwrap_or(0) {
            0 => {
                let _ = session.commit();
            }
            1 => session.rollback(),
            _ => drop(session),
        }
    }

    // Exercise direct package-preserving edits and explicit read-view refresh.
    let direct_ops = u.int_in_range(0u8..=MAX_OPS).unwrap_or(0);
    for _ in 0..direct_ops {
        if u.is_empty() {
            break;
        }
        apply_one_edit(&mut doc, &mut u);
    }
    let _ = doc.refresh_read_view();

    let Ok(saved) = doc.save() else {
        return;
    };
    // save -> reopen -> save exercises serialization and re-parse of self-produced output.
    if let Ok(reopened) = rwml::Document::open(&saved) {
        let _ = reopened.text();
        let _ = reopened.save();
    }
});
