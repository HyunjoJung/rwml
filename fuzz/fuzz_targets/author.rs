#![no_main]
//! Fuzz the `.docx` authoring path (`DocBuilder` -> `write_docx` / `try_write_docx`)
//! from arbitrary bytes. No sequence of bounded builder calls may panic, abort,
//! OOM, or hang, and any emitted `.docx` must survive a reopen without panicking.
//!
//! ```text
//! cargo +nightly fuzz run author
//! ```

use arbitrary::{Arbitrary, Unstructured};
use libfuzzer_sys::fuzz_target;
use rwml::{
    Align, Color, CommentBuilder, ContentControlBuilder, DocBuilder, ParagraphBuilder,
    RevisionBuilder, RunBuilder,
};

const MAX_STR_BYTES: usize = 256;
const MAX_OPS: u8 = 48;
const MAX_TABLE_ROWS: usize = 6;
const MAX_TABLE_COLS: usize = 6;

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

fn arbitrary_color(u: &mut Unstructured<'_>) -> Color {
    let [r, g, b] = <[u8; 3]>::arbitrary(u).unwrap_or([0, 0, 0]);
    Color::rgb(r, g, b)
}

fn arbitrary_align(u: &mut Unstructured<'_>) -> Align {
    match u.int_in_range(0u8..=3).unwrap_or(0) {
        0 => Align::Left,
        1 => Align::Center,
        2 => Align::Right,
        _ => Align::Justify,
    }
}

fn arbitrary_run(u: &mut Unstructured<'_>) -> rwml::Run {
    let mut run = RunBuilder::new(bounded_string(u));
    if bool::arbitrary(u).unwrap_or(false) {
        run = run.bold();
    }
    if bool::arbitrary(u).unwrap_or(false) {
        run = run.italic();
    }
    if bool::arbitrary(u).unwrap_or(false) {
        run = run.underline();
    }
    if bool::arbitrary(u).unwrap_or(false) {
        run = run.rtl();
    }
    if bool::arbitrary(u).unwrap_or(false) {
        run = run.font(bounded_string(u));
    }
    if bool::arbitrary(u).unwrap_or(false) {
        run = run.size_half_pt(u.int_in_range(2u16..=144).unwrap_or(22));
    }
    if bool::arbitrary(u).unwrap_or(false) {
        run = run.color(arbitrary_color(u));
    }
    match u.int_in_range(0u8..=7).unwrap_or(0) {
        1 => run = run.hyperlink(bounded_string(u)),
        2 => run = run.field(bounded_string(u)),
        3 => run = run.bookmark(bounded_string(u)),
        4 => run = run.footnote(bounded_string(u)),
        5 => run = run.endnote(bounded_string(u)),
        6 => {
            let comment = CommentBuilder::new(bounded_string(u)).author(bounded_string(u));
            run = run.comment(comment);
        }
        7 => {
            let rev = if bool::arbitrary(u).unwrap_or(false) {
                RevisionBuilder::insertion()
            } else {
                RevisionBuilder::deletion()
            }
            .author(bounded_string(u));
            run = run.revision(rev);
        }
        _ => {}
    }
    if u.ratio(1u8, 6).unwrap_or(false) {
        let control = ContentControlBuilder::new()
            .alias(bounded_string(u))
            .tag(bounded_string(u));
        run = run.content_control(control);
    }
    run.build()
}

fuzz_target!(|data: &[u8]| {
    let mut u = Unstructured::new(&data[..data.len().min(8_192)]);
    let mut builder = DocBuilder::new();

    if bool::arbitrary(&mut u).unwrap_or(false) {
        builder = builder
            .title(bounded_string(&mut u))
            .subject(bounded_string(&mut u))
            .creator(bounded_string(&mut u))
            .keywords(bounded_string(&mut u))
            .custom_property(bounded_string(&mut u), bounded_string(&mut u));
    }

    let n_ops = u.int_in_range(0u8..=MAX_OPS).unwrap_or(0);
    for _ in 0..n_ops {
        if u.is_empty() {
            break;
        }
        match u.int_in_range(0u8..=12).unwrap_or(0) {
            0 => {
                let mut para = ParagraphBuilder::new()
                    .align(arbitrary_align(&mut u))
                    .spacing_before_pt(f32::arbitrary(&mut u).unwrap_or(0.0))
                    .spacing_after_pt(f32::arbitrary(&mut u).unwrap_or(0.0));
                if bool::arbitrary(&mut u).unwrap_or(false) {
                    para = para.bidi();
                }
                if bool::arbitrary(&mut u).unwrap_or(false) {
                    para = para.shading(arbitrary_color(&mut u));
                }
                let n_runs = u.int_in_range(1u8..=4).unwrap_or(1);
                for _ in 0..n_runs {
                    para = para.push_run(arbitrary_run(&mut u));
                }
                builder = builder.rich_paragraph(para);
            }
            1 => {
                let level = u8::arbitrary(&mut u).unwrap_or(1);
                builder = builder.heading(level, bounded_string(&mut u));
            }
            2 => {
                let n_items = u.int_in_range(1usize..=4).unwrap_or(1);
                let items: Vec<String> = (0..n_items).map(|_| bounded_string(&mut u)).collect();
                let ordered = bool::arbitrary(&mut u).unwrap_or(false);
                let level = u.int_in_range(0u8..=10).unwrap_or(0);
                builder = builder.list_level(items, ordered, level);
            }
            3 => {
                builder = builder.hyperlink(bounded_string(&mut u), bounded_string(&mut u));
            }
            4 => {
                builder = builder.field(bounded_string(&mut u), bounded_string(&mut u));
            }
            5 => {
                let start = u8::arbitrary(&mut u).unwrap_or(1);
                let end = u8::arbitrary(&mut u).unwrap_or(3);
                builder = builder.toc_heading_range(start, end);
            }
            6 => {
                let rows = u.int_in_range(1usize..=MAX_TABLE_ROWS).unwrap_or(1);
                let cols = u.int_in_range(1usize..=MAX_TABLE_COLS).unwrap_or(1);
                let table: Vec<Vec<String>> = (0..rows)
                    .map(|_| (0..cols).map(|_| bounded_string(&mut u)).collect())
                    .collect();
                let headers = u.int_in_range(0usize..=2).unwrap_or(0);
                builder = builder.table_with_header_rows(table, headers);
            }
            7 => {
                builder = builder.header(bounded_string(&mut u));
            }
            8 => {
                builder = builder.footer(bounded_string(&mut u));
            }
            9 => {
                builder = builder.page_break();
            }
            10 => {
                builder = match u.int_in_range(0u8..=2).unwrap_or(0) {
                    0 => builder.section_break(),
                    1 => builder.section_break_even_page(),
                    _ => builder.section_break_odd_page(),
                };
            }
            11 => {
                builder = builder.image(MINIMAL_PNG.to_vec(), "image/png");
            }
            _ => {
                builder = builder.rich_paragraph(ParagraphBuilder::text(bounded_string(&mut u)));
            }
        }
    }

    let model = builder.build();
    let docx = rwml::write_docx(&model);
    let _ = rwml::try_write_docx(&model);
    if !docx.is_empty() {
        if let Ok(doc) = rwml::Document::open(&docx) {
            let _ = doc.text();
            let _ = doc.report().to_json();
        }
    }
});
