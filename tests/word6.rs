//! Integration tests for Word 6.0 / Word 95 (`nFib` 101–104) `.doc` reading,
//! multi-codepage decoding, complex CLX piece tables, tables/fields/formatting,
//! security bounds, and Markdown/HTML/DOCX/PDF conversions.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::io::{Cursor, Write};

use rwml::{
    extract_text, Align, Block, Document, DocumentFormat, DocumentLimits, DocumentWarning,
    EditReadOnlyReason, Error, FieldRole, OpenOptions,
};

/// Wrap a `WordDocument` stream (and optional extra streams like `\x05SummaryInformation`)
/// inside a valid OLE2/CFB compound file. Notice no `0Table`/`1Table` stream is needed.
fn wrap_cfb(word: &[u8], extra_streams: &[(&str, &[u8])]) -> Vec<u8> {
    let mut comp = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    {
        let mut s = comp.create_stream("/WordDocument").unwrap();
        s.write_all(word).unwrap();
    }
    for (name, data) in extra_streams {
        let mut s = comp.create_stream(format!("/{name}")).unwrap();
        s.write_all(data).unwrap();
    }
    comp.flush().unwrap();
    comp.into_inner().into_inner()
}

/// Build a minimal OLE `\x05SummaryInformation` stream setting `PID_CODEPAGE` (VT_I2).
fn summary_info_with_codepage(cp: u16) -> Vec<u8> {
    let mut buf = vec![0u8; 72];
    buf[0..2].copy_from_slice(&0xFFFEu16.to_le_bytes()); // byte order
    buf[24..28].copy_from_slice(&1u32.to_le_bytes()); // 1 section
    let sec_off = 48u32;
    buf[44..48].copy_from_slice(&sec_off.to_le_bytes());
    // Section header at 48: size(4), num_props(4), (pid=1, rel_off=16), prop at 64: vt=2(4), val(2)
    buf[48..52].copy_from_slice(&24u32.to_le_bytes());
    buf[52..56].copy_from_slice(&1u32.to_le_bytes());
    buf[56..60].copy_from_slice(&1u32.to_le_bytes()); // PID_CODEPAGE
    buf[60..64].copy_from_slice(&16u32.to_le_bytes()); // relative offset
    buf[64..68].copy_from_slice(&2u32.to_le_bytes()); // VT_I2
    buf[68..70].copy_from_slice(&cp.to_le_bytes());
    buf
}

/// Build a non-complex Word 6.0 / Word 95 `WordDocument` stream.
fn build_word6_simple(
    w_ident: u16,
    nfib: u16,
    lid: u16,
    flags: u16,
    text_bytes: &[u8],
    ccp: [u32; 6],
) -> Vec<u8> {
    let fc_min = 0x300usize;
    let fc_mac = fc_min + text_bytes.len();
    let mut word = vec![0u8; fc_mac];
    word[0..2].copy_from_slice(&w_ident.to_le_bytes());
    word[2..4].copy_from_slice(&nfib.to_le_bytes());
    word[6..8].copy_from_slice(&lid.to_le_bytes());
    word[0x0A..0x0C].copy_from_slice(&flags.to_le_bytes());
    word[0x18..0x1C].copy_from_slice(&(fc_min as u32).to_le_bytes());
    word[0x1C..0x20].copy_from_slice(&(fc_mac as u32).to_le_bytes());
    // ccpText(0x34), ccpFtn(0x38), ccpHdd(0x3C), ccpMcr(0x40=0), ccpAtn(0x44), ccpEdn(0x48), ccpTxbx(0x4C)
    word[0x34..0x38].copy_from_slice(&ccp[0].to_le_bytes());
    word[0x38..0x3C].copy_from_slice(&ccp[1].to_le_bytes());
    word[0x3C..0x40].copy_from_slice(&ccp[2].to_le_bytes());
    word[0x44..0x48].copy_from_slice(&ccp[3].to_le_bytes());
    word[0x48..0x4C].copy_from_slice(&ccp[4].to_le_bytes());
    word[0x4C..0x50].copy_from_slice(&ccp[5].to_le_bytes());
    word[fc_min..fc_mac].copy_from_slice(text_bytes);
    word
}

/// Append a Word 6.0 / Word 95 `Sttbfffn` font table at the end of `word` and wire `0xD0`/`0xD4`.
fn attach_word6_ffn(word: &mut Vec<u8>, fonts: &[(&str, u8)]) {
    let start = word.len();
    let mut tbl = vec![0u8, 0u8]; // cbSttbfffn placeholder
    for &(name, chs) in fonts {
        let mut entry = vec![0u8; 5]; // [0] flags, [1..3] weight, [3] chs, [4] ixchSzAlt
        entry[3] = chs;
        entry.extend_from_slice(name.as_bytes());
        entry.push(0); // NUL terminator
        tbl.push(entry.len() as u8);
        tbl.extend_from_slice(&entry);
    }
    let total = tbl.len() as u16;
    tbl[0..2].copy_from_slice(&total.to_le_bytes());
    word.extend_from_slice(&tbl);
    word[0xD0..0xD4].copy_from_slice(&(start as u32).to_le_bytes());
    word[0xD4..0xD8].copy_from_slice(&(tbl.len() as u32).to_le_bytes());
}

