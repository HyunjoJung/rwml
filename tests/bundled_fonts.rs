#![cfg(all(feature = "render", feature = "bundled-fonts"))]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rwml::DocBuilder;

#[test]
fn bundled_font_rendering_produces_pdf_for_korean_hanja_arabic_hebrew_and_latin_text() {
    let model = DocBuilder::new()
        .paragraph("안녕하세요 rwml 보고서")
        .paragraph("契約書 第一條 (계약서)")
        .paragraph("مرحبا بالعالم ١٢٣")
        .paragraph("שלום עולם 123")
        .paragraph("Latin line")
        .build();

    let pdf = rwml::try_render_pdf_bundled(&model).expect("bundled font render succeeds");

    assert!(!pdf.is_empty());
    assert!(pdf.starts_with(b"%PDF"));
}

#[test]
fn bundled_font_rendering_handles_long_multibyte_paragraph_crossing_64kib_utf8_boundary() {
    // A single >65,535-byte multibyte paragraph exercises Parley's u16 cluster
    // offset wrap where raw cluster ranges can fall mid-character in UTF-8.
    let long_korean = "가나다".repeat(7_400); // 66,600 bytes
    let mixed_boundary = format!("가{}•e\u{0301}가나", "a".repeat(65_530));
    let model = DocBuilder::new()
        .paragraph(long_korean)
        .paragraph(mixed_boundary)
        .build();

    let pdf = rwml::try_render_pdf_bundled(&model)
        .expect("long multibyte UTF-8 paragraph should render to PDF without panicking");

    assert!(!pdf.is_empty());
    assert!(pdf.starts_with(b"%PDF"));

    // Also render on a single oversized page so wrapped-offset glyphs past byte
    // 65,535 are emitted through PageScene validation and Krilla PDF encoding.
    let mut single_page = DocBuilder::new()
        .paragraph(format!("가{}가나다", "a".repeat(65_531)))
        .build();
    single_page.setup.page.width_pt = 4_000.0;
    single_page.setup.page.height_pt = 4_000.0;

    let single_page_pdf = rwml::try_render_pdf_bundled(&single_page)
        .expect("single-page render past 64 KiB byte offset should succeed");

    assert!(!single_page_pdf.is_empty());
    assert!(single_page_pdf.starts_with(b"%PDF"));
}
