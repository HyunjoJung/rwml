//! Integration tests for core RTF reading, formatting, tables, disguised `.doc`
//! RTF files, CLI/DOCX/PDF integration, and resource-limit security boundaries.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use rwml::{
    Align, Block, Color, ContentWarning, Document, DocumentFormat, DocumentLimits,
    EditReadOnlyReason, Error, OpenOptions, VCell, VertAlign,
};

#[test]
fn decodes_korean_cp949_unicode_escapes_surrogates_and_symbols() {
    // Mixes CP949 hex pairs (\'c7\'d1\'b1\'db = "한글"), \uc2 + \uN with 2-byte
    // CP949 fallback, negative \uN (\u-10179?\u-8704? = U+1F600 😀), and
    // Symbol / Wingdings / Webdings fonts.
    let rtf = concat!(
        r"{\rtf1\ansi\ansicpg949\deff0",
        r"{\fonttbl",
        r"{\f0\fcharset129 Batang;}",
        r"{\f1\fcharset2 Symbol;}",
        r"{\f2\fcharset2 Wingdings;}",
        r"{\f3\fcharset2 Webdings;}",
        r"}",
        r"\pard\f0 \'c7\'d1\'b1\'db ",
        r"\uc2\u54620\'c7\'d1 ",
        r"\uc1\u-10179?\u-8704? ",
        r"{\f1 a\'b7} ",
        r"{\f2 \'fc\'fe} ",
        r"{\f3 a}",
        r"\par}"
    );

    let doc = Document::open(rtf.as_bytes()).expect("open Korean/symbol RTF");
    let report = doc.report();
    assert_eq!(report.format, DocumentFormat::Rtf);
    assert!(!report.edit.package_preserving);
    assert_eq!(report.edit.read_only_reasons, vec![EditReadOnlyReason::Rtf]);
    assert_eq!(doc.text(), "한글 한 😀 α• ✓☑ a");
    assert_eq!(doc.main_text(), "한글 한 😀 α• ✓☑ a");
    assert_eq!(doc.footnote_text(), "");
    assert_eq!(doc.endnote_text(), "");
    assert_eq!(doc.header_text(), "");
    assert_eq!(doc.annotation_text(), "");
    assert_eq!(doc.text_box_text(), "");
    assert!(!doc.is_complex());
    assert!(doc.char_count() > 0);
    // Webdings 'a' has no Unicode table entry, so content_warnings surfaces it.
    assert_eq!(
        doc.content_warnings(),
        vec![ContentWarning::UnmappedSymbolCharacters { count: 1 }]
    );
}

#[test]
fn decodes_mac_pc_pca_codepages_and_special_symbols() {
    let mac = Document::open(br"{\rtf1\mac Caf\'8e}").expect("open Mac RTF");
    assert_eq!(mac.text(), "Café");

    let pc = Document::open(br"{\rtf1\pc Caf\'82 \emdash\endash\lquote a\rquote\ldblquote b\rdblquote\bullet\~\_\-\\\{\}}")
        .expect("open PC437 RTF");
    assert_eq!(pc.text(), "Café —–‘a’“b”• -\u{00AD}\\{}");

    let pca = Document::open(br"{\rtf1\pca \'b8 2026}").expect("open CP850 RTF");
    assert_eq!(pca.text(), "© 2026");
}

#[test]
fn skips_ignorable_and_non_body_destinations_without_leaking_garbage() {
    let rtf = concat!(
        r"{\rtf1\ansi",
        r"{\*\generator SecretGen 9.9}",
        r"{\*\themedata deadbeefcafebabe}",
        r"{\*\colorschememapping 001122334455}",
        r"{\*\datastore 66778899aabb}",
        r"{\*\latentstyles stylejunk}",
        r"{\*\mmathPr mathjunk}",
        r"{\*\xmlnstbl xmlnsjunk}",
        r"{\stylesheet{\s0 Normal;}{\s1 Heading 1;}}",
        r"{\revtbl{Unknown;}{Author;}}",
        r"{\*\rsidtbl\rsid12345}",
        r"{\*\bkmkstart bm1}Before{\*\bkmkend bm1}",
        r"{\xe index term}{\tc toc term}",
        r"{\pict\pngblip 89504e470d0a1a0a0000000d49484452}",
        r"{\*\shppict{\pict\jpegblip ffd8ffe000104a464946}}{\nonshppict{\pict\wmetafile8 01000900}}",
        r" After}"
    );

    let doc = Document::open(rtf.as_bytes()).expect("open RTF with ignorable/non-body groups");
    assert_eq!(doc.text(), "Before After");
    assert_eq!(
        doc.content_warnings(),
        vec![ContentWarning::OmittedPictures { count: 2 }]
    );
}