/// Append one 512-byte Word 6/95 CHPX FKP and its `PlcfbteChpx` (2-byte PN), wiring `0xB8`/`0xBC`.
fn attach_word6_chpx_fkp(word: &mut Vec<u8>, runs: &[(u32, u32, &[u8])]) {
    // Pad to 512-byte page boundary for the FKP.
    let pad = (512 - (word.len() % 512)) % 512;
    word.resize(word.len() + pad, 0);
    let pn = (word.len() / 512) as u16;
    let mut fkp = vec![0u8; 512];
    let crun = runs.len();
    fkp[511] = crun as u8;
    for (i, &(fc0, _, _)) in runs.iter().enumerate() {
        fkp[i * 4..i * 4 + 4].copy_from_slice(&fc0.to_le_bytes());
    }
    if let Some(&(_, last_end, _)) = runs.last() {
        fkp[crun * 4..crun * 4 + 4].copy_from_slice(&last_end.to_le_bytes());
    }
    let rgb_base = (crun + 1) * 4;
    let mut cursor = 510usize;
    for (i, &(_, _, grpprl)) in runs.iter().enumerate() {
        if grpprl.is_empty() {
            fkp[rgb_base + i] = 0;
            continue;
        }
        let need = 1 + grpprl.len();
        cursor = (cursor - need) & !1; // 2-byte aligned offset
        fkp[cursor] = grpprl.len() as u8;
        fkp[cursor + 1..cursor + 1 + grpprl.len()].copy_from_slice(grpprl);
        fkp[rgb_base + i] = (cursor / 2) as u8;
    }
    word.extend_from_slice(&fkp);

    let plc_start = word.len();
    let fc_first = runs.first().map_or(0, |r| r.0);
    let fc_last = runs.last().map_or(0, |r| r.1);
    word.extend_from_slice(&fc_first.to_le_bytes());
    word.extend_from_slice(&fc_last.to_le_bytes());
    word.extend_from_slice(&pn.to_le_bytes());
    let plc_len = word.len() - plc_start;
    word[0xB8..0xBC].copy_from_slice(&(plc_start as u32).to_le_bytes());
    word[0xBC..0xC0].copy_from_slice(&(plc_len as u32).to_le_bytes());
}

/// Append one 512-byte Word 6/95 PAPX FKP (7-byte `BxPap`) and its `PlcfbtePapx`, wiring `0xC0`/`0xC4`.
fn attach_word6_papx_fkp(word: &mut Vec<u8>, runs: &[(u32, u32, &[u8])]) {
    let pad = (512 - (word.len() % 512)) % 512;
    word.resize(word.len() + pad, 0);
    let pn = (word.len() / 512) as u16;
    let mut fkp = vec![0u8; 512];
    let crun = runs.len();
    fkp[511] = crun as u8;
    for (i, &(fc0, _, _)) in runs.iter().enumerate() {
        fkp[i * 4..i * 4 + 4].copy_from_slice(&fc0.to_le_bytes());
    }
    if let Some(&(_, last_end, _)) = runs.last() {
        fkp[crun * 4..crun * 4 + 4].copy_from_slice(&last_end.to_le_bytes());
    }
    let bx_base = (crun + 1) * 4;
    let mut cursor = 510usize;
    for (i, &(_, _, grpprl)) in runs.iter().enumerate() {
        if grpprl.is_empty() {
            fkp[bx_base + i * 7] = 0;
            continue;
        }
        // Word 6/95 PapxInFkp: [cw: u8] [istd: u16] [grpprl...] where byte_len = cw * 2
        let payload_len = 2 + grpprl.len();
        let cw = payload_len.div_ceil(2);
        let need = 1 + cw * 2;
        cursor = (cursor - need) & !1;
        fkp[cursor] = cw as u8;
        fkp[cursor + 1..cursor + 3].copy_from_slice(&0u16.to_le_bytes()); // istd = 0
        fkp[cursor + 3..cursor + 3 + grpprl.len()].copy_from_slice(grpprl);
        fkp[bx_base + i * 7] = (cursor / 2) as u8;
    }
    word.extend_from_slice(&fkp);

    let plc_start = word.len();
    let fc_first = runs.first().map_or(0, |r| r.0);
    let fc_last = runs.last().map_or(0, |r| r.1);
    word.extend_from_slice(&fc_first.to_le_bytes());
    word.extend_from_slice(&fc_last.to_le_bytes());
    word.extend_from_slice(&pn.to_le_bytes());
    let plc_len = word.len() - plc_start;
    word[0xC0..0xC4].copy_from_slice(&(plc_start as u32).to_le_bytes());
    word[0xC4..0xC8].copy_from_slice(&(plc_len as u32).to_le_bytes());
}

/// Build a complex Word 6.0 / Word 95 `WordDocument` with CLX inside `WordDocument`.
fn build_word6_complex(
    w_ident: u16,
    nfib: u16,
    raw_chunks: &[&[u8]],
    piece_order: &[usize],
    ext_char: bool,
    leading_prc: Option<&[u8]>,
) -> Vec<u8> {
    let mut word = vec![0u8; 0x300];
    let flags: u16 = 0x0004 | if ext_char { 0x1000 } else { 0 };
    word[0..2].copy_from_slice(&w_ident.to_le_bytes());
    word[2..4].copy_from_slice(&nfib.to_le_bytes());
    word[6..8].copy_from_slice(&0x0409u16.to_le_bytes());
    word[0x0A..0x0C].copy_from_slice(&flags.to_le_bytes());

    let mut chunk_fcs = Vec::with_capacity(raw_chunks.len());
    for chunk in raw_chunks {
        chunk_fcs.push(word.len());
        word.extend_from_slice(chunk);
    }
    let fc_mac = word.len();
    word[0x18..0x1C].copy_from_slice(&0x300u32.to_le_bytes());
    word[0x1C..0x20].copy_from_slice(&(fc_mac as u32).to_le_bytes());

    // Build PlcPcd
    let mut cps = vec![0u32];
    let mut pcds = Vec::new();
    let mut cp = 0u32;
    for &idx in piece_order {
        let bytes = raw_chunks[idx];
        let cch = if ext_char {
            bytes.len() / 2
        } else {
            bytes.len()
        } as u32;
        cp += cch;
        cps.push(cp);
        pcds.extend_from_slice(&0u16.to_le_bytes()); // flags
        pcds.extend_from_slice(&(chunk_fcs[idx] as u32).to_le_bytes()); // raw byte offset fc
        pcds.extend_from_slice(&0u16.to_le_bytes()); // prm
    }
    word[0x34..0x38].copy_from_slice(&cp.to_le_bytes()); // ccpText

    let mut plc = Vec::new();
    for c in &cps {
        plc.extend_from_slice(&c.to_le_bytes());
    }
    plc.extend_from_slice(&pcds);

    let mut clx = Vec::new();
    if let Some(prc) = leading_prc {
        clx.push(0x01);
        clx.extend_from_slice(&(prc.len() as u16).to_le_bytes());
        clx.extend_from_slice(prc);
    }
    clx.push(0x02);
    clx.extend_from_slice(&(plc.len() as u32).to_le_bytes());
    clx.extend_from_slice(&plc);

    let fc_clx = word.len();
    word.extend_from_slice(&clx);
    word[0x160..0x164].copy_from_slice(&(fc_clx as u32).to_le_bytes());
    word[0x164..0x168].copy_from_slice(&(clx.len() as u32).to_le_bytes());
    word
}

