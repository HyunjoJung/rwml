//! Page breaks around tables whose caption, repeated header, or rows are kept
//! with what follows. Unless noted, Word 16 breaks the same documents the same way.

use std::io::Write;

use super::*;
use crate::Document;

const KEEP: &str = "<w:keepNext/>";
const CANT_SPLIT: &str = "<w:cantSplit/>";
const HEADER: &str = "<w:cantSplit/><w:tblHeader/>";
const TWO_COLUMNS: &str = r#"<w:cols w:num="2" w:space="360"/>"#;

/// One 12pt line of text.
fn line(text: &str, properties: &str) -> String {
    format!(
        r#"<w:p><w:pPr>{properties}<w:widowControl w:val="0"/><w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="exact"/></w:pPr><w:r><w:rPr><w:sz w:val="16"/></w:rPr><w:t>{text}</w:t></w:r></w:p>"#
    )
}

/// Lines named `gap` that leave `left` points of the 348pt body.
fn filler(left: u32) -> String {
    let twips = (348 - left) * 20 / 4;
    line("gap", "")
        .replace(r#"w:line="240""#, &format!(r#"w:line="{twips}""#))
        .repeat(4)
}

fn row(properties: &str, cells: &[String]) -> String {
    let cells = cells
        .iter()
        .map(|cell| format!("<w:tc>{cell}</w:tc>"))
        .collect::<String>();
    format!("<w:tr><w:trPr>{properties}</w:trPr>{cells}</w:tr>")
}

/// A one-cell row whose lines are `name` followed by a letter.
fn text_row(name: &str, properties: &str, lines: usize, paragraph: &str) -> String {
    let lines = ('a'..)
        .take(lines)
        .map(|letter| line(&format!("{name}{letter}"), paragraph))
        .collect();
    row(properties, &[lines])
}

fn table(rows: &[String]) -> String {
    format!(
        r#"<w:tbl><w:tblPr><w:tblCellMar><w:top w:w="0" w:type="dxa"/><w:bottom w:w="0" w:type="dxa"/></w:tblCellMar></w:tblPr>{}</w:tbl>"#,
        rows.concat()
    )
}

fn header() -> String {
    row(HEADER, &[line("H", "")])
}

/// Two-line rows named from 1.
fn body_rows(count: usize, properties: &str, paragraph: &str) -> Vec<String> {
    (1..=count)
        .map(|index| text_row(&index.to_string(), properties, 2, paragraph))
        .collect()
}

/// One header line and three two-line body rows.
fn header_table(body_properties: &str) -> String {
    let mut rows = vec![header()];
    rows.extend(body_rows(3, body_properties, ""));
    table(&rows)
}

fn docx(body: &str, columns: &str, compatibility_mode: Option<u32>) -> Vec<u8> {
    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    const PACKAGE: &str = "http://schemas.openxmlformats.org/package/2006";
    const OFFICE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    const PART: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml";
    let mode = compatibility_mode.map_or(String::new(), |mode| {
        format!(
            r#"<w:compat><w:compatSetting w:name="compatibilityMode" w:uri="http://schemas.microsoft.com/office/word" w:val="{mode}"/></w:compat>"#
        )
    });
    let parts = [
        (
            "[Content_Types].xml",
            format!(
                r#"<Types xmlns="{PACKAGE}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="{PART}.document.main+xml"/><Override PartName="/word/settings.xml" ContentType="{PART}.settings+xml"/></Types>"#
            ),
        ),
        (
            "_rels/.rels",
            format!(
                r#"<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rId1" Type="{OFFICE}/officeDocument" Target="word/document.xml"/></Relationships>"#
            ),
        ),
        (
            "word/_rels/document.xml.rels",
            format!(
                r#"<Relationships xmlns="{PACKAGE}/relationships"><Relationship Id="rId1" Type="{OFFICE}/settings" Target="settings.xml"/></Relationships>"#
            ),
        ),
        (
            "word/settings.xml",
            format!("<w:settings {W}>{mode}</w:settings>"),
        ),
        (
            "word/document.xml",
            format!(
                r#"<w:document {W}><w:body>{body}<w:sectPr><w:pgSz w:w="8400" w:h="8400"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/>{columns}</w:sectPr></w:body></w:document>"#
            ),
        ),
    ];
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, body) in parts {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn push_line_text(line: &LineLayout, words: &mut Vec<String>) {
    if let Some(CellVisual::NestedRow { row }) = &line.cell_visual {
        push_row_text(row, words);
    }
    if let Some(run) = line.runs.first().filter(|run| &*run.text != "gap") {
        words.push(run.text.to_string());
    }
}

fn push_row_text(row: &RowLayout, words: &mut Vec<String>) {
    for line in row.cells.iter().flat_map(|cell| &cell.lines) {
        push_line_text(line, words);
    }
}

/// The lines on each page, with columns run together and pages split by `|`.
fn layout_in(body: &str, columns: &str, compatibility_mode: Option<u32>) -> String {
    let document = Document::open(&docx(body, columns, compatibility_mode)).unwrap();
    let mut font_cx =
        strict_font_context(&[rwml_fonts::noto_sans_kr_subset().to_vec()], false).unwrap();
    let mut tcx = TextCx {
        font_cx: &mut font_cx,
        layout_cx: &mut LayoutContext::new(),
        font_cache: &mut HashMap::new(),
    };
    document.with_render_model_and_hints(|model, hints| {
        let geom = Geom::from_setup(&model.setup.page);
        let mut capture = LayoutCapture::default();
        let pagination = collect_and_paginate_pdf_flow(
            model,
            geom,
            &mut tcx,
            &mut capture,
            hints,
            &[],
            None,
            usize::MAX,
        );
        let pages = pagination.pages.iter().map(|page| {
            let mut words = Vec::new();
            for placed in page {
                match &placed.item {
                    FlowItem::Line(line) => push_line_text(line, &mut words),
                    FlowItem::Row(row) => push_row_text(row, &mut words),
                    _ => {}
                }
            }
            words.join(" ")
        });
        pages.collect::<Vec<_>>().join(" | ")
    })
}

fn layout(body: &str) -> String {
    layout_in(body, "", Some(15))
}

#[test]
fn a_kept_caption_moves_with_the_header_and_first_body_row() {
    let caption = line("C", KEEP);
    let splittable = header_table("");
    let whole = header_table(CANT_SPLIT);
    let plain = table(&body_rows(3, "", ""));
    let plain_whole = table(&body_rows(3, CANT_SPLIT, ""));
    for (left, table, expected) in [
        (32, &splittable, " | C H 1a 1b 2a 2b 3a 3b"),
        (45, &splittable, "C H 1a | H 1b 2a 2b 3a 3b"),
        (45, &whole, " | C H 1a 1b 2a 2b 3a 3b"),
        (58, &whole, "C H 1a 1b | H 2a 2b 3a 3b"),
        // Without a repeated header the caption still needs the first row.
        (18, &plain, " | C 1a 1b 2a 2b 3a 3b"),
        (32, &plain, "C 1a | 1b 2a 2b 3a 3b"),
        (32, &plain_whole, " | C 1a 1b 2a 2b 3a 3b"),
        (45, &plain_whole, "C 1a 1b | 2a 2b 3a 3b"),
    ] {
        let body = format!("{}{caption}{table}", filler(left));
        assert_eq!(layout(&body), expected, "{left}pt left");
    }
    // The space above and below the caption counts too.
    for space in [r#"w:before="0""#, r#"w:after="0""#] {
        let caption = caption.replace(space, &space.replace('0', "360"));
        let body = |left| format!("{}{caption}{splittable}", filler(left));
        assert_eq!(layout(&body(45)), " | C H 1a 1b 2a 2b 3a 3b", "{space}");
        assert_eq!(layout(&body(64)), "C H 1a | H 1b 2a 2b 3a 3b", "{space}");
    }
    // An empty cell does not separate the table from its caption, but an empty
    // paragraph between them does.
    let empty_cell = table(&[
        header(),
        row(
            CANT_SPLIT,
            &[line("1", ""), "<w:p><w:pPr/></w:p>".to_string()],
        ),
    ]);
    let body = format!("{}{caption}{empty_cell}", filler(32));
    assert_eq!(layout(&body), " | C H 1");
    let body = format!("{}{caption}<w:p/>{splittable}", filler(32));
    assert_eq!(layout(&body), "C | H 1a 1b 2a 2b 3a 3b");
    // A caption that is not kept stays behind.
    let body = format!("{}{}{splittable}", filler(32), line("C", ""));
    assert_eq!(layout(&body), "C | H 1a 1b 2a 2b 3a 3b");
}

#[test]
fn consecutive_kept_paragraphs_move_with_the_table() {
    let table = header_table("");
    let kept = |name| line(name, KEEP);
    let captions = kept("A") + &kept("B") + &kept("C");
    let body = format!("{}{captions}{table}", filler(45));
    assert_eq!(layout(&body), " | A B C H 1a 1b 2a 2b 3a 3b");
    let body = format!("{}{captions}{table}", filler(70));
    assert_eq!(layout(&body), "A B C H 1a | H 1b 2a 2b 3a 3b");
    // A paragraph that is not kept ends the group before it.
    let captions = kept("A") + &line("B", "") + &kept("C");
    let body = format!("{}{captions}{table}", filler(45));
    assert_eq!(layout(&body), "A B | C H 1a 1b 2a 2b 3a 3b");
}

/// Word starts these groups on a fresh page and can leave the caption alone there.
/// Breaking them where they fall avoids that nearly empty page.
#[test]
fn a_group_too_tall_for_a_page_breaks_where_it_falls() {
    let caption = line("C", KEEP);
    let tall = row(CANT_SPLIT, &[line("t", "").repeat(40)]);
    let tall = table(&[header(), tall]);
    let result = layout(&format!("{}{caption}{tall}", filler(60)));
    let pages = result.split(" | ").collect::<Vec<_>>();
    assert_eq!((pages.len(), pages[0]), (3, "C H"));
    let rows = table(&body_rows(20, "", KEEP));
    let result = layout(&format!("{}{rows}", filler(60)));
    let pages = result.split(" | ").collect::<Vec<_>>();
    assert_eq!((pages.len(), pages[0]), (3, "1a 1b 2a 2b"));
}

/// A repeated header and one-line rows, all kept with the next row.
fn kept_table(rows: std::ops::RangeInclusive<usize>) -> String {
    let rows = rows.map(|name| row("", &[line(&name.to_string(), KEEP)]));
    table(
        &std::iter::once(row(HEADER, &[line("H", KEEP)]))
            .chain(rows)
            .collect::<Vec<_>>(),
    )
}

#[test]
fn a_kept_group_too_tall_for_a_page_still_keeps_its_start() {
    let captions = line("C", KEEP) + &line("D", KEEP);
    let first_pages = |body: String| {
        let result = layout(&body);
        let mut pages = result.split(" | ").map(str::to_string);
        (pages.next().unwrap(), pages.next().unwrap())
    };
    // A page holds the table with one caption but not with two, or not even alone.
    let one_page = format!("{}{}", line("D", KEEP), kept_table(1..=23));
    assert!(!layout(&one_page).contains('|'));
    assert!(layout(&(line("C", KEEP) + &one_page)).contains('|'));
    for rows in [23, 40] {
        let rows = kept_table(1..=rows);
        let (first, second) = first_pages(format!("{}{captions}{rows}", filler(44)));
        assert_eq!(first, "");
        assert!(second.starts_with("C D H 1 2 "), "{second}");
        let (first, second) = first_pages(format!("{}{captions}{rows}", filler(56)));
        assert_eq!(first, "C D H 1");
        assert!(second.starts_with("H 2 3 "), "{second}");
    }
    let rows = kept_table(1..=40);
    let (first, second) = first_pages(format!("{}{rows}", filler(20)));
    assert_eq!(first, "");
    assert!(second.starts_with("H 1 2 "), "{second}");
}

/// A run of kept tables that no page can hold fills its pages. Every table stays whole
/// and with its caption. Word also keeps the tables whole, but it always starts such a
/// run on a fresh page and can leave a caption alone at the end of a page.
#[test]
fn a_run_of_kept_tables_taller_than_a_page_fills_its_pages() {
    let run = |count: usize, caption: &str, between: &str| {
        let tables = (0..count).map(|index| {
            let rows = (1..=4).map(|row| row_named(&format!("{index}.{row}")));
            let caption = match caption {
                "" => String::new(),
                name => line(&format!("{name}{index}"), KEEP),
            };
            caption + &table(&rows.collect::<Vec<_>>())
        });
        tables.collect::<Vec<_>>().join(between)
    };
    let expect = |pages: &[std::ops::Range<usize>], caption: &str| {
        let page = |tables: &std::ops::Range<usize>| {
            let table = |index| {
                let rows = (1..=4).map(|row| format!("{index}.{row}"));
                let caption = (!caption.is_empty()).then(|| format!("{caption}{index}"));
                caption.into_iter().chain(rows).collect::<Vec<_>>()
            };
            tables.clone().flat_map(table).collect::<Vec<_>>().join(" ")
        };
        pages.iter().map(page).collect::<Vec<_>>().join(" | ")
    };
    let kept_blank = r#"<w:p><w:pPr><w:keepNext/><w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/></w:pPr></w:p>"#;
    let end = line("E", "");
    // A page holds four captioned tables or five without captions.
    for (caption, between, pages) in [
        ("C", "", vec![0..4, 4..8, 8..12]),
        ("C", kept_blank, vec![0..4, 4..8, 8..12]),
        ("", kept_blank, vec![0..5, 5..10, 10..12]),
    ] {
        let body = run(12, caption, between) + &end;
        let expected = expect(&pages, caption) + " E";
        assert_eq!(layout(&body), expected, "{caption:?}");
        // The largest part that fits a page moves first.
        let moved = layout(&format!("{}{body}", filler(100)));
        assert_eq!(moved, format!(" | {expected}"), "{caption:?}");
    }
}

fn row_named(name: &str) -> String {
    row("", &[line(name, KEEP)])
}

#[test]
fn a_kept_run_taller_than_a_page_leaves_only_its_last_paragraph_with_the_table() {
    let run = |count: usize| line("k", KEEP).repeat(count - 1) + &line("C", KEEP);
    // The run fills the first page and two lines short of the second.
    let result = layout(&format!("{}{}", run(56), kept_table(1..=3)));
    let pages = result.split(" | ").collect::<Vec<_>>();
    assert_eq!(pages.len(), 3);
    assert_eq!(pages[1], ["k"; 26].join(" "));
    assert_eq!(pages[2], "C H 1 2 3");
}

/// The first line of each page after the first.
fn page_starts(body: &str) -> String {
    let result = layout(body);
    let starts = result
        .split(" | ")
        .skip(1)
        .map(|page| page.split(' ').next().unwrap());
    starts.collect::<Vec<_>>().join(" ")
}

/// Moves each layout down the page one line at a time and compares every page
/// break with Word 16. A 6pt gap that rwml adds below a table explains the
/// positions listed as different.
#[test]
fn page_breaks_match_word_at_every_position() {
    let blank = |properties: &str| {
        format!(
            r#"<w:p><w:pPr>{properties}<w:spacing w:before="0" w:after="0" w:line="20" w:lineRule="exact"/></w:pPr></w:p>"#
        )
    };
    let [caption, second, heading] = ["C", "D", "T"].map(|name| line(name, KEEP));
    let end = line("E", "");
    let page_break = line("P", "<w:pageBreakBefore/>");
    let (first, other) = (kept_table(1..=3), kept_table(4..=6));
    let plain = {
        let rows = (1..=3).map(|name: usize| row("", &[line(&name.to_string(), "")]));
        table(&std::iter::once(header()).chain(rows).collect::<Vec<_>>())
    };
    // Page starts in Word with 1 to 13 lines left, and those that differ in rwml.
    type Sweep = (
        &'static str,
        String,
        [&'static str; 13],
        &'static [(usize, &'static str)],
    );
    let sweeps: [Sweep; 7] = [
        (
            "kept heading at the end",
            format!("{caption}{first}{heading}"),
            ["C", "C", "C", "C", "C", "", "", "", "", "", "", "", ""],
            &[(6, "C")],
        ),
        (
            "blank, then a kept heading before a page break",
            format!("{caption}{first}{}{heading}{page_break}", blank("")),
            [
                "C P", "C P", "C P", "C P", "T P", "P", "P", "P", "P", "P", "P", "P", "P",
            ],
            &[(6, "T P")],
        ),
        (
            "two kept tables with a blank between them",
            format!(
                "{caption}{first}{}{second}{other}{}{end}",
                blank(""),
                blank("")
            ),
            ["C", "C", "C", "C", "D", "D", "D", "D", "D", "E", "", "", ""],
            &[(10, "D"), (11, "D"), (12, "E")],
        ),
        (
            "two kept tables with a kept blank between them",
            format!(
                "{caption}{first}{}{second}{other}{}{end}",
                blank(KEEP),
                blank("")
            ),
            ["C", "C", "C", "C", "C", "C", "C", "C", "C", "E", "", "", ""],
            &[(10, "C"), (11, "C"), (12, "E")],
        ),
        (
            "two kept tables without captions",
            format!("{first}{}{other}{}{end}", blank(""), blank("")),
            ["H", "H", "H", "H", "H", "H", "H", "E", "", "", "", "", ""],
            &[(8, "H"), (9, "H"), (10, "E")],
        ),
        (
            "caption above a table without kept rows",
            format!("{caption}{plain}{}{end}", blank("")),
            ["C", "C", "H", "H", "E", "", "", "", "", "", "", "", ""],
            &[(6, "E")],
        ),
        (
            "caption, blank, table",
            format!("{caption}{}{plain}{end}", blank("")),
            ["H", "H", "H", "H", "E", "", "", "", "", "", "", "", ""],
            &[(6, "E")],
        ),
    ];
    for (name, body, word, different) in sweeps {
        for (lines, word) in (1..).zip(word) {
            let expected = different
                .iter()
                .find(|(position, _)| *position == lines as usize)
                .map_or(word, |(_, starts)| starts);
            let starts = page_starts(&format!("{}{body}", filler(lines * 12 + 8)));
            assert_eq!(starts, expected, "{name}, {lines} lines left");
        }
    }
}

#[test]
fn a_table_longer_than_a_page_only_keeps_its_start_with_the_caption() {
    let mut rows = vec![header()];
    rows.extend(body_rows(30, CANT_SPLIT, ""));
    let long = table(&rows);
    let first_page = |left| {
        let result = layout(&format!("{}{}{long}", filler(left), line("C", KEEP)));
        let pages = result.split(" | ").collect::<Vec<_>>();
        assert!(pages[1..].iter().all(|page| page.contains("H ")));
        pages[0].to_string()
    };
    assert_eq!(first_page(40), "");
    assert_eq!(first_page(50), "C H 1a 1b");
}

#[test]
fn the_first_paragraph_of_the_first_cell_keeps_a_row_with_the_next_one() {
    let cell = |first: &str, second: &str| line("a", first) + &line("b", second);
    let next = row(CANT_SPLIT, &[cell("", ""), cell("", "")]);
    let moves = |cells: &[String]| {
        let body = format!("{}{}", filler(32), table(&[row("", cells), next.clone()]));
        layout(&body).starts_with(" | ")
    };
    assert!(moves(&[cell(KEEP, KEEP), cell("", "")]));
    assert!(moves(&[cell(KEEP, ""), cell("", "")]));
    assert!(!moves(&[cell("", KEEP), cell("", "")]));
    assert!(!moves(&[cell("", ""), cell(KEEP, KEEP)]));
    // An empty paragraph leaves no block in the model but still decides.
    let empty = |properties: &str| format!("<w:p><w:pPr>{properties}</w:pPr></w:p>");
    assert!(moves(&[empty(KEEP), cell("", "")]));
    assert!(!moves(&[empty(""), cell(KEEP, KEEP)]));
    assert!(!moves(&["<w:p/>".to_string(), cell(KEEP, KEEP)]));

    // So does the empty paragraph of a vertically merged continuation.
    let merged = |state: &str, content: String| {
        format!(r#"<w:tcPr><w:vMerge w:val="{state}"/></w:tcPr>{content}"#)
    };
    let first_page = |first: &str, second: &str| {
        let rows = [
            row("", &[merged("restart", line("M", "")), cell("", "")]),
            row(
                "",
                &[merged("continue", empty(first)), cell(second, second)],
            ),
            next.clone(),
        ];
        let result = layout(&format!("{}{}", filler(56), table(&rows)));
        result.split(" | ").next().unwrap().to_string()
    };
    assert_eq!(first_page(KEEP, ""), "M a b");
    assert_eq!(first_page("", KEEP), "M a b a b");
}

#[test]
fn kept_rows_group_from_the_middle_and_the_end_of_a_table() {
    let [first, second] = [1, 2].map(|name| text_row(&name.to_string(), "", 2, ""));
    let kept = text_row("K", "", 2, KEEP);
    let last = text_row("L", CANT_SPLIT, 2, "");
    let rows = [header(), first.clone(), second.clone(), kept.clone(), last];
    let body = format!("{}{}", filler(92), table(&rows));
    assert_eq!(layout(&body), "H 1a 1b 2a 2b | H Ka Kb La Lb");

    // A kept last row holds on to the paragraph below the table.
    let below = line("P", "");
    let body = format!("{}{}{below}", filler(50), table(&[first.clone(), kept]));
    assert_eq!(layout(&body), "1a 1b | Ka Kb P");
    let body = format!("{}{}{below}", filler(50), table(&[first, second]));
    assert_eq!(layout(&body), "1a 1b 2a 2b | P");
}

#[test]
fn groups_move_to_the_next_column_but_not_across_a_section_break() {
    let table = header_table("");
    let caption = line("C", KEEP);
    // The second column of the same page holds the whole group.
    let body = format!("{}{caption}{table}", filler(30));
    assert_eq!(
        layout_in(&body, TWO_COLUMNS, Some(15)),
        "C H 1a 1b 2a 2b 3a 3b"
    );
    // From the last column the group moves to the next page.
    let body = format!("{}{}{caption}{table}", filler(0), filler(30));
    let expected = " | C H 1a 1b 2a 2b 3a 3b";
    assert_eq!(layout_in(&body, TWO_COLUMNS, Some(15)), expected);

    let section = r#"<w:sectPr><w:pgSz w:w="8400" w:h="8400"/><w:pgMar w:top="720" w:right="720" w:bottom="720" w:left="720"/></w:sectPr>"#;
    let caption = line("C", &format!("{KEEP}{section}"));
    let body = format!("{}{caption}{table}", filler(30));
    assert_eq!(layout(&body), "C | H 1a 1b 2a 2b 3a 3b");
}

#[test]
fn nested_headers_and_captions_stay_with_the_nested_body() {
    let place = |content: String, mode| {
        let cell = line("O", "") + &content + &line("E", "");
        layout_in(
            &format!("{}{}", filler(45), table(&[row("", &[cell])])),
            "",
            Some(mode),
        )
    };
    let nested = header_table(CANT_SPLIT);
    assert_eq!(place(nested.clone(), 15), "O | H 1a 1b 2a 2b 3a 3b E");
    assert_eq!(place(nested.clone(), 14), "O H | 1a 1b 2a 2b 3a 3b E");
    let captioned = line("C", KEEP) + &nested;
    assert_eq!(place(captioned.clone(), 15), "O | C H 1a 1b 2a 2b 3a 3b E");
    assert_eq!(place(captioned, 14), "O C H | 1a 1b 2a 2b 3a 3b E");
    // An empty paragraph that is not kept lets the caption stay behind.
    let whole = table(&body_rows(1, CANT_SPLIT, ""));
    let separated = |blank: &str| place(line("C", KEEP) + blank + &whole, 15);
    assert_eq!(separated(""), "O | C 1a 1b E");
    assert_eq!(separated("<w:p/>"), "O C | 1a 1b E");
    // The rows of a nested table are not kept with each other.
    let rows = table(&body_rows(3, "", KEEP));
    assert_eq!(place(rows, 15), "O 1a 1b | 2a 2b 3a 3b E");
}

/// Word splits the body row below the header instead. Neither leaves a page that
/// holds only the header or the caption.
#[test]
fn a_nested_group_too_tall_for_a_page_breaks_where_it_falls() {
    let place = |above: &str, lines: usize, repeated_header: &str| {
        let tall = row(CANT_SPLIT, &[line("t", "").repeat(lines)]);
        let nested = if above == "H" {
            table(&[header(), tall])
        } else {
            line(above, KEEP) + &table(&[tall])
        };
        let outer = row("", &[nested + &line("E", "")]);
        let rows = match repeated_header {
            "" => table(&[outer]),
            name => table(&[row(HEADER, &[line(name, "")]), outer]),
        };
        let result = layout(&format!("{}{rows}", filler(56)));
        result.split(" | ").next().unwrap().to_string()
    };
    for above in ["H", "C"] {
        assert_eq!(place(above, 29, ""), above);
        // A shorter group fits a page, unless an outer header repeats there.
        assert_eq!(place(above, 27, ""), "");
        assert_eq!(place(above, 27, "O"), format!("O {above}"));
    }
}

#[test]
fn older_compatibility_modes_leave_the_header_but_keep_the_caption() {
    let caption = line("C", KEEP);
    let table = header_table(CANT_SPLIT);
    let body = format!("{}{caption}{table}", filler(45));
    for mode in [None, Some(11), Some(12), Some(14)] {
        let result = layout_in(&body, "", mode);
        assert_eq!(result, "C H | H 1a 1b 2a 2b 3a 3b", "mode {mode:?}");
    }
    let together = " | C H 1a 1b 2a 2b 3a 3b";
    assert_eq!(layout_in(&body, "", Some(16)), together);
    let body = format!("{}{caption}{table}", filler(18));
    assert_eq!(layout_in(&body, "", Some(12)), together);
}