#[test]
fn parses_run_and_paragraph_formatting_colors_and_info_metadata() {
    let rtf = concat!(
        r"{\rtf1\ansi\deff0",
        r"{\fonttbl{\f0\fnil Arial{\*\falt Helvetica};}{\f1\fnil Courier New;}}",
        r"{\colortbl;\red255\green0\blue0;\red255\green255\blue0;\red240\green240\blue240;}",
        r"{\info",
        r"{\title Quarterly Report}",
        r"{\subject Finance}",
        r"{\author Jane Doe}",
        r"{\keywords rtf, rust}",
        r"{\doccomm Internal summary}",
        r"}",
        r"\pard\qc\outlinelevel0\sb240\sa120\sl360\slmult1\li400\ri200\fi-100\cbpat3\pagebb\rtlpar",
        r"\f0\fs32\b\i\ul\strike\cf1\highlight2\super\caps\rtlch Heading\plain ",
        r"\f1\v hidden\v0 \sub\scaps sub\nosupersub\b0\i0\ulnone\strike0\ltrch\par",
        r"\pard\ql\fi200 Body\line line2\tab tabbed\page Next\par}"
    );

    let doc = Document::open(rtf.as_bytes()).expect("open formatted RTF");
    let props = doc.core_properties();
    assert_eq!(props.title.as_deref(), Some("Quarterly Report"));
    assert_eq!(props.subject.as_deref(), Some("Finance"));
    assert_eq!(props.creator.as_deref(), Some("Jane Doe"));
    assert_eq!(props.keywords.as_deref(), Some("rtf, rust"));
    assert_eq!(props.description.as_deref(), Some("Internal summary"));

    let model = doc.model();
    assert_eq!(model.setup.title.as_deref(), Some("Quarterly Report"));
    assert_eq!(model.setup.creator.as_deref(), Some("Jane Doe"));

    let Block::Paragraph(p0) = &model.blocks[0] else {
        panic!("expected first block to be paragraph");
    };
    assert_eq!(p0.props.align, Align::Center);
    assert_eq!(p0.props.outline_level, Some(0));
    assert_eq!(p0.props.heading_level, Some(1));
    assert_eq!(p0.props.spacing.before_pt, Some(12.0));
    assert_eq!(p0.props.spacing.after_pt, Some(6.0));
    assert_eq!(p0.props.spacing.line_pct, Some(1.5));
    assert_eq!(p0.props.indent.left_pt, Some(20.0));
    assert_eq!(p0.props.indent.right_pt, Some(10.0));
    assert_eq!(p0.props.indent.hanging_pt, Some(5.0));
    assert_eq!(p0.props.indent.first_line_pt, None);
    assert_eq!(p0.props.shading, Some(Color::rgb(240, 240, 240)));
    assert!(p0.props.page_break_before);
    assert!(p0.props.bidi);

    let r0 = &p0.runs[0];
    assert_eq!(r0.text, "Heading");
    assert_eq!(r0.props.font.as_deref(), Some("Arial"));
    assert_eq!(r0.props.size_half_pt, Some(32));
    assert!(r0.props.bold);
    assert!(r0.props.italic);
    assert!(r0.props.underline);
    assert!(r0.props.strike);
    assert_eq!(r0.props.color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(r0.props.highlight.as_deref(), Some("yellow"));
    assert_eq!(r0.props.vert_align, VertAlign::Super);
    assert!(r0.props.caps);
    assert!(r0.props.rtl);

    let hidden_run = p0
        .runs
        .iter()
        .find(|r| r.text == "hidden")
        .expect("hidden run present");
    assert!(hidden_run.props.hidden);
    assert_eq!(hidden_run.props.font.as_deref(), Some("Courier New"));

    let sub_run = p0
        .runs
        .iter()
        .find(|r| r.text == "sub")
        .expect("sub run present");
    assert_eq!(sub_run.props.vert_align, VertAlign::Sub);
    assert!(sub_run.props.small_caps);

    assert!(model.blocks.iter().any(|b| matches!(b, Block::PageBreak)));
    let Block::Paragraph(p1) = &model.blocks[1] else {
        panic!("expected second block to be paragraph");
    };
    assert_eq!(p1.props.indent.first_line_pt, Some(10.0));
    assert_eq!(p1.text(), "Body\nline2\ttabbed");
}

#[test]
fn parses_flat_tables_and_flushes_incomplete_table_at_eof() {
    let rtf = concat!(
        r"{\rtf1\ansi",
        r"{\colortbl;\red200\green220\blue255;\red245\green245\blue245;}",
        r"\trowd\trhdr\trqc\clcbpat1\clvertalc\cellx2000\clcbpat2\clvertalb\cellx6000",
        r"\pard\intbl Header 1\cell Header 2\cell\row",
        r"\trowd\clvertalt\cellx2000\cellx6000",
        r"\pard\intbl A1\par A2\cell B1\cell\row",
        r"\pard After table\par}"
    );

    let doc = Document::open(rtf.as_bytes()).expect("open RTF table");
    let model = doc.model();
    assert_eq!(model.meta.stats.tables, 1);
    let Block::Table(table) = &model.blocks[0] else {
        panic!("expected first block to be table");
    };
    assert_eq!(table.header_rows, 1);
    assert_eq!(table.align, Some(Align::Center));
    assert_eq!(table.rows.len(), 2);
    assert_eq!(table.col_widths_pct.len(), 2);
    assert!((table.col_widths_pct[0] - (2000.0 / 6000.0)).abs() < 1e-4);
    assert!((table.col_widths_pct[1] - (4000.0 / 6000.0)).abs() < 1e-4);

    assert!(table.rows[0].cells[0].is_header);
    assert_eq!(
        table.rows[0].cells[0].shading,
        Some(Color::rgb(200, 220, 255))
    );
    assert_eq!(table.rows[0].cells[0].valign, VCell::Center);
    assert_eq!(table.rows[0].cells[1].valign, VCell::Bottom);
    assert_eq!(table.rows[0].cells[0].text(), "Header 1");
    assert_eq!(table.rows[0].cells[1].text(), "Header 2");
    assert_eq!(table.rows[1].cells[0].text(), "A1\nA2");
    assert_eq!(table.rows[1].cells[1].text(), "B1");

    let Block::Paragraph(after) = &model.blocks[1] else {
        panic!("expected paragraph after table");
    };
    assert_eq!(after.text(), "After table");

    // Incomplete table missing `\row` at EOF must flush safely without dropping cells.
    let eof_table = br"{\rtf1\ansi\trowd\cellx2000\cellx4000\pard\intbl Left\cell Right}";
    let doc_eof = Document::open(eof_table).expect("open EOF-truncated RTF table");
    let model_eof = doc_eof.model();
    assert_eq!(model_eof.meta.stats.tables, 1);
    let Block::Table(t_eof) = &model_eof.blocks[0] else {
        panic!("expected table from EOF flush");
    };
    assert_eq!(t_eof.rows.len(), 1);
    assert_eq!(t_eof.rows[0].cells.len(), 2);
    assert_eq!(t_eof.rows[0].cells[0].text(), "Left");
    assert_eq!(t_eof.rows[0].cells[1].text(), "Right");
}

#[test]
fn disguised_doc_named_rtf_opens_and_exports_across_backends() {
    let rtf_bytes = concat!(
        r"{\rtf1\ansi\ansicpg949",
        r"{\fonttbl{\f0\fcharset129 Batang;}}",
        r"{\info{\title Disguised Doc}}",
        r"\pard\outlinelevel0\b Title\b0\par",
        r"\pard\f0 Hello \'c7\'d1\'b1\'db\par",
        r"\trowd\cellx3000\cellx6000\pard\intbl K1\cell V1\cell\row}"
    )
    .as_bytes()
    .to_vec();

    // Write with a `.doc` filename to verify content-based detection regardless of extension.
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let disguised_path = std::env::temp_dir().join(format!(
        "rwml-disguised-rtf-{}-{stamp}.doc",
        std::process::id()
    ));
    std::fs::write(&disguised_path, &rtf_bytes).unwrap();
    let disk_bytes = std::fs::read(&disguised_path).unwrap();
    let _ = std::fs::remove_file(&disguised_path);

    let doc = Document::open(&disk_bytes).expect("open .doc-named RTF");
    let report = doc.report();
    assert_eq!(report.format, DocumentFormat::Rtf);
    assert!(report.to_json().contains(r#""format":"rtf""#));
    assert!(report.to_json().contains(r#""read_only_reasons":["rtf"]"#));

    let md = doc.to_markdown();
    assert!(md.contains("# **Title**") || md.contains("# Title"), "{md}");
    assert!(md.contains("Hello 한글"), "{md}");
    assert!(md.contains("K1") && md.contains("V1"), "{md}");

    let html = doc.to_html();
    assert!(html.contains("<h1>") && html.contains("Title"), "{html}");
    assert!(html.contains("Hello 한글"), "{html}");
    assert!(html.contains("<table>"), "{html}");

    #[cfg(feature = "docx")]
    {
        assert!(
            doc.save().is_err(),
            "RTF documents are read-only for save()"
        );
        let docx_bytes = doc.to_docx();
        assert!(docx_bytes.starts_with(b"PK\x03\x04"));
        let reopened = Document::open(&docx_bytes).expect("reopen converted DOCX");
        assert_eq!(reopened.report().format, DocumentFormat::Docx);
        assert!(reopened.text().contains("Title"));
        assert!(reopened.text().contains("Hello 한글"));
        assert!(reopened.text().contains("K1"));
    }

    #[cfg(feature = "render")]
    {
        let pdf = doc
            .try_to_pdf_with_fonts(&[rwml_fonts::noto_sans_kr_subset().to_vec()])
            .expect("render RTF to PDF");
        assert!(pdf.starts_with(b"%PDF-"));
    }
}

#[test]
fn security_boundaries_reject_hostile_nesting_tables_and_text_budgets() {
    // 1. Nesting depth 512 succeeds; depth 513 is rejected as a limit error.
    let mut ok_depth = b"{\\rtf1".to_vec();
    ok_depth.extend(std::iter::repeat_n(b'{', 511));
    ok_depth.extend_from_slice(b"ok");
    ok_depth.extend(std::iter::repeat_n(b'}', 512));
    assert_eq!(Document::open(&ok_depth).unwrap().text(), "ok");

    let mut too_deep = b"{\\rtf1".to_vec();
    too_deep.extend(std::iter::repeat_n(b'{', 512));
    too_deep.extend_from_slice(b"nope");
    too_deep.extend(std::iter::repeat_n(b'}', 513));
    let err = Document::open(&too_deep).unwrap_err();
    assert!(matches!(err, Error::Rtf(_)), "got {err:?}");
    assert!(err.is_limit_exceeded(), "got {err}");

    // 2. Giant \bin2147483647 clamps in O(1) without allocating and emits TruncatedPart.
    let huge_bin = b"{\\rtf1\\ansi Hello {\\pict\\bin2147483647 abc}}";
    let bin_doc = Document::open(huge_bin).expect("open RTF with huge truncated \\bin");
    assert_eq!(bin_doc.text(), "Hello");
    assert!(
        bin_doc
            .content_warnings()
            .contains(&ContentWarning::TruncatedPart {
                part: "rtf".into(),
                byte_offset: huge_bin.len(),
            }),
        "warnings={:?}",
        bin_doc.content_warnings()
    );

    // 3. Sparse font ID \f999999999 does not resize a Vec or allocate huge memory.
    let sparse_font = br"{\rtf1\ansi{\fonttbl{\f999999999\fnil SparseFont;}}\f999999999 Safe text}";
    let sparse_doc = Document::open(sparse_font).expect("open RTF with sparse font id");
    assert_eq!(sparse_doc.text(), "Safe text");
    let Block::Paragraph(p) = &sparse_doc.model().blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(p.runs[0].props.font.as_deref(), Some("SparseFont"));

    // 4. Huge \uc999999 is clamped to 16 so it cannot swallow the rest of the body.
    let huge_uc = b"{\\rtf1\\ansi\\uc999999\\u65 0123456789abcdefSURVIVED}";
    let uc_doc = Document::open(huge_uc).expect("open RTF with huge \\uc");
    assert_eq!(uc_doc.text(), "ASURVIVED");

    // 5. Incremental max_text_bytes aborts early with Error::Rtf + is_limit_exceeded().
    let mut big_text = b"{\\rtf1\\ansi ".to_vec();
    big_text.extend_from_slice(&b"word ".repeat(20_000));
    big_text.push(b'}');
    let text_err = OpenOptions::new()
        .with_max_text_bytes(64)
        .open(&big_text)
        .unwrap_err();
    assert!(matches!(text_err, Error::Rtf(_)), "got {text_err:?}");
    assert!(text_err.is_limit_exceeded(), "got {text_err}");

    // 6. Row with 1,025 cells is rejected as a limit error.
    let mut wide_row = b"{\\rtf1\\ansi\\trowd".to_vec();
    for i in 1..=1_025 {
        wide_row.extend_from_slice(format!("\\cellx{}", i * 100).as_bytes());
    }
    wide_row.push(b'}');
    let row_err = Document::open_with_limits(&wide_row, &DocumentLimits::default()).unwrap_err();
    assert!(matches!(row_err, Error::Rtf(_)), "got {row_err:?}");
    assert!(row_err.is_limit_exceeded(), "got {row_err}");

    let mut wide_cells = b"{\\rtf1\\ansi\\pard\\intbl ".to_vec();
    for _ in 0..1_025 {
        wide_cells.extend_from_slice(b"x\\cell ");
    }
    wide_cells.extend_from_slice(b"\\row}");
    let cells_err = Document::open(&wide_cells).unwrap_err();
    assert!(matches!(cells_err, Error::Rtf(_)), "got {cells_err:?}");
    assert!(cells_err.is_limit_exceeded(), "got {cells_err}");
}

#[test]
fn b1_repeated_structural_controls_cannot_bypass_max_text_bytes() {
    let opts = OpenOptions::new().with_max_text_bytes(1_024);

    let cases: [(&str, Vec<u8>); 5] = [
        ("repeat_par_200k", {
            let mut v = b"{\\rtf1\\ansi ".to_vec();
            v.extend_from_slice(&b"\\par ".repeat(200_000));
            v.push(b'}');
            v
        }),
        ("repeat_backslash_lf_200k", {
            let mut v = b"{\\rtf1\\ansi ".to_vec();
            v.extend_from_slice(&b"\\\n".repeat(200_000));
            v.push(b'}');
            v
        }),
        ("repeat_page_200k", {
            let mut v = b"{\\rtf1\\ansi ".to_vec();
            v.extend_from_slice(&b"\\page ".repeat(200_000));
            v.push(b'}');
            v
        }),
        ("empty_1col_table_rows_200k", {
            let mut v = b"{\\rtf1\\ansi\\trowd\\cellx2000 ".to_vec();
            v.extend_from_slice(&b"\\pard\\intbl \\cell\\row".repeat(200_000));
            v.push(b'}');
            v
        }),
        ("empty_table_cells_200x1000", {
            let mut v = b"{\\rtf1\\ansi\\trowd\\cellx2000 ".to_vec();
            let mut row = b"\\pard\\intbl ".to_vec();
            row.extend_from_slice(&b"\\cell".repeat(1_000));
            row.extend_from_slice(b"\\row");
            for _ in 0..200 {
                v.extend_from_slice(&row);
            }
            v.push(b'}');
            v
        }),
    ];

    for (name, input) in cases {
        let err = opts
            .open(&input)
            .expect_err(&format!("{name} must be rejected under 1 KiB text budget"));
        assert!(matches!(err, Error::Rtf(_)), "{name}: got {err:?}");
        assert!(err.is_limit_exceeded(), "{name}: got {err}");
    }
}

#[test]
fn b2_streaming_multibyte_cp949_linear_and_gb18030_4kib_boundary_intact() {
    // 40,000 CP949 pairs (\'b0\'a1 = '가'): linear O(N) decode and early budget rejection.
    let mut cp949_stream = b"{\\rtf1\\ansi\\ansicpg949 ".to_vec();
    cp949_stream.extend_from_slice(&b"\\'b0\\'a1".repeat(40_000));
    cp949_stream.push(b'}');

    let doc = OpenOptions::new()
        .with_max_text_bytes(2 << 20)
        .open(&cp949_stream)
        .expect("40k CP949 pairs should decode cleanly");
    assert_eq!(doc.text().chars().count(), 40_000);
    assert!(doc.text().chars().all(|c| c == '가'));

    let err = OpenOptions::new()
        .with_max_text_bytes(1_024)
        .open(&cp949_stream)
        .expect_err("40k CP949 pairs must be rejected under 1 KiB text budget");
    assert!(matches!(err, Error::Rtf(_)), "got {err:?}");
    assert!(err.is_limit_exceeded(), "got {err}");

    // GB18030 (\ansicpg936) 4-byte supplementary characters straddling the 4 KiB chunk boundary:
    // 4,094 'A' bytes + first 2 bytes in chunk 1, last 2 bytes in chunk 2.
    for (hex_seq, expected_ch) in [
        (&b"\\'94\\'39\\'fc\\'38"[..], '\u{1F602}'),
        (&b"\\'94\\'39\\'fc\\'36"[..], '\u{1F600}'),
    ] {
        let mut gb = b"{\\rtf1\\ansi\\ansicpg936 ".to_vec();
        gb.extend(std::iter::repeat_n(b'A', 4_094));
        gb.extend_from_slice(hex_seq);
        gb.push(b'}');
        let gb_doc = Document::open(&gb).expect("open GB18030 4-byte boundary RTF");
        let expected = format!("{}{expected_ch}", "A".repeat(4_094));
        assert_eq!(gb_doc.text(), expected);
    }
}

#[test]
fn b3_single_large_plain_text_and_info_tokens_abort_early() {
    let opts = OpenOptions::new().with_max_text_bytes(1_024);

    let mut body_4mib = b"{\\rtf1\\ansi ".to_vec();
    body_4mib.extend(std::iter::repeat_n(b'A', 4 << 20));
    body_4mib.push(b'}');
    let body_err = opts
        .open(&body_4mib)
        .expect_err("4 MiB body text must abort under 1 KiB limit");
    assert!(matches!(body_err, Error::Rtf(_)), "got {body_err:?}");
    assert!(body_err.is_limit_exceeded(), "got {body_err}");

    let mut info_4mib = b"{\\rtf1\\ansi{\\info{\\title ".to_vec();
    info_4mib.extend(std::iter::repeat_n(b'A', 4 << 20));
    info_4mib.extend_from_slice(b"}}}");
    let info_err = opts
        .open(&info_4mib)
        .expect_err("4 MiB info title must abort under 1 KiB limit");
    assert!(matches!(info_err, Error::Rtf(_)), "got {info_err:?}");
    assert!(info_err.is_limit_exceeded(), "got {info_err}");
}

#[test]
fn n1_n3_n4_orphan_table_controls_ansi_skip_reset_and_shppict_scope() {
    // N1: Orphan \cell / \row outside \intbl must not create 1x1 tables.
    let orphan_cell = Document::open(br"{\rtf1\ansi\pard Hello\cell After}").unwrap();
    assert_eq!(orphan_cell.model().meta.stats.tables, 0);
    assert_eq!(orphan_cell.text(), "Hello\nAfter");

    let orphan_row = Document::open(br"{\rtf1\ansi\pard Hello\cell World\cell\row}").unwrap();
    assert_eq!(orphan_row.model().meta.stats.tables, 0);
    assert_eq!(orphan_row.text(), "Hello\nWorld");

    // N3: Unconsumed ansi_skip must reset at paragraph boundary.
    let short_fallback = Document::open(br"{\rtf1\ansi\uc2\u44032?\par Hello}").unwrap();
    assert_eq!(short_fallback.text(), "가\nHello");

    // N4: Non-adjacent \nonshppict after \shppict counts separately, while adjacent deduplicates.
    let separated = Document::open(
        br"{\rtf1\ansi{\*\shppict{\pict\pngblip 8950}} Between {\nonshppict{\pict\wmetafile8 0100}}}",
    )
    .unwrap();
    assert_eq!(separated.text(), "Between");
    assert_eq!(
        separated.content_warnings(),
        vec![ContentWarning::OmittedPictures { count: 2 }]
    );

    let adjacent = Document::open(
        br"{\rtf1\ansi{\*\shppict{\pict\pngblip 8950}}{\nonshppict{\pict\wmetafile8 0100}} Ok}",
    )
    .unwrap();
    assert_eq!(adjacent.text(), "Ok");
    assert_eq!(
        adjacent.content_warnings(),
        vec![ContentWarning::OmittedPictures { count: 1 }]
    );
}

#[cfg(feature = "docx")]
#[test]
fn cli_handles_rtf_and_disguised_doc_in_extract_diagnose_and_corpus_report() {
    use std::process::Command;

    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("rwml-rtf-cli-{}-{stamp}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    let rtf_path = dir.join("sample.rtf");
    let disguised_path = dir.join("disguised.doc");
    let bad_rtf_path = dir.join("too_deep.rtf");

    let valid_rtf =
        br"{\rtf1\ansi\ansicpg949{\fonttbl{\f0\fcharset129 Batang;}}\f0 Hello \'c7\'d1\'b1\'db}";
    std::fs::write(&rtf_path, valid_rtf).unwrap();
    std::fs::write(&disguised_path, valid_rtf).unwrap();
    let mut deep = b"{\\rtf1".to_vec();
    deep.extend_from_slice(&vec![b'{'; 512]);
    deep.extend_from_slice(&vec![b'}'; 513]);
    std::fs::write(&bad_rtf_path, &deep).unwrap();

    let bin = env!("CARGO_BIN_EXE_rwml");
    let extract = Command::new(bin)
        .args(["extract", rtf_path.to_str().unwrap()])
        .output()
        .expect("run rwml extract");
    assert!(extract.status.success());
    assert_eq!(String::from_utf8(extract.stdout).unwrap(), "Hello 한글");

    let diagnose = Command::new(bin)
        .args(["diagnose", disguised_path.to_str().unwrap()])
        .output()
        .expect("run rwml diagnose");
    assert!(diagnose.status.success());
    let diag_json = String::from_utf8(diagnose.stdout).unwrap();
    assert!(diag_json.contains(r#""format":"rtf""#), "{diag_json}");

    let corpus = Command::new(bin)
        .args(["corpus-report", dir.to_str().unwrap()])
        .output()
        .expect("run rwml corpus-report");
    assert!(corpus.status.success());
    let corpus_json = String::from_utf8(corpus.stdout).unwrap();
    assert!(
        corpus_json.contains(r#""total":3,"opened":2,"failed":1"#),
        "{corpus_json}"
    );
    assert!(
        corpus_json.contains(r#"".rtf":{"total":2,"opened":1,"failed":1}"#),
        "{corpus_json}"
    );
    assert!(corpus_json.contains(r#""format":"rtf""#), "{corpus_json}");
    assert!(
        corpus_json.contains(r#""limit_exceeded":1"#),
        "{corpus_json}"
    );

    let _ = std::fs::remove_dir_all(&dir);
}