#[test]
fn non_complex_word6_and_word95_paragraphs_and_page_breaks() {
    for nfib in [101u16, 104u16] {
        let body = b"First\x1Eline\x1F!\r\x0CSecond\xA0page.\r";
        let word = build_word6_simple(
            0xA5DC,
            nfib,
            0x0409,
            0,
            body,
            [body.len() as u32, 0, 0, 0, 0, 0],
        );
        let bytes = wrap_cfb(&word, &[]);

        let text = extract_text(&bytes).expect("extract Word 6/95 text");
        assert_eq!(text, "First-line!\nSecond page.");

        let doc = Document::open(&bytes).expect("open Word 6/95");
        assert!(!doc.is_complex());
        assert_eq!(doc.main_text(), "First-line!\nSecond page.");
        let model = doc.model();
        assert_eq!(model.blocks.len(), 3);
        assert!(matches!(model.blocks[1], Block::PageBreak));
        assert!(doc.to_markdown().contains("First-line!"));
        assert!(doc.to_html().contains("Second page."));

        let report = doc.report();
        assert_eq!(report.format, DocumentFormat::Doc);
        assert!(!report.edit.package_preserving);
        assert_eq!(
            report.edit.read_only_reasons,
            vec![EditReadOnlyReason::LegacyDoc]
        );
        assert!(doc.content_warnings().is_empty());
    }
}

#[test]
fn complex_word6_clx_with_prc_and_multiple_pieces_in_word_document() {
    // Notice chunks are stored out-of-order and reassembled via CLX inside WordDocument
    // with a leading PRC block and zero 0Table/1Table streams.
    let word = build_word6_complex(
        0xA5DC,
        101,
        &[b"World!\r", b"Hello, ", b"Second paragraph.\r"],
        &[1, 0, 2],
        false,
        Some(&[0x55, 0x01]),
    );
    let bytes = wrap_cfb(&word, &[]);
    let doc = Document::open(&bytes).expect("open complex Word 6");
    assert!(doc.is_complex());
    assert_eq!(doc.text(), "Hello, World!\nSecond paragraph.");
    assert_eq!(doc.main_text(), "Hello, World!\nSecond paragraph.");
    assert!(doc.to_markdown().contains("Hello, World!"));
    assert!(doc.to_html().contains("Second paragraph."));
}

#[test]
fn word95_unicode_a699_fextchar_utf16le_complex_and_non_complex() {
    let encode_u16 = |s: &str| -> Vec<u8> {
        s.encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<u8>>()
    };

    // Non-complex 0xA699 with fExtChar (0x1000)
    let u16_text = encode_u16("Fax: 한글 & Привет\rLine 2\r");
    let cch = (u16_text.len() / 2) as u32;
    let simple_word =
        build_word6_simple(0xA699, 104, 0x0409, 0x1000, &u16_text, [cch, 0, 0, 0, 0, 0]);
    let simple_doc = Document::open(&wrap_cfb(&simple_word, &[])).expect("open simple 0xA699");
    assert_eq!(simple_doc.text(), "Fax: 한글 & Привет\nLine 2");

    // Complex 0xA699 with fExtChar (0x1000 | 0x0004)
    let c0 = encode_u16("Part B\r");
    let c1 = encode_u16("Part A: 한국어\r");
    let complex_word = build_word6_complex(0xA699, 104, &[&c0, &c1], &[1, 0], true, None);
    let complex_doc = Document::open(&wrap_cfb(&complex_word, &[])).expect("open complex 0xA699");
    assert!(complex_doc.is_complex());
    assert_eq!(complex_doc.text(), "Part A: 한국어\nPart B");

    // Strict check: 0xA699 without fExtChar bit (0x1000) must be rejected as malformed FIB.
    let bad_a699 = build_word6_simple(0xA699, 104, 0x0409, 0, b"nope\r", [5, 0, 0, 0, 0, 0]);
    assert!(matches!(
        Document::open(&wrap_cfb(&bad_a699, &[])),
        Err(Error::Fib(_))
    ));
}

#[test]
fn word6_codepages_cyrillic_korean_czech_and_summary_info() {
    // 1. Cyrillic CP1251 via lid = 0x0419
    let ru_bytes = encoding_rs::WINDOWS_1251.encode("Привет мир\r").0;
    let ru_word = build_word6_simple(
        0xA5DC,
        104,
        0x0419,
        0,
        &ru_bytes,
        [ru_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    let ru_doc = Document::open(&wrap_cfb(&ru_word, &[])).unwrap();
    assert_eq!(ru_doc.text(), "Привет мир");
    assert_eq!(ru_doc.model().meta.codepage, 1251);

    // 2. Korean CP949 via lid = 0x0412
    let ko_bytes = encoding_rs::EUC_KR.encode("안녕하세요 한글 테스트\r").0;
    let ko_word = build_word6_simple(
        0xA5DC,
        104,
        0x0412,
        0,
        &ko_bytes,
        [ko_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    let ko_doc = Document::open(&wrap_cfb(&ko_word, &[])).unwrap();
    assert_eq!(ko_doc.text(), "안녕하세요 한글 테스트");
    assert_eq!(ko_doc.model().meta.codepage, 949);

    // 3. Cyrillic CP1251 via \x05SummaryInformation PID_CODEPAGE when lid = 0x0409
    let si_word = build_word6_simple(
        0xA5DC,
        104,
        0x0409,
        0,
        &ru_bytes,
        [ru_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    let si = summary_info_with_codepage(1251);
    let si_doc =
        Document::open(&wrap_cfb(&si_word, &[("\u{0005}SummaryInformation", &si)])).unwrap();
    assert_eq!(si_doc.text(), "Привет мир");
    assert_eq!(si_doc.model().meta.codepage, 1251);

    // 4. Czech CP1250 via per-run Sttbfffn (chs = 238) + PlcfbteChpx (sprmCFtc = 93)
    let cz_bytes = encoding_rs::WINDOWS_1250
        .encode("4 skóre a před 7 lety\r")
        .0;
    let mut cz_word = build_word6_simple(
        0xA5DC,
        101,
        0x0409,
        0,
        &cz_bytes,
        [cz_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    attach_word6_ffn(&mut cz_word, &[("Times New Roman", 0), ("CzechFont", 238)]);
    // sprmCFtc = 0x5D, ftc = 1 (u16 LE)
    attach_word6_chpx_fkp(
        &mut cz_word,
        &[(0x300, 0x300 + cz_bytes.len() as u32, &[0x5D, 0x01, 0x00])],
    );
    let cz_doc = Document::open(&wrap_cfb(&cz_word, &[])).unwrap();
    assert_eq!(cz_doc.text(), "4 skóre a před 7 lety");

    // 5. Korean CP949 via per-run Sttbfffn (chs = 129) + PlcfbteChpx when lid = 0x0409
    let mut ko_run_word = build_word6_simple(
        0xA5DC,
        101,
        0x0409,
        0,
        &ko_bytes,
        [ko_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    attach_word6_ffn(&mut ko_run_word, &[("Times New Roman", 0), ("Batang", 129)]);
    attach_word6_chpx_fkp(
        &mut ko_run_word,
        &[(0x300, 0x300 + ko_bytes.len() as u32, &[0x5D, 0x01, 0x00])],
    );
    let ko_run_doc = Document::open(&wrap_cfb(&ko_run_word, &[])).unwrap();
    assert_eq!(ko_run_doc.text(), "안녕하세요 한글 테스트");
}

#[test]
fn word6_tables_fields_chpx_formatting_and_subdocuments() {
    // Main body:
    //   "Title\r" (bold + centered)
    //   "Col1\x07Col2\x07\x07" (1x2 table row)
    //   "\x13DATE \\@ dd/MM/yy\x1431/12/26\x15 \x13HYPERLINK \"https://example.com\"\x14Example\x15\r"
    // Footnote: "Note 1\r"
    // Header:   "Header Text\r"
    let title = b"Title\r";
    let cell1 = b"Col1\x07";
    let cell2 = b"Col2\x07";
    let row_end = b"\x07";
    let fields_line = b"\x13DATE \\@ dd/MM/yy\x1431/12/26\x15 \x13HYPERLINK \"https://example.com\"\x14Example\x15\r";
    let footnote = b"Note 1\r";
    let header = b"Header Text\r";

    let mut all = Vec::new();
    let fc_title = 0x300u32;
    all.extend_from_slice(title);
    let fc_cell1 = fc_title + title.len() as u32;
    all.extend_from_slice(cell1);
    let fc_cell2 = fc_cell1 + cell1.len() as u32;
    all.extend_from_slice(cell2);
    let fc_row_end = fc_cell2 + cell2.len() as u32;
    all.extend_from_slice(row_end);
    let fc_fields = fc_row_end + row_end.len() as u32;
    all.extend_from_slice(fields_line);
    let main_len = all.len() as u32;
    all.extend_from_slice(footnote);
    all.extend_from_slice(header);
    let fc_end = 0x300u32 + all.len() as u32;

    let mut word = build_word6_simple(
        0xA5DC,
        104,
        0x0409,
        0,
        &all,
        [
            main_len,
            footnote.len() as u32,
            header.len() as u32,
            0,
            0,
            0,
        ],
    );
    // PAPX: title centered (sprmPJc=5, 1), cells in table (sprmPFInTable=24, 1), row end (24=1, 25=1)
    attach_word6_papx_fkp(
        &mut word,
        &[
            (fc_title, fc_cell1, &[5, 1]),
            (fc_cell1, fc_cell2, &[24, 1]),
            (fc_cell2, fc_row_end, &[24, 1]),
            (fc_row_end, fc_fields, &[24, 1, 25, 1]),
            (fc_fields, fc_end, &[]),
        ],
    );
    // CHPX: title bold (85=1) + italic (86=1) + 16pt (99=32) + red (98=6)
    attach_word6_chpx_fkp(
        &mut word,
        &[(fc_title, fc_cell1, &[85, 1, 86, 1, 98, 6, 99, 32, 0])],
    );

    let doc = Document::open(&wrap_cfb(&word, &[])).expect("open rich Word 6");
    assert_eq!(
        doc.text(),
        "Title\nCol1\tCol2\n31/12/26 Example\nNote 1\nHeader Text"
    );
    assert_eq!(doc.main_text(), "Title\nCol1\tCol2\n31/12/26 Example");
    assert_eq!(doc.footnote_text(), "Note 1");
    assert_eq!(doc.header_text(), "Header Text");
    assert_eq!(doc.header_footers().len(), 1);

    let model = doc.model();
    // Title paragraph
    match &model.blocks[0] {
        Block::Paragraph(p) => {
            assert_eq!(p.props.align, Align::Center);
            assert!(p.runs[0].props.bold);
            assert!(p.runs[0].props.italic);
            assert_eq!(p.runs[0].props.size_half_pt, Some(32));
        }
        other => panic!("expected paragraph, got {other:?}"),
    }
    // Structured 1x2 table
    match &model.blocks[1] {
        Block::Table(t) => {
            assert_eq!(t.rows.len(), 1);
            assert_eq!(t.rows[0].cells.len(), 2);
        }
        other => panic!("expected table, got {other:?}"),
    }
    // Fields on paragraph 2
    match &model.blocks[2] {
        Block::Paragraph(p) => {
            assert!(p.runs.iter().any(|r| matches!(
                &r.field,
                FieldRole::Simple { instruction } if instruction.starts_with("DATE")
            )));
            assert!(p.runs.iter().any(|r| matches!(
                &r.field,
                FieldRole::Hyperlink { url } if url == "https://example.com"
            )));
        }
        other => panic!("expected field paragraph, got {other:?}"),
    }
    assert!(!doc.fields().is_empty());

    let report = doc.report();
    assert!(report.warnings.iter().any(|w| matches!(
        w,
        DocumentWarning::LegacyDocFlattenedSubdocuments {
            footnotes,
            headers_footers,
            ..
        } if *footnotes > 0 && *headers_footers > 0
    )));

    let md = doc.to_markdown();
    assert!(md.contains("Col1") && md.contains("Col2"));
    assert!(md.contains("[Example](https://example.com)"));
    let html = doc.to_html();
    assert!(html.contains("<table>"));
    assert!(html.contains("href=\"https://example.com\""));
}

#[test]
fn word6_refuses_encrypted_and_unsupported_versions() {
    // Encrypted Word 6.0 (0xA5DC, fEncrypted = 0x0100)
    let enc6 = build_word6_simple(0xA5DC, 101, 0x0409, 0x0100, b"secret\r", [7, 0, 0, 0, 0, 0]);
    assert!(matches!(
        Document::open(&wrap_cfb(&enc6, &[])),
        Err(Error::Encrypted { obfuscated: true })
    ));

    // Encrypted Word 95 Unicode (0xA699, fEncrypted | fExtChar)
    let enc95 = build_word6_simple(0xA699, 104, 0x0409, 0x1100, b"s\0e\0", [2, 0, 0, 0, 0, 0]);
    assert!(matches!(
        Document::open(&wrap_cfb(&enc95, &[])),
        Err(Error::Encrypted { obfuscated: true })
    ));

    // Unsupported pre-Word-6 nFib (45)
    let old = build_word6_simple(0xA5DC, 45, 0x0409, 0, b"old\r", [4, 0, 0, 0, 0, 0]);
    assert!(matches!(
        Document::open(&wrap_cfb(&old, &[])),
        Err(Error::UnsupportedVersion(45))
    ));

    // Mismatched Word 97 nFib with Word 6 wIdent
    let mismatch = build_word6_simple(0xA5DC, 0x00C1, 0x0409, 0, b"bad\r", [4, 0, 0, 0, 0, 0]);
    assert!(matches!(
        Document::open(&wrap_cfb(&mismatch, &[])),
        Err(Error::UnsupportedVersion(0x00C1))
    ));
}

#[test]
fn word6_rejects_malformed_offsets_and_clx() {
    // Truncated WordDocument (< 0x54)
    let mut trunc = vec![0u8; 32];
    trunc[0..2].copy_from_slice(&0xA5DCu16.to_le_bytes());
    trunc[2..4].copy_from_slice(&101u16.to_le_bytes());
    assert!(matches!(
        Document::open(&wrap_cfb(&trunc, &[])),
        Err(Error::Fib(_))
    ));

    // fcMin > fcMac
    let mut inverted = build_word6_simple(0xA5DC, 101, 0x0409, 0, b"abc\r", [4, 0, 0, 0, 0, 0]);
    inverted[0x18..0x1C].copy_from_slice(&0x305u32.to_le_bytes());
    inverted[0x1C..0x20].copy_from_slice(&0x300u32.to_le_bytes());
    assert!(matches!(
        Document::open(&wrap_cfb(&inverted, &[])),
        Err(Error::Fib(_))
    ));

    // fcMac > word.len()
    let mut oob_mac = build_word6_simple(0xA5DC, 101, 0x0409, 0, b"abc\r", [4, 0, 0, 0, 0, 0]);
    oob_mac[0x1C..0x20].copy_from_slice(&0x9999u32.to_le_bytes());
    assert!(matches!(
        Document::open(&wrap_cfb(&oob_mac, &[])),
        Err(Error::Fib(_))
    ));

    // fComplex with out-of-bounds fcClx/lcbClx
    let mut bad_clx = build_word6_simple(0xA5DC, 104, 0x0409, 0x0004, b"abc\r", [4, 0, 0, 0, 0, 0]);
    bad_clx[0x160..0x164].copy_from_slice(&0x5000u32.to_le_bytes());
    bad_clx[0x164..0x168].copy_from_slice(&32u32.to_le_bytes());
    assert!(matches!(
        Document::open(&wrap_cfb(&bad_clx, &[])),
        Err(Error::PieceTable(_))
    ));

    // fComplex with piece fc beyond WordDocument length
    let mut oob_piece = build_word6_complex(0xA5DC, 104, &[b"hello\r"], &[0], false, None);
    let fc_clx = u32::from_le_bytes(oob_piece[0x160..0x164].try_into().unwrap()) as usize;
    // Pcdt starts at fc_clx: marker(1) + lcb(4) + 2 CPs(8) + flags(2) = +15 -> fc
    oob_piece[fc_clx + 15..fc_clx + 19].copy_from_slice(&0xFFFF_0000u32.to_le_bytes());
    assert!(matches!(
        Document::open(&wrap_cfb(&oob_piece, &[])),
        Err(Error::PieceTable(_))
    ));

    // fComplex with non-monotonic CP (cp1 < cp0)
    let mut bad_cp = build_word6_complex(0xA5DC, 104, &[b"hello\r"], &[0], false, None);
    let fc_clx = u32::from_le_bytes(bad_cp[0x160..0x164].try_into().unwrap()) as usize;
    bad_cp[fc_clx + 5..fc_clx + 9].copy_from_slice(&10u32.to_le_bytes());
    bad_cp[fc_clx + 9..fc_clx + 13].copy_from_slice(&5u32.to_le_bytes());
    assert!(matches!(
        Document::open(&wrap_cfb(&bad_cp, &[])),
        Err(Error::PieceTable(_))
    ));

    // fComplex with bad CLX marker
    let mut bad_marker = build_word6_complex(0xA5DC, 104, &[b"hello\r"], &[0], false, None);
    let fc_clx = u32::from_le_bytes(bad_marker[0x160..0x164].try_into().unwrap()) as usize;
    bad_marker[fc_clx] = 0x99;
    assert!(matches!(
        Document::open(&wrap_cfb(&bad_marker, &[])),
        Err(Error::PieceTable(_))
    ));
}

#[test]
fn word6_enforces_max_text_bytes_and_overlapping_piece_budget() {
    let payload = b"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\r";
    let word = build_word6_simple(
        0xA5DC,
        104,
        0x0409,
        0,
        payload,
        [payload.len() as u32, 0, 0, 0, 0, 0],
    );
    let bytes = wrap_cfb(&word, &[]);

    let err = OpenOptions::new()
        .with_max_text_bytes(16)
        .open(&bytes)
        .expect_err("must reject text exceeding max_text_bytes");
    assert!(err.is_limit_exceeded(), "expected limit error, got {err}");

    // Overlapping pieces DoS bound: 200 pieces all referencing the same 64-byte slice.
    let order = vec![0usize; 200];
    let overlap_word = build_word6_complex(
        0xA5DC,
        104,
        &[b"AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"],
        &order,
        false,
        None,
    );
    let overlap_bytes = wrap_cfb(&overlap_word, &[]);
    let doc = Document::open_with_limits(&overlap_bytes, &DocumentLimits::new())
        .expect("overlapping pieces stay bounded");
    assert!(
        doc.text().len() <= overlap_word.len() + 128,
        "overlapping pieces were not bounded: {} bytes",
        doc.text().len()
    );
}

#[cfg(feature = "docx")]
#[test]
fn word6_converts_to_docx_and_save_is_read_only() {
    let body = b"Word 6 heading\r\x13HYPERLINK \"https://rust-lang.org\"\x14Rust\x15\r";
    let word = build_word6_simple(
        0xA5DC,
        101,
        0x0409,
        0,
        body,
        [body.len() as u32, 0, 0, 0, 0, 0],
    );
    let bytes = wrap_cfb(&word, &[]);
    let doc = Document::open(&bytes).unwrap();
    assert!(
        doc.save().is_err(),
        "legacy Word 6 doc must not support save()"
    );

    let docx_bytes = doc.to_docx();
    assert!(docx_bytes.starts_with(b"PK\x03\x04"));
    let reopened = Document::open(&docx_bytes).expect("reopen converted .docx");
    assert_eq!(reopened.text(), "Word 6 heading\nRust");
    let direct_docx = rwml::try_write_docx(&doc.model()).expect("try_write_docx from Word 6 model");
    assert!(direct_docx.starts_with(b"PK\x03\x04"));
}

#[cfg(feature = "render")]
#[test]
fn word6_renders_to_pdf() {
    let body = b"Word 6 PDF preview test\rSecond paragraph.\r";
    let word = build_word6_simple(
        0xA5DC,
        104,
        0x0409,
        0,
        body,
        [body.len() as u32, 0, 0, 0, 0, 0],
    );
    let bytes = wrap_cfb(&word, &[]);
    let doc = Document::open(&bytes).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let rendered = doc
        .try_to_pdf_with_fonts_and_report(&fonts)
        .expect("render Word 6 doc to PDF");
    assert!(rendered.pdf.starts_with(b"%PDF"));
    assert!(rendered.report.pages >= 1);
}

#[test]
fn word6_b1_single_large_8bit_and_utf16_pieces_reject_early_and_preserve_dbcs_chunks() {
    // 2 MiB single 8-bit CP1251 piece without control chars must reject early under 1 KiB cap.
    let big_8bit = vec![0xC0u8; 2 << 20];
    let word_8bit = build_word6_simple(
        0xA5DC,
        104,
        0x0419,
        0,
        &big_8bit,
        [big_8bit.len() as u32, 0, 0, 0, 0, 0],
    );
    let err_8bit = OpenOptions::new()
        .with_max_text_bytes(1024)
        .open(&wrap_cfb(&word_8bit, &[]))
        .expect_err("2 MiB 8-bit single piece must exceed 1 KiB text budget");
    assert!(
        err_8bit.is_limit_exceeded(),
        "expected limit error, got {err_8bit}"
    );

    // 2 MiB single UTF-16LE piece ('가' = 0xAC00) without control chars must reject early.
    let mut big_u16 = Vec::with_capacity(2 << 20);
    for _ in 0..(1 << 20) {
        big_u16.extend_from_slice(&0xAC00u16.to_le_bytes());
    }
    let word_u16 = build_word6_simple(
        0xA699,
        104,
        0x0409,
        0x1000,
        &big_u16,
        [(big_u16.len() / 2) as u32, 0, 0, 0, 0, 0],
    );
    let err_u16 = OpenOptions::new()
        .with_max_text_bytes(1024)
        .open(&wrap_cfb(&word_u16, &[]))
        .expect_err("2 MiB UTF-16LE single piece must exceed 1 KiB text budget");
    assert!(
        err_u16.is_limit_exceeded(),
        "expected limit error, got {err_u16}"
    );

    // Streaming 4 KiB chunk boundary with a 2-byte CP949 character (0x81 0xA0 = '걽')
    // straddling byte 4095..4096 must decode identically in text() and main_text().
    let mut boundary_bytes = vec![b'A'; 4095];
    boundary_bytes.extend_from_slice(&[0x81, 0xA0, b'B', b'\r']);
    let boundary_word = build_word6_simple(
        0xA5DC,
        104,
        0x0412,
        0,
        &boundary_bytes,
        [boundary_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    let boundary_doc = Document::open(&wrap_cfb(&boundary_word, &[])).unwrap();
    let expected = format!("{}걽B", "A".repeat(4095));
    assert_eq!(boundary_doc.text(), expected);
    assert_eq!(boundary_doc.main_text(), expected);
}

#[test]
fn word6_b2_duplicate_fkp_pn_in_chpx_and_papx_is_deduplicated() {
    let body = b"hi\r";
    let mut word = build_word6_simple(
        0xA5DC,
        104,
        0x0409,
        0,
        body,
        [body.len() as u32, 0, 0, 0, 0, 0],
    );

    // Pad to 512-byte boundary and write one CHPX FKP (50 runs) and one PAPX FKP (40 runs).
    let pad = (512 - (word.len() % 512)) % 512;
    word.resize(word.len() + pad, 0);

    let chpx_pn = (word.len() / 512) as u16;
    let mut chpx_fkp = vec![0u8; 512];
    let chpx_crun = 50usize;
    chpx_fkp[511] = chpx_crun as u8;
    for i in 0..=chpx_crun {
        let fc = 0x300u32 + i as u32;
        chpx_fkp[i * 4..i * 4 + 4].copy_from_slice(&fc.to_le_bytes());
    }
    // Single bold CHPX at byte offset 400 (word offset 200)
    chpx_fkp[400] = 2;
    chpx_fkp[401] = 85;
    chpx_fkp[402] = 1;
    let rgb_base = (chpx_crun + 1) * 4;
    for i in 0..chpx_crun {
        chpx_fkp[rgb_base + i] = 200;
    }
    word.extend_from_slice(&chpx_fkp);

    let papx_pn = (word.len() / 512) as u16;
    let mut papx_fkp = vec![0u8; 512];
    let papx_crun = 40usize;
    papx_fkp[511] = papx_crun as u8;
    for i in 0..=papx_crun {
        let fc = 0x300u32 + i as u32;
        papx_fkp[i * 4..i * 4 + 4].copy_from_slice(&fc.to_le_bytes());
    }
    // Single centered PAPX at byte offset 490 (word offset 245)
    papx_fkp[490] = 2;
    papx_fkp[491..495].copy_from_slice(&[0, 0, 5, 1]);
    let bx_base = (papx_crun + 1) * 4;
    for i in 0..papx_crun {
        papx_fkp[bx_base + i * 7] = 245;
    }
    word.extend_from_slice(&papx_fkp);

    // Repeat the same pn 10,000 times in both PlcfbteChpx and PlcfbtePapx.
    let repeats = 10_000usize;
    let mut chpx_plc = Vec::with_capacity((repeats + 1) * 4 + repeats * 2);
    for i in 0..=repeats {
        chpx_plc.extend_from_slice(&(0x300u32 + i as u32).to_le_bytes());
    }
    for _ in 0..repeats {
        chpx_plc.extend_from_slice(&chpx_pn.to_le_bytes());
    }
    let chpx_plc_off = word.len();
    word.extend_from_slice(&chpx_plc);
    word[0xB8..0xBC].copy_from_slice(&(chpx_plc_off as u32).to_le_bytes());
    word[0xBC..0xC0].copy_from_slice(&(chpx_plc.len() as u32).to_le_bytes());

    let mut papx_plc = Vec::with_capacity((repeats + 1) * 4 + repeats * 2);
    for i in 0..=repeats {
        papx_plc.extend_from_slice(&(0x300u32 + i as u32).to_le_bytes());
    }
    for _ in 0..repeats {
        papx_plc.extend_from_slice(&papx_pn.to_le_bytes());
    }
    let papx_plc_off = word.len();
    word.extend_from_slice(&papx_plc);
    word[0xC0..0xC4].copy_from_slice(&(papx_plc_off as u32).to_le_bytes());
    word[0xC4..0xC8].copy_from_slice(&(papx_plc.len() as u32).to_le_bytes());

    let doc = OpenOptions::new()
        .with_max_text_bytes(1024)
        .open(&wrap_cfb(&word, &[]))
        .expect("duplicate pn FKPs must be deduplicated cleanly");
    assert_eq!(doc.text(), "hi");
    assert_eq!(doc.main_text(), "hi");
}

#[test]
fn word6_b3_dbcs_and_mac_roman_0xa0_matches_main_text() {
    // 1. Shift-JIS: "あいうえお" where 'あ' = 0x82 0xA0
    let sjis_bytes = b"\x82\xA0\x82\xA2\x82\xA4\x82\xA6\x82\xA8\r";
    let sjis_word = build_word6_simple(
        0xA5DC,
        104,
        0x0411,
        0,
        sjis_bytes,
        [sjis_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    let sjis_doc = Document::open(&wrap_cfb(&sjis_word, &[])).unwrap();
    assert_eq!(sjis_doc.text(), "あいうえお");
    assert_eq!(sjis_doc.main_text(), "あいうえお");

    // 2. CP949: "걽궇뀪 테스트" where 0x81 0xA0 = '걽', 0x82 0xA0 = '궇', 0x85 0xA0 = '뀪'
    let cp949_tail = encoding_rs::EUC_KR.encode(" 테스트\r").0;
    let mut cp949_bytes = vec![0x81, 0xA0, 0x82, 0xA0, 0x85, 0xA0];
    cp949_bytes.extend_from_slice(&cp949_tail);
    let cp949_word = build_word6_simple(
        0xA5DC,
        104,
        0x0412,
        0,
        &cp949_bytes,
        [cp949_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    let cp949_doc = Document::open(&wrap_cfb(&cp949_word, &[])).unwrap();
    assert_eq!(cp949_doc.text(), "걽궇뀪 테스트");
    assert_eq!(cp949_doc.main_text(), "걽궇뀪 테스트");

    // 3. GBK: "仩A" where 0x81 0xA0 = '仩'
    let gbk_bytes = b"\x81\xA0A\r";
    let gbk_word = build_word6_simple(
        0xA5DC,
        104,
        0x0804,
        0,
        gbk_bytes,
        [gbk_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    let gbk_doc = Document::open(&wrap_cfb(&gbk_word, &[])).unwrap();
    assert_eq!(gbk_doc.text(), "仩A");
    assert_eq!(gbk_doc.main_text(), "仩A");

    // 4. Mac Roman (chse = 256): 0xA0 is '†' (U+2020), while 0xCA is NBSP (U+00A0 -> ' ')
    let mac_bytes = b"A\xA0B\xCAC\r";
    let mut mac_word = build_word6_simple(
        0xA5DC,
        101,
        0x0409,
        0,
        mac_bytes,
        [mac_bytes.len() as u32, 0, 0, 0, 0, 0],
    );
    mac_word[0x14..0x16].copy_from_slice(&256u16.to_le_bytes());
    let mac_doc = Document::open(&wrap_cfb(&mac_word, &[])).unwrap();
    assert_eq!(mac_doc.text(), "A†B C");
    assert_eq!(mac_doc.main_text(), "A†B C");
}

#[test]
fn word6_b4_nul_and_hidden_field_instruction_floods_hit_text_budget() {
    // 1. 200,000 NUL bytes must hit TextBudget raw ceiling during open().
    let nuls = vec![0u8; 200_000];
    let nul_word = build_word6_simple(
        0xA5DC,
        104,
        0x0409,
        0,
        &nuls,
        [nuls.len() as u32, 0, 0, 0, 0, 0],
    );
    let err_nul = OpenOptions::new()
        .with_max_text_bytes(1024)
        .open(&wrap_cfb(&nul_word, &[]))
        .expect_err("200k NUL flood must be rejected by max_text_bytes");
    assert!(
        err_nul.is_limit_exceeded(),
        "expected limit error, got {err_nul}"
    );

    // 2. 8-bit hidden field instruction flood: \x13 + 200,000 'A'
    let mut hidden_8bit = Vec::with_capacity(200_001);
    hidden_8bit.push(0x13);
    hidden_8bit.resize(200_001, b'A');
    let hidden_word = build_word6_simple(
        0xA5DC,
        104,
        0x0409,
        0,
        &hidden_8bit,
        [hidden_8bit.len() as u32, 0, 0, 0, 0, 0],
    );
    let err_hidden = OpenOptions::new()
        .with_max_text_bytes(1024)
        .open(&wrap_cfb(&hidden_word, &[]))
        .expect_err("200k hidden field instruction must be rejected by max_text_bytes");
    assert!(
        err_hidden.is_limit_exceeded(),
        "expected limit error, got {err_hidden}"
    );

    // 3. UTF-16LE hidden field instruction flood: \x13 + 200,000 'A'
    let mut hidden_u16 = Vec::with_capacity(400_002);
    hidden_u16.extend_from_slice(&0x0013u16.to_le_bytes());
    for _ in 0..200_000 {
        hidden_u16.extend_from_slice(&0x0041u16.to_le_bytes());
    }
    let hidden_u16_word = build_word6_simple(
        0xA699,
        104,
        0x0409,
        0x1000,
        &hidden_u16,
        [(hidden_u16.len() / 2) as u32, 0, 0, 0, 0, 0],
    );
    let err_hidden_u16 = OpenOptions::new()
        .with_max_text_bytes(1024)
        .open(&wrap_cfb(&hidden_u16_word, &[]))
        .expect_err("200k UTF-16LE hidden field instruction must be rejected by max_text_bytes");
    assert!(
        err_hidden_u16.is_limit_exceeded(),
        "expected limit error, got {err_hidden_u16}"
    );
}

#[test]
fn word6_nb4_macro_subdocument_is_excluded_from_flat_text() {
    let main_body = b"MainBody\r";
    let macro_code = b"MacroCode\r";
    let comment = b"CommentText\r";
    let mut all = Vec::new();
    all.extend_from_slice(main_body);
    all.extend_from_slice(macro_code);
    all.extend_from_slice(comment);

    let mut word = build_word6_simple(
        0xA5DC,
        104,
        0x0409,
        0,
        &all,
        [main_body.len() as u32, 0, 0, comment.len() as u32, 0, 0],
    );
    // Set ccpMcr at FIB offset 0x40.
    word[0x40..0x44].copy_from_slice(&(macro_code.len() as u32).to_le_bytes());

    let doc = Document::open(&wrap_cfb(&word, &[])).expect("open Word 6 with macro subdocument");
    assert_eq!(doc.text(), "MainBody\nCommentText");
    assert_eq!(doc.main_text(), "MainBody");
    assert_eq!(doc.annotation_text(), "CommentText");
}
