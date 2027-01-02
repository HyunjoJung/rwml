use super::*;
#[cfg(feature = "docx")]
use crate::document::{
    legacy_build_output_from_doc_state, legacy_doc_block_text,
    legacy_project_promoted_running_surfaces, Backend, CT_DOCUMENT_MAIN,
};
#[cfg(feature = "docx")]
use std::io::Read;
use std::io::{Cursor, Write};

/// Build a minimal valid `.doc` in memory: one uncompressed (UTF-16LE)
/// piece and one compressed (cp1252) piece, with a single-piece CLX in the
/// `1Table` stream.
fn synth_doc(text_utf16: &str, ansi_tail: &str) -> Vec<u8> {
    synth_doc_ex(text_utf16, ansi_tail, 0x00C1, 0, 0)
}

/// As [`synth_doc`] but with explicit `nFib`, `lid`, and extra FIB flag bits.
fn synth_doc_ex(
    text_utf16: &str,
    ansi_tail: &str,
    nfib: u16,
    lid: u16,
    extra_flags: u16,
) -> Vec<u8> {
    let ccp_text = (text_utf16.chars().count() + ansi_tail.chars().count()) as u32;
    synth_doc_with_ccp(
        text_utf16,
        ansi_tail,
        nfib,
        lid,
        extra_flags,
        [ccp_text, 0, 0, 0, 0, 0],
    )
}

/// As [`synth_doc_ex`] but with explicit FIB `ccpText`, `ccpFtn`,
/// `ccpHdd`, `ccpAtn`, `ccpEdn`, and `ccpTxbx` counts.
fn synth_doc_with_ccp(
    text_utf16: &str,
    ansi_tail: &str,
    nfib: u16,
    lid: u16,
    extra_flags: u16,
    ccp: [u32; 6],
) -> Vec<u8> {
    synth_doc_with_ccp_and_plcfhdd(text_utf16, ansi_tail, nfib, lid, extra_flags, ccp, None)
}

fn synth_doc_with_ccp_and_plcfhdd(
    text_utf16: &str,
    ansi_tail: &str,
    nfib: u16,
    lid: u16,
    extra_flags: u16,
    ccp: [u32; 6],
    plcf_hdd_cps: Option<&[u32]>,
) -> Vec<u8> {
    synth_doc_with_ccp_and_tables(
        text_utf16,
        ansi_tail,
        nfib,
        lid,
        extra_flags,
        ccp,
        SyntheticDocTables {
            plcf_hdd_cps,
            ..SyntheticDocTables::default()
        },
    )
}

fn synth_doc_with_ccp_plcfhdd_and_plcfsed(
    text_utf16: &str,
    ccp: [u32; 6],
    plcf_hdd_cps: &[u32],
    plcf_sed_cps: &[u32],
    plcf_sed_lcb_override: Option<u32>,
) -> Vec<u8> {
    synth_doc_with_ccp_and_tables(
        text_utf16,
        "",
        0x00C1,
        0,
        0,
        ccp,
        SyntheticDocTables {
            plcf_hdd_cps: Some(plcf_hdd_cps),
            plcf_sed_cps: Some(plcf_sed_cps),
            plcf_sed_lcb_override,
            ..SyntheticDocTables::default()
        },
    )
}

fn synth_doc_with_annotation_tables(
    text_utf16: &str,
    ccp: [u32; 6],
    refs: &[(&str, u16)],
    owners: &[&str],
    owner_lcb_override: Option<u32>,
) -> Vec<u8> {
    synth_doc_with_ccp_and_tables(
        text_utf16,
        "",
        0x00C1,
        0,
        0,
        ccp,
        SyntheticDocTables {
            annotation_refs: Some(refs),
            annotation_owners: Some(owners),
            owner_lcb_override,
            ..SyntheticDocTables::default()
        },
    )
}

fn synth_doc_with_note_reference_tables(
    text_utf16: &str,
    ccp: [u32; 6],
    footnote_refs: Option<&[u32]>,
    footnote_ref_lcb_override: Option<u32>,
    endnote_refs: Option<&[u32]>,
    endnote_ref_lcb_override: Option<u32>,
) -> Vec<u8> {
    synth_doc_with_ccp_and_tables(
        text_utf16,
        "",
        0x00C1,
        0,
        0,
        ccp,
        SyntheticDocTables {
            footnote_ref_cps: footnote_refs,
            footnote_ref_lcb_override,
            endnote_ref_cps: endnote_refs,
            endnote_ref_lcb_override,
            ..SyntheticDocTables::default()
        },
    )
}

fn synth_doc_with_shape_anchor_table(
    text_utf16: &str,
    ccp: [u32; 6],
    shape_anchor_cps: Option<&[u32]>,
    shape_anchor_lcb_override: Option<u32>,
) -> Vec<u8> {
    synth_doc_with_ccp_and_tables(
        text_utf16,
        "",
        0x00C1,
        0,
        0,
        ccp,
        SyntheticDocTables {
            shape_anchor_cps,
            shape_anchor_lcb_override,
            ..SyntheticDocTables::default()
        },
    )
}

#[derive(Default)]
struct SyntheticDocTables<'a> {
    data: Option<&'a [u8]>,
    stylesheet: Option<&'a [u8]>,
    plcf_hdd_cps: Option<&'a [u32]>,
    plcf_sed_cps: Option<&'a [u32]>,
    plcf_sed_sepx_grpprls: Option<&'a [&'a [u8]]>,
    plcf_sed_lcb_override: Option<u32>,
    annotation_refs: Option<&'a [(&'a str, u16)]>,
    annotation_owners: Option<&'a [&'a str]>,
    owner_lcb_override: Option<u32>,
    footnote_ref_cps: Option<&'a [u32]>,
    footnote_ref_lcb_override: Option<u32>,
    footnote_txt_cps: Option<&'a [u32]>,
    endnote_ref_cps: Option<&'a [u32]>,
    endnote_ref_lcb_override: Option<u32>,
    endnote_txt_cps: Option<&'a [u32]>,
    shape_anchor_cps: Option<&'a [u32]>,
    shape_anchor_lcb_override: Option<u32>,
    prcs: Option<&'a [&'a [u8]]>,
    piece_prms: [u16; 2],
    fonts: Option<&'a [&'a str]>,
    chpx_runs: Option<&'a [SyntheticChpxRun]>,
    papx_runs: Option<&'a [SyntheticPapxRun]>,
    list_definition: Option<(&'a [u8], &'a [u8])>,
    list_overrides: Option<&'a [u8]>,
}

struct SyntheticChpxRun {
    cp_lim: u32,
    grpprl: Vec<u8>,
}

struct SyntheticPapxRun {
    cp_lim: u32,
    grpprl: Vec<u8>,
}

fn synth_doc_with_ccp_and_tables(
    text_utf16: &str,
    ansi_tail: &str,
    nfib: u16,
    lid: u16,
    extra_flags: u16,
    ccp: [u32; 6],
    tables: SyntheticDocTables<'_>,
) -> Vec<u8> {
    // --- WordDocument stream ---
    let mut word = vec![0u8; 0x200];
    word[0] = 0xEC; // wIdent 0xA5EC
    word[1] = 0xA5;
    word[2..4].copy_from_slice(&nfib.to_le_bytes());
    // flags @ 0x0A: fWhichTblStm (bit 9) set -> use 1Table, plus extras.
    word[0x0A..0x0C].copy_from_slice(&(0x0200u16 | extra_flags).to_le_bytes());
    word[0x14..0x16].copy_from_slice(&lid.to_le_bytes());
    // csw @ 32 = 14, cslw @ 34+28 = 22 (standard Word 97 layout).
    word[32] = 14;
    word[34 + 28] = 22;
    let rglw = 34 + 28 + 2;
    let fclcb = rglw + 22 * 4 + 2;
    word.resize(fclcb + 75 * 8, 0);
    // Character counts partitioning the CP stream by subdocument.
    for (idx, count) in [
        (3usize, ccp[0]),
        (4, ccp[1]),
        (5, ccp[2]),
        (7, ccp[3]),
        (8, ccp[4]),
        (9, ccp[5]),
    ] {
        word[rglw + idx * 4..rglw + idx * 4 + 4].copy_from_slice(&count.to_le_bytes());
    }

    // Piece 1 text (UTF-16LE) at offset 0x200; piece 2 (cp1252) right after.
    let utf16: Vec<u8> = text_utf16
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    let fc1 = word.len();
    word.extend_from_slice(&utf16);
    let fc2 = word.len();
    word.extend_from_slice(ansi_tail.as_bytes());
    let sepx_offsets: Vec<i32> = tables
        .plcf_sed_sepx_grpprls
        .unwrap_or_default()
        .iter()
        .map(|grpprl| {
            let offset = i32::try_from(word.len()).expect("synthetic SEPX offset fits i32");
            let cb = i16::try_from(grpprl.len()).expect("synthetic SEPX fits i16");
            word.extend_from_slice(&cb.to_le_bytes());
            word.extend_from_slice(grpprl);
            offset
        })
        .collect();

    // --- 1Table stream: CLX = Pcdt(0x02) + lcb + PlcPcd(2 pieces) ---
    let cch1 = text_utf16.encode_utf16().count() as u32;
    let cch2 = ansi_tail.len() as u32;
    let mut plc = Vec::new();
    // CPs: [0, cch1, cch1+cch2]
    plc.extend_from_slice(&0u32.to_le_bytes());
    plc.extend_from_slice(&cch1.to_le_bytes());
    plc.extend_from_slice(&(cch1 + cch2).to_le_bytes());
    // PCD 1: uncompressed, fc = fc1
    plc.extend_from_slice(&0u16.to_le_bytes());
    plc.extend_from_slice(&(fc1 as u32).to_le_bytes());
    plc.extend_from_slice(&tables.piece_prms[0].to_le_bytes());
    // PCD 2: compressed, FcCompressed = bit30 | (fc2*2)
    plc.extend_from_slice(&0u16.to_le_bytes());
    plc.extend_from_slice(&(0x4000_0000u32 | (fc2 as u32 * 2)).to_le_bytes());
    plc.extend_from_slice(&tables.piece_prms[1].to_le_bytes());

    let mut clx = Vec::new();
    for grpprl in tables.prcs.unwrap_or_default() {
        assert!(grpprl.len() <= 0x3FA2);
        clx.push(0x01);
        clx.extend_from_slice(&(grpprl.len() as i16).to_le_bytes());
        clx.extend_from_slice(grpprl);
    }
    clx.push(0x02);
    clx.extend_from_slice(&(plc.len() as u32).to_le_bytes());
    clx.extend_from_slice(&plc);

    if let Some(stylesheet) = tables.stylesheet {
        let offset = clx.len() as u32;
        clx.extend_from_slice(stylesheet);
        word[fclcb + 8..fclcb + 12].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 12..fclcb + 16].copy_from_slice(&(stylesheet.len() as u32).to_le_bytes());
    }
    let plcf_hdd_offset = clx.len() as u32;
    if let Some(cps) = tables.plcf_hdd_cps {
        for cp in cps {
            clx.extend_from_slice(&cp.to_le_bytes());
        }
        word[fclcb + 11 * 8..fclcb + 11 * 8 + 4].copy_from_slice(&plcf_hdd_offset.to_le_bytes());
        word[fclcb + 11 * 8 + 4..fclcb + 11 * 8 + 8]
            .copy_from_slice(&((cps.len() as u32) * 4).to_le_bytes());
    }

    if let Some(cps) = tables.plcf_sed_cps {
        let (offset, lcb) = append_plcf_sed(
            &mut clx,
            cps,
            (!sepx_offsets.is_empty()).then_some(sepx_offsets.as_slice()),
            tables.plcf_sed_lcb_override,
        );
        word[fclcb + 6 * 8..fclcb + 6 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 6 * 8 + 4..fclcb + 6 * 8 + 8].copy_from_slice(&lcb.to_le_bytes());
    }

    if let Some(refs) = tables.annotation_refs {
        let plcfand_ref_offset = clx.len() as u32;
        for cp in 0..=refs.len() as u32 {
            clx.extend_from_slice(&cp.to_le_bytes());
        }
        for (initials, ibst) in refs {
            push_lpx_char_buffer9(&mut clx, initials);
            clx.extend_from_slice(&ibst.to_le_bytes());
            clx.extend_from_slice(&0u16.to_le_bytes());
            clx.extend_from_slice(&0u16.to_le_bytes());
            clx.extend_from_slice(&0i32.to_le_bytes());
        }
        let plcfand_ref_lcb = (refs.len() * 34 + 4) as u32;
        word[fclcb + 4 * 8..fclcb + 4 * 8 + 4].copy_from_slice(&plcfand_ref_offset.to_le_bytes());
        word[fclcb + 4 * 8 + 4..fclcb + 4 * 8 + 8].copy_from_slice(&plcfand_ref_lcb.to_le_bytes());
    }

    if let Some(refs) = tables.footnote_ref_cps {
        let (offset, lcb) =
            append_plc_with_u16_records(&mut clx, refs, ccp[0], tables.footnote_ref_lcb_override);
        word[fclcb + 2 * 8..fclcb + 2 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 2 * 8 + 4..fclcb + 2 * 8 + 8].copy_from_slice(&lcb.to_le_bytes());
    }

    if let Some(cps) = tables.footnote_txt_cps {
        let offset = clx.len() as u32;
        for &cp in cps {
            clx.extend_from_slice(&cp.to_le_bytes());
        }
        let lcb = (cps.len() * 4) as u32;
        word[fclcb + 3 * 8..fclcb + 3 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 3 * 8 + 4..fclcb + 3 * 8 + 8].copy_from_slice(&lcb.to_le_bytes());
    }

    if let Some(refs) = tables.endnote_ref_cps {
        let (offset, lcb) =
            append_plc_with_u16_records(&mut clx, refs, ccp[0], tables.endnote_ref_lcb_override);
        word[fclcb + 46 * 8..fclcb + 46 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 46 * 8 + 4..fclcb + 46 * 8 + 8].copy_from_slice(&lcb.to_le_bytes());
    }

    if let Some(cps) = tables.endnote_txt_cps {
        let offset = clx.len() as u32;
        for &cp in cps {
            clx.extend_from_slice(&cp.to_le_bytes());
        }
        let lcb = (cps.len() * 4) as u32;
        word[fclcb + 47 * 8..fclcb + 47 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 47 * 8 + 4..fclcb + 47 * 8 + 8].copy_from_slice(&lcb.to_le_bytes());
    }

    if let Some(refs) = tables.shape_anchor_cps {
        let (offset, lcb) =
            append_plc_with_spa_records(&mut clx, refs, ccp[0], tables.shape_anchor_lcb_override);
        word[fclcb + 40 * 8..fclcb + 40 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 40 * 8 + 4..fclcb + 40 * 8 + 8].copy_from_slice(&lcb.to_le_bytes());
    }

    if let Some(owners) = tables.annotation_owners {
        let owners_offset = clx.len() as u32;
        for owner in owners {
            push_xst(&mut clx, owner);
        }
        let owners_lcb = tables
            .owner_lcb_override
            .unwrap_or(clx.len() as u32 - owners_offset);
        word[fclcb + 36 * 8..fclcb + 36 * 8 + 4].copy_from_slice(&owners_offset.to_le_bytes());
        word[fclcb + 36 * 8 + 4..fclcb + 36 * 8 + 8].copy_from_slice(&owners_lcb.to_le_bytes());
    }

    if let Some(fonts) = tables.fonts {
        let offset = clx.len();
        let fonts: Vec<_> = fonts.iter().map(|font| (*font, None, 0)).collect();
        clx.extend(ffn::tests::sttbf_ffn(&fonts));
        word[fclcb + 15 * 8..fclcb + 15 * 8 + 4].copy_from_slice(&(offset as u32).to_le_bytes());
        word[fclcb + 15 * 8 + 4..fclcb + 15 * 8 + 8]
            .copy_from_slice(&((clx.len() - offset) as u32).to_le_bytes());
    }

    if let Some(runs) = tables.chpx_runs {
        let (offset, lcb) = append_synthetic_chpx(&mut word, &mut clx, fc1, runs);
        word[fclcb + 12 * 8..fclcb + 12 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 12 * 8 + 4..fclcb + 12 * 8 + 8].copy_from_slice(&lcb.to_le_bytes());
    }

    if let Some(runs) = tables.papx_runs {
        let (offset, lcb) = append_synthetic_papx(&mut word, &mut clx, fc1, runs);
        word[fclcb + 13 * 8..fclcb + 13 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 13 * 8 + 4..fclcb + 13 * 8 + 8].copy_from_slice(&lcb.to_le_bytes());
    }

    if let Some((header, levels)) = tables.list_definition {
        let offset = clx.len() as u32;
        clx.extend_from_slice(header);
        clx.extend_from_slice(levels);
        word[fclcb + 73 * 8..fclcb + 73 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 73 * 8 + 4..fclcb + 73 * 8 + 8]
            .copy_from_slice(&(header.len() as u32).to_le_bytes());
    }

    if let Some(overrides) = tables.list_overrides {
        let offset = clx.len() as u32;
        clx.extend_from_slice(overrides);
        word[fclcb + 74 * 8..fclcb + 74 * 8 + 4].copy_from_slice(&offset.to_le_bytes());
        word[fclcb + 74 * 8 + 4..fclcb + 74 * 8 + 8]
            .copy_from_slice(&(overrides.len() as u32).to_le_bytes());
    }

    // fcClx = 0, lcbClx = clx.len() (CLX at start of 1Table).
    word[fclcb + 33 * 8..fclcb + 33 * 8 + 4].copy_from_slice(&0u32.to_le_bytes());
    word[fclcb + 33 * 8 + 4..fclcb + 33 * 8 + 8].copy_from_slice(&(clx.len() as u32).to_le_bytes());

    // --- assemble compound file ---
    let mut comp = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    comp.create_stream("/WordDocument")
        .unwrap()
        .write_all(&word)
        .unwrap();
    comp.create_stream("/1Table")
        .unwrap()
        .write_all(&clx)
        .unwrap();
    if let Some(data) = tables.data {
        comp.create_stream("/Data")
            .unwrap()
            .write_all(data)
            .unwrap();
    }
    comp.flush().unwrap();
    comp.into_inner().into_inner()
}

#[test]
fn legacy_doc_text_keeps_repeated_paragraphs() {
    let bytes = synth_doc("Yes\rYes\rNo\rNo\r", "");
    assert_eq!(extract_text(&bytes).unwrap(), "Yes\nYes\nNo\nNo");
}

fn count_during<T>(
    counter: &'static std::thread::LocalKey<std::cell::Cell<usize>>,
    work: impl FnOnce() -> T,
) -> (T, usize) {
    let before = counter.with(std::cell::Cell::get);
    let result = work();
    (result, counter.with(std::cell::Cell::get) - before)
}

fn unmapped_symbols(doc: &Document) -> usize {
    match doc.content_warnings()[..] {
        [] => 0,
        [ContentWarning::UnmappedSymbolCharacters { count }] => count,
        ref other => panic!("{other:?}"),
    }
}

#[test]
fn legacy_doc_content_warnings_build_the_model_only_when_needed() {
    use crate::assemble::MODEL_BUILDS;

    let font_run = |cp_lim, font: u8, hidden: bool| SyntheticChpxRun {
        cp_lim,
        grpprl: [
            &[0x4F, 0x4A, font, 0][..],
            if hidden { &[0x3C, 0x08, 1] } else { &[] },
        ]
        .concat(),
    };
    let symbol_run = |cp_lim, font, xchar| SyntheticChpxRun {
        cp_lim,
        grpprl: symbol_grpprl(font, xchar),
    };
    let doc = |text: &str, ansi: &str, runs: &[SyntheticChpxRun]| {
        let ccp = [
            (text.encode_utf16().count() + ansi.len()) as u32,
            0,
            0,
            0,
            0,
            0,
        ];
        synth_doc_with_ccp_and_tables(
            text,
            ansi,
            0x00C1,
            0,
            0,
            ccp,
            SyntheticDocTables {
                fonts: Some(&["Arial", "Symbol", "Webdings"]),
                chpx_runs: Some(runs),
                ..SyntheticDocTables::default()
            },
        )
    };
    let arial = |cp_lim| vec![font_run(cp_lim, 0, false)];
    // An 8-bit piece can hold a private-use character only as four GB18030 bytes.
    let gb18030 = |text: &str| {
        let (encoded, _, unmappable) = encoding_rs::GB18030.encode("\u{F0B7}");
        assert!(!unmappable && encoded.len() == 4);
        let ccp = [(text.encode_utf16().count() + 5) as u32, 0, 0, 0, 0, 0];
        let mut bytes = synth_doc_with_ccp(text, "####\r", 0x00C1, 0x0804, 0, ccp);
        let at = bytes.windows(4).position(|window| window == b"####");
        let at = at.expect("placeholder in the 8-bit piece");
        bytes[at..at + 4].copy_from_slice(&encoded);
        bytes
    };
    // The seventh header story and later belong to sections; this is the first
    // section's odd-page header.
    let header = synth_doc_with_ccp_and_plcfhdd(
        "Body\rHead \u{F0B7}\r",
        "",
        0x00C1,
        0,
        0,
        [5, 0, 7, 0, 0, 0],
        Some(&[0, 0, 0, 0, 0, 0, 0, 0, 7, 7, 7, 7, 7, 7]),
    );
    // Document, unmapped characters, models needed to count them.
    for (name, bytes, expected, builds) in [
        // Symbol is only listed in the font table, as in most Word documents.
        ("plain", doc("Plain 본문\r", "tail\r", &arial(9)), 0, 0),
        ("private use", doc("Arial \u{F0B7}\r", "", &arial(8)), 1, 1),
        (
            "private use in Webdings",
            doc(
                "ab\u{F061}\r",
                "",
                &[font_run(2, 0, false), font_run(4, 2, false)],
            ),
            1,
            1,
        ),
        (
            "letter in Webdings",
            doc("ab\r", "", &[font_run(1, 0, false), font_run(3, 2, false)]),
            1,
            1,
        ),
        (
            "number label",
            numbered_legacy_doc("a\rb\r", '\u{F0B7}'),
            2,
            1,
        ),
        (
            "ordinary number label",
            numbered_legacy_doc("a\rb\r", '.'),
            0,
            0,
        ),
        ("8-bit piece", gb18030(""), 1, 1),
        ("second of two pieces", gb18030("Plain\r"), 1, 1),
        // Promoted legacy `.doc` headers live in both `model.blocks` and the running
        // surface; each unmapped symbol character must count once, not twice.
        ("header", header, 1, 1),
        // A symbol whose equivalent is known needs no model, wherever it is stored.
        (
            "inserted symbol",
            doc(
                "(\r",
                "",
                &[symbol_run(1, 1, 0xF0B3), font_run(2, 0, false)],
            ),
            0,
            0,
        ),
        (
            "inserted symbol without an equivalent",
            doc(
                "(\r",
                "",
                &[symbol_run(1, 2, 0xF061), font_run(2, 0, false)],
            ),
            1,
            1,
        ),
        (
            "inserted symbol of a missing font",
            doc("(\r", "", &[symbol_run(1, 9, 0x61), font_run(2, 0, false)]),
            1,
            1,
        ),
        // These have to be checked, but nothing is lost.
        (
            "letter in Symbol",
            doc("ab\r", "", &[font_run(1, 0, false), font_run(3, 1, false)]),
            0,
            1,
        ),
        (
            "hidden",
            doc(
                "ab\u{F061}\r",
                "",
                &[font_run(2, 0, false), font_run(4, 0, true)],
            ),
            0,
            1,
        ),
        (
            "field instruction",
            doc("\u{13} X \u{F061} \u{14}ok\u{15}\r", "", &arial(11)),
            0,
            1,
        ),
    ] {
        let opened = Document::open(&bytes).unwrap();
        let (count, built) = count_during(&MODEL_BUILDS, || unmapped_symbols(&opened));
        assert_eq!((count, built), (expected, builds), "{name}");
        let (again, built) = count_during(&MODEL_BUILDS, || unmapped_symbols(&opened));
        assert_eq!((again, built), (expected, 0), "{name}");

        // Building the model populates the cached count so a subsequent warning check is free.
        let opened = Document::open(&bytes).unwrap();
        let _model = opened.model();
        let (count, built) = count_during(&MODEL_BUILDS, || unmapped_symbols(&opened));
        assert_eq!((count, built), (expected, 0), "{name}");
    }
}

#[test]
fn legacy_doc_header_unmapped_symbols_are_counted_once_each() {
    let make = |body: &str, header: &str| {
        let body_len = body.encode_utf16().count() as u32;
        let head_len = header.encode_utf16().count() as u32;
        let text = format!("{body}{header}");
        synth_doc_with_ccp_and_plcfhdd(
            &text,
            "",
            0x00C1,
            0,
            0,
            [body_len, 0, head_len, 0, 0, 0],
            Some(&[
                0, 0, 0, 0, 0, 0, 0, 0, head_len, head_len, head_len, head_len, head_len, head_len,
            ]),
        )
    };

    for (label, body, header, expected) in [
        ("0 in header, 0 in body", "Body\r", "Head\r", 0usize),
        ("1 in header, 0 in body", "Body\r", "Head \u{F0B7}\r", 1),
        (
            "2 in header, 0 in body",
            "Body\r",
            "Head \u{F0B7}\u{F0A7}\r",
            2,
        ),
        (
            "1 in header, 1 in body (same char)",
            "Body \u{F0B7}\r",
            "Head \u{F0B7}\r",
            2,
        ),
        (
            "1 in header, 1 in body (distinct chars)",
            "Body \u{F0A7}\r",
            "Head \u{F0B7}\r",
            2,
        ),
        (
            "2 in header, 1 in body",
            "Body \u{F061}\r",
            "Head \u{F0B7}\u{F0A7}\r",
            3,
        ),
    ] {
        let bytes = make(body, header);
        let doc = Document::open(&bytes).unwrap();
        assert_eq!(unmapped_symbols(&doc), expected, "{label}");
        // Verify JSON output also reports the exact count.
        let json = doc
            .report()
            .to_json_with_content_warnings(&doc.content_warnings());
        if expected == 0 {
            assert!(
                !json.contains("UnmappedSymbolCharacters"),
                "{label}: {json}"
            );
        } else {
            assert!(
                json.contains(&format!(
                    r#"{{"kind":"UnmappedSymbolCharacters","count":{expected}}}"#
                )),
                "{label}: {json}"
            );
        }
    }

    // Two sections sharing one legacy header story with 1 unmapped symbol must still count 1.
    let shared_body = "Sec1\x0CSec2\r";
    let shared_head = "Shared \u{F0B7}\r";
    let shared_bytes = synth_doc_with_ccp_and_plcfhdd(
        &format!("{shared_body}{shared_head}"),
        "",
        0x00C1,
        0,
        0,
        [
            shared_body.encode_utf16().count() as u32,
            0,
            shared_head.encode_utf16().count() as u32,
            0,
            0,
            0,
        ],
        None,
    );
    let shared_doc = Document::open(&shared_bytes).unwrap();
    assert_eq!(
        unmapped_symbols(&shared_doc),
        1,
        "shared multi-section header"
    );
}

/// `sprmCSymbol` as Word writes it, without `sprmCFSpec`.
fn symbol_grpprl(font: u16, xchar: u16) -> Vec<u8> {
    [[0x09, 0x6A], font.to_le_bytes(), xchar.to_le_bytes()].concat()
}

const SYMBOL_FONTS: &[&str] = &[
    "Arial",
    "Symbol",
    "Wingdings",
    "WP IconicSymbolsA",
    "WP TypographicSymbols",
    "WP IconicSymbolsB",
];

/// A document where each `(` in turn is the given symbol, or a plain parenthesis.
/// Other text is set in Arial.
fn doc_with_symbols(text: &str, ansi: &str, symbols: &[Option<(u16, u16)>]) -> Vec<u8> {
    let mut symbols = symbols.iter();
    let mut runs: Vec<_> = text
        .chars()
        .zip(1..)
        .map(|(ch, cp_lim)| SyntheticChpxRun {
            cp_lim,
            grpprl: match (ch == '(').then(|| symbols.next()).flatten() {
                Some(Some((font, xchar))) => symbol_grpprl(*font, *xchar),
                _ => vec![0x4F, 0x4A, 0, 0],
            },
        })
        .collect();
    let units = text.encode_utf16().count() as u32;
    if let Some(Some((font, xchar))) = symbols.next() {
        // Two bytes at the start of the 8-bit piece.
        runs.push(SyntheticChpxRun {
            cp_lim: units + 1,
            grpprl: symbol_grpprl(*font, *xchar),
        });
    }
    synth_doc_with_ccp_and_tables(
        text,
        ansi,
        0x00C1,
        0,
        0,
        [units + ansi.len() as u32, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            fonts: Some(SYMBOL_FONTS),
            chpx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[test]
fn inserted_symbols_reach_every_text_output() {
    const CHECKED: Option<(u16, u16)> = Some((2, 0xF0FE));
    const EMPTY: Option<(u16, u16)> = Some((2, 0xF0A8));
    for (first, second, expected) in [
        (CHECKED, EMPTY, "☑ Yes\n◻ No\n(plain)\n🕿 tail"),
        (EMPTY, CHECKED, "◻ Yes\n☑ No\n(plain)\n🕿 tail"),
    ] {
        // The last symbol is outside the BMP, in the 8-bit piece.
        let expected = expected.replace('🕿', "🖉");
        let symbols = [first, second, None, Some((2, 0xF021))];
        let bytes = doc_with_symbols("( Yes\r( No\r(plain)\r", "( tail\r", &symbols);
        let doc = Document::open(&bytes).unwrap();
        assert_eq!(doc.text(), expected);
        assert_eq!(doc.main_text(), expected);
        let (markdown, html) = (doc.to_markdown(), doc.to_html());
        for line in expected.lines() {
            assert!(markdown.contains(line), "{line}: {markdown}");
            assert!(html.contains(line), "{line}: {html}");
        }
        assert_eq!(doc.content_warnings(), []);
        #[cfg(feature = "docx")]
        {
            let docx = Document::open(&write_docx(&doc.model())).unwrap();
            assert_eq!(docx.text(), expected);
            assert_eq!(docx.content_warnings(), []);
        }
        #[cfg(feature = "render")]
        assert!(doc.to_pdf().starts_with(b"%PDF"));
    }
}

#[test]
fn inserted_symbols_use_the_encoding_of_their_font() {
    for (symbol, expected, unmapped) in [
        ((1, 0xF06D), '\u{3BC}', 0),
        ((2, 0xF0E0), '→', 0),
        ((3, 0xF091), '❑', 0),
        ((4, 0x3D), '’', 0),
        ((5, 0xF021), '\u{F021}', 1),
        ((3, 0xF021), '\u{F021}', 1),
        // Neither a paragraph mark nor half of a surrogate pair may leak out.
        ((0, 0x0D), '\u{F0FF}', 1),
        ((0, 0xD83D), '\u{F0FF}', 1),
    ] {
        let bytes = doc_with_symbols("a(b\r", "", &[Some(symbol)]);
        let doc = Document::open(&bytes).unwrap();
        let text = format!("a{expected}b");
        assert_eq!(doc.text(), text, "{symbol:x?}");
        assert_eq!(doc.main_text(), text, "{symbol:x?}");
        assert_eq!(unmapped_symbols(&doc), unmapped, "{symbol:x?}");
        let Block::Paragraph(paragraph) = &doc.model().blocks[0] else {
            panic!("paragraph");
        };
        // Only an unmapped symbol needs its own font.
        let mut runs = paragraph.runs.iter();
        let run = runs.find(|run| run.text.contains(expected)).unwrap();
        let font = run.props.font.as_deref();
        let own = (unmapped == 1).then(|| SYMBOL_FONTS[usize::from(symbol.0)]);
        assert_eq!(font, own, "{symbol:x?}");
    }
}

#[test]
fn private_use_text_in_a_symbol_font_is_decoded() {
    let runs = [1u8, 2, 0].map(|font| SyntheticChpxRun {
        cp_lim: [3, 1, 2][usize::from(font)],
        grpprl: vec![0x4F, 0x4A, font, 0],
    });
    let bytes = synth_doc_with_ccp_and_tables(
        "\u{F0B7}\u{F0D8}\r",
        "",
        0x00C1,
        0,
        0,
        [3, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            fonts: Some(SYMBOL_FONTS),
            chpx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    );
    let doc = Document::open(&bytes).unwrap();
    assert_eq!(doc.text(), "•➢");
    assert_eq!(doc.main_text(), "•➢");
    assert_eq!(doc.content_warnings(), []);
}

#[test]
fn symbols_inserted_by_a_piece_modifier_are_read() {
    let mapped = symbol_grpprl(2, 0xF0FC);
    let unmapped = symbol_grpprl(5, 0xF021);
    for (grpprl, expected, count) in [(&mapped, "✓b", 0), (&unmapped, "\u{F021}b", 1)] {
        let prcs = [grpprl.as_slice()];
        let bytes = synth_doc_with_ccp_and_tables(
            "(b\r",
            "",
            0x00C1,
            0,
            0,
            [3, 0, 0, 0, 0, 0],
            SyntheticDocTables {
                fonts: Some(SYMBOL_FONTS),
                prcs: Some(&prcs),
                piece_prms: [1, 0],
                ..SyntheticDocTables::default()
            },
        );
        let doc = Document::open(&bytes).unwrap();
        assert_eq!(doc.text(), expected);
        assert_eq!(doc.main_text(), expected);
        assert_eq!(unmapped_symbols(&doc), count);
    }
}

#[test]
fn note_anchors_show_symbols_around_the_reference() {
    let text = "( Yes\u{2}\rNote\r";
    let runs = [
        SyntheticChpxRun {
            cp_lim: 1,
            grpprl: symbol_grpprl(2, 0xF021),
        },
        SyntheticChpxRun {
            cp_lim: 12,
            grpprl: vec![0x4F, 0x4A, 0, 0],
        },
    ];
    let bytes = synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [7, 5, 0, 0, 0, 0],
        SyntheticDocTables {
            fonts: Some(SYMBOL_FONTS),
            chpx_runs: Some(&runs),
            footnote_ref_cps: Some(&[5]),
            ..SyntheticDocTables::default()
        },
    );
    let notes = Document::open(&bytes).unwrap().notes();
    let anchor = notes[0].anchor.as_ref().unwrap();
    assert_eq!(anchor.text, "🖉 Yes");
}

#[test]
fn legacy_bullets_use_the_encoding_of_their_font() {
    for (font, glyph, expected, unmapped) in [
        (Some(2), 0xF0D8, "➢", 0),
        (Some(1), 0xF0B7, "•", 0),
        (None, 0xF0B7, "•", 0),
        (Some(0), u16::from(b'o'), "o", 0),
        (Some(5), 0xF021, "\u{F021}", 1),
    ] {
        let bytes = bulleted_legacy_doc("a\r", font, glyph);
        let doc = Document::open(&bytes).unwrap();
        assert_eq!(unmapped_symbols(&doc), unmapped, "{font:?}");
        let model = doc.model();
        let Block::Paragraph(paragraph) = &model.blocks[0] else {
            panic!("paragraph");
        };
        let list = paragraph.props.list.as_ref().unwrap();
        assert_eq!((list.ordered, list.label.as_str()), (false, expected));
        assert_eq!(doc.to_markdown().trim(), "- a");
        // Plain text holds numbers but no list bullets, as for `.docx`.
        assert_eq!(doc.text(), "a");
    }
}

#[cfg(feature = "docx")]
#[test]
fn symbol_font_lookups_do_not_grow_with_text_length() {
    use crate::symbols::LOOKUPS;

    let model = |words: usize| {
        let run = |text: String, font: &str| Run {
            text,
            props: CharProps {
                font: Some(font.to_string()),
                ..CharProps::default()
            },
            ..Run::default()
        };
        DocModel {
            blocks: vec![Block::Paragraph(Paragraph {
                runs: vec![
                    run("text ".repeat(words), "Arial"),
                    run("본문 ".repeat(words), "Batang"),
                    run("\u{F0A7}".repeat(words), "Webdings"),
                ],
                ..Paragraph::default()
            })],
            ..DocModel::default()
        }
    };
    let (short, long) = (model(2), model(200));
    for (model, unmapped) in [(&short, 2), (&long, 200)] {
        let doc = Document::open(&write_docx(model)).unwrap();
        let (count, lookups) = count_during(&LOOKUPS, || unmapped_symbols(&doc));
        assert_eq!((count, lookups), (unmapped, 3));
    }
    #[cfg(feature = "render")]
    {
        let lookups = |model| count_during(&LOOKUPS, || render_pdf(model)).1;
        assert!(lookups(&short) > 0);
        assert_eq!(lookups(&long), lookups(&short));
    }
}

// NilPICFAndBinData containing a checkbox FFData with empty Xstz strings.
fn checkbox_record(current: u8, default: u16) -> Vec<u8> {
    let mut record = vec![0; 104];
    record[..4].copy_from_slice(&104u32.to_le_bytes());
    record[4..6].copy_from_slice(&68u16.to_le_bytes());
    record[68..72].copy_from_slice(&u32::MAX.to_le_bytes());
    record[72] = 1 | (current << 2);
    record[82..84].copy_from_slice(&default.to_le_bytes());
    record
}

fn legacy_checkbox_doc(text: &str, data: &[u8], offsets: &[u32]) -> Document {
    let mut runs = Vec::new();
    let mut offsets = offsets.iter();
    for (cp, unit) in text.encode_utf16().enumerate() {
        if unit == 1 {
            let mut grpprl = vec![0x55, 0x08, 1, 0x06, 0x08, 1, 0x03, 0x6a];
            grpprl.extend_from_slice(&offsets.next().unwrap().to_le_bytes());
            runs.push(SyntheticChpxRun {
                cp_lim: cp as u32,
                grpprl: Vec::new(),
            });
            runs.push(SyntheticChpxRun {
                cp_lim: cp as u32 + 1,
                grpprl,
            });
        }
    }
    assert!(offsets.next().is_none());
    let bytes = synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00c1,
        0,
        0,
        [text.encode_utf16().count() as u32, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            data: Some(data),
            chpx_runs: (!runs.is_empty()).then_some(&runs),
            ..Default::default()
        },
    );
    Document::open(&bytes).unwrap()
}

#[test]
fn deeply_nested_eq_fields_in_legacy_documents_are_bounded() {
    // Release builds get the 1 MiB that Windows main threads have.
    const STACK: usize = if cfg!(debug_assertions) { 2 } else { 1 } * 1024 * 1024;
    let unsupported = |open: &str, depth: usize| {
        let bytes = synth_doc(
            &format!(
                "\x13 EQ {}1{}\x14cached\x15\r",
                open.repeat(depth),
                ")".repeat(depth)
            ),
            "",
        );
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn(move || {
                let document = Document::open(&bytes).unwrap();
                let unsupported = document
                    .report()
                    .features
                    .unsupported_field_reasons
                    .iter()
                    .any(|item| item.reason == FieldEvaluationReason::UnsupportedSwitch);
                assert!(!unsupported || document.text().contains("cached"));
                unsupported
            })
            .unwrap()
            .join()
            .unwrap()
    };
    // A literal ")" on every level must not hide the nesting from the limit.
    for open in [
        r"\x(",
        r"\l(",
        r"\f(1,",
        r"\s\up2(",
        r"\r(",
        r"\a(",
        r"\o(",
        r"\b(",
        r"\i(1,2,",
        r"\d \fo2(",
        r"\l(\),",
        r"\f(\),",
    ] {
        for (depth, expected) in [(3, false), (64, false), (65, true), (2_000, true)] {
            assert_eq!(unsupported(open, depth), expected, "{open} x {depth}");
        }
    }
    assert!(unsupported(r#"\l(")","#, 2_000));
}

#[test]
fn legacy_checkbox_recovers_current_states_and_keeps_ordinary_characters() {
    let text = concat!(
        "☑☐ ",
        "\x13 FORMCHECKBOX \x01\x14\x15",
        "\x13 FORMCHECKBOX\x01\x15",
        "\x13 formcheckbox \x01\x14stale\x13 PAGE \x143\x15\x15!"
    );
    let mut data = checkbox_record(0, 1);
    let checked = data.len() as u32;
    data.extend(checkbox_record(1, 0));
    let undefined = data.len() as u32;
    data.extend(checkbox_record(25, 1));
    let doc = legacy_checkbox_doc(text, &data, &[checked, 0, undefined]);
    let fields = doc.fields();
    assert_eq!(
        fields.iter().map(|f| f.result.as_str()).collect::<Vec<_>>(),
        ["☒", "☐", "☐"]
    );
    assert!(fields
        .iter()
        .all(|f| f.kind == FieldKind::FormField("FORMCHECKBOX".into())
            && f.computed_result.as_ref() == Some(&f.result)));
    let model = doc.model();
    let Block::Paragraph(p) = &model.blocks[0] else {
        panic!("expected paragraph")
    };
    assert_eq!(p.text(), "☑☐ ☒☐☐!");
    let report = doc.report();
    assert_eq!(report.features.fields, 3);
    assert!(report.features.unsupported_field_kinds.is_empty());
    #[cfg(feature = "render")]
    {
        let rendered = doc.try_to_pdf_with_report().unwrap();
        assert!(rendered.report.warnings.is_empty());
        let swapped = legacy_checkbox_doc(text, &data, &[0, checked, undefined]);
        assert!(
            rendered.pdf != swapped.try_to_pdf_with_report().unwrap().pdf,
            "swapping checkbox states must change the rendered page"
        );
    }
}

#[test]
fn legacy_checkbox_in_another_instruction_stays_hidden() {
    let doc = legacy_checkbox_doc(
        "\x13 QUOTE \x13 FORMCHECKBOX \x01\x14\x15\x14cached\x15!",
        &checkbox_record(1, 0),
        &[0],
    );
    let fields = doc.fields();
    assert_eq!(fields.len(), 1);
    assert_eq!(fields[0].instruction, "QUOTE");
    assert_eq!(fields[0].result, "cached");
}

#[test]
fn legacy_checkbox_reports_unrecoverable_fields_even_in_an_empty_paragraph() {
    let mut data = checkbox_record(2, 1); // reserved iRes, plausible default
    let truncated = data.len() as u32;
    data.extend(&checkbox_record(1, 0)[..74]); // declared lcb extends past Data
    let text = concat!(
        "\x13 FORMCHECKBOX \x01\x14\x15\r",
        "\x13 FORMCHECKBOX \x01\x15\r",
        "\x13 FORMCHECKBOX \x14☒\x15\r",
        "\x13 FORMCHECKBOX \x01\x15"
    );
    let doc = legacy_checkbox_doc(text, &data, &[0, truncated, u32::MAX]);
    let fields = doc.fields();
    assert_eq!(
        fields.iter().map(|f| f.result.as_str()).collect::<Vec<_>>(),
        ["", "", "☒", ""]
    );
    assert!(fields.iter().all(|field| field.computed_result.is_none()));
    let report = doc.report();
    assert_eq!(
        report.features.unsupported_field_reasons,
        [FieldEvaluationReasonCount {
            reason: FieldEvaluationReason::NoComputedResult,
            count: 4
        }]
    );
    #[cfg(feature = "render")]
    {
        let rendered = doc.try_to_pdf_with_report().unwrap();
        assert_eq!(
            rendered.report.unsupported.unsupported_field_reasons,
            report.features.unsupported_field_reasons
        );
        assert!(rendered.report.warnings.iter().any(|w| matches!(
            w,
            RenderWarning::UnsupportedFieldEvaluation { count: 4, .. }
        )));
    }
}

#[test]
fn legacy_checkbox_rejects_mistyped_or_ambiguous_operands() {
    let mut wrong_type = checkbox_record(1, 0);
    wrong_type[72] = 2; // a dropdown FFData
    let mut wrong_header = checkbox_record(1, 0);
    wrong_header[4] = 8;
    let mut wrong_version = checkbox_record(1, 0);
    wrong_version[68] = 0;
    let mut broken_name = checkbox_record(1, 0);
    broken_name[78..80].copy_from_slice(&u16::MAX.to_le_bytes());
    for data in [wrong_type, wrong_header, wrong_version, broken_name] {
        let doc = legacy_checkbox_doc("\x13 FORMCHECKBOX \x01\x14\x15", &data, &[0]);
        assert_eq!(
            doc.report().features.unsupported_field_reasons[0].reason,
            FieldEvaluationReason::NoComputedResult
        );
    }
    // Two pointers in one instruction cannot identify a unique state.
    let doc = legacy_checkbox_doc(
        "\x13 FORMCHECKBOX \x01\x01\x15",
        &checkbox_record(1, 0),
        &[0, 0],
    );
    assert_eq!(
        doc.report().features.unsupported_field_reasons[0].reason,
        FieldEvaluationReason::NoComputedResult
    );
}

fn append_synthetic_chpx(
    word: &mut Vec<u8>,
    table: &mut Vec<u8>,
    text_fc: usize,
    runs: &[SyntheticChpxRun],
) -> (u32, u32) {
    assert!(!runs.is_empty());
    assert!(runs.len() <= 0x65);

    let page_number = word.len().div_ceil(512);
    word.resize(page_number * 512, 0);
    let mut page = [0u8; 512];
    let rgb_base = 4 * (runs.len() + 1);
    let mut chpx_offset = (rgb_base + runs.len() + 1) & !1;

    page[..4].copy_from_slice(&(text_fc as u32).to_le_bytes());
    for (index, run) in runs.iter().enumerate() {
        let fc_lim = (text_fc as u32).saturating_add(run.cp_lim.saturating_mul(2));
        page[4 * (index + 1)..4 * (index + 2)].copy_from_slice(&fc_lim.to_le_bytes());

        if run.grpprl.is_empty() {
            continue;
        }
        assert!(run.grpprl.len() <= u8::MAX as usize);
        assert!(chpx_offset + 1 + run.grpprl.len() < 511);
        page[rgb_base + index] = (chpx_offset / 2) as u8;
        page[chpx_offset] = run.grpprl.len() as u8;
        page[chpx_offset + 1..chpx_offset + 1 + run.grpprl.len()].copy_from_slice(&run.grpprl);
        chpx_offset = (chpx_offset + 1 + run.grpprl.len() + 1) & !1;
    }
    page[511] = runs.len() as u8;
    word.extend_from_slice(&page);

    let offset = table.len() as u32;
    table.extend_from_slice(&(text_fc as u32).to_le_bytes());
    let last_cp = runs.last().expect("non-empty CHPX runs").cp_lim;
    let fc_lim = (text_fc as u32).saturating_add(last_cp.saturating_mul(2));
    table.extend_from_slice(&fc_lim.to_le_bytes());
    table.extend_from_slice(&(page_number as u32).to_le_bytes());
    (offset, 12)
}

fn append_synthetic_papx(
    word: &mut Vec<u8>,
    table: &mut Vec<u8>,
    text_fc: usize,
    runs: &[SyntheticPapxRun],
) -> (u32, u32) {
    assert!(!runs.is_empty());
    assert!(runs.len() <= u8::MAX as usize);

    let page_number = word.len().div_ceil(512);
    word.resize(page_number * 512, 0);
    let mut page = [0u8; 512];
    let bx_base = 4 * (runs.len() + 1);
    let mut papx_offset = (bx_base + 13 * runs.len() + 1) & !1;

    page[..4].copy_from_slice(&(text_fc as u32).to_le_bytes());
    for (index, run) in runs.iter().enumerate() {
        let fc_lim = (text_fc as u32).saturating_add(run.cp_lim.saturating_mul(2));
        page[4 * (index + 1)..4 * (index + 2)].copy_from_slice(&fc_lim.to_le_bytes());

        let data_len = 2 + run.grpprl.len();
        let encoded_len = if data_len % 2 == 1 {
            page[papx_offset] = data_len.div_ceil(2) as u8;
            page[papx_offset + 1..papx_offset + 3].copy_from_slice(&0u16.to_le_bytes());
            page[papx_offset + 3..papx_offset + 3 + run.grpprl.len()].copy_from_slice(&run.grpprl);
            1 + data_len
        } else {
            page[papx_offset] = 0;
            page[papx_offset + 1] = (data_len / 2) as u8;
            page[papx_offset + 2..papx_offset + 4].copy_from_slice(&0u16.to_le_bytes());
            page[papx_offset + 4..papx_offset + 4 + run.grpprl.len()].copy_from_slice(&run.grpprl);
            2 + data_len
        };
        assert!(papx_offset + encoded_len < 511);
        page[bx_base + index * 13] = (papx_offset / 2) as u8;
        papx_offset = (papx_offset + encoded_len + 1) & !1;
    }
    page[511] = runs.len() as u8;
    word.extend_from_slice(&page);

    let offset = table.len() as u32;
    table.extend_from_slice(&(text_fc as u32).to_le_bytes());
    let last_cp = runs.last().expect("non-empty PAPX runs").cp_lim;
    let fc_lim = (text_fc as u32).saturating_add(last_cp.saturating_mul(2));
    table.extend_from_slice(&fc_lim.to_le_bytes());
    table.extend_from_slice(&(page_number as u32).to_le_bytes());
    (offset, 12)
}

fn append_plc_with_u16_records(
    clx: &mut Vec<u8>,
    refs: &[u32],
    last_cp: u32,
    lcb_override: Option<u32>,
) -> (u32, u32) {
    let offset = clx.len() as u32;
    for cp in refs {
        clx.extend_from_slice(&cp.to_le_bytes());
    }
    clx.extend_from_slice(&last_cp.to_le_bytes());
    for _ in refs {
        clx.extend_from_slice(&0u16.to_le_bytes());
    }
    let actual_lcb = (refs.len() as u32) * 6 + 4;
    (offset, lcb_override.unwrap_or(actual_lcb))
}

fn append_plc_with_spa_records(
    clx: &mut Vec<u8>,
    refs: &[u32],
    last_cp: u32,
    lcb_override: Option<u32>,
) -> (u32, u32) {
    let offset = clx.len() as u32;
    for cp in refs {
        clx.extend_from_slice(&cp.to_le_bytes());
    }
    clx.extend_from_slice(&last_cp.to_le_bytes());
    for index in 0..refs.len() {
        clx.extend_from_slice(&(index as u32 + 1).to_le_bytes());
        clx.extend_from_slice(&0i32.to_le_bytes());
        clx.extend_from_slice(&0i32.to_le_bytes());
        clx.extend_from_slice(&0i32.to_le_bytes());
        clx.extend_from_slice(&0i32.to_le_bytes());
        clx.extend_from_slice(&0u16.to_le_bytes());
        clx.extend_from_slice(&0u32.to_le_bytes());
    }
    let actual_lcb = (refs.len() as u32) * 30 + 4;
    (offset, lcb_override.unwrap_or(actual_lcb))
}

fn append_plcf_sed(
    clx: &mut Vec<u8>,
    cps: &[u32],
    sepx_offsets: Option<&[i32]>,
    lcb_override: Option<u32>,
) -> (u32, u32) {
    let offset = clx.len() as u32;
    for cp in cps {
        clx.extend_from_slice(&cp.to_le_bytes());
    }
    let section_count = cps.len().saturating_sub(1);
    if let Some(offsets) = sepx_offsets {
        assert_eq!(offsets.len(), section_count);
    }
    for index in 0..section_count {
        clx.extend_from_slice(&0u16.to_le_bytes());
        clx.extend_from_slice(
            &sepx_offsets
                .and_then(|offsets| offsets.get(index))
                .copied()
                .unwrap_or_default()
                .to_le_bytes(),
        );
        clx.extend_from_slice(&0u16.to_le_bytes());
        clx.extend_from_slice(&0i32.to_le_bytes());
    }
    let actual_lcb = (cps.len() as u32)
        .saturating_mul(4)
        .saturating_add((cps.len().saturating_sub(1) as u32).saturating_mul(12));
    (offset, lcb_override.unwrap_or(actual_lcb))
}

fn two_section_legacy_header_footer_doc(plcf_sed_lcb_override: Option<u32>) -> Vec<u8> {
    let plcf_hdd = [
        0, 0, 0, 0, 0, 0, 0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 24,
    ];
    let plcf_sed = [0, 5, 10];
    synth_doc_with_ccp_plcfhdd_and_plcfsed(
        "ABCDEabcdeE0O0e0o0F0f0E1O1e1o1F1f1",
        [10, 0, 24, 0, 0, 0],
        &plcf_hdd,
        &plcf_sed,
        plcf_sed_lcb_override,
    )
}

#[cfg(feature = "docx")]
fn two_section_legacy_running_column_break_doc() -> Vec<u8> {
    let mut text = "ABCDEabcde".to_string();
    let main_len = text.encode_utf16().count() as u32;
    let mut story_ends = Vec::with_capacity(12);
    for marker in [
        "E0", "O0", "e0", "o0", "F0", "f0", "E1", "O1", "e1", "o1", "F1", "f1",
    ] {
        text.push_str(marker);
        text.push('A');
        text.push('\u{000e}');
        text.push_str(marker);
        text.push('B');
        text.push('\r');
        story_ends.push(text.encode_utf16().count() as u32 - main_len);
    }

    let mut plcf_hdd = vec![0u32; 7];
    plcf_hdd.extend_from_slice(&story_ends);
    plcf_hdd.push(*story_ends.last().unwrap());
    synth_doc_with_ccp_plcfhdd_and_plcfsed(
        &text,
        [main_len, 0, *story_ends.last().unwrap(), 0, 0, 0],
        &plcf_hdd,
        &[0, 5, 10],
        None,
    )
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_surface_absolute_spacing_doc(
    story_position: usize,
    line_spacing: (u16, u16),
) -> Vec<u8> {
    assert!(story_position < 6);
    let mut text = "PAGE1\u{c}PAGE2\u{c}PAGE3\r".to_string();
    let main_len = text.encode_utf16().count() as u32;
    let mut runs = vec![SyntheticPapxRun {
        cp_lim: main_len,
        grpprl: Vec::new(),
    }];
    for (index, label) in ["EH", "OH", "EF", "OF", "FH", "FF"].into_iter().enumerate() {
        text.push_str(label);
        text.push('\r');
        let mut grpprl = Vec::new();
        if index == story_position {
            push_paragraph_line_spacing(&mut grpprl, line_spacing.0, line_spacing.1);
        }
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    let plcf_hdd = [0, 0, 0, 0, 0, 0, 0, 3, 6, 9, 12, 15, 18, 18];

    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [main_len, 0, 18, 0, 0, 0],
        SyntheticDocTables {
            plcf_hdd_cps: Some(&plcf_hdd),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
fn legacy_running_surface_distance_doc(
    header_twips: Option<u16>,
    footer_twips: Option<u16>,
) -> Vec<u8> {
    let mut text = "PAGE1\u{c}PAGE2\u{c}PAGE3\r".to_string();
    let main_len = text.encode_utf16().count() as u32;
    for label in ["EH", "OH", "EF", "OF", "FH", "FF"] {
        text.push_str(label);
        text.push('\r');
    }
    let plcf_hdd = [0, 0, 0, 0, 0, 0, 0, 3, 6, 9, 12, 15, 18, 18];
    let plcf_sed = [0, main_len];
    let mut grpprl = Vec::new();
    if let Some(value) = header_twips {
        grpprl.extend_from_slice(&0xB017u16.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    }
    if let Some(value) = footer_twips {
        grpprl.extend_from_slice(&0xB018u16.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    }
    let sepx_grpprls = [&grpprl[..]];

    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [main_len, 0, 18, 0, 0, 0],
        SyntheticDocTables {
            plcf_hdd_cps: Some(&plcf_hdd),
            plcf_sed_cps: Some(&plcf_sed),
            plcf_sed_sepx_grpprls: Some(&sepx_grpprls),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_table_absolute_spacing_doc(
    story_position: usize,
    line_spacing: (u16, u16),
) -> Vec<u8> {
    assert!(story_position < 6);
    let mut text = "PAGE1\u{c}PAGE2\u{c}PAGE3\r".to_string();
    let main_len = text.encode_utf16().count() as u32;
    let mut runs = vec![SyntheticPapxRun {
        cp_lim: main_len,
        grpprl: Vec::new(),
    }];
    for (index, label) in ["EH", "OH", "EF", "OF", "FH", "FF"].into_iter().enumerate() {
        if index == story_position {
            text.push('T');
            text.push('\u{7}');
            let mut cell_grpprl = vec![
                0x16, 0x24, 0x01, // sprmPFInTable
            ];
            push_paragraph_line_spacing(&mut cell_grpprl, line_spacing.0, line_spacing.1);
            runs.push(SyntheticPapxRun {
                cp_lim: text.encode_utf16().count() as u32,
                grpprl: cell_grpprl,
            });

            text.push('\u{7}');
            let mut row_grpprl = vec![
                0x16, 0x24, 0x01, // sprmPFInTable
                0x17, 0x24, 0x01, // sprmPFTtp
                0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
                0x01, // one cell
                0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
            ];
            row_grpprl.extend_from_slice(&[0u8; 20]);
            runs.push(SyntheticPapxRun {
                cp_lim: text.encode_utf16().count() as u32,
                grpprl: row_grpprl,
            });
        } else {
            text.push_str(label);
            text.push('\r');
            runs.push(SyntheticPapxRun {
                cp_lim: text.encode_utf16().count() as u32,
                grpprl: Vec::new(),
            });
        }
    }
    let plcf_hdd = [0, 0, 0, 0, 0, 0, 0, 3, 6, 9, 12, 15, 18, 18];

    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [main_len, 0, 18, 0, 0, 0],
        SyntheticDocTables {
            plcf_hdd_cps: Some(&plcf_hdd),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_tabs_doc(story_position: usize, in_table: bool, include_tabs: bool) -> Vec<u8> {
    assert!(story_position < 6);
    let mut text = "PAGE1\u{c}PAGE2\u{c}PAGE3\r".to_string();
    let main_len = text.encode_utf16().count() as u32;
    let mut runs = vec![SyntheticPapxRun {
        cp_lim: main_len,
        grpprl: Vec::new(),
    }];
    let mut story_ends = Vec::with_capacity(6);

    for (index, label) in ["EH", "OH", "EF", "OF", "FH", "FF"].into_iter().enumerate() {
        if index == story_position && in_table {
            text.push_str("T\tX");
            text.push('\u{7}');
            let mut cell_grpprl = vec![
                0x16, 0x24, 0x01, // sprmPFInTable
            ];
            if include_tabs {
                push_legacy_tab_change(&mut cell_grpprl, 0xC60D, &[], &[(1200, 0x0A)]);
            }
            runs.push(SyntheticPapxRun {
                cp_lim: text.encode_utf16().count() as u32,
                grpprl: cell_grpprl,
            });

            text.push('\u{7}');
            let mut row_grpprl = vec![
                0x16, 0x24, 0x01, // sprmPFInTable
                0x17, 0x24, 0x01, // sprmPFTtp
                0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
                0x01, // one cell
                0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
            ];
            row_grpprl.extend_from_slice(&[0u8; 20]);
            runs.push(SyntheticPapxRun {
                cp_lim: text.encode_utf16().count() as u32,
                grpprl: row_grpprl,
            });
        } else {
            text.push_str(label);
            if index == story_position {
                text.push('\t');
                text.push('X');
            }
            text.push('\r');
            let mut grpprl = Vec::new();
            if index == story_position && include_tabs {
                push_legacy_tab_change(&mut grpprl, 0xC615, &[], &[(1080, 0x1B)]);
            }
            runs.push(SyntheticPapxRun {
                cp_lim: text.encode_utf16().count() as u32,
                grpprl,
            });
        }
        story_ends.push(text.encode_utf16().count() as u32 - main_len);
    }

    let mut plcf_hdd = vec![0u32; 7];
    plcf_hdd.extend_from_slice(&story_ends);
    plcf_hdd.push(*story_ends.last().unwrap());
    let ccp_hdd = *story_ends.last().unwrap();
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [main_len, 0, ccp_hdd, 0, 0, 0],
        SyntheticDocTables {
            plcf_hdd_cps: Some(&plcf_hdd),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "docx")]
fn legacy_running_pagination_doc(
    story_position: usize,
    in_table: bool,
    include_pagination: bool,
) -> Vec<u8> {
    assert!(story_position < 6);
    let mut text = "PAGE1\u{c}PAGE2\u{c}PAGE3\r".to_string();
    let main_len = text.encode_utf16().count() as u32;
    let mut runs = vec![SyntheticPapxRun {
        cp_lim: main_len,
        grpprl: Vec::new(),
    }];

    for (index, label) in ["EH", "OH", "EF", "OF", "FH", "FF"].into_iter().enumerate() {
        if index == story_position && in_table {
            text.push('T');
            text.push('\u{7}');
            let mut cell_grpprl = vec![
                0x16, 0x24, 0x01, // sprmPFInTable
            ];
            if include_pagination {
                cell_grpprl.extend_from_slice(&[
                    0x05, 0x24, 0x01, // sprmPFKeep
                    0x06, 0x24, 0x01, // sprmPFKeepFollow
                    0x31, 0x24, 0x00, // sprmPFWidowControl
                ]);
            }
            runs.push(SyntheticPapxRun {
                cp_lim: text.encode_utf16().count() as u32,
                grpprl: cell_grpprl,
            });

            text.push('\u{7}');
            let mut row_grpprl = vec![
                0x16, 0x24, 0x01, // sprmPFInTable
                0x17, 0x24, 0x01, // sprmPFTtp
            ];
            if include_pagination {
                row_grpprl.extend_from_slice(&[
                    0x66, 0x34, 0x01, // sprmTFCantSplit
                ]);
            }
            row_grpprl.extend_from_slice(&[
                0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
                0x01, // one cell
                0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
            ]);
            row_grpprl.extend_from_slice(&[0u8; 20]);
            runs.push(SyntheticPapxRun {
                cp_lim: text.encode_utf16().count() as u32,
                grpprl: row_grpprl,
            });
        } else {
            text.push_str(label);
            text.push('\r');
            let mut grpprl = Vec::new();
            if index == story_position && include_pagination {
                grpprl.extend_from_slice(&[
                    0x05, 0x24, 0x01, // sprmPFKeep
                    0x06, 0x24, 0x01, // sprmPFKeepFollow
                    0x31, 0x24, 0x00, // sprmPFWidowControl
                ]);
            }
            runs.push(SyntheticPapxRun {
                cp_lim: text.encode_utf16().count() as u32,
                grpprl,
            });
        }
    }
    let plcf_hdd = [0, 0, 0, 0, 0, 0, 0, 3, 6, 9, 12, 15, 18, 18];

    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [main_len, 0, 18, 0, 0, 0],
        SyntheticDocTables {
            plcf_hdd_cps: Some(&plcf_hdd),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
fn legacy_note_tabs_doc(kind: SourceRegionKind, in_table: bool, include_tabs: bool) -> Vec<u8> {
    assert!(matches!(
        kind,
        SourceRegionKind::Footnote | SourceRegionKind::Endnote
    ));
    let mut text = "BODY\r".to_string();
    let main_len = text.encode_utf16().count() as u32;
    let mut runs = vec![SyntheticPapxRun {
        cp_lim: main_len,
        grpprl: Vec::new(),
    }];

    if in_table {
        text.push_str("T\tX");
        text.push('\u{7}');
        let mut cell_grpprl = vec![
            0x16, 0x24, 0x01, // sprmPFInTable
        ];
        if include_tabs {
            push_legacy_tab_change(&mut cell_grpprl, 0xC60D, &[], &[(1200, 0x0A)]);
        }
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl: cell_grpprl,
        });

        text.push('\u{7}');
        let mut row_grpprl = vec![
            0x16, 0x24, 0x01, // sprmPFInTable
            0x17, 0x24, 0x01, // sprmPFTtp
            0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
            0x01, // one cell
            0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
        ];
        row_grpprl.extend_from_slice(&[0u8; 20]);
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl: row_grpprl,
        });
    } else {
        text.push_str("N\tX\r");
        let mut grpprl = Vec::new();
        if include_tabs {
            push_legacy_tab_change(&mut grpprl, 0xC615, &[], &[(1080, 0x1B)]);
        }
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }

    let note_len = text.encode_utf16().count() as u32 - main_len;
    let ccp = match kind {
        SourceRegionKind::Footnote => [main_len, note_len, 0, 0, 0, 0],
        SourceRegionKind::Endnote => [main_len, 0, 0, 0, note_len, 0],
        _ => unreachable!(),
    };
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        ccp,
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
fn render_opened_document_without_body_line_spacing(
    document: &Document,
    fonts: &[Vec<u8>],
) -> Vec<u8> {
    let features = document.report().features;
    let shapes = document.floating_shapes();
    document.with_render_model_and_hints(|model, mut source_hints| {
        source_hints.line_spacing = &[];
        render::to_pdf_with_fonts_and_features_and_shapes(
            model,
            fonts,
            features,
            &shapes,
            source_hints,
        )
    })
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_spacing_at(
    hints: &model::RunningSurfaceLineSpacingHints,
    story_position: usize,
) -> &[Option<crate::model::LineSpacingHint>] {
    match story_position {
        0 => &hints.even_header,
        1 => &hints.header,
        2 => &hints.even_footer,
        3 => &hints.footer,
        4 => &hints.first_header,
        _ => &hints.first_footer,
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_table_spacing_at(
    hints: &model::RunningSurfaceLineSpacingHints,
    story_position: usize,
) -> &[crate::model::TableCellLineSpacingHints] {
    match story_position {
        0 => &hints.even_header_table_cells,
        1 => &hints.header_table_cells,
        2 => &hints.even_footer_table_cells,
        3 => &hints.footer_table_cells,
        4 => &hints.first_header_table_cells,
        _ => &hints.first_footer_table_cells,
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_tabs_at(
    hints: &model::RunningSurfaceTabStopHints,
    story_position: usize,
) -> &[Vec<crate::model::TabStop>] {
    match story_position {
        0 => &hints.even_header,
        1 => &hints.header,
        2 => &hints.even_footer,
        3 => &hints.footer,
        4 => &hints.first_header,
        _ => &hints.first_footer,
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_running_table_tabs_at(
    hints: &model::RunningSurfaceTableCellTabStopHints,
    story_position: usize,
) -> &[crate::model::TableCellTabStopHints] {
    match story_position {
        0 => &hints.even_header,
        1 => &hints.header,
        2 => &hints.even_footer,
        3 => &hints.footer,
        4 => &hints.first_header,
        _ => &hints.first_footer,
    }
}

#[cfg(feature = "render")]
fn assert_legacy_note_tab_overlay(document: &Document, kind: SourceRegionKind, in_table: bool) {
    let state = match &document.backend {
        Backend::Doc(state) => state,
        #[cfg(feature = "docx")]
        Backend::Docx(_) => panic!("synthetic legacy document must use the DOC backend"),
        Backend::Word6(_) | Backend::Rtf(_) => {
            panic!("synthetic legacy document must use the DOC backend")
        }
    };
    let assembled = legacy_build_output_from_doc_state(state);
    assert_eq!(assembled.tab_stops.len(), assembled.model.blocks.len());
    assert_eq!(
        assembled.table_cell_tab_stops.len(),
        assembled.model.blocks.len()
    );
    assert!(assembled.tab_stops.iter().all(Vec::is_empty));
    assert!(assembled.table_cell_tab_stops.iter().all(Vec::is_empty));
    assert_eq!(
        assembled.render_tab_stops.len(),
        assembled.model.blocks.len()
    );
    assert_eq!(
        assembled.render_table_cell_tab_stops.len(),
        assembled.model.blocks.len()
    );

    let region = assembled.model.source_regions(kind).next().unwrap();
    assert_eq!(region.block_end, region.block_start + 1);
    if in_table {
        assert!(assembled.render_tab_stops.iter().all(Vec::is_empty));
        assert_eq!(
            assembled
                .render_table_cell_tab_stops
                .iter()
                .filter(|tabs| !tabs.is_empty())
                .count(),
            1
        );
        assert_eq!(
            assembled.render_table_cell_tab_stops[region.block_start],
            vec![vec![vec![vec![crate::model::TabStop {
                position_pt: 60.0,
                alignment: crate::model::TabAlignment::Right,
                leader: crate::model::TabLeader::Dot,
            }]]]]
        );
    } else {
        assert!(assembled
            .render_table_cell_tab_stops
            .iter()
            .all(Vec::is_empty));
        assert_eq!(
            assembled
                .render_tab_stops
                .iter()
                .filter(|tabs| !tabs.is_empty())
                .count(),
            1
        );
        assert_eq!(
            assembled.render_tab_stops[region.block_start],
            vec![crate::model::TabStop {
                position_pt: 54.0,
                alignment: crate::model::TabAlignment::Decimal,
                leader: crate::model::TabLeader::Underscore,
            }]
        );
    }
}

fn section_page_grpprl(
    width_twips: u16,
    height_twips: u16,
    left_twips: u16,
    right_twips: u16,
    top_twips: i16,
    bottom_twips: i16,
    landscape: bool,
) -> Vec<u8> {
    let mut grpprl = Vec::new();
    grpprl.extend_from_slice(&0x301Du16.to_le_bytes());
    grpprl.push(if landscape { 2 } else { 1 });
    for (sprm, value) in [
        (0xB01Fu16, width_twips),
        (0xB020, height_twips),
        (0xB021, left_twips),
        (0xB022, right_twips),
    ] {
        grpprl.extend_from_slice(&sprm.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    }
    for (sprm, value) in [(0x9023u16, top_twips), (0x9024, bottom_twips)] {
        grpprl.extend_from_slice(&sprm.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    }
    grpprl
}

fn push_section_break_kind(grpprl: &mut Vec<u8>, kind: u8) {
    grpprl.extend_from_slice(&0x3009u16.to_le_bytes());
    grpprl.push(kind);
}

fn push_section_column_count(grpprl: &mut Vec<u8>, columns_minus_one: u16) {
    grpprl.extend_from_slice(&0x500Bu16.to_le_bytes());
    grpprl.extend_from_slice(&columns_minus_one.to_le_bytes());
}

#[cfg(any(feature = "docx", feature = "render"))]
fn push_section_column_spacing(grpprl: &mut Vec<u8>, spacing_twips: u16) {
    grpprl.extend_from_slice(&0x900Cu16.to_le_bytes());
    grpprl.extend_from_slice(&spacing_twips.to_le_bytes());
}

fn push_section_evenly_spaced(grpprl: &mut Vec<u8>, evenly_spaced: u8) {
    grpprl.extend_from_slice(&0x3005u16.to_le_bytes());
    grpprl.push(evenly_spaced);
}

fn push_section_column_width(grpprl: &mut Vec<u8>, index: u8, width_twips: u16) {
    grpprl.extend_from_slice(&0xF203u16.to_le_bytes());
    grpprl.push(index);
    grpprl.extend_from_slice(&width_twips.to_le_bytes());
}

fn push_section_column_custom_spacing(grpprl: &mut Vec<u8>, index: u8, spacing_twips: u16) {
    grpprl.extend_from_slice(&0xF204u16.to_le_bytes());
    grpprl.push(index);
    grpprl.extend_from_slice(&spacing_twips.to_le_bytes());
}

#[cfg(any(feature = "docx", feature = "render"))]
fn push_section_column_separator(grpprl: &mut Vec<u8>, separator: u8) {
    grpprl.extend_from_slice(&0x3019u16.to_le_bytes());
    grpprl.push(separator);
}

#[cfg(any(feature = "docx", feature = "render"))]
fn push_section_column_rtl(grpprl: &mut Vec<u8>, rtl: u8) {
    grpprl.extend_from_slice(&0x3228u16.to_le_bytes());
    grpprl.push(rtl);
}

fn push_section_title_page(grpprl: &mut Vec<u8>, title_page: u8) {
    grpprl.extend_from_slice(&0x300Au16.to_le_bytes());
    grpprl.push(title_page);
}

fn push_section_page_number_format(grpprl: &mut Vec<u8>, format: u8) {
    grpprl.extend_from_slice(&0x300Eu16.to_le_bytes());
    grpprl.push(format);
}

fn push_section_page_number_restart(grpprl: &mut Vec<u8>, restart: u8) {
    grpprl.extend_from_slice(&0x3011u16.to_le_bytes());
    grpprl.push(restart);
}

fn push_section_page_number_start97(grpprl: &mut Vec<u8>, start: u16) {
    grpprl.extend_from_slice(&0x501Cu16.to_le_bytes());
    grpprl.extend_from_slice(&start.to_le_bytes());
}

fn push_section_page_number_start(grpprl: &mut Vec<u8>, start: u32) {
    grpprl.extend_from_slice(&0x7044u16.to_le_bytes());
    grpprl.extend_from_slice(&start.to_le_bytes());
}

fn push_section_document_grid_mode(grpprl: &mut Vec<u8>, mode: u16) {
    grpprl.extend_from_slice(&0x5032u16.to_le_bytes());
    grpprl.extend_from_slice(&mode.to_le_bytes());
}

fn push_section_document_grid_line_pitch(grpprl: &mut Vec<u8>, line_pitch: u16) {
    grpprl.extend_from_slice(&0x9031u16.to_le_bytes());
    grpprl.extend_from_slice(&line_pitch.to_le_bytes());
}

fn push_section_document_grid_character_space(grpprl: &mut Vec<u8>, character_space: i32) {
    grpprl.extend_from_slice(&0x7030u16.to_le_bytes());
    grpprl.extend_from_slice(&character_space.to_le_bytes());
}

fn push_section_text_direction(grpprl: &mut Vec<u8>, text_flow: u16) {
    grpprl.extend_from_slice(&0x5033u16.to_le_bytes());
    grpprl.extend_from_slice(&text_flow.to_le_bytes());
}

fn legacy_doc_with_section_page_grpprls(
    text: &str,
    section_cps: &[u32],
    sepx_grpprls: &[&[u8]],
) -> Vec<u8> {
    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [text.encode_utf16().count() as u32, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            plcf_sed_cps: Some(section_cps),
            plcf_sed_sepx_grpprls: Some(sepx_grpprls),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
fn legacy_five_line_column_page_height_twips() -> u16 {
    use skrifa::{instance::Size, MetadataProvider};

    let font = skrifa::FontRef::new(rwml_fonts::noto_sans_kr_subset()).unwrap();
    let metrics = font.metrics(Size::new(11.0), skrifa::instance::LocationRef::default());
    let line_height = metrics.ascent - metrics.descent + metrics.leading;
    // Five single-spaced lines per column, with the fixture's 20pt margins.
    // Column policy should not depend on an em-size approximation of a line.
    ((40.0 + 5.0 * line_height) * 20.0).ceil() as u16
}

fn single_paragraph_text(blocks: &[Block]) -> String {
    let [Block::Paragraph(paragraph)] = blocks else {
        panic!("expected exactly one paragraph block, got {blocks:?}");
    };
    paragraph.text()
}

#[cfg(feature = "docx")]
fn docx_part(bytes: &[u8], name: &str) -> String {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut file = zip.by_name(name).unwrap();
    let mut out = String::new();
    file.read_to_string(&mut out).unwrap();
    out
}

#[cfg(feature = "docx")]
fn docx_running_parts(bytes: &[u8]) -> Vec<(String, String)> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts = Vec::new();
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        if (name.starts_with("word/header") || name.starts_with("word/footer"))
            && name.ends_with(".xml")
        {
            let mut xml = String::new();
            file.read_to_string(&mut xml).unwrap();
            parts.push((name, xml));
        }
    }
    parts
}

#[cfg(feature = "docx")]
fn assert_single_running_line_rule(bytes: &[u8], marker: &str, expected: &str) {
    let parts = docx_running_parts(bytes);
    let selected = parts
        .iter()
        .filter(|(_, xml)| xml.contains(marker))
        .collect::<Vec<_>>();
    assert_eq!(
        selected.len(),
        1,
        "expected one generated running part containing {marker:?}: {parts:?}"
    );
    assert!(
        selected[0].1.contains(expected),
        "missing {expected:?} in {}: {}",
        selected[0].0,
        selected[0].1
    );
    assert_eq!(
        parts
            .iter()
            .map(|(_, xml)| {
                xml.matches(r#"w:lineRule="exact""#).count()
                    + xml.matches(r#"w:lineRule="atLeast""#).count()
            })
            .sum::<usize>(),
        1,
        "unexpected generated running absolute line rule: {parts:?}"
    );
}

#[cfg(feature = "docx")]
fn assert_single_running_tabs(bytes: &[u8], marker: &str, expected: &str) {
    let parts = docx_running_parts(bytes);
    let selected = parts
        .iter()
        .filter(|(_, xml)| xml.contains(marker))
        .collect::<Vec<_>>();
    assert_eq!(
        selected.len(),
        1,
        "expected one generated running part containing {marker:?}: {parts:?}"
    );
    assert!(
        selected[0].1.contains(expected),
        "missing {expected:?} in {}: {}",
        selected[0].0,
        selected[0].1
    );
    assert_eq!(
        parts
            .iter()
            .map(|(_, xml)| xml.matches("<w:tabs>").count())
            .sum::<usize>(),
        1,
        "expected exactly one running tab definition: {parts:?}"
    );
}

#[cfg(feature = "docx")]
fn docx_page_margin_tags(document_xml: &str) -> Vec<&str> {
    document_xml
        .match_indices("<w:pgMar ")
        .map(|(start, _)| {
            let end = document_xml[start..]
                .find("/>")
                .map(|offset| start + offset + 2)
                .expect("closed page-margin element");
            &document_xml[start..end]
        })
        .collect()
}

#[cfg(feature = "docx")]
fn docx_paragraph_with_text<'a>(document_xml: &'a str, text: &str) -> &'a str {
    let marker = format!(">{text}</w:t>");
    let text_start = document_xml
        .find(&marker)
        .unwrap_or_else(|| panic!("missing paragraph text {text:?}: {document_xml}"));
    let start = document_xml[..text_start]
        .rfind("<w:p>")
        .expect("paragraph start");
    let end = document_xml[text_start..]
        .find("</w:p>")
        .map(|offset| text_start + offset + "</w:p>".len())
        .expect("paragraph end");
    &document_xml[start..end]
}

fn push_lpx_char_buffer9(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    assert!(units.len() <= 9);
    out.extend_from_slice(&(units.len() as u16).to_le_bytes());
    for unit in units.iter().copied() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    for _ in units.len()..9 {
        out.extend_from_slice(&0u16.to_le_bytes());
    }
}

fn push_xst(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    assert!(units.len() < 56);
    out.extend_from_slice(&(units.len() as u16).to_le_bytes());
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

#[test]
fn extracts_utf16_and_cp1252_pieces() {
    let bytes = synth_doc("안녕 rwml\r세계", " ABC");
    let text = extract_text(&bytes).unwrap();
    assert!(text.contains("안녕 rwml"), "{text:?}");
    assert!(text.contains("세계"), "{text:?}");
    assert!(text.contains("ABC"), "{text:?}");
    // 0x0D became a line break.
    assert_eq!(text, "안녕 rwml\n세계 ABC");
}

#[test]
fn main_text_excludes_nothing_when_all_main() {
    let bytes = synth_doc("본문", "X");
    let doc = Document::open(&bytes).unwrap();
    assert_eq!(doc.main_text(), "본문X");
    assert_eq!(doc.char_count(), 3);
    assert!(!doc.is_complex());
}

#[test]
fn report_warns_when_doc_subdocuments_are_flattened_into_model() {
    let bytes = synth_doc_with_ccp("MAINHEAD", "", 0x00C1, 0, 0, [4, 0, 4, 0, 0, 0]);
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "MAIN");
    assert_eq!(doc.header_text(), "HEAD");
    let model = doc.model();
    assert_eq!(model.regions.len(), 2);
    assert_eq!(model.regions[0].kind, SourceRegionKind::Main);
    assert_eq!(model.regions[1].kind, SourceRegionKind::HeaderFooter);
    let Block::Paragraph(main) = &model.blocks[model.regions[0].block_start] else {
        panic!("expected main paragraph");
    };
    let Block::Paragraph(header) = &model.blocks[model.regions[1].block_start] else {
        panic!("expected header/footer paragraph");
    };
    assert_eq!(main.text(), "MAIN");
    assert_eq!(header.text(), "HEAD");

    let report = doc.report();
    assert!(report.warnings.iter().any(|warning| matches!(
        warning,
        DocumentWarning::LegacyDocFlattenedSubdocuments {
            footnotes: 0,
            headers_footers: 4,
            annotations: 0,
            endnotes: 0,
            text_boxes: 0,
        }
    )));
    assert!(report.to_json().contains(
        r#"{"kind":"LegacyDocFlattenedSubdocuments","footnotes":0,"headers_footers":4,"annotations":0,"endnotes":0,"text_boxes":0}"#
    ));
}

#[test]
fn doc_region_text_uses_exact_fib_subdocument_boundaries() {
    let bytes = synth_doc_with_ccp("BODYFTNHEADANNENDBOX", "", 0x00C1, 0, 0, [4, 3, 4, 3, 3, 3]);
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "BODY");
    assert_eq!(doc.footnote_text(), "FTN\nEND");
    assert_eq!(doc.header_text(), "HEAD");
    assert_eq!(doc.annotation_text(), "ANN");
    assert_eq!(doc.endnote_text(), "END");
    assert_eq!(doc.text_box_text(), "BOX");
}

#[test]
fn doc_model_exposes_legacy_subdocument_regions() {
    let bytes = synth_doc_with_ccp("BODYFTNHEADANNENDBOX", "", 0x00C1, 0, 0, [4, 3, 4, 3, 3, 3]);
    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    assert_eq!(model.regions.len(), 6);
    let expected = [
        (SourceRegionKind::Main, "BODY", 0, 4),
        (SourceRegionKind::Footnote, "FTN", 4, 3),
        (SourceRegionKind::HeaderFooter, "HEAD", 7, 4),
        (SourceRegionKind::Annotation, "ANN", 11, 3),
        (SourceRegionKind::Endnote, "END", 14, 3),
        (SourceRegionKind::TextBox, "BOX", 17, 3),
    ];
    for (region, (kind, text, source_start_cp, source_len_cp)) in model.regions.iter().zip(expected)
    {
        assert_eq!(region.kind, kind);
        assert_eq!(region.source_start_cp, source_start_cp);
        assert_eq!(region.source_len_cp, source_len_cp);
        assert_eq!(region.block_end, region.block_start + 1);
        let Block::Paragraph(paragraph) = &model.blocks[region.block_start] else {
            panic!("expected region paragraph for {kind:?}");
        };
        assert_eq!(paragraph.text(), text);
        assert_eq!(region.text_len, text.chars().count());
    }
}

#[test]
fn doc_model_promotes_legacy_header_footer_region_into_setup_header() {
    let bytes = synth_doc_with_ccp("BODYHEAD", "", 0x00C1, 0, 0, [4, 0, 4, 0, 0, 0]);
    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    assert_eq!(doc.main_text(), "BODY");
    assert_eq!(doc.header_text(), "HEAD");
    assert_eq!(model.setup.footer.len(), 0);
    assert_eq!(model.setup.header.len(), 1);
    let Block::Paragraph(header) = &model.setup.header[0] else {
        panic!("expected promoted header paragraph");
    };
    assert_eq!(header.text(), "HEAD");
    assert_eq!(
        model
            .source_regions(SourceRegionKind::HeaderFooter)
            .next()
            .map(|region| model.source_region_text(region)),
        Some("HEAD".to_string())
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_fresh_conversion_projects_only_promoted_running_regions_from_body() {
    let bytes = synth_doc_with_ccp("BODYFTNHEADANNENDBOX", "", 0x00C1, 0, 0, [4, 3, 4, 3, 3, 3]);
    let doc = Document::open(&bytes).unwrap();
    let public_model = doc.model();

    let converted = doc.to_docx();
    assert_eq!(converted, doc.to_docx());
    assert_eq!(public_model, doc.model());
    let document_xml = docx_part(&converted, "word/document.xml");
    let mut previous = 0;
    for marker in ["BODY", "FTN", "ANN", "END", "BOX"] {
        let position = document_xml
            .find(&format!(">{marker}</w:t>"))
            .unwrap_or_else(|| panic!("missing retained fallback {marker:?}: {document_xml}"));
        assert!(
            position >= previous,
            "fallback order changed: {document_xml}"
        );
        previous = position;
    }
    assert!(
        !document_xml.contains(">HEAD</w:t>"),
        "promoted header leaked into the generated body: {document_xml}"
    );

    let running_parts = docx_running_parts(&converted);
    assert_eq!(
        running_parts
            .iter()
            .filter(|(_, xml)| xml.contains(">HEAD</w:t>"))
            .count(),
        1,
        "promoted header missing or duplicated: {running_parts:?}"
    );

    let standalone_body = docx_part(&write_docx(&public_model), "word/document.xml");
    assert!(
        standalone_body.contains(">HEAD</w:t>"),
        "standalone model writing must remain model-only: {standalone_body}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_running_projection_remaps_all_block_sidecars_and_regions() {
    let bytes = synth_doc_with_ccp("BODYFTNHEADANNENDBOX", "", 0x00C1, 0, 0, [4, 3, 4, 3, 3, 3]);
    let doc = Document::open(&bytes).unwrap();
    let Backend::Doc(state) = &doc.backend else {
        panic!("synthetic fixture must use the legacy backend");
    };
    let mut assembled = legacy_build_output_from_doc_state(state);

    assert_eq!(assembled.promoted_running_block_ranges, vec![(2, 3)]);
    assert!(legacy_project_promoted_running_surfaces(&mut assembled));
    assert!(assembled.promoted_running_block_ranges.is_empty());
    assert_eq!(assembled.model.setup.header.len(), 1);
    assert_eq!(
        assembled
            .model
            .blocks
            .iter()
            .map(legacy_doc_block_text)
            .collect::<Vec<_>>(),
        ["BODY", "FTN", "ANN", "END", "BOX"]
    );
    let block_count = assembled.model.blocks.len();
    assert_eq!(assembled.pagination_hints.len(), block_count);
    assert_eq!(assembled.line_spacing_hints.len(), block_count);
    assert_eq!(assembled.tab_stops.len(), block_count);
    assert_eq!(assembled.note_reference_anchors.len(), block_count);
    assert_eq!(assembled.column_break_offsets.len(), block_count);
    assert_eq!(assembled.table_cell_column_break_offsets.len(), block_count);
    assert_eq!(assembled.section_column_gap_pt.len(), block_count);
    assert_eq!(assembled.section_column_layouts.len(), block_count);
    assert_eq!(assembled.section_column_separators.len(), block_count);
    assert_eq!(assembled.section_column_rtl.len(), block_count);
    assert_eq!(assembled.table_row_pagination.len(), block_count);
    assert_eq!(assembled.table_cell_pagination.len(), block_count);
    assert_eq!(assembled.table_cell_line_spacing.len(), block_count);
    assert_eq!(assembled.table_cell_tab_stops.len(), block_count);
    #[cfg(feature = "render")]
    {
        assert_eq!(assembled.render_tab_stops.len(), block_count);
        assert_eq!(assembled.render_table_cell_tab_stops.len(), block_count);
    }

    let expected = [
        (SourceRegionKind::Main, 0, 4),
        (SourceRegionKind::Footnote, 1, 3),
        (SourceRegionKind::Annotation, 2, 3),
        (SourceRegionKind::Endnote, 3, 3),
        (SourceRegionKind::TextBox, 4, 3),
    ];
    let mut text_start = 0;
    for (region, (kind, block_start, text_len)) in assembled.model.regions.iter().zip(expected) {
        assert_eq!(region.kind, kind);
        assert_eq!(region.block_start, block_start);
        assert_eq!(region.block_end, block_start + 1);
        assert_eq!(region.text_start, text_start);
        assert_eq!(region.text_len, text_len);
        text_start += text_len;
    }
}

#[cfg(feature = "docx")]
#[test]
fn legacy_running_projection_rejects_corrupt_ranges_and_sidecars_without_mutation() {
    let bytes = synth_doc_with_ccp("BODYHEAD", "", 0x00C1, 0, 0, [4, 0, 4, 0, 0, 0]);
    let doc = Document::open(&bytes).unwrap();
    let Backend::Doc(state) = &doc.backend else {
        panic!("synthetic fixture must use the legacy backend");
    };

    let mut corrupt_range = legacy_build_output_from_doc_state(state);
    corrupt_range.promoted_running_block_ranges[0].1 = corrupt_range.model.blocks.len() + 1;
    let range_model = corrupt_range.model.clone();
    let range_sidecars = corrupt_range.pagination_hints.clone();
    assert!(!legacy_project_promoted_running_surfaces(
        &mut corrupt_range
    ));
    assert_eq!(corrupt_range.model, range_model);
    assert_eq!(corrupt_range.pagination_hints, range_sidecars);

    let mut overlapping_region = legacy_build_output_from_doc_state(state);
    overlapping_region.model.regions[0].block_end =
        overlapping_region.promoted_running_block_ranges[0].1;
    let overlapping_model = overlapping_region.model.clone();
    assert!(!legacy_project_promoted_running_surfaces(
        &mut overlapping_region
    ));
    assert_eq!(overlapping_region.model, overlapping_model);

    let mut misaligned = legacy_build_output_from_doc_state(state);
    misaligned.table_cell_pagination.pop();
    let misaligned_model = misaligned.model.clone();
    let misaligned_ranges = misaligned.promoted_running_block_ranges.clone();
    assert!(!legacy_project_promoted_running_surfaces(&mut misaligned));
    assert_eq!(misaligned.model, misaligned_model);
    assert_eq!(misaligned.promoted_running_block_ranges, misaligned_ranges);

    let mut misaligned_breaks = legacy_build_output_from_doc_state(state);
    misaligned_breaks.table_cell_column_break_offsets.pop();
    let break_model = misaligned_breaks.model.clone();
    let break_ranges = misaligned_breaks.promoted_running_block_ranges.clone();
    assert!(!legacy_project_promoted_running_surfaces(
        &mut misaligned_breaks
    ));
    assert_eq!(misaligned_breaks.model, break_model);
    assert_eq!(
        misaligned_breaks.promoted_running_block_ranges,
        break_ranges
    );
}

#[test]
fn doc_model_queries_legacy_source_regions() {
    let bytes = synth_doc_with_ccp("BODYFTNHEADANNENDBOX", "", 0x00C1, 0, 0, [4, 3, 4, 3, 3, 3]);
    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    let header = model
        .source_regions(SourceRegionKind::HeaderFooter)
        .next()
        .expect("header/footer region");
    assert_eq!(model.source_region_text(header), "HEAD");
    assert_eq!(model.source_region_blocks(header).len(), 1);
    assert_eq!(model.source_regions(SourceRegionKind::Footnote).count(), 1);
    assert_eq!(model.source_regions(SourceRegionKind::TextBox).count(), 1);
}

#[test]
fn doc_region_text_apis_use_model_region_text() {
    let bytes = synth_doc_with_ccp("BODYFTNHEADANNENDBOX", "", 0x00C1, 0, 0, [4, 3, 4, 3, 3, 3]);
    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    assert_eq!(
        model.source_region_kind_text(SourceRegionKind::Main),
        "BODY"
    );
    assert_eq!(
        model.source_region_kind_text(SourceRegionKind::HeaderFooter),
        "HEAD"
    );
    assert_eq!(
        model.source_region_kind_text(SourceRegionKind::Annotation),
        "ANN"
    );
    assert_eq!(
        model.source_region_kind_text(SourceRegionKind::Endnote),
        "END"
    );
    assert_eq!(
        model.source_region_kind_text(SourceRegionKind::TextBox),
        "BOX"
    );
    assert_eq!(
        doc.main_text(),
        model.source_region_kind_text(SourceRegionKind::Main)
    );
    assert_eq!(
        doc.footnote_text(),
        format!(
            "{}\n{}",
            model.source_region_kind_text(SourceRegionKind::Footnote),
            model.source_region_kind_text(SourceRegionKind::Endnote)
        )
    );
    assert_eq!(
        doc.header_text(),
        model.source_region_kind_text(SourceRegionKind::HeaderFooter)
    );
    assert_eq!(
        doc.annotation_text(),
        model.source_region_kind_text(SourceRegionKind::Annotation)
    );
    assert_eq!(
        doc.endnote_text(),
        model.source_region_kind_text(SourceRegionKind::Endnote)
    );
    assert_eq!(
        doc.text_box_text(),
        model.source_region_kind_text(SourceRegionKind::TextBox)
    );
}

#[test]
fn legacy_doc_annotation_region_is_exposed_as_comment_side_table() {
    let bytes = synth_doc_with_ccp("BODYANN", "", 0x00C1, 0, 0, [4, 0, 0, 3, 0, 0]);
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "BODY");
    assert_eq!(doc.annotation_text(), "ANN");
    let comments = doc.comments();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].id, "legacy-doc-annotation-0");
    assert_eq!(comments[0].text, "ANN");
    assert_eq!(comments[0].author, None);
    assert_eq!(comments[0].initials, None);
    assert_eq!(
        comments[0].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-annotation-0@cp4+3")
    );
    assert_eq!(
        comments[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.text.as_str()),
        Some("ANN")
    );
}

#[test]
fn legacy_doc_comment_author_metadata_uses_annotation_tables() {
    let bytes = synth_doc_with_annotation_tables(
        "BODYONE\rTWO",
        [4, 0, 0, 7, 0, 0],
        &[("R1", 0), ("R2", 1)],
        &["Reviewer One", "Reviewer Two"],
        None,
    );
    let doc = Document::open(&bytes).unwrap();

    let comments = doc.comments();
    assert_eq!(comments.len(), 2);
    assert_eq!(comments[0].text, "ONE");
    assert_eq!(comments[0].author.as_deref(), Some("Reviewer One"));
    assert_eq!(comments[0].initials.as_deref(), Some("R1"));
    assert_eq!(comments[1].text, "TWO");
    assert_eq!(comments[1].author.as_deref(), Some("Reviewer Two"));
    assert_eq!(comments[1].initials.as_deref(), Some("R2"));
}

#[test]
fn legacy_doc_comment_author_metadata_ignores_malformed_owner_table() {
    let bytes = synth_doc_with_annotation_tables(
        "BODYANN",
        [4, 0, 0, 3, 0, 0],
        &[("R1", 0)],
        &["Reviewer One"],
        Some(1),
    );
    let doc = Document::open(&bytes).unwrap();

    let comments = doc.comments();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].text, "ANN");
    assert_eq!(comments[0].author, None);
    assert_eq!(comments[0].initials.as_deref(), Some("R1"));
}

#[test]
fn legacy_doc_comment_author_metadata_ignores_out_of_range_owner_index() {
    let bytes = synth_doc_with_annotation_tables(
        "BODYANN",
        [4, 0, 0, 3, 0, 0],
        &[("R1", 7)],
        &["Reviewer One"],
        None,
    );
    let doc = Document::open(&bytes).unwrap();

    let comments = doc.comments();
    assert_eq!(comments.len(), 1);
    assert_eq!(comments[0].text, "ANN");
    assert_eq!(comments[0].author, None);
    assert_eq!(comments[0].initials.as_deref(), Some("R1"));
}

#[test]
fn legacy_doc_note_regions_are_exposed_as_note_side_table() {
    let bytes = synth_doc_with_ccp("BODYFTNHEADEND", "", 0x00C1, 0, 0, [4, 3, 4, 0, 3, 0]);
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "BODY");
    assert_eq!(doc.footnote_text(), "FTN\nEND");
    assert_eq!(doc.endnote_text(), "END");
    let notes = doc.notes();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].id, "legacy-doc-footnote-0");
    assert_eq!(notes[0].kind, NoteKind::Footnote);
    assert_eq!(notes[0].text, "FTN");
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-footnote-0@cp4+3")
    );
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.text.as_str()),
        Some("FTN")
    );
    assert_eq!(notes[1].id, "legacy-doc-endnote-0");
    assert_eq!(notes[1].kind, NoteKind::Endnote);
    assert_eq!(notes[1].text, "END");
    assert_eq!(
        notes[1].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-endnote-0@cp11+3")
    );
    assert_eq!(
        notes[1].anchor.as_ref().map(|anchor| anchor.text.as_str()),
        Some("END")
    );
}

#[test]
fn legacy_doc_single_footnote_marker_anchors_note_to_body_text() {
    let bytes = synth_doc_with_ccp("BO\u{0002}DYFTN", "", 0x00C1, 0, 0, [5, 3, 0, 0, 0, 0]);
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "BODY");
    let notes = doc.notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].id, "legacy-doc-footnote-0");
    assert_eq!(notes[0].kind, NoteKind::Footnote);
    assert_eq!(notes[0].text, "FTN");
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-footnote-0@body-cp2")
    );
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.text.as_str()),
        Some("BODY")
    );
    #[cfg(feature = "docx")]
    {
        let body = docx_part(&doc.to_docx(), "word/document.xml");
        assert!(!body.contains("footnoteReference"));
        assert!(body.contains("FTN"));
    }
}

#[test]
fn legacy_doc_single_endnote_marker_anchors_note_to_body_text() {
    let bytes = synth_doc_with_ccp("BO\u{0002}DYEND", "", 0x00C1, 0, 0, [5, 0, 0, 0, 3, 0]);
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "BODY");
    let notes = doc.notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].id, "legacy-doc-endnote-0");
    assert_eq!(notes[0].kind, NoteKind::Endnote);
    assert_eq!(notes[0].text, "END");
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-endnote-0@body-cp2")
    );
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.text.as_str()),
        Some("BODY")
    );
}

#[test]
fn legacy_doc_plcffnd_ref_anchors_each_footnote_to_body_reference_cp() {
    let bytes = synth_doc_with_note_reference_tables(
        "A\u{0002}A\rB\u{0002}BONE\rTWO",
        [7, 7, 0, 0, 0, 0],
        Some(&[1, 5]),
        None,
        None,
        None,
    );
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "AA\nBB");
    let notes = doc.notes();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].id, "legacy-doc-footnote-0");
    assert_eq!(notes[0].kind, NoteKind::Footnote);
    assert_eq!(notes[0].text, "ONE");
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-footnote-0@body-cp1")
    );
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.text.as_str()),
        Some("AA")
    );
    assert_eq!(notes[1].id, "legacy-doc-footnote-1");
    assert_eq!(notes[1].kind, NoteKind::Footnote);
    assert_eq!(notes[1].text, "TWO");
    assert_eq!(
        notes[1].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-footnote-1@body-cp5")
    );
    assert_eq!(
        notes[1].anchor.as_ref().map(|anchor| anchor.text.as_str()),
        Some("BB")
    );
}

#[test]
fn legacy_doc_plcfend_ref_anchors_each_endnote_to_body_reference_cp() {
    let bytes = synth_doc_with_note_reference_tables(
        "A\u{0002}A\rB\u{0002}BONE\rTWO",
        [7, 0, 0, 0, 7, 0],
        None,
        None,
        Some(&[1, 5]),
        None,
    );
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "AA\nBB");
    let notes = doc.notes();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].id, "legacy-doc-endnote-0");
    assert_eq!(notes[0].kind, NoteKind::Endnote);
    assert_eq!(notes[0].text, "ONE");
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-endnote-0@body-cp1")
    );
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.text.as_str()),
        Some("AA")
    );
    assert_eq!(notes[1].id, "legacy-doc-endnote-1");
    assert_eq!(notes[1].kind, NoteKind::Endnote);
    assert_eq!(notes[1].text, "TWO");
    assert_eq!(
        notes[1].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-endnote-1@body-cp5")
    );
    assert_eq!(
        notes[1].anchor.as_ref().map(|anchor| anchor.text.as_str()),
        Some("BB")
    );
}

#[test]
fn legacy_doc_truncated_plcffnd_ref_keeps_marker_fallback() {
    let bytes = synth_doc_with_note_reference_tables(
        "BO\u{0002}DYFTN",
        [5, 3, 0, 0, 0, 0],
        Some(&[2]),
        Some(5),
        None,
        None,
    );
    let doc = Document::open(&bytes).unwrap();

    let notes = doc.notes();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].id, "legacy-doc-footnote-0");
    assert_eq!(notes[0].text, "FTN");
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-footnote-0@body-cp2")
    );
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.text.as_str()),
        Some("BODY")
    );
    #[cfg(feature = "docx")]
    {
        let body = docx_part(&doc.to_docx(), "word/document.xml");
        assert!(!body.contains("footnoteReference"));
        assert!(body.contains("FTN"));
    }
}

#[test]
fn legacy_doc_mixed_note_marker_keeps_source_region_anchor_when_kind_is_ambiguous() {
    let bytes = synth_doc_with_ccp("BO\u{0002}DYFTNEND", "", 0x00C1, 0, 0, [5, 3, 0, 0, 3, 0]);
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "BODY");
    let notes = doc.notes();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0].kind, NoteKind::Footnote);
    assert_eq!(
        notes[0].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-footnote-0@cp5+3")
    );
    assert_eq!(notes[1].kind, NoteKind::Endnote);
    assert_eq!(
        notes[1].anchor.as_ref().map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-endnote-0@cp8+3")
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_exact_notes_roundtrip_through_fresh_conversion() {
    let main = "AA\u{0002}BB\rCC\u{0002}DD\r";
    let bytes = synth_doc_with_note_reference_tables(
        &format!("{main}FOOT\rEND\r"),
        [12, 5, 0, 0, 4, 0],
        Some(&[2]),
        None,
        Some(&[8]),
        None,
    );
    let document = Document::open(&bytes).unwrap();
    let public_model = document.model();
    assert_eq!(document.main_text(), "AABB\nCCDD");
    let state = match &document.backend {
        Backend::Doc(state) => state,
        Backend::Word6(_) | Backend::Docx(_) | Backend::Rtf(_) => {
            panic!("synthetic legacy document must use the DOC backend")
        }
    };
    let assembled = legacy_build_output_from_doc_state(state);
    assert_eq!(
        assembled.note_reference_anchors.len(),
        assembled.model.blocks.len()
    );
    assert_eq!(
        assembled
            .note_reference_anchors
            .iter()
            .enumerate()
            .flat_map(|(block_index, anchors)| anchors
                .iter()
                .map(move |anchor| { (block_index, anchor.source_cp, anchor.text_offset) }))
            .collect::<Vec<_>>(),
        vec![(0, 2, 2), (1, 8, 2)]
    );
    assert_eq!(
        document
            .notes()
            .into_iter()
            .map(|note| (note.kind, note.text))
            .collect::<Vec<_>>(),
        vec![
            (NoteKind::Footnote, "FOOT".to_string()),
            (NoteKind::Endnote, "END".to_string()),
        ]
    );

    let converted = document.to_docx();
    assert_eq!(converted, document.to_docx());
    let body = docx_part(&converted, "word/document.xml");
    assert!(
        body.contains(r#"<w:footnoteReference w:id="1"/>"#),
        "missing promoted footnote reference: {body}"
    );
    assert!(
        body.contains(r#"<w:endnoteReference w:id="1"/>"#),
        "missing promoted endnote reference: {body}"
    );
    let mut cursor = 0;
    for needle in [
        ">AA</w:t>",
        "<w:footnoteReference",
        ">BB</w:t>",
        ">CC</w:t>",
        "<w:endnoteReference",
        ">DD</w:t>",
    ] {
        let relative = body[cursor..]
            .find(needle)
            .unwrap_or_else(|| panic!("missing ordered fragment {needle:?}: {body}"));
        cursor += relative + needle.len();
    }
    assert!(!body.contains("FOOT"));
    assert!(!body.contains("END"));
    assert!(docx_part(&converted, "word/footnotes.xml").contains("FOOT"));
    assert!(docx_part(&converted, "word/endnotes.xml").contains("END"));

    let reopened = Document::open(&converted).unwrap();
    assert_eq!(reopened.main_text(), "AABB\nCCDD");
    assert_eq!(
        reopened
            .notes()
            .into_iter()
            .map(|note| (note.kind, note.text))
            .collect::<Vec<_>>(),
        vec![
            (NoteKind::Footnote, "FOOT".to_string()),
            (NoteKind::Endnote, "END".to_string()),
        ]
    );
    assert!(
        !docx_part(&write_docx(&reopened.model()), "word/document.xml")
            .contains("footnoteReference")
    );
    assert_eq!(converted, reopened.to_docx());
    assert_eq!(document.model(), public_model);
    assert!(
        !docx_part(&write_docx(&public_model), "word/document.xml").contains("footnoteReference")
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_rich_footnotes_and_empty_adjacent_notes_roundtrip_via_to_docx() {
    // Body has 3 footnote references at CPs 2, 6, 10.
    // Footnote subdocument (via PlcffndTxt):
    //   Note 1 (CP 0..10): "Bold\rMore\r" where "Bold" is bold+red.
    //   Note 2 (CP 10..11): "\r" (intentionally empty footnote!).
    //   Note 3 (CP 11..16): "Ital\r" where "Ital" is italic.
    //   Sentinel dummy CP: 17 ("\r").
    let main = "AA\u{0002}BB\rCC\u{0002}DD\rEE\u{0002}FF\r";
    let main_len = main.encode_utf16().count() as u32;
    let ftn_text = "Bold\rMore\r\rItal\r\r";
    let ftn_len = ftn_text.encode_utf16().count() as u32;
    let all = format!("{main}{ftn_text}");
    let bold_red_end = main_len + 4; // "Bold"
    let ital_start = main_len + 11; // "Ital"
    let ital_end = main_len + 15;
    let chpx = [
        SyntheticChpxRun {
            cp_lim: main_len,
            grpprl: Vec::new(),
        },
        SyntheticChpxRun {
            cp_lim: bold_red_end,
            // sprmCFBold=1 (0x0835), sprmCCv=0x000000CC (0x6870: R=CC,G=00,B=00,00)
            grpprl: vec![0x35, 0x08, 0x01, 0x70, 0x68, 0xCC, 0x00, 0x00, 0x00],
        },
        SyntheticChpxRun {
            cp_lim: ital_start,
            grpprl: Vec::new(),
        },
        SyntheticChpxRun {
            cp_lim: ital_end,
            // sprmCFItalic=1 (0x0836)
            grpprl: vec![0x36, 0x08, 0x01],
        },
        SyntheticChpxRun {
            cp_lim: main_len + ftn_len,
            grpprl: Vec::new(),
        },
    ];
    let bytes = synth_doc_with_ccp_and_tables(
        &all,
        "",
        0x00C1,
        0,
        0,
        [main_len, ftn_len, 0, 0, 0, 0],
        SyntheticDocTables {
            footnote_ref_cps: Some(&[2, 8, 14]),
            footnote_txt_cps: Some(&[0, 10, 11, 16, 17]),
            chpx_runs: Some(&chpx),
            ..SyntheticDocTables::default()
        },
    );

    let doc = Document::open(&bytes).unwrap();
    assert!(
        doc.report().warnings.iter().any(|w| matches!(
            w,
            crate::DocumentWarning::LegacyDocFlattenedSubdocuments { footnotes, .. } if *footnotes > 0
        )),
        "legacy doc report must include LegacyDocFlattenedSubdocuments warning: {:?}",
        doc.report().warnings
    );
    let notes = doc.notes();
    assert_eq!(notes.len(), 3);
    assert_eq!(notes[0].text, "Bold\nMore");
    assert_eq!(notes[1].text, "");
    assert_eq!(notes[2].text, "Ital");

    let converted = doc.to_docx();
    let body = docx_part(&converted, "word/document.xml");
    let styles = docx_part(&converted, "word/styles.xml");
    let footnotes = docx_part(&converted, "word/footnotes.xml");

    assert!(body.contains(
        r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="1"/></w:r>"#
    ));
    assert!(body.contains(
        r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="2"/></w:r>"#
    ));
    assert!(body.contains(
        r#"<w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="3"/></w:r>"#
    ));
    assert!(styles.contains(r#"w:styleId="FootnoteReference""#));
    assert!(styles.contains(r#"<w:vertAlign w:val="superscript"/>"#));
    assert!(footnotes.contains("<w:footnoteRef/>"));
    assert!(
        footnotes.contains("<w:b/>"),
        "bold lost in legacy footnote: {footnotes}"
    );
    assert!(
        footnotes.contains(r#"w:val="CC0000""#),
        "color lost in legacy footnote: {footnotes}"
    );
    assert!(
        footnotes.contains("<w:i/>"),
        "italic lost in legacy footnote: {footnotes}"
    );
    assert!(footnotes.contains(">More</w:t>"), "{footnotes}");

    let reopened = Document::open(&converted).unwrap();
    assert_eq!(
        reopened
            .notes()
            .iter()
            .map(|n| (n.id.as_str(), n.text.as_str()))
            .collect::<Vec<_>>(),
        vec![("1", "Bold\nMore"), ("2", ""), ("3", "Ital")]
    );
    assert_eq!(reopened.to_docx(), converted);
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_note_tables_reject_duplicate_cps_zero_ranges_and_enforce_limits() {
    // 1. Attack A6c: 4-byte body + 50,000 duplicate CP PlcffndRef + 50,002 zero CP
    //    PlcffndTxt under max_text_bytes = 512 must not allocate 50,000 SourceRegions/Notes.
    let dup_refs = vec![1u32; 50_000];
    let zero_txt = vec![0u32; 50_002];
    let dup_bytes = synth_doc_with_ccp_and_tables(
        "A\u{0002}\r\r",
        "",
        0x00C1,
        0,
        0,
        [3, 1, 0, 0, 0, 0],
        SyntheticDocTables {
            footnote_ref_cps: Some(&dup_refs),
            footnote_txt_cps: Some(&zero_txt),
            ..SyntheticDocTables::default()
        },
    );
    let tight = DocumentLimits {
        max_text_bytes: 512,
        ..DocumentLimits::default()
    };
    let doc = Document::open_with_limits(&dup_bytes, &tight).unwrap();
    assert!(doc.notes().is_empty());
    assert!(
        doc.model()
            .source_regions(SourceRegionKind::Footnote)
            .count()
            <= 1
    );

    // 2. Distinct markers exceeding max_text_bytes = 512 (10,000 empty notes) must
    //    be capped instead of creating 10,000 empty SourceRegions/Notes.
    let count = 10_000usize;
    let mut main = String::with_capacity(count * 2 + 2);
    let mut refs = Vec::with_capacity(count);
    for i in 0..count {
        main.push('a');
        refs.push((i * 2 + 1) as u32);
        main.push('\u{0002}');
    }
    main.push('\r');
    let ftn = "\r".repeat(count + 1);
    let txt_cps: Vec<u32> = (0..=(count + 1) as u32).collect();
    let flood_bytes = synth_doc_with_ccp_and_tables(
        &format!("{main}{ftn}"),
        "",
        0x00C1,
        0,
        0,
        [
            main.encode_utf16().count() as u32,
            ftn.encode_utf16().count() as u32,
            0,
            0,
            0,
            0,
        ],
        SyntheticDocTables {
            footnote_ref_cps: Some(&refs),
            footnote_txt_cps: Some(&txt_cps),
            ..SyntheticDocTables::default()
        },
    );
    // Exceeds default MAX_LEGACY_DOC_NOTE_RANGES (4096) too, so it must stay bounded.
    let flood_doc = Document::open(&flood_bytes).unwrap();
    assert!(flood_doc.notes().is_empty());
    assert!(
        flood_doc
            .model()
            .source_regions(SourceRegionKind::Footnote)
            .count()
            <= 1
    );

    // 3. Single-paragraph linear scaling: 2,000 valid empty notes in one paragraph
    //    must attach in O(N) without quadratic blowup.
    let linear_n = 2_000usize;
    let mut main2 = String::with_capacity(linear_n * 2 + 2);
    let mut refs2 = Vec::with_capacity(linear_n);
    for i in 0..linear_n {
        main2.push('x');
        refs2.push((i * 2 + 1) as u32);
        main2.push('\u{0002}');
    }
    main2.push('\r');
    let ftn2 = "\r".repeat(linear_n + 1);
    let txt_cps2: Vec<u32> = (0..=(linear_n + 1) as u32).collect();
    let linear_bytes = synth_doc_with_ccp_and_tables(
        &format!("{main2}{ftn2}"),
        "",
        0x00C1,
        0,
        0,
        [
            main2.encode_utf16().count() as u32,
            ftn2.encode_utf16().count() as u32,
            0,
            0,
            0,
            0,
        ],
        SyntheticDocTables {
            footnote_ref_cps: Some(&refs2),
            footnote_txt_cps: Some(&txt_cps2),
            ..SyntheticDocTables::default()
        },
    );
    let linear_doc = Document::open(&linear_bytes).unwrap();
    assert_eq!(linear_doc.notes().len(), linear_n);
    let converted = linear_doc.to_docx();
    let body = docx_part(&converted, "word/document.xml");
    assert_eq!(body.matches("<w:footnoteReference ").count(), linear_n);
}

#[cfg(feature = "docx")]
#[test]
fn reopened_docx_custom_note_mark_keeps_flattened_fresh_conversion_fallback() {
    let bytes = synth_doc_with_note_reference_tables(
        "A\u{0002}B\rNOTE\r",
        [4, 5, 0, 0, 0, 0],
        Some(&[1]),
        None,
        None,
        None,
    );
    let converted = Document::open(&bytes).unwrap().to_docx();
    let mut package = opc::Package::from_zip(&converted).unwrap();
    let document_xml = String::from_utf8(package.part("word/document.xml").unwrap())
        .unwrap()
        .replace(
            r#"<w:footnoteReference w:id="1"/>"#,
            r#"<w:footnoteReference w:id="1" w:customMarkFollows="1"/>"#,
        );
    package.set_part(
        "word/document.xml",
        document_xml.into_bytes(),
        Some(CT_DOCUMENT_MAIN),
    );

    let custom_mark = Document::open(&package.to_zip().unwrap()).unwrap();
    assert_eq!(custom_mark.notes().len(), 1);
    let body = docx_part(&custom_mark.to_docx(), "word/document.xml");
    assert!(!body.contains("footnoteReference"));
    assert!(body.contains("NOTE"));
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_note_conversion_fails_closed_across_note_families() {
    let main = "AA\u{0002}BB\rCC\u{0002}DD\r";
    let bytes = synth_doc_with_note_reference_tables(
        &format!("{main}FOOT\rEND\r"),
        [12, 5, 0, 0, 4, 0],
        Some(&[2]),
        None,
        None,
        None,
    );
    let document = Document::open(&bytes).unwrap();
    assert_eq!(document.notes().len(), 2);

    let converted = document.to_docx();
    let body = docx_part(&converted, "word/document.xml");
    assert!(!body.contains("footnoteReference"));
    assert!(!body.contains("endnoteReference"));
    assert!(body.contains("FOOT"));
    assert!(body.contains("END"));
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_note_conversion_rejects_marker_and_record_mismatches() {
    let extra_marker = synth_doc_with_note_reference_tables(
        "A\u{0002}B\u{0002}C\rNOTE\r",
        [6, 5, 0, 0, 0, 0],
        Some(&[1]),
        None,
        None,
        None,
    );
    let duplicate_reference = synth_doc_with_note_reference_tables(
        "A\u{0002}B\rONE\r",
        [4, 4, 0, 0, 0, 0],
        Some(&[1, 1]),
        None,
        None,
        None,
    );

    for (label, bytes, note_text) in [
        ("extra marker", extra_marker, "NOTE"),
        (
            "duplicate reference and record-count mismatch",
            duplicate_reference,
            "ONE",
        ),
    ] {
        let body = docx_part(
            &Document::open(&bytes).unwrap().to_docx(),
            "word/document.xml",
        );
        assert!(
            !body.contains("footnoteReference"),
            "{label} must preserve the complete flattened fallback: {body}"
        );
        assert!(body.contains(note_text), "{label}: {body}");
    }
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_note_conversion_rejects_unsupported_body_contexts() {
    let note = "NOTE\r";

    let manual_main = "A\u{0002}B\u{000c}C\r";
    let manual = synth_doc_with_note_reference_tables(
        &format!("{manual_main}{note}"),
        [
            manual_main.encode_utf16().count() as u32,
            note.encode_utf16().count() as u32,
            0,
            0,
            0,
            0,
        ],
        Some(&[1]),
        None,
        None,
        None,
    );

    let side_table_main = "A\u{0002}B\r";
    let annotation = "ANN\r";
    let text_box = "BOX\r";
    let side_tables = synth_doc_with_note_reference_tables(
        &format!("{side_table_main}{note}{annotation}{text_box}"),
        [
            side_table_main.encode_utf16().count() as u32,
            note.encode_utf16().count() as u32,
            0,
            annotation.encode_utf16().count() as u32,
            0,
            text_box.encode_utf16().count() as u32,
        ],
        Some(&[1]),
        None,
        None,
        None,
    );

    let table_main = "A\u{0002}B\u{0007}\u{0007}";
    let table_main_len = table_main.encode_utf16().count() as u32;
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
        0x01, // one cell
        0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
    ];
    row_grpprl.extend_from_slice(&[0u8; 20]);
    let table_text = format!("{table_main}{note}");
    let table_runs = vec![
        SyntheticPapxRun {
            cp_lim: 4,
            grpprl: vec![0x16, 0x24, 0x01],
        },
        SyntheticPapxRun {
            cp_lim: table_main_len,
            grpprl: row_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: table_text.encode_utf16().count() as u32,
            grpprl: Vec::new(),
        },
    ];
    let table_cell = synth_doc_with_ccp_and_tables(
        &table_text,
        "",
        0x00C1,
        0,
        0,
        [
            table_main_len,
            note.encode_utf16().count() as u32,
            0,
            0,
            0,
            0,
        ],
        SyntheticDocTables {
            footnote_ref_cps: Some(&[1]),
            papx_runs: Some(&table_runs),
            ..SyntheticDocTables::default()
        },
    );

    for (label, bytes, extra_text) in [
        ("manual page break", manual, None),
        ("annotation and text box", side_tables, Some(("ANN", "BOX"))),
        ("table cell", table_cell, None),
    ] {
        let body = docx_part(
            &Document::open(&bytes).unwrap().to_docx(),
            "word/document.xml",
        );
        assert!(
            !body.contains("footnoteReference"),
            "{label} must preserve the complete flattened fallback: {body}"
        );
        assert!(body.contains("NOTE"), "{label}: {body}");
        if let Some((first, second)) = extra_text {
            assert!(body.contains(first), "{label}: {body}");
            assert!(body.contains(second), "{label}: {body}");
        }
    }
}

#[cfg(feature = "docx")]
#[test]
fn legacy_note_run_splitting_preserves_order_and_rejects_ambiguity() {
    let authored = |kind, text: &str| AuthoredNote {
        kind,
        text: text.to_string(),
    };
    let mut paragraph = Paragraph {
        runs: vec![Run {
            text: "AABBCC".to_string(),
            ..Run::default()
        }],
        ..Paragraph::default()
    };
    assert!(attach_authored_notes_to_paragraph(
        &mut paragraph,
        vec![
            (2, authored(NoteKind::Footnote, "FOOT")),
            (4, authored(NoteKind::Endnote, "END")),
        ]
    ));
    assert_eq!(
        paragraph
            .runs
            .iter()
            .map(|run| {
                (
                    run.text.as_str(),
                    run.note
                        .as_ref()
                        .map(|note| (note.kind, note.text.as_str())),
                )
            })
            .collect::<Vec<_>>(),
        vec![
            ("AA", Some((NoteKind::Footnote, "FOOT"))),
            ("BB", Some((NoteKind::Endnote, "END"))),
            ("CC", None),
        ]
    );

    let duplicate_original = Paragraph {
        runs: vec![Run {
            text: "AB".to_string(),
            ..Run::default()
        }],
        ..Paragraph::default()
    };
    let mut duplicate = duplicate_original.clone();
    assert!(!attach_authored_notes_to_paragraph(
        &mut duplicate,
        vec![
            (1, authored(NoteKind::Footnote, "ONE")),
            (1, authored(NoteKind::Endnote, "TWO")),
        ]
    ));
    assert_eq!(duplicate, duplicate_original);

    let wrapped_original = Paragraph {
        runs: vec![Run {
            text: "AB".to_string(),
            field: FieldRole::Other,
            ..Run::default()
        }],
        ..Paragraph::default()
    };
    let mut wrapped = wrapped_original.clone();
    assert!(!attach_authored_notes_to_paragraph(
        &mut wrapped,
        vec![(1, authored(NoteKind::Footnote, "NOTE"))]
    ));
    assert_eq!(wrapped, wrapped_original);
}

#[test]
fn legacy_doc_text_box_region_is_exposed_as_text_box_side_table() {
    let bytes = synth_doc_with_ccp("BODYBOX", "", 0x00C1, 0, 0, [4, 0, 0, 0, 0, 3]);
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "BODY");
    assert_eq!(doc.text_box_text(), "BOX");
    let text_boxes = doc.text_boxes();
    assert_eq!(text_boxes.len(), 1);
    assert_eq!(text_boxes[0].id, "legacy-doc-text-box-0");
    assert_eq!(text_boxes[0].text, "BOX");
    assert_eq!(
        text_boxes[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-text-box-0@cp4+3")
    );
    assert_eq!(
        text_boxes[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.text.as_str()),
        Some("BOX")
    );
}

#[test]
fn legacy_doc_plcspa_mom_anchors_each_text_box_to_body_anchor_cp() {
    let bytes = synth_doc_with_shape_anchor_table(
        "A\u{0008}A\rB\u{0008}BONE\rTWO",
        [7, 0, 0, 0, 0, 7],
        Some(&[1, 5]),
        None,
    );
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "AA\nBB");
    let text_boxes = doc.text_boxes();
    assert_eq!(text_boxes.len(), 2);
    assert_eq!(text_boxes[0].id, "legacy-doc-text-box-0");
    assert_eq!(text_boxes[0].text, "ONE");
    assert_eq!(
        text_boxes[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-text-box-0@body-cp1")
    );
    assert_eq!(
        text_boxes[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.text.as_str()),
        Some("AA")
    );
    assert_eq!(text_boxes[1].id, "legacy-doc-text-box-1");
    assert_eq!(text_boxes[1].text, "TWO");
    assert_eq!(
        text_boxes[1]
            .anchor
            .as_ref()
            .map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-text-box-1@body-cp5")
    );
    assert_eq!(
        text_boxes[1]
            .anchor
            .as_ref()
            .map(|anchor| anchor.text.as_str()),
        Some("BB")
    );
}

#[test]
fn legacy_doc_plcspa_mom_count_mismatch_keeps_source_region_anchor() {
    let bytes = synth_doc_with_shape_anchor_table(
        "BO\u{0008}DYBOX",
        [5, 0, 0, 0, 0, 3],
        Some(&[2, 3]),
        None,
    );
    let doc = Document::open(&bytes).unwrap();

    let text_boxes = doc.text_boxes();
    assert_eq!(text_boxes.len(), 1);
    assert_eq!(
        text_boxes[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-text-box-0@cp5+3")
    );
    assert_eq!(
        text_boxes[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.text.as_str()),
        Some("BOX")
    );
}

#[test]
fn legacy_doc_truncated_plcspa_mom_keeps_source_region_anchor() {
    let bytes = synth_doc_with_shape_anchor_table(
        "BO\u{0008}DYBOX",
        [5, 0, 0, 0, 0, 3],
        Some(&[2]),
        Some(10),
    );
    let doc = Document::open(&bytes).unwrap();

    let text_boxes = doc.text_boxes();
    assert_eq!(text_boxes.len(), 1);
    assert_eq!(
        text_boxes[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.id.as_str()),
        Some("legacy-doc-text-box-0@cp5+3")
    );
    assert_eq!(
        text_boxes[0]
            .anchor
            .as_ref()
            .map(|anchor| anchor.text.as_str()),
        Some("BOX")
    );
}

#[test]
fn legacy_doc_header_footer_region_is_exposed_as_header_footer_side_table() {
    let bytes = synth_doc_with_ccp("BODYHEAD", "", 0x00C1, 0, 0, [4, 0, 4, 0, 0, 0]);
    let doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.main_text(), "BODY");
    assert_eq!(doc.header_text(), "HEAD");
    let header_footers = doc.header_footers();
    assert_eq!(header_footers.len(), 1);
    assert_eq!(header_footers[0].id, "legacy-doc-header-footer-0");
    assert_eq!(header_footers[0].kind, HeaderFooterKind::Unknown);
    assert_eq!(header_footers[0].text, "HEAD");
}

#[test]
fn legacy_doc_plcfhdd_splits_header_footer_stories() {
    // First six PlcfHdd stories are footnote/endnote separators. In the
    // first section group, story 7 is odd-page header and story 9 is
    // odd-page footer.
    let plcf_hdd = [0, 0, 0, 0, 0, 0, 0, 0, 4, 4, 8, 8, 8, 8];
    let bytes = synth_doc_with_ccp_and_plcfhdd(
        "BODYHEADFOOT",
        "",
        0x00C1,
        0,
        0,
        [4, 0, 8, 0, 0, 0],
        Some(&plcf_hdd),
    );
    let doc = Document::open(&bytes).unwrap();

    let header_footers = doc.header_footers();
    assert_eq!(header_footers.len(), 2);
    assert_eq!(header_footers[0].kind, HeaderFooterKind::OddPageHeader);
    assert_eq!(header_footers[0].text, "HEAD");
    assert_eq!(header_footers[1].kind, HeaderFooterKind::OddPageFooter);
    assert_eq!(header_footers[1].text, "FOOT");

    let model = doc.model();
    let regions: Vec<_> = model
        .source_regions(SourceRegionKind::HeaderFooter)
        .collect();
    assert_eq!(regions.len(), 2);
    assert_eq!(regions[0].source_start_cp, 4);
    assert_eq!(regions[0].source_len_cp, 4);
    assert_eq!(regions[0].source_story_index, Some(7));
    assert_eq!(regions[1].source_start_cp, 8);
    assert_eq!(regions[1].source_len_cp, 4);
    assert_eq!(regions[1].source_story_index, Some(9));
    assert_eq!(model.source_region_text(regions[0]), "HEAD");
}

#[test]
fn legacy_doc_header_footer_side_table_ids_skip_empty_stories() {
    // Story 6 is an empty even-page header paragraph; story 7 is the first
    // visible header/footer record. Public side-table ids should stay dense.
    let plcf_hdd = [0, 0, 0, 0, 0, 0, 0, 1, 5, 5, 5, 5, 5, 5];
    let bytes = synth_doc_with_ccp_and_plcfhdd(
        "BODY\rFOOT",
        "",
        0x00C1,
        0,
        0,
        [4, 0, 5, 0, 0, 0],
        Some(&plcf_hdd),
    );
    let doc = Document::open(&bytes).unwrap();

    let header_footers = doc.header_footers();
    assert_eq!(header_footers.len(), 1);
    assert_eq!(header_footers[0].id, "legacy-doc-header-footer-0");
    assert_eq!(header_footers[0].kind, HeaderFooterKind::OddPageHeader);
    assert_eq!(header_footers[0].text, "FOOT");
}

#[test]
fn legacy_doc_plcfhdd_maps_all_header_footer_story_variants() {
    let plcf_hdd = [0, 0, 0, 0, 0, 0, 0, 2, 4, 6, 8, 10, 12, 12];
    let bytes = synth_doc_with_ccp_and_plcfhdd(
        "BODYEHOHEFOFFHFF",
        "",
        0x00C1,
        0,
        0,
        [4, 0, 12, 0, 0, 0],
        Some(&plcf_hdd),
    );
    let doc = Document::open(&bytes).unwrap();

    let header_footers = doc.header_footers();
    let variants: Vec<_> = header_footers
        .iter()
        .map(|record| (record.kind, record.text.as_str()))
        .collect();
    assert_eq!(
        variants,
        vec![
            (HeaderFooterKind::EvenPageHeader, "EH"),
            (HeaderFooterKind::OddPageHeader, "OH"),
            (HeaderFooterKind::EvenPageFooter, "EF"),
            (HeaderFooterKind::OddPageFooter, "OF"),
            (HeaderFooterKind::FirstPageHeader, "FH"),
            (HeaderFooterKind::FirstPageFooter, "FF"),
        ]
    );
    let model = doc.model();
    assert_eq!(
        model.source_region_text(
            model
                .source_regions(SourceRegionKind::HeaderFooter)
                .next()
                .unwrap()
        ),
        "EH"
    );

    let Block::Paragraph(default_header) = &model.setup.header[0] else {
        panic!("expected default legacy header paragraph");
    };
    let Block::Paragraph(even_header) = &model.setup.even_header[0] else {
        panic!("expected even legacy header paragraph");
    };
    let Block::Paragraph(first_header) = &model.setup.first_header[0] else {
        panic!("expected first-page legacy header paragraph");
    };
    let Block::Paragraph(default_footer) = &model.setup.footer[0] else {
        panic!("expected default legacy footer paragraph");
    };
    let Block::Paragraph(even_footer) = &model.setup.even_footer[0] else {
        panic!("expected even legacy footer paragraph");
    };
    let Block::Paragraph(first_footer) = &model.setup.first_footer[0] else {
        panic!("expected first-page legacy footer paragraph");
    };
    assert_eq!(default_header.text(), "OH");
    assert_eq!(even_header.text(), "EH");
    assert_eq!(first_header.text(), "FH");
    assert_eq!(default_footer.text(), "OF");
    assert_eq!(even_footer.text(), "EF");
    assert_eq!(first_footer.text(), "FF");
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_running_surfaces_roundtrip_absolute_line_spacing_to_docx() {
    const EXACT_FIVE_POINTS: u16 = 0xFF9C;
    let variants = ["EH", "OH", "EF", "OF", "FH", "FF"];

    for (story_position, marker) in variants.into_iter().enumerate() {
        let exact = Document::open(&legacy_running_surface_absolute_spacing_doc(
            story_position,
            (EXACT_FIVE_POINTS, 0),
        ))
        .unwrap();
        let minimum = Document::open(&legacy_running_surface_absolute_spacing_doc(
            story_position,
            (800, 0),
        ))
        .unwrap();
        let exact_model = exact.model();
        let minimum_model = minimum.model();

        assert_eq!(
            exact_model, minimum_model,
            "legacy {marker} absolute spacing must remain outside the public model"
        );

        let exact_converted = exact.to_docx();
        let minimum_converted = minimum.to_docx();
        assert_eq!(exact_converted, exact.to_docx());
        assert_eq!(minimum_converted, minimum.to_docx());
        assert_ne!(exact_converted, minimum_converted);
        assert!(!docx_part(&exact_converted, "word/document.xml").contains(r#"w:lineRule="exact""#));
        assert!(
            !docx_part(&minimum_converted, "word/document.xml").contains(r#"w:lineRule="atLeast""#)
        );
        assert_single_running_line_rule(
            &exact_converted,
            &format!(">{marker}</w:t>"),
            r#"w:line="100" w:lineRule="exact""#,
        );
        assert_single_running_line_rule(
            &minimum_converted,
            &format!(">{marker}</w:t>"),
            r#"w:line="800" w:lineRule="atLeast""#,
        );

        let exact_reopened = Document::open(&exact_converted).unwrap();
        let minimum_reopened = Document::open(&minimum_converted).unwrap();
        let Backend::Docx(exact_state) = &exact_reopened.backend else {
            panic!("converted document must use the DOCX backend");
        };
        let Backend::Docx(minimum_state) = &minimum_reopened.backend else {
            panic!("converted document must use the DOCX backend");
        };
        assert_eq!(exact_state.running_line_spacing_hints.len(), 1);
        assert_eq!(minimum_state.running_line_spacing_hints.len(), 1);
        assert_eq!(
            legacy_running_spacing_at(&exact_state.running_line_spacing_hints[0], story_position,),
            &[Some(crate::model::LineSpacingHint::Exact(5.0))]
        );
        assert_eq!(
            legacy_running_spacing_at(&minimum_state.running_line_spacing_hints[0], story_position,),
            &[Some(crate::model::LineSpacingHint::AtLeast(40.0))]
        );

        assert!(docx_running_parts(&write_docx(&exact_model))
            .iter()
            .all(|(_, xml)| !xml.contains(r#"w:lineRule="exact""#)
                && !xml.contains(r#"w:lineRule="atLeast""#)));
    }
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_running_surfaces_roundtrip_pagination_to_docx() {
    let variants = ["EH", "OH", "EF", "OF", "FH", "FF"];

    for in_table in [false, true] {
        for (story_position, marker) in variants.into_iter().enumerate() {
            let paginated = Document::open(&legacy_running_pagination_doc(
                story_position,
                in_table,
                true,
            ))
            .unwrap();
            let control = Document::open(&legacy_running_pagination_doc(
                story_position,
                in_table,
                false,
            ))
            .unwrap();
            let model = paginated.model();
            assert_eq!(model, control.model());

            let converted = paginated.to_docx();
            let control_converted = control.to_docx();
            assert_eq!(converted, paginated.to_docx());
            assert_ne!(converted, control_converted);
            let document_xml = docx_part(&converted, "word/document.xml");
            assert!(!document_xml.contains("<w:keep"), "{document_xml}");

            let text = if in_table { "T" } else { marker };
            let parts = docx_running_parts(&converted);
            let selected = parts
                .iter()
                .filter(|(_, xml)| xml.contains(&format!(">{text}</w:t>")))
                .collect::<Vec<_>>();
            assert_eq!(selected.len(), 1, "{story_position} {in_table}: {parts:?}");
            let paragraph = docx_paragraph_with_text(&selected[0].1, text);
            assert!(paragraph.contains("<w:keepNext/>"), "{paragraph}");
            assert!(paragraph.contains("<w:keepLines/>"), "{paragraph}");
            assert!(
                paragraph.contains(r#"<w:widowControl w:val="0"/>"#),
                "{paragraph}"
            );
            assert_eq!(
                parts
                    .iter()
                    .map(|(_, xml)| xml.matches("<w:keepNext/>").count())
                    .sum::<usize>(),
                1
            );
            assert_eq!(
                parts
                    .iter()
                    .map(|(_, xml)| xml.matches("<w:keepLines/>").count())
                    .sum::<usize>(),
                1
            );
            assert_eq!(
                parts
                    .iter()
                    .map(|(_, xml)| xml.matches("<w:widowControl").count())
                    .sum::<usize>(),
                1
            );
            assert_eq!(
                parts
                    .iter()
                    .map(|(_, xml)| xml.matches("<w:cantSplit/>").count())
                    .sum::<usize>(),
                usize::from(in_table)
            );

            assert_eq!(
                Document::open(&converted).unwrap().model(),
                Document::open(&control_converted).unwrap().model()
            );
            assert!(docx_running_parts(&write_docx(&model))
                .iter()
                .all(|(_, xml)| !xml.contains("<w:keepNext")
                    && !xml.contains("<w:keepLines")
                    && !xml.contains("<w:widowControl")
                    && !xml.contains("<w:cantSplit")));
        }
    }
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_running_surfaces_consume_absolute_line_spacing() {
    const EXACT_FIVE_POINTS: u16 = 0xFF9C;
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let variants = [
        "even header",
        "default header",
        "even footer",
        "default footer",
        "first header",
        "first footer",
    ];

    for (story_position, variant) in variants.into_iter().enumerate() {
        let exact = Document::open(&legacy_running_surface_absolute_spacing_doc(
            story_position,
            (EXACT_FIVE_POINTS, 0),
        ))
        .unwrap();
        let minimum = Document::open(&legacy_running_surface_absolute_spacing_doc(
            story_position,
            (800, 0),
        ))
        .unwrap();

        assert_eq!(
            exact.model(),
            minimum.model(),
            "legacy {variant} absolute spacing must remain outside the public model"
        );
        let Backend::Doc(exact_state) = &exact.backend else {
            panic!("synthetic legacy document must use the DOC backend");
        };
        let Backend::Doc(minimum_state) = &minimum.backend else {
            panic!("synthetic legacy document must use the DOC backend");
        };
        let exact_running =
            legacy_build_output_from_doc_state(exact_state).running_line_spacing_hints;
        let minimum_running =
            legacy_build_output_from_doc_state(minimum_state).running_line_spacing_hints;
        assert_eq!(exact_running.len(), 1);
        assert_eq!(minimum_running.len(), 1);
        assert_eq!(
            legacy_running_spacing_at(&exact_running[0], story_position),
            &[Some(crate::model::LineSpacingHint::Exact(5.0))]
        );
        assert_eq!(
            legacy_running_spacing_at(&minimum_running[0], story_position),
            &[Some(crate::model::LineSpacingHint::AtLeast(40.0))]
        );
        assert_eq!(exact.layout_pages_with_fonts(&fonts).unwrap().pages, 3);
        assert_eq!(minimum.layout_pages_with_fonts(&fonts).unwrap().pages, 3);
        let exact_pdf = render_opened_document_without_body_line_spacing(&exact, &fonts);
        let minimum_pdf = render_opened_document_without_body_line_spacing(&minimum, &fonts);
        assert_ne!(exact_pdf, minimum_pdf, "legacy {variant} hint was ignored");
        assert_eq!(
            exact_pdf,
            render_opened_document_without_body_line_spacing(&exact, &fonts)
        );
        assert_eq!(
            minimum_pdf,
            render_opened_document_without_body_line_spacing(&minimum, &fonts)
        );
    }
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_running_table_cells_roundtrip_absolute_line_spacing_to_docx() {
    const EXACT_FIVE_POINTS: u16 = 0xFF9C;

    for story_position in 0..6 {
        let exact = Document::open(&legacy_running_table_absolute_spacing_doc(
            story_position,
            (EXACT_FIVE_POINTS, 0),
        ))
        .unwrap();
        let minimum = Document::open(&legacy_running_table_absolute_spacing_doc(
            story_position,
            (800, 0),
        ))
        .unwrap();
        let exact_model = exact.model();
        let minimum_model = minimum.model();

        assert_eq!(
            exact_model, minimum_model,
            "legacy running table {story_position} absolute spacing must remain outside the public model"
        );

        let exact_converted = exact.to_docx();
        let minimum_converted = minimum.to_docx();
        assert_eq!(exact_converted, exact.to_docx());
        assert_eq!(minimum_converted, minimum.to_docx());
        assert_ne!(exact_converted, minimum_converted);
        assert!(!docx_part(&exact_converted, "word/document.xml").contains(r#"w:lineRule="exact""#));
        assert!(
            !docx_part(&minimum_converted, "word/document.xml").contains(r#"w:lineRule="atLeast""#)
        );
        assert_single_running_line_rule(
            &exact_converted,
            ">T</w:t>",
            r#"w:line="100" w:lineRule="exact""#,
        );
        assert_single_running_line_rule(
            &minimum_converted,
            ">T</w:t>",
            r#"w:line="800" w:lineRule="atLeast""#,
        );

        let exact_reopened = Document::open(&exact_converted).unwrap();
        let minimum_reopened = Document::open(&minimum_converted).unwrap();
        let Backend::Docx(exact_state) = &exact_reopened.backend else {
            panic!("converted document must use the DOCX backend");
        };
        let Backend::Docx(minimum_state) = &minimum_reopened.backend else {
            panic!("converted document must use the DOCX backend");
        };
        assert_eq!(exact_state.running_line_spacing_hints.len(), 1);
        assert_eq!(minimum_state.running_line_spacing_hints.len(), 1);
        assert_eq!(
            legacy_running_table_spacing_at(
                &exact_state.running_line_spacing_hints[0],
                story_position,
            ),
            &[vec![vec![vec![Some(
                crate::model::LineSpacingHint::Exact(5.0)
            )]]]]
        );
        assert_eq!(
            legacy_running_table_spacing_at(
                &minimum_state.running_line_spacing_hints[0],
                story_position,
            ),
            &[vec![vec![vec![Some(
                crate::model::LineSpacingHint::AtLeast(40.0)
            )]]]]
        );

        assert!(docx_running_parts(&write_docx(&exact_model))
            .iter()
            .all(|(_, xml)| !xml.contains(r#"w:lineRule="exact""#)
                && !xml.contains(r#"w:lineRule="atLeast""#)));
    }
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_running_table_cells_consume_absolute_line_spacing() {
    const EXACT_FIVE_POINTS: u16 = 0xFF9C;
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let variants = [
        "even header table",
        "default header table",
        "even footer table",
        "default footer table",
        "first header table",
        "first footer table",
    ];

    for (story_position, variant) in variants.into_iter().enumerate() {
        let exact = Document::open(&legacy_running_table_absolute_spacing_doc(
            story_position,
            (EXACT_FIVE_POINTS, 0),
        ))
        .unwrap();
        let minimum = Document::open(&legacy_running_table_absolute_spacing_doc(
            story_position,
            (800, 0),
        ))
        .unwrap();

        assert_eq!(
            exact.model(),
            minimum.model(),
            "legacy {variant} absolute spacing must remain outside the public model"
        );
        let Backend::Doc(exact_state) = &exact.backend else {
            panic!("synthetic legacy document must use the DOC backend");
        };
        let Backend::Doc(minimum_state) = &minimum.backend else {
            panic!("synthetic legacy document must use the DOC backend");
        };
        let exact_running =
            legacy_build_output_from_doc_state(exact_state).running_line_spacing_hints;
        let minimum_running =
            legacy_build_output_from_doc_state(minimum_state).running_line_spacing_hints;
        assert_eq!(exact_running.len(), 1);
        assert_eq!(minimum_running.len(), 1);
        assert_eq!(
            legacy_running_table_spacing_at(&exact_running[0], story_position),
            &[vec![vec![vec![Some(
                crate::model::LineSpacingHint::Exact(5.0)
            )]]]]
        );
        assert_eq!(
            legacy_running_table_spacing_at(&minimum_running[0], story_position),
            &[vec![vec![vec![Some(
                crate::model::LineSpacingHint::AtLeast(40.0)
            )]]]]
        );
        assert_eq!(exact.layout_pages_with_fonts(&fonts).unwrap().pages, 3);
        assert_eq!(minimum.layout_pages_with_fonts(&fonts).unwrap().pages, 3);
        let exact_pdf = render_opened_document_without_body_line_spacing(&exact, &fonts);
        let minimum_pdf = render_opened_document_without_body_line_spacing(&minimum, &fonts);
        assert_ne!(exact_pdf, minimum_pdf, "legacy {variant} hint was ignored");
        assert_eq!(
            exact_pdf,
            render_opened_document_without_body_line_spacing(&exact, &fonts)
        );
        assert_eq!(
            minimum_pdf,
            render_opened_document_without_body_line_spacing(&minimum, &fonts)
        );
    }
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_running_surfaces_roundtrip_custom_tabs_to_docx() {
    let variants = ["EH", "OH", "EF", "OF", "FH", "FF"];
    let expected_xml = concat!(
        r#"<w:tabs><w:tab w:val="decimal" w:pos="1080" "#,
        r#"w:leader="underscore"/></w:tabs>"#,
    );
    let expected_stop = crate::model::TabStop {
        position_pt: 54.0,
        alignment: crate::model::TabAlignment::Decimal,
        leader: crate::model::TabLeader::Underscore,
    };

    for (story_position, marker) in variants.into_iter().enumerate() {
        let tabbed = Document::open(&legacy_running_tabs_doc(story_position, false, true)).unwrap();
        let control =
            Document::open(&legacy_running_tabs_doc(story_position, false, false)).unwrap();
        let model = tabbed.model();
        assert_eq!(model, control.model());

        let converted = tabbed.to_docx();
        assert_eq!(converted, tabbed.to_docx());
        assert_ne!(converted, control.to_docx());
        assert!(!docx_part(&converted, "word/document.xml").contains("<w:tabs>"));
        assert_single_running_tabs(&converted, &format!(">{marker}</w:t>"), expected_xml);

        let reopened = Document::open(&converted).unwrap();
        let Backend::Docx(state) = &reopened.backend else {
            panic!("converted document must use the DOCX backend");
        };
        assert_eq!(state.running_tab_stops.len(), 1);
        assert_eq!(
            legacy_running_tabs_at(&state.running_tab_stops[0], story_position),
            &[vec![expected_stop]]
        );
        assert!(docx_running_parts(&write_docx(&model))
            .iter()
            .all(|(_, xml)| !xml.contains("<w:tabs>")));
    }
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_running_table_cells_roundtrip_custom_tabs_to_docx() {
    let expected_xml = r#"<w:tabs><w:tab w:val="right" w:pos="1200" w:leader="dot"/></w:tabs>"#;
    let expected_stop = crate::model::TabStop {
        position_pt: 60.0,
        alignment: crate::model::TabAlignment::Right,
        leader: crate::model::TabLeader::Dot,
    };

    for story_position in 0..6 {
        let tabbed = Document::open(&legacy_running_tabs_doc(story_position, true, true)).unwrap();
        let control =
            Document::open(&legacy_running_tabs_doc(story_position, true, false)).unwrap();
        let model = tabbed.model();
        assert_eq!(model, control.model());

        let converted = tabbed.to_docx();
        assert_eq!(converted, tabbed.to_docx());
        assert_ne!(converted, control.to_docx());
        assert!(!docx_part(&converted, "word/document.xml").contains("<w:tabs>"));
        assert_single_running_tabs(&converted, ">T</w:t>", expected_xml);

        let reopened = Document::open(&converted).unwrap();
        let Backend::Docx(state) = &reopened.backend else {
            panic!("converted document must use the DOCX backend");
        };
        assert_eq!(state.running_table_cell_tab_stops.len(), 1);
        assert_eq!(
            legacy_running_table_tabs_at(&state.running_table_cell_tab_stops[0], story_position,),
            &[vec![vec![vec![vec![expected_stop]]]]]
        );
        assert!(docx_running_parts(&write_docx(&model))
            .iter()
            .all(|(_, xml)| !xml.contains("<w:tabs>")));
    }
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_running_tabs_change_preview_deterministically() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    for in_table in [false, true] {
        for story_position in 0..6 {
            let tabbed =
                Document::open(&legacy_running_tabs_doc(story_position, in_table, true)).unwrap();
            let control =
                Document::open(&legacy_running_tabs_doc(story_position, in_table, false)).unwrap();
            assert_eq!(tabbed.model(), control.model());
            let Backend::Doc(state) = &tabbed.backend else {
                panic!("synthetic legacy document must use the DOC backend");
            };
            let assembled = legacy_build_output_from_doc_state(state);
            assert!(assembled.tab_stops.iter().all(Vec::is_empty));
            assert!(assembled.table_cell_tab_stops.iter().all(Vec::is_empty));
            if in_table {
                assert_eq!(
                    legacy_running_table_tabs_at(
                        &assembled.running_table_cell_tab_stops[0],
                        story_position,
                    ),
                    &[vec![vec![vec![vec![crate::model::TabStop {
                        position_pt: 60.0,
                        alignment: crate::model::TabAlignment::Right,
                        leader: crate::model::TabLeader::Dot,
                    }]]]]]
                );
            } else {
                assert_eq!(
                    legacy_running_tabs_at(&assembled.running_tab_stops[0], story_position),
                    &[vec![crate::model::TabStop {
                        position_pt: 54.0,
                        alignment: crate::model::TabAlignment::Decimal,
                        leader: crate::model::TabLeader::Underscore,
                    }]]
                );
            }

            let rendered = tabbed.to_pdf_with_fonts(&fonts);
            let control_rendered = control.to_pdf_with_fonts(&fonts);
            assert!(rendered.starts_with(b"%PDF-"));
            assert_ne!(
                rendered, control_rendered,
                "legacy running tabs were ignored for story {story_position}, table={in_table}"
            );
            assert_eq!(rendered, tabbed.to_pdf_with_fonts(&fonts));
        }
    }
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_note_paragraph_tabs_change_preview_without_conversion() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    for kind in [SourceRegionKind::Footnote, SourceRegionKind::Endnote] {
        let tabbed = Document::open(&legacy_note_tabs_doc(kind, false, true)).unwrap();
        let control = Document::open(&legacy_note_tabs_doc(kind, false, false)).unwrap();
        assert_eq!(tabbed.model(), control.model());
        assert_legacy_note_tab_overlay(&tabbed, kind, false);
        #[cfg(feature = "docx")]
        assert_eq!(tabbed.to_docx(), control.to_docx());

        let rendered = tabbed.to_pdf_with_fonts(&fonts);
        let control_rendered = control.to_pdf_with_fonts(&fonts);
        assert!(rendered.starts_with(b"%PDF-"));
        assert_ne!(
            rendered, control_rendered,
            "legacy {kind:?} paragraph tabs were ignored"
        );
        assert_eq!(rendered, tabbed.to_pdf_with_fonts(&fonts));
    }
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_note_table_tabs_change_preview_without_conversion() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    for kind in [SourceRegionKind::Footnote, SourceRegionKind::Endnote] {
        let tabbed = Document::open(&legacy_note_tabs_doc(kind, true, true)).unwrap();
        let control = Document::open(&legacy_note_tabs_doc(kind, true, false)).unwrap();
        assert_eq!(tabbed.model(), control.model());
        assert_legacy_note_tab_overlay(&tabbed, kind, true);
        #[cfg(feature = "docx")]
        assert_eq!(tabbed.to_docx(), control.to_docx());

        let rendered = tabbed.to_pdf_with_fonts(&fonts);
        let control_rendered = control.to_pdf_with_fonts(&fonts);
        assert!(rendered.starts_with(b"%PDF-"));
        assert_ne!(
            rendered, control_rendered,
            "legacy {kind:?} table-cell tabs were ignored"
        );
        assert_eq!(rendered, tabbed.to_pdf_with_fonts(&fonts));
    }
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_running_surface_distances_change_preview_only() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let baseline = Document::open(&legacy_running_surface_distance_doc(None, None)).unwrap();
    let header = Document::open(&legacy_running_surface_distance_doc(Some(1_000), None)).unwrap();
    let footer = Document::open(&legacy_running_surface_distance_doc(None, Some(1_000))).unwrap();
    let both = Document::open(&legacy_running_surface_distance_doc(
        Some(1_000),
        Some(1_000),
    ))
    .unwrap();
    let invalid =
        Document::open(&legacy_running_surface_distance_doc(Some(u16::MAX), None)).unwrap();

    for document in [&header, &footer, &both, &invalid] {
        assert_eq!(
            baseline.model(),
            document.model(),
            "legacy running distances must remain outside the public model"
        );
        assert_eq!(
            baseline.layout_pages_with_fonts(&fonts).unwrap().pages,
            document.layout_pages_with_fonts(&fonts).unwrap().pages,
            "legacy running distances must not repaginate the body"
        );
    }

    let baseline_pdf = baseline.to_pdf_with_fonts(&fonts);
    let header_pdf = header.to_pdf_with_fonts(&fonts);
    let footer_pdf = footer.to_pdf_with_fonts(&fonts);
    let both_pdf = both.to_pdf_with_fonts(&fonts);
    assert_ne!(
        header_pdf, baseline_pdf,
        "legacy header distance was ignored"
    );
    assert_ne!(
        footer_pdf, baseline_pdf,
        "legacy footer distance was ignored"
    );
    assert_ne!(both_pdf, header_pdf);
    assert_ne!(both_pdf, footer_pdf);
    assert_eq!(invalid.to_pdf_with_fonts(&fonts), baseline_pdf);
    assert_eq!(header_pdf, header.to_pdf_with_fonts(&fonts));
    assert_eq!(footer_pdf, footer.to_pdf_with_fonts(&fonts));
    assert_eq!(both_pdf, both.to_pdf_with_fonts(&fonts));
}

#[test]
fn legacy_doc_plcfhdd_disambiguates_header_footer_sections() {
    let plcf_hdd = [
        0, 0, 0, 0, 0, 0, 0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 24,
    ];
    let bytes = synth_doc_with_ccp_and_plcfhdd(
        "BODYEHOHEFOFFHFFehohefoffhff",
        "",
        0x00C1,
        0,
        0,
        [4, 0, 24, 0, 0, 0],
        Some(&plcf_hdd),
    );
    let doc = Document::open(&bytes).unwrap();

    let records: Vec<_> = doc
        .header_footers()
        .iter()
        .map(|record| (record.kind, record.text.clone(), record.section))
        .collect();
    assert_eq!(
        records,
        vec![
            (HeaderFooterKind::EvenPageHeader, "EH".to_string(), Some(0)),
            (HeaderFooterKind::OddPageHeader, "OH".to_string(), Some(0)),
            (HeaderFooterKind::EvenPageFooter, "EF".to_string(), Some(0)),
            (HeaderFooterKind::OddPageFooter, "OF".to_string(), Some(0)),
            (HeaderFooterKind::FirstPageHeader, "FH".to_string(), Some(0)),
            (HeaderFooterKind::FirstPageFooter, "FF".to_string(), Some(0)),
            (HeaderFooterKind::EvenPageHeader, "eh".to_string(), Some(1)),
            (HeaderFooterKind::OddPageHeader, "oh".to_string(), Some(1)),
            (HeaderFooterKind::EvenPageFooter, "ef".to_string(), Some(1)),
            (HeaderFooterKind::OddPageFooter, "of".to_string(), Some(1)),
            (HeaderFooterKind::FirstPageHeader, "fh".to_string(), Some(1)),
            (HeaderFooterKind::FirstPageFooter, "ff".to_string(), Some(1)),
        ]
    );
}

#[test]
fn legacy_doc_plcfsed_applies_plcfhdd_groups_to_section_setups() {
    let bytes = two_section_legacy_header_footer_doc(None);
    let doc = Document::open(&bytes).unwrap();

    let records: Vec<_> = doc
        .header_footers()
        .iter()
        .map(|record| (record.kind, record.text.clone(), record.section))
        .collect();
    assert!(records.contains(&(HeaderFooterKind::OddPageHeader, "O0".to_string(), Some(0))));
    assert!(records.contains(&(HeaderFooterKind::OddPageHeader, "O1".to_string(), Some(1))));

    let model = doc.model();
    let sections: Vec<_> = model
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup),
            _ => None,
        })
        .collect();
    assert_eq!(sections.len(), 1);
    let first_section = sections[0];
    assert_eq!(
        first_section.section_break,
        Some(SectionBreakKind::NextPage)
    );
    assert_eq!(single_paragraph_text(&first_section.header), "O0");
    assert_eq!(single_paragraph_text(&first_section.even_header), "E0");
    assert_eq!(single_paragraph_text(&first_section.footer), "o0");
    assert_eq!(single_paragraph_text(&first_section.even_footer), "e0");
    assert_eq!(single_paragraph_text(&first_section.first_header), "F0");
    assert_eq!(single_paragraph_text(&first_section.first_footer), "f0");

    assert_eq!(single_paragraph_text(&model.setup.header), "O1");
    assert_eq!(single_paragraph_text(&model.setup.even_header), "E1");
    assert_eq!(single_paragraph_text(&model.setup.footer), "o1");
    assert_eq!(single_paragraph_text(&model.setup.even_footer), "e1");
    assert_eq!(single_paragraph_text(&model.setup.first_header), "F1");
    assert_eq!(single_paragraph_text(&model.setup.first_footer), "f1");
}

#[test]
fn legacy_doc_sepx_preserves_section_page_geometry() {
    let section_cps = [0, 5, 10];
    let first = section_page_grpprl(12_240, 15_840, 1_440, 1_800, 720, 900, false);
    let second = section_page_grpprl(15_840, 12_240, 2_160, 1_080, 1_440, 720, true);
    let sepx_grpprls = [first.as_slice(), second.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("FIRSTFINAL", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();
    let first_page = model
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.page),
            _ => None,
        })
        .expect("SEPX section boundary");

    assert_eq!(first_page.width_pt, 612.0);
    assert_eq!(first_page.height_pt, 792.0);
    assert_eq!(first_page.margin_left_pt, Some(72.0));
    assert_eq!(first_page.margin_right_pt, Some(90.0));
    assert_eq!(first_page.margin_top_pt, Some(36.0));
    assert_eq!(first_page.margin_bottom_pt, Some(45.0));
    assert!(!first_page.landscape);

    let final_page = model.setup.page;
    assert_eq!(final_page.width_pt, 792.0);
    assert_eq!(final_page.height_pt, 612.0);
    assert_eq!(final_page.margin_left_pt, Some(108.0));
    assert_eq!(final_page.margin_right_pt, Some(54.0));
    assert_eq!(final_page.margin_top_pt, Some(72.0));
    assert_eq!(final_page.margin_bottom_pt, Some(36.0));
    assert!(final_page.landscape);
}

#[cfg(feature = "render")]
#[test]
fn legacy_doc_sepx_aligns_running_surface_distances_and_isolates_malformed_sections() {
    let section_cps = [0, 5, 10, 15];
    let mut first = Vec::new();
    first.extend_from_slice(&0xB017u16.to_le_bytes());
    first.extend_from_slice(&0u16.to_le_bytes());
    first.extend_from_slice(&0xB018u16.to_le_bytes());
    first.extend_from_slice(&31_680u16.to_le_bytes());
    let malformed = [0x17];
    let mut final_section = Vec::new();
    final_section.extend_from_slice(&0xB017u16.to_le_bytes());
    final_section.extend_from_slice(&2_000u16.to_le_bytes());
    final_section.extend_from_slice(&0xB018u16.to_le_bytes());
    final_section.extend_from_slice(&3_000u16.to_le_bytes());
    let sepx_grpprls = [
        first.as_slice(),
        malformed.as_slice(),
        final_section.as_slice(),
    ];
    let bytes =
        legacy_doc_with_section_page_grpprls("AAAAABBBBBCCCCC", &section_cps, &sepx_grpprls);

    let document = Document::open(&bytes).unwrap();
    let Backend::Doc(state) = &document.backend else {
        panic!("synthetic legacy document must use the DOC backend");
    };
    let hints = legacy_build_output_from_doc_state(state).running_surface_distances;

    assert_eq!(
        hints,
        vec![
            crate::model::RunningSurfaceDistanceHints {
                header_pt: Some(0.0),
                footer_pt: Some(1_584.0),
            },
            crate::model::RunningSurfaceDistanceHints::default(),
            crate::model::RunningSurfaceDistanceHints {
                header_pt: Some(100.0),
                footer_pt: Some(150.0),
            },
        ]
    );
}

#[test]
fn legacy_doc_sepx_preserves_title_page_state_in_source_order() {
    let section_cps = [0, 5, 10, 15];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    let mut second = first.clone();
    let mut final_section = first.clone();
    push_section_title_page(&mut first, 1);
    push_section_title_page(&mut first, 2);
    push_section_title_page(&mut second, 1);
    push_section_title_page(&mut second, 0);
    push_section_title_page(&mut final_section, 1);
    let sepx_grpprls = [
        first.as_slice(),
        second.as_slice(),
        final_section.as_slice(),
    ];
    let bytes =
        legacy_doc_with_section_page_grpprls("AAAAABBBBBCCCCC", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();
    let section_title_pages = model
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.title_page),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(section_title_pages, vec![true, false]);
    assert!(model.setup.title_page);

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        let document_xml = docx_part(&docx, "word/document.xml");
        assert_eq!(document_xml.matches("<w:titlePg/>").count(), 2);

        let reopened = Document::open(&docx).unwrap().model();
        let reopened_title_pages = reopened
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::SectionBreak(setup) => Some(setup.title_page),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(reopened_title_pages, section_title_pages);
        assert!(reopened.setup.title_page);
    }
}

#[test]
fn legacy_doc_sepx_preserves_single_section_title_page_state() {
    let section_cps = [0, 4];
    let mut only = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_title_page(&mut only, 1);
    let sepx_grpprls = [only.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("ONLY", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    assert!(model
        .blocks
        .iter()
        .all(|block| !matches!(block, Block::SectionBreak(_))));
    assert!(model.setup.title_page);

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        assert_eq!(
            docx_part(&docx, "word/document.xml")
                .matches("<w:titlePg/>")
                .count(),
            1
        );
        assert!(Document::open(&docx).unwrap().model().setup.title_page);
    }
}

#[test]
fn legacy_doc_sepx_preserves_page_number_state_in_source_order() {
    let section_cps = [0, 5, 10, 15];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    let mut second = first.clone();
    let mut final_section = first.clone();

    push_section_page_number_format(&mut first, 0x01);
    push_section_page_number_format(&mut first, 0x3C);
    push_section_page_number_restart(&mut first, 1);
    push_section_page_number_start97(&mut first, 4);
    push_section_page_number_start(&mut first, 70_000);
    push_section_page_number_start(&mut first, u32::MAX);
    push_section_page_number_restart(&mut first, 2);

    push_section_page_number_format(&mut second, 0x39);
    push_section_page_number_restart(&mut second, 1);
    push_section_page_number_start97(&mut second, 9);
    push_section_page_number_restart(&mut second, 0);

    push_section_page_number_format(&mut final_section, 0x17);
    push_section_page_number_restart(&mut final_section, 1);

    let sepx_grpprls = [
        first.as_slice(),
        second.as_slice(),
        final_section.as_slice(),
    ];
    let bytes =
        legacy_doc_with_section_page_grpprls("AAAAABBBBBCCCCC", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();
    let section_page_numbers = model
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::SectionBreak(setup) => Some((setup.page_number_start, setup.page_number_format)),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(
        section_page_numbers,
        vec![
            (Some(70_000), Some(PageNumberFormat::UpperRoman)),
            (None, Some(PageNumberFormat::NumberInDash)),
        ]
    );
    assert_eq!(model.setup.page_number_start, Some(1));
    assert_eq!(
        model.setup.page_number_format,
        Some(PageNumberFormat::Decimal)
    );

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        let document_xml = docx_part(&docx, "word/document.xml");
        assert!(document_xml.contains(r#"<w:pgNumType w:start="70000" w:fmt="upperRoman"/>"#));
        assert!(document_xml.contains(r#"<w:pgNumType w:fmt="numberInDash"/>"#));
        assert!(document_xml.contains(r#"<w:pgNumType w:start="1" w:fmt="decimal"/>"#));

        let reopened = Document::open(&docx).unwrap();
        let reopened_model = reopened.model();
        let reopened_page_numbers = reopened_model
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::SectionBreak(setup) => {
                    Some((setup.page_number_start, setup.page_number_format))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(reopened_page_numbers, section_page_numbers);
        assert_eq!(
            reopened_model.setup.page_number_start,
            model.setup.page_number_start
        );
        assert_eq!(
            reopened_model.setup.page_number_format,
            model.setup.page_number_format
        );
    }
}

#[test]
fn legacy_doc_sepx_preserves_single_section_page_number_state() {
    let section_cps = [0, 4];
    let mut only = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_page_number_format(&mut only, 0x16);
    push_section_page_number_restart(&mut only, 1);
    push_section_page_number_start97(&mut only, 0);
    let sepx_grpprls = [only.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("ONLY", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    assert!(model
        .blocks
        .iter()
        .all(|block| !matches!(block, Block::SectionBreak(_))));
    assert_eq!(model.setup.page_number_start, Some(1));
    assert_eq!(
        model.setup.page_number_format,
        Some(PageNumberFormat::DecimalZero)
    );

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        assert!(docx_part(&docx, "word/document.xml")
            .contains(r#"<w:pgNumType w:start="1" w:fmt="decimalZero"/>"#));
        let reopened = Document::open(&docx).unwrap();
        assert_eq!(reopened.model().setup.page_number_start, Some(1));
        assert_eq!(
            reopened.model().setup.page_number_format,
            Some(PageNumberFormat::DecimalZero)
        );
    }
}

#[test]
fn legacy_doc_sepx_preserves_document_grid_state_in_source_order() {
    let section_cps = [0, 5, 10, 15];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    let mut disabled = first.clone();
    let mut final_section = first.clone();

    push_section_document_grid_mode(&mut first, 1);
    push_section_document_grid_line_pitch(&mut first, 360);
    push_section_document_grid_character_space(&mut first, 40_960);

    push_section_document_grid_mode(&mut disabled, 1);
    push_section_document_grid_line_pitch(&mut disabled, 480);
    push_section_document_grid_mode(&mut disabled, 0);

    push_section_document_grid_mode(&mut final_section, 3);
    push_section_document_grid_line_pitch(&mut final_section, 720);
    push_section_document_grid_character_space(&mut final_section, 20_480);
    push_section_document_grid_character_space(&mut final_section, -4_096);

    let sepx_grpprls = [
        first.as_slice(),
        disabled.as_slice(),
        final_section.as_slice(),
    ];
    let bytes =
        legacy_doc_with_section_page_grpprls("AAAAABBBBBCCCCC", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();
    let section_grids = model
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.doc_grid),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(
        section_grids,
        vec![
            Some(DocGrid {
                grid_type: DocGridType::LinesAndChars,
                line_pitch: Some(360),
                character_space: Some(40_960),
            }),
            None,
        ]
    );
    assert_eq!(
        model.setup.doc_grid,
        Some(DocGrid {
            grid_type: DocGridType::SnapToChars,
            line_pitch: Some(720),
            character_space: None,
        })
    );

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        let document_xml = docx_part(&docx, "word/document.xml");
        assert_eq!(document_xml.matches("<w:docGrid").count(), 2);
        assert!(document_xml.contains(
            r#"<w:docGrid w:type="linesAndChars" w:linePitch="360" w:charSpace="40960"/>"#
        ));
        assert!(document_xml.contains(r#"<w:docGrid w:type="snapToChars" w:linePitch="720"/>"#));

        let reopened = Document::open(&docx).unwrap();
        let reopened_model = reopened.model();
        let reopened_section_grids = reopened_model
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::SectionBreak(setup) => Some(setup.doc_grid),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(reopened_section_grids, section_grids);
        assert_eq!(reopened_model.setup.doc_grid, model.setup.doc_grid);
    }
}

#[test]
fn legacy_doc_sepx_preserves_single_section_line_grid() {
    let section_cps = [0, 4];
    let mut only = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_document_grid_mode(&mut only, 2);
    push_section_document_grid_line_pitch(&mut only, 480);
    let sepx_grpprls = [only.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("ONLY", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();
    let expected = Some(DocGrid {
        grid_type: DocGridType::Lines,
        line_pitch: Some(480),
        character_space: None,
    });

    assert!(model
        .blocks
        .iter()
        .all(|block| !matches!(block, Block::SectionBreak(_))));
    assert_eq!(model.setup.doc_grid, expected);

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        assert!(docx_part(&docx, "word/document.xml")
            .contains(r#"<w:docGrid w:type="lines" w:linePitch="480"/>"#));
        assert_eq!(
            Document::open(&docx).unwrap().model().setup.doc_grid,
            expected
        );
    }
}

#[test]
fn legacy_doc_sepx_preserves_all_section_text_directions() {
    let section_cps = [0, 5, 10, 15, 20, 25, 30];
    let expected = [
        TextDirection::LeftToRightTopToBottom,
        TextDirection::TopToBottomRightToLeft,
        TextDirection::BottomToTopLeftToRight,
        TextDirection::TopToBottomRightToLeftVertical,
        TextDirection::LeftToRightTopToBottomVertical,
        TextDirection::TopToBottomLeftToRightVertical,
    ];
    let mut sections = Vec::new();
    for text_flow in 0..=5 {
        let mut section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
        push_section_text_direction(&mut section, text_flow);
        sections.push(section);
    }
    let sepx_grpprls = sections.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let bytes = legacy_doc_with_section_page_grpprls(
        "AAAAABBBBBCCCCCDDDDDEEEEEFFFFF",
        &section_cps,
        &sepx_grpprls,
    );

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();
    let section_directions = model
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.text_direction),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(
        section_directions,
        expected[..5].iter().copied().map(Some).collect::<Vec<_>>()
    );
    assert_eq!(model.setup.text_direction, Some(expected[5]));

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        let document_xml = docx_part(&docx, "word/document.xml");
        for value in ["lrTb", "tbRl", "btLr", "tbRlV", "lrTbV", "tbLrV"] {
            assert!(
                document_xml.contains(&format!(r#"<w:textDirection w:val="{value}"/>"#)),
                "missing text direction {value}: {document_xml}"
            );
        }

        let reopened = Document::open(&docx).unwrap().model();
        let reopened_directions = reopened
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::SectionBreak(setup) => Some(setup.text_direction),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(reopened_directions, section_directions);
        assert_eq!(reopened.setup.text_direction, model.setup.text_direction);
    }
}

#[test]
fn legacy_doc_sepx_preserves_single_section_text_direction() {
    let section_cps = [0, 4];
    let mut only = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_text_direction(&mut only, 3);
    push_section_text_direction(&mut only, 7);
    let sepx_grpprls = [only.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("ONLY", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();
    let expected = Some(TextDirection::TopToBottomRightToLeftVertical);

    assert!(model
        .blocks
        .iter()
        .all(|block| !matches!(block, Block::SectionBreak(_))));
    assert_eq!(model.setup.text_direction, expected);

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        assert!(
            docx_part(&docx, "word/document.xml").contains(r#"<w:textDirection w:val="tbRlV"/>"#)
        );
        assert_eq!(
            Document::open(&docx).unwrap().model().setup.text_direction,
            expected
        );
    }
}

#[test]
fn legacy_doc_sepx_preserves_equal_width_section_columns() {
    let section_cps = [0, 5, 10, 15];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    let mut unequal = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    let mut final_section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut first, 1);
    push_section_column_count(&mut unequal, 2);
    push_section_evenly_spaced(&mut unequal, 0);
    push_section_column_count(&mut final_section, 43);
    let sepx_grpprls = [
        first.as_slice(),
        unequal.as_slice(),
        final_section.as_slice(),
    ];
    let bytes =
        legacy_doc_with_section_page_grpprls("AAAAABBBBBCCCCC", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();
    let section_columns = model
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.columns),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(section_columns, vec![Some(2), None]);
    assert_eq!(model.setup.columns, Some(44));

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        let document_xml = docx_part(&docx, "word/document.xml");
        assert_eq!(document_xml.matches("<w:cols").count(), 2);
        let first_columns = document_xml
            .find(r#"<w:cols w:num="2"/>"#)
            .expect("first section columns");
        let final_columns = document_xml
            .find(r#"<w:cols w:num="44"/>"#)
            .expect("final section columns");
        assert!(
            first_columns < final_columns,
            "column counts must preserve section order: {document_xml}"
        );

        let reopened = Document::open(&docx).unwrap();
        let reopened_model = reopened.model();
        let reopened_section_columns = reopened_model
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::SectionBreak(setup) => Some(setup.columns),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(reopened_section_columns, section_columns);
        assert_eq!(reopened_model.setup.columns, Some(44));
    }
}

#[test]
fn legacy_doc_sepx_preserves_complete_unequal_section_column_counts() {
    let section_cps = [0, 5, 10];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut first, 1);
    push_section_column_width(&mut first, 0, 2_000);
    push_section_column_custom_spacing(&mut first, 0, 400);
    push_section_column_width(&mut first, 1, 4_000);
    push_section_evenly_spaced(&mut first, 0);

    let mut final_section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut final_section, 2);
    for (index, width) in [(0, 1_500), (1, 2_500), (2, 3_500)] {
        push_section_column_width(&mut final_section, index, width);
    }
    push_section_evenly_spaced(&mut final_section, 0);

    let bytes = legacy_doc_with_section_page_grpprls(
        "FIRSTFINAL",
        &section_cps,
        &[first.as_slice(), final_section.as_slice()],
    );
    let model = Document::open(&bytes).unwrap().model();
    let first_columns = model
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.columns),
            _ => None,
        })
        .expect("section boundary");

    assert_eq!(first_columns, Some(2));
    assert_eq!(model.setup.columns, Some(3));
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_to_docx_preserves_private_unequal_column_semantics() {
    let text = "CUSTOM";
    let section_cps = [0, text.encode_utf16().count() as u32];
    let mut section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut section, 1);
    push_section_column_width(&mut section, 0, 2_000);
    push_section_column_custom_spacing(&mut section, 0, 400);
    push_section_column_width(&mut section, 1, 4_000);
    push_section_evenly_spaced(&mut section, 0);
    push_section_column_separator(&mut section, 1);
    push_section_column_rtl(&mut section, 1);
    let document = Document::open(&legacy_doc_with_section_page_grpprls(
        text,
        &section_cps,
        &[section.as_slice()],
    ))
    .unwrap();

    let converted = document.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    assert!(
        document_xml.contains(
            r#"<w:cols w:num="2" w:equalWidth="0" w:sep="1"><w:col w:w="2000" w:space="400"/><w:col w:w="4000"/></w:cols>"#
        ),
        "custom legacy column geometry was not preserved: {document_xml}"
    );
    assert!(
        document_xml.contains("<w:bidi/>"),
        "legacy section bidi was not preserved: {document_xml}"
    );
    assert_eq!(converted, document.to_docx());

    let reopened = Document::open(&converted).unwrap();
    assert_eq!(reopened.model().setup.columns, Some(2));
    #[cfg(feature = "render")]
    reopened.with_render_model_and_hints(|_, hints| {
        let layout = hints
            .final_section_column_layout
            .expect("converted custom column geometry");
        assert_eq!(layout.columns[0].width_pt, 100.0);
        assert_eq!(layout.columns[0].space_after_pt, 20.0);
        assert_eq!(layout.columns[1].width_pt, 200.0);
        assert!(hints.final_section_column_separator);
        assert!(hints.final_section_column_rtl);
    });

    let model_only = write_docx(&document.model());
    let model_only_xml = docx_part(&model_only, "word/document.xml");
    assert!(model_only_xml.contains(r#"<w:cols w:num="2"/>"#));
    assert!(!model_only_xml.contains("w:equalWidth"));
    assert!(!model_only_xml.contains("<w:bidi/>"));
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_to_docx_preserves_equal_column_hints_by_section() {
    let section_cps = [0, 5, 10];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut first, 1);
    push_section_column_spacing(&mut first, 720);
    push_section_column_separator(&mut first, 1);
    push_section_column_rtl(&mut first, 1);

    let mut final_section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut final_section, 2);
    push_section_column_spacing(&mut final_section, 0);

    let document = Document::open(&legacy_doc_with_section_page_grpprls(
        "FIRSTFINAL",
        &section_cps,
        &[first.as_slice(), final_section.as_slice()],
    ))
    .unwrap();
    let converted = document.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    let first_columns = document_xml
        .find(r#"<w:cols w:num="2" w:space="720" w:sep="1"/>"#)
        .expect("ending-section equal columns");
    let final_columns = document_xml
        .find(r#"<w:cols w:num="3" w:space="0"/>"#)
        .expect("final-section equal columns");
    assert!(first_columns < final_columns, "{document_xml}");
    assert_eq!(document_xml.matches("<w:bidi/>").count(), 1);

    #[cfg(feature = "render")]
    Document::open(&converted)
        .unwrap()
        .with_render_model_and_hints(|model, hints| {
            let boundary = model
                .blocks
                .iter()
                .position(|block| matches!(block, Block::SectionBreak(_)))
                .expect("converted section boundary");
            assert_eq!(hints.section_column_gap_pt[boundary], Some(36.0));
            assert!(hints.section_column_separators[boundary]);
            assert!(hints.section_column_rtl[boundary]);
            assert_eq!(hints.final_section_column_gap_pt, Some(0.0));
            assert!(!hints.final_section_column_separator);
            assert!(!hints.final_section_column_rtl);
        });
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_aligns_unequal_column_geometry_and_isolates_malformed_sepx() {
    let section_cps = [0, 5, 10, 15];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut first, 1);
    push_section_column_width(&mut first, 0, 2_000);
    push_section_column_custom_spacing(&mut first, 0, 400);
    push_section_column_width(&mut first, 1, 4_000);
    push_section_evenly_spaced(&mut first, 0);
    let malformed = [0x03];
    let mut final_section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut final_section, 1);
    push_section_column_width(&mut final_section, 0, 3_000);
    push_section_column_custom_spacing(&mut final_section, 0, 200);
    push_section_column_width(&mut final_section, 1, 5_000);
    push_section_evenly_spaced(&mut final_section, 0);

    let bytes = legacy_doc_with_section_page_grpprls(
        "AAAAABBBBBCCCCC",
        &section_cps,
        &[
            first.as_slice(),
            malformed.as_slice(),
            final_section.as_slice(),
        ],
    );
    let document = Document::open(&bytes).unwrap();

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 5);
        assert!(hints.section_column_layouts[0].is_none());
        let first_layout = hints.section_column_layouts[1]
            .as_ref()
            .expect("first ending-section geometry");
        assert_eq!(first_layout.columns[0].width_pt, 100.0);
        assert_eq!(first_layout.columns[0].space_after_pt, 20.0);
        assert_eq!(first_layout.columns[1].width_pt, 200.0);
        assert!(hints.section_column_layouts[2].is_none());
        assert!(hints.section_column_layouts[3].is_none());
        assert!(hints.section_column_layouts[4].is_none());

        let final_layout = hints
            .final_section_column_layout
            .expect("final-section geometry");
        assert_eq!(final_layout.columns[0].width_pt, 150.0);
        assert_eq!(final_layout.columns[0].space_after_pt, 10.0);
        assert_eq!(final_layout.columns[1].width_pt, 250.0);
    });
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_unequal_columns_change_preview_pdf_deterministically() {
    let text = "left column\u{000e}right column\r";
    let section_cps = [0, text.encode_utf16().count() as u32];
    let custom_document = |first_width, second_width| {
        let mut section = section_page_grpprl(4_400, 3_000, 400, 400, 400, 400, false);
        push_section_column_count(&mut section, 1);
        push_section_column_width(&mut section, 0, first_width);
        push_section_column_custom_spacing(&mut section, 0, 400);
        push_section_column_width(&mut section, 1, second_width);
        push_section_evenly_spaced(&mut section, 0);
        Document::open(&legacy_doc_with_section_page_grpprls(
            text,
            &section_cps,
            &[section.as_slice()],
        ))
        .unwrap()
    };
    let first_wide = custom_document(2_000, 1_200);
    let second_wide = custom_document(1_200, 2_000);
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    assert_eq!(first_wide.model(), second_wide.model());
    let first_pdf = first_wide.try_to_pdf_with_fonts(&fonts).unwrap();
    let second_pdf = second_wide.try_to_pdf_with_fonts(&fonts).unwrap();
    assert!(first_pdf.starts_with(b"%PDF-"));
    assert_ne!(first_pdf, second_pdf);
    assert_eq!(first_pdf, first_wide.try_to_pdf_with_fonts(&fonts).unwrap());
    assert_eq!(
        first_wide.layout_pages_with_fonts(&fonts).unwrap(),
        first_wide.layout_pages_with_fonts(&fonts).unwrap()
    );
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_aligns_column_separators_and_isolates_malformed_sepx() {
    let section_cps = [0, 5, 10, 15];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut first, 1);
    push_section_column_separator(&mut first, 1);
    let malformed = [0x03];
    let mut final_section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut final_section, 1);
    push_section_column_separator(&mut final_section, 1);
    let document = Document::open(&legacy_doc_with_section_page_grpprls(
        "AAAAABBBBBCCCCC",
        &section_cps,
        &[
            first.as_slice(),
            malformed.as_slice(),
            final_section.as_slice(),
        ],
    ))
    .unwrap();

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 5);
        assert_eq!(
            hints.section_column_separators,
            &[false, true, false, false, false]
        );
        assert!(hints.final_section_column_separator);
    });
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_column_separator_changes_pdf_without_layout_change() {
    let text = "legacy separator";
    let section_cps = [0, text.encode_utf16().count() as u32];
    let document = |separator| {
        let mut section = section_page_grpprl(4_400, 3_000, 400, 400, 400, 400, false);
        push_section_column_count(&mut section, 1);
        if separator {
            push_section_column_separator(&mut section, 1);
        }
        Document::open(&legacy_doc_with_section_page_grpprls(
            text,
            &section_cps,
            &[section.as_slice()],
        ))
        .unwrap()
    };
    let baseline = document(false);
    let separated = document(true);
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    assert_eq!(baseline.model(), separated.model());
    assert_eq!(
        baseline.layout_pages_with_fonts(&fonts).unwrap(),
        separated.layout_pages_with_fonts(&fonts).unwrap()
    );
    separated.with_render_model_and_hints(|_, hints| {
        assert!(hints.final_section_column_separator);
    });
    let baseline_pdf = baseline.try_to_pdf_with_fonts(&fonts).unwrap();
    let separated_pdf = separated.try_to_pdf_with_fonts(&fonts).unwrap();
    assert_ne!(baseline_pdf, separated_pdf);
    assert_eq!(
        separated_pdf,
        separated.try_to_pdf_with_fonts(&fonts).unwrap()
    );
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_aligns_rtl_columns_and_isolates_malformed_sepx() {
    let section_cps = [0, 5, 10, 15];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut first, 1);
    push_section_column_rtl(&mut first, 1);
    let malformed = [0x03];
    let mut final_section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut final_section, 1);
    push_section_column_rtl(&mut final_section, 1);
    let document = Document::open(&legacy_doc_with_section_page_grpprls(
        "AAAAABBBBBCCCCC",
        &section_cps,
        &[
            first.as_slice(),
            malformed.as_slice(),
            final_section.as_slice(),
        ],
    ))
    .unwrap();

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 5);
        assert_eq!(
            hints.section_column_rtl,
            &[false, true, false, false, false]
        );
        assert!(hints.final_section_column_rtl);
    });
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_rtl_section_populates_columns_from_right_without_layout_change() {
    let text = "legacy right-to-left columns";
    let section_cps = [0, text.encode_utf16().count() as u32];
    let document = |rtl| {
        let mut section = section_page_grpprl(4_400, 3_000, 400, 400, 400, 400, false);
        push_section_column_count(&mut section, 1);
        if rtl {
            push_section_column_rtl(&mut section, 1);
        }
        Document::open(&legacy_doc_with_section_page_grpprls(
            text,
            &section_cps,
            &[section.as_slice()],
        ))
        .unwrap()
    };
    let ltr = document(false);
    let rtl = document(true);
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    assert_eq!(ltr.model(), rtl.model());
    assert_eq!(
        ltr.layout_pages_with_fonts(&fonts).unwrap(),
        rtl.layout_pages_with_fonts(&fonts).unwrap()
    );
    rtl.with_render_model_and_hints(|_, hints| assert!(hints.final_section_column_rtl));
    let ltr_pdf = ltr.try_to_pdf_with_fonts(&fonts).unwrap();
    let rtl_pdf = rtl.try_to_pdf_with_fonts(&fonts).unwrap();
    assert_ne!(ltr_pdf, rtl_pdf);
    assert_eq!(rtl_pdf, rtl.try_to_pdf_with_fonts(&fonts).unwrap());
}

#[test]
fn legacy_doc_sepx_preserves_single_section_columns() {
    let section_cps = [0, 4];
    let mut only = section_page_grpprl(11_520, 16_560, 1_200, 1_600, 800, 1_000, false);
    push_section_column_count(&mut only, 2);
    let sepx_grpprls = [only.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("ONLY", &section_cps, &sepx_grpprls);

    let model = Document::open(&bytes).unwrap().model();

    assert!(model
        .blocks
        .iter()
        .all(|block| !matches!(block, Block::SectionBreak(_))));
    assert_eq!(model.setup.columns, Some(3));
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_section_columns_change_preview_flow() {
    let text = (0..8)
        .map(|index| format!("line {index}\r"))
        .collect::<String>();
    let section_cps = [0, text.encode_utf16().count() as u32];
    let single = section_page_grpprl(
        4_400,
        legacy_five_line_column_page_height_twips(),
        400,
        400,
        400,
        400,
        false,
    );
    let mut double = single.clone();
    push_section_column_count(&mut double, 1);
    let single_grpprls = [single.as_slice()];
    let double_grpprls = [double.as_slice()];
    let single_bytes = legacy_doc_with_section_page_grpprls(&text, &section_cps, &single_grpprls);
    let double_bytes = legacy_doc_with_section_page_grpprls(&text, &section_cps, &double_grpprls);
    let single_model = Document::open(&single_bytes).unwrap().model();
    let double_model = Document::open(&double_bytes).unwrap().model();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    let single_layout = layout_pages_with_fonts(&single_model, &fonts).unwrap();
    let double_layout = layout_pages_with_fonts(&double_model, &fonts).unwrap();

    assert_eq!(single_model.blocks.len(), 8);
    assert_eq!(double_model.blocks.len(), 8);
    assert_eq!(single_model.setup.columns, None);
    assert_eq!(double_model.setup.columns, Some(2));
    assert!(
        double_layout.pages < single_layout.pages,
        "recovered equal-width columns must alter page flow: single={single_layout:?}, double={double_layout:?}"
    );
    assert_eq!(single_layout.block_pages.last(), Some(&Some(2)));
    assert_eq!(double_layout.block_pages.last(), Some(&Some(1)));
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_section_column_spacing_reaches_preview_hints_and_flow() {
    let section_cps = [0, 5, 10];
    let mut first = section_page_grpprl(4_400, 2_000, 400, 400, 400, 400, false);
    push_section_column_count(&mut first, 1);
    push_section_column_spacing(&mut first, 800);
    let mut final_section = first.clone();
    push_section_column_spacing(&mut final_section, 200);
    let sepx_grpprls = [first.as_slice(), final_section.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("FIRSTFINAL", &section_cps, &sepx_grpprls);
    let document = Document::open(&bytes).unwrap();

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 3);
        assert_eq!(hints.section_column_gap_pt, &[None, Some(40.0), None]);
        assert_eq!(hints.final_section_column_gap_pt, Some(10.0));
    });

    let text = "alpha beta gamma delta epsilon zeta eta theta iota kappa lambda mu nu xi \
        omicron pi rho sigma tau upsilon phi chi psi omega";
    let section_cps = [0, text.encode_utf16().count() as u32];
    let mut section = section_page_grpprl(4_400, 2_000, 400, 400, 400, 400, false);
    push_section_column_count(&mut section, 1);
    push_section_column_spacing(&mut section, 2_000);
    let section_grpprls = [section.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls(text, &section_cps, &section_grpprls);
    let document = Document::open(&bytes).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    let model_only = layout_pages_with_fonts(&document.model(), &fonts).unwrap();
    let opened = document.layout_pages_with_fonts(&fonts).unwrap();
    assert!(
        opened.pages > model_only.pages,
        "explicit legacy spacing must narrow equal columns: model={model_only:?}, opened={opened:?}"
    );
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_section_columns_switch_at_section_boundary() {
    let first_text = (0..8)
        .map(|index| format!("first {index}\r"))
        .collect::<String>();
    let final_text = (0..8)
        .map(|index| format!("final {index}\r"))
        .collect::<String>();
    let text = format!("{first_text}{final_text}");
    let section_cps = [
        0,
        first_text.encode_utf16().count() as u32,
        text.encode_utf16().count() as u32,
    ];
    let height = legacy_five_line_column_page_height_twips();
    let mut first = section_page_grpprl(4_400, height, 400, 400, 400, 400, false);
    push_section_column_count(&mut first, 1);
    let final_section = section_page_grpprl(4_400, height, 400, 400, 400, 400, false);
    let sepx_grpprls = [first.as_slice(), final_section.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls(&text, &section_cps, &sepx_grpprls);
    let model = Document::open(&bytes).unwrap().model();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    let layout = layout_pages_with_fonts(&model, &fonts).unwrap();

    assert_eq!(model.blocks.len(), 17);
    let Block::SectionBreak(first_setup) = &model.blocks[8] else {
        panic!("expected section boundary");
    };
    assert_eq!(first_setup.columns, Some(2));
    assert_eq!(model.setup.columns, None);
    assert_eq!(layout.pages, 3);
    assert_eq!(layout.block_pages[7], Some(1));
    assert_eq!(layout.block_pages[8], Some(2));
    assert_eq!(layout.block_pages[9], Some(2));
    assert_eq!(layout.block_pages[16], Some(3));
}

#[test]
fn legacy_doc_malformed_column_sepx_does_not_harm_neighbor() {
    let section_cps = [0, 5, 10];
    let mut malformed = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut malformed, 1);
    malformed.push(0xFF);
    let mut valid = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_column_count(&mut valid, 3);
    let sepx_grpprls = [malformed.as_slice(), valid.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("FIRSTFINAL", &section_cps, &sepx_grpprls);

    let model = Document::open(&bytes).unwrap().model();
    let first_columns = model
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.columns),
            _ => None,
        })
        .expect("section boundary");

    assert_eq!(first_columns, None);
    assert_eq!(model.setup.columns, Some(4));
}

#[test]
fn legacy_doc_sepx_preserves_even_and_odd_section_breaks() {
    let section_cps = [0, 5, 10, 15];
    let mut first = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    let mut second = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    let mut final_section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_break_kind(&mut first, 0x03);
    push_section_break_kind(&mut second, 0x04);
    push_section_break_kind(&mut final_section, 0x02);
    let sepx_grpprls = [
        first.as_slice(),
        second.as_slice(),
        final_section.as_slice(),
    ];
    let bytes =
        legacy_doc_with_section_page_grpprls("AAAAABBBBBCCCCC", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let kinds = doc
        .model()
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::SectionBreak(setup) => setup.section_break,
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        kinds,
        vec![SectionBreakKind::EvenPage, SectionBreakKind::OddPage]
    );

    #[cfg(feature = "render")]
    {
        let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
        let model = doc.model();
        let layout = layout_pages_with_fonts(&model, &fonts).expect("layout legacy DOC");
        let section_break_pages = model
            .blocks
            .iter()
            .zip(&layout.block_pages)
            .filter_map(|(block, page)| match block {
                Block::SectionBreak(setup) => setup.section_break.map(|kind| (kind, *page)),
                _ => None,
            })
            .collect::<Vec<_>>();

        assert_eq!(layout.pages, 3);
        assert_eq!(
            section_break_pages,
            vec![
                (SectionBreakKind::EvenPage, Some(2)),
                (SectionBreakKind::OddPage, Some(3))
            ]
        );
    }

    #[cfg(feature = "docx")]
    {
        let docx = doc.to_docx();
        let document_xml = docx_part(&docx, "word/document.xml");
        let even = document_xml
            .find(r#"<w:type w:val="evenPage"/>"#)
            .expect("even-page section mark");
        let odd = document_xml
            .find(r#"<w:type w:val="oddPage"/>"#)
            .expect("odd-page section mark");
        assert!(even < odd, "section marks must preserve source order");

        let reopened = Document::open(&docx).unwrap();
        let reopened_kinds = reopened
            .model()
            .blocks
            .iter()
            .filter_map(|block| match block {
                Block::SectionBreak(setup) => setup.section_break,
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(reopened_kinds, kinds);
    }
}

#[test]
fn legacy_doc_malformed_sepx_defaults_its_break_without_harming_neighbor() {
    let section_cps = [0, 5, 10, 15];
    let mut malformed = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_break_kind(&mut malformed, 0x03);
    malformed.push(0xFF);
    let mut valid = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    push_section_break_kind(&mut valid, 0x04);
    let final_section = section_page_grpprl(12_240, 15_840, 1_440, 1_440, 1_440, 1_440, false);
    let sepx_grpprls = [
        malformed.as_slice(),
        valid.as_slice(),
        final_section.as_slice(),
    ];
    let bytes =
        legacy_doc_with_section_page_grpprls("AAAAABBBBBCCCCC", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let kinds = doc
        .model()
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::SectionBreak(setup) => setup.section_break,
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(
        kinds,
        vec![SectionBreakKind::NextPage, SectionBreakKind::OddPage]
    );
}

#[test]
fn legacy_doc_sepx_preserves_single_section_page_geometry() {
    let section_cps = [0, 4];
    let only = section_page_grpprl(11_520, 16_560, 1_200, 1_600, 800, 1_000, false);
    let sepx_grpprls = [only.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("ONLY", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    assert!(model
        .blocks
        .iter()
        .all(|block| !matches!(block, Block::SectionBreak(_))));
    assert_eq!(model.setup.page.width_pt, 576.0);
    assert_eq!(model.setup.page.height_pt, 828.0);
    assert_eq!(model.setup.page.margin_left_pt, Some(60.0));
    assert_eq!(model.setup.page.margin_right_pt, Some(80.0));
    assert_eq!(model.setup.page.margin_top_pt, Some(40.0));
    assert_eq!(model.setup.page.margin_bottom_pt, Some(50.0));
    assert!(!model.setup.page.landscape);
}

#[test]
fn legacy_doc_malformed_sepx_falls_back_per_section() {
    let section_cps = [0, 5, 10];
    let mut malformed = section_page_grpprl(12_240, 15_840, 1_440, 1_800, 720, 900, false);
    malformed.push(0xFF);
    let valid = section_page_grpprl(15_840, 12_240, 2_160, 1_080, 1_440, 720, true);
    let sepx_grpprls = [malformed.as_slice(), valid.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("FIRSTFINAL", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();
    let first_page = model
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.page),
            _ => None,
        })
        .expect("outer PlcfSed remains valid");

    assert_eq!(first_page.width_pt, 612.0);
    assert_eq!(first_page.height_pt, 792.0);
    assert_eq!(first_page.margin_left_pt, None);
    assert_eq!(first_page.margin_right_pt, None);
    assert_eq!(first_page.margin_top_pt, None);
    assert_eq!(first_page.margin_bottom_pt, None);
    assert!(!first_page.landscape);
    assert_eq!(model.setup.page.width_pt, 792.0);
    assert_eq!(model.setup.page.height_pt, 612.0);
    assert!(model.setup.page.landscape);
}

#[test]
fn legacy_doc_sepx_partial_geometry_uses_word_defaults() {
    let section_cps = [0, 4];
    let mut partial = Vec::new();
    partial.extend_from_slice(&0xB021u16.to_le_bytes());
    partial.extend_from_slice(&1_440u16.to_le_bytes());
    let sepx_grpprls = [partial.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("ONLY", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let page = doc.model().setup.page;

    assert_eq!(page.width_pt, 612.0);
    assert_eq!(page.height_pt, 792.0);
    assert_eq!(page.margin_left_pt, Some(72.0));
    assert!(!page.landscape);
}

#[test]
fn legacy_doc_plcfsed_clamps_final_cp_beyond_main_story() {
    let section_cps = [0, 5, 12];
    let first = section_page_grpprl(12_240, 15_840, 1_440, 1_800, 720, 900, false);
    let second = section_page_grpprl(15_840, 12_240, 2_160, 1_080, 1_440, 720, true);
    let sepx_grpprls = [first.as_slice(), second.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("FIRSTFINAL", &section_cps, &sepx_grpprls);

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    assert_eq!(
        model
            .blocks
            .iter()
            .filter(|block| matches!(block, Block::SectionBreak(_)))
            .count(),
        1
    );
    assert_eq!(model.setup.page.width_pt, 792.0);
    assert_eq!(model.setup.page.height_pt, 612.0);
    assert!(model.setup.page.landscape);
}

#[test]
fn legacy_doc_sections_preserve_unsplit_header_fallback() {
    let section_cps = [0, 5, 10];
    let first = section_page_grpprl(12_240, 15_840, 1_440, 1_800, 720, 900, false);
    let second = section_page_grpprl(15_840, 12_240, 2_160, 1_080, 1_440, 720, true);
    let sepx_grpprls = [first.as_slice(), second.as_slice()];
    let bytes = synth_doc_with_ccp_and_tables(
        "FIRSTFINALHEAD",
        "",
        0x00C1,
        0,
        0,
        [10, 0, 4, 0, 0, 0],
        SyntheticDocTables {
            plcf_sed_cps: Some(&section_cps),
            plcf_sed_sepx_grpprls: Some(&sepx_grpprls),
            ..SyntheticDocTables::default()
        },
    );

    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    let first_section = model
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup),
            _ => None,
        })
        .expect("legacy section boundary");
    assert_eq!(single_paragraph_text(&first_section.header), "HEAD");
    assert_eq!(single_paragraph_text(&model.setup.header), "HEAD");
    assert_eq!(model.setup.page.width_pt, 792.0);
    assert!(model.setup.page.landscape);

    #[cfg(feature = "docx")]
    {
        let reopened = Document::open(&doc.to_docx()).unwrap();
        let reopened_model = reopened.model();
        let reopened_first_section = reopened_model
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::SectionBreak(setup) => Some(setup),
                _ => None,
            })
            .expect("DOCX section boundary");
        assert_eq!(
            single_paragraph_text(&reopened_first_section.header),
            "HEAD"
        );
        assert_eq!(single_paragraph_text(&reopened_model.setup.header), "HEAD");
    }
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_sepx_page_geometry_roundtrips_through_docx() {
    let section_cps = [0, 5, 10];
    let first = section_page_grpprl(12_240, 15_840, 1_440, 1_800, 720, 900, false);
    let second = section_page_grpprl(15_840, 12_240, 2_160, 1_080, 1_440, 720, true);
    let sepx_grpprls = [first.as_slice(), second.as_slice()];
    let bytes = legacy_doc_with_section_page_grpprls("FIRSTFINAL", &section_cps, &sepx_grpprls);

    let legacy = Document::open(&bytes).unwrap();
    let docx = legacy.to_docx();
    let document_xml = docx_part(&docx, "word/document.xml");
    assert!(document_xml.contains(r#"<w:pgSz w:w="12240" w:h="15840"/>"#));
    assert!(document_xml.contains(r#"<w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>"#));

    let reopened = Document::open(&docx).unwrap();
    let reopened_model = reopened.model();
    let first_page = reopened_model
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.page),
            _ => None,
        })
        .expect("DOCX section boundary");
    assert_eq!(first_page.width_pt, 612.0);
    assert_eq!(first_page.height_pt, 792.0);
    assert_eq!(first_page.margin_left_pt, Some(72.0));
    assert_eq!(first_page.margin_right_pt, Some(90.0));
    assert_eq!(first_page.margin_top_pt, Some(36.0));
    assert_eq!(first_page.margin_bottom_pt, Some(45.0));
    assert!(!first_page.landscape);

    assert_eq!(reopened_model.setup.page.width_pt, 792.0);
    assert_eq!(reopened_model.setup.page.height_pt, 612.0);
    assert_eq!(reopened_model.setup.page.margin_left_pt, Some(108.0));
    assert_eq!(reopened_model.setup.page.margin_right_pt, Some(54.0));
    assert_eq!(reopened_model.setup.page.margin_top_pt, Some(72.0));
    assert_eq!(reopened_model.setup.page.margin_bottom_pt, Some(36.0));
    assert!(reopened_model.setup.page.landscape);
}

#[cfg(feature = "docx")]
#[test]
fn legacy_header_copied_into_every_section_is_saved_as_one_part() {
    // One header story without a section index, shown by both sections.
    let bytes = synth_doc_with_ccp_plcfhdd_and_plcfsed(
        "ABCDEabcdeHEAD",
        [10, 0, 4, 0, 0, 0],
        &[],
        &[0, 5, 10],
        None,
    );
    let doc = Document::open(&bytes).unwrap();
    assert_eq!(doc.header_text(), "HEAD");

    let converted = doc.to_docx();
    let parts = docx_running_parts(&converted);
    assert_eq!(parts.len(), 1, "{parts:?}");
    let document_xml = docx_part(&converted, "word/document.xml");
    assert_eq!(document_xml.matches("<w:headerReference").count(), 2);
    assert_eq!(
        Document::open(&converted).unwrap().text(),
        "ABCDE\nabcde\nHEAD"
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_plcfsed_sections_roundtrip_to_docx_sectpr_refs() {
    let bytes = two_section_legacy_header_footer_doc(None);
    let doc = Document::open(&bytes).unwrap();
    let docx = doc.to_docx();
    let document_xml = docx_part(&docx, "word/document.xml");

    assert_eq!(document_xml.matches("<w:sectPr").count(), 2);
    assert_eq!(
        document_xml
            .matches(r#"<w:headerReference w:type="default""#)
            .count(),
        2
    );
    assert!(
        document_xml.contains(r#"<w:type w:val="nextPage"/>"#),
        "legacy section break should serialize as nextPage: {document_xml}"
    );
    for marker in [
        "E0", "O0", "e0", "o0", "F0", "f0", "E1", "O1", "e1", "o1", "F1", "f1",
    ] {
        assert!(
            !document_xml.contains(&format!(">{marker}</w:t>")),
            "promoted running story {marker:?} leaked into the body: {document_xml}"
        );
    }

    let mut zip = zip::ZipArchive::new(Cursor::new(docx)).unwrap();
    let mut header_xml = Vec::new();
    for index in 0..zip.len() {
        let mut file = zip.by_index(index).unwrap();
        let name = file.name().unwrap().into_owned();
        if name.starts_with("word/header") && name.ends_with(".xml") {
            let mut body = String::new();
            file.read_to_string(&mut body).unwrap();
            header_xml.push(body);
        }
    }
    assert!(
        header_xml.iter().any(|xml| xml.contains(">O0<")),
        "first section odd header part missing: {header_xml:?}"
    );
    assert!(
        header_xml.iter().any(|xml| xml.contains(">O1<")),
        "final section odd header part missing: {header_xml:?}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_running_paragraph_column_breaks_roundtrip_to_docx() {
    let document = Document::open(&two_section_legacy_running_column_break_doc()).unwrap();
    let source_model = document.model();
    let converted = document.to_docx();
    assert_eq!(converted, document.to_docx());
    assert_eq!(document.model(), source_model);

    let document_xml = docx_part(&converted, "word/document.xml");
    let parts = docx_running_parts(&converted);
    assert_eq!(parts.len(), 12, "{parts:?}");
    for marker in [
        "E0", "O0", "e0", "o0", "F0", "f0", "E1", "O1", "e1", "o1", "F1", "f1",
    ] {
        assert!(!document_xml.contains(&format!(">{marker}A</w:t>")));
        let selected = parts
            .iter()
            .filter(|(_, xml)| xml.contains(&format!(">{marker}A</w:t>")))
            .collect::<Vec<_>>();
        assert_eq!(selected.len(), 1, "{marker}: {parts:?}");
        assert_eq!(
            selected[0].1.matches(r#"<w:br w:type="column"/>"#).count(),
            1,
            "{marker}: {}",
            selected[0].1
        );
        assert!(!selected[0].1.contains("<w:br/>"), "{}", selected[0].1);
    }

    let reopened = Document::open(&converted).unwrap();
    assert_eq!(reopened.to_docx(), converted);

    let model_only = write_docx(&source_model);
    let model_only_parts = docx_running_parts(&model_only);
    assert_eq!(model_only_parts.len(), 12, "{model_only_parts:?}");
    assert!(model_only_parts.iter().all(|(_, xml)| {
        !xml.contains(r#"<w:br w:type="column"/>"#) && xml.matches("<w:br/>").count() == 1
    }));
}

/// A `.doc` with an unused stream `Other`, and the offset and sector numbers of its
/// sector allocation table.
fn doc_with_another_stream(sectors: usize) -> (Vec<u8>, usize, [usize; 2]) {
    const SECTOR: usize = 4096;
    let text = "Letter text. ".repeat(700) + "\r";
    let mut file = cfb::CompoundFile::open(Cursor::new(synth_doc(&text, ""))).unwrap();
    file.create_stream("/\u{1}Other")
        .unwrap()
        .write_all(&vec![0xAB; sectors * SECTOR])
        .unwrap();
    file.flush().unwrap();
    let bytes = file.into_inner().into_inner();
    let fat = u32::from_le_bytes(bytes[76..80].try_into().unwrap()) as usize;
    let find = |start: &[u8]| {
        let mut sectors = bytes.chunks(SECTOR).skip(1);
        sectors
            .position(|sector| sector.starts_with(start))
            .unwrap()
    };
    let sectors = [find(&0xA5ECu16.to_le_bytes()), find(&[0xAB; SECTOR])];
    (bytes, (fat + 1) * SECTOR, sectors)
}

#[test]
fn a_doc_with_a_short_stream_is_refused_or_reported() {
    let (bytes, fat, [word, other]) = doc_with_another_stream(3);
    let document = Document::open(&bytes).unwrap();
    assert_eq!(document.content_warnings(), []);
    let end_after = |sector: usize| {
        let mut bytes = bytes.clone();
        bytes[fat + 4 * sector..][..4].copy_from_slice(&5000u32.to_le_bytes());
        Document::open(&bytes)
    };

    assert!(matches!(end_after(word), Err(Error::Cfb(_))));

    let damaged = end_after(other).unwrap();
    assert_eq!(damaged.text(), document.text());
    let warning = ContentWarning::DamagedStream {
        stream: "Other".to_string(),
    };
    assert!(warning.to_string().contains("its stream Other cannot"));
    assert_eq!(damaged.content_warnings(), [warning]);
    assert!(damaged
        .report()
        .to_json_with_content_warnings(&damaged.content_warnings())
        .contains(r#""kind":"DamagedStream","stream":"Other""#));
}

#[test]
fn a_doc_whose_directory_loses_a_stream_is_reported() {
    let (bytes, _, _) = doc_with_another_stream(3);
    let name: Vec<u8> = "\u{1}Other"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let entry = bytes.windows(name.len()).position(|w| w == name).unwrap();
    let directory = entry - entry % 4096;
    let id = ((entry - directory) / 128) as u32;
    let links = (directory..directory + 4096)
        .step_by(128)
        .flat_map(|entry| [entry + 68, entry + 72, entry + 76]);

    // The reserved value END_OF_CHAIN replaces the link to the stream.
    let mut lost = bytes.clone();
    for link in links.clone() {
        if bytes[link..link + 4] == id.to_le_bytes() {
            lost[link..link + 4].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
        }
    }
    assert_ne!(lost, bytes);
    assert_eq!(
        Document::open(&lost).unwrap().content_warnings(),
        [ContentWarning::DamagedStream {
            stream: "Other".to_string()
        }]
    );

    // The same value where there is nothing to link to loses nothing.
    let mut unused = bytes.clone();
    for link in [entry + 68, entry + 72] {
        if bytes[link..link + 4] == [0xFF; 4] {
            unused[link..link + 4].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
        }
    }
    assert_ne!(unused, bytes);
    assert_eq!(Document::open(&unused).unwrap().content_warnings(), []);
}

#[test]
fn a_doc_that_lists_an_allocation_sector_twice_is_refused() {
    // Large enough for a second allocation sector: a repeated sector 0 counts as
    // padding and is skipped.
    let (mut bytes, _, _) = doc_with_another_stream(1100);
    assert!(Document::open(&bytes).is_ok());
    let second = bytes[80..84].to_vec();
    assert_ne!(second, [0xFF; 4]);
    bytes[84..88].copy_from_slice(&second);
    let error = Document::open(&bytes).unwrap_err().to_string();
    assert!(error.contains("more than once"), "{error}");
}

/// Six sections and a header story without a usable index, which all sections show.
fn legacy_doc_with_a_header_for_all_sections() -> Vec<u8> {
    synth_doc_with_ccp_plcfhdd_and_plcfsed(
        "a\rb\rc\rd\re\rf\rLetterhead\r",
        [12, 0, 11, 0, 0, 0],
        &[0, 11],
        &[0, 2, 4, 6, 8, 10, 12],
        None,
    )
}

#[test]
fn legacy_sections_over_the_header_limit_are_reported() {
    use crate::model::{RepeatLimits, TEST_REPEAT_LIMITS};

    let bytes = legacy_doc_with_a_header_for_all_sections();
    let document = Document::open(&bytes).unwrap();
    let headers = |document: &Document| {
        let model = document.model();
        let mut headers: Vec<Vec<Block>> = Vec::new();
        for block in model.blocks {
            if let Block::SectionBreak(setup) = block {
                headers.push(setup.header);
            }
        }
        headers.push(model.setup.header);
        headers
    };
    let all = headers(&document);
    assert_eq!(all.len(), 6);
    assert!(all
        .iter()
        .all(|header| single_paragraph_text(header) == "Letterhead"));
    assert_eq!(document.content_warnings(), []);
    let text = document.text();

    let size = crate::util::debug_size(&all[0]);
    let before = TEST_REPEAT_LIMITS.replace(RepeatLimits {
        header_footer: 3 * size,
        pictures: usize::MAX,
        #[cfg(feature = "docx")]
        charts: usize::MAX,
    });
    let document = Document::open(&bytes).unwrap();
    let warnings = document.content_warnings();
    let limited = headers(&document);
    let kept = limited.iter().filter(|header| !header.is_empty()).count();
    assert!((2..=4).contains(&kept), "{kept}");
    assert_eq!(limited[..kept], all[..kept]);
    assert!(limited[kept..].iter().all(Vec::is_empty));
    assert_eq!(
        warnings,
        [ContentWarning::OmittedRepeatedHeadersFooters { sections: 6 - kept }]
    );
    assert_eq!(document.text(), text);
    #[cfg(feature = "docx")]
    assert_eq!(
        Document::open(&document.to_docx()).unwrap().main_text(),
        document.main_text()
    );
    #[cfg(feature = "render")]
    assert!(document.to_pdf().starts_with(b"%PDF"));
    TEST_REPEAT_LIMITS.set(before);
}

/// A `.doc` whose text shows the one picture of its `Data` stream for each U+0001. The
/// text ends with a header for all sections, `header_len` characters long.
fn legacy_doc_with_pictures(
    text: &str,
    header_len: u32,
    sections: Option<&[u32]>,
    picture_len: usize,
) -> Vec<u8> {
    let mut picture = tiny_png();
    picture.resize(picture_len.max(picture.len()), 0);
    let mut data = ((picture.len() + 8) as u32).to_le_bytes().to_vec();
    data.extend_from_slice(&[8, 0, 0, 0]);
    data.extend_from_slice(&picture);
    let len = text.encode_utf16().count() as u32;
    let runs = [SyntheticChpxRun {
        cp_lim: len,
        grpprl: [&[0x55, 0x08, 1][..], &[0x03, 0x6A, 0, 0, 0, 0]].concat(),
    }];
    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [len - header_len, 0, header_len, 0, 0, 0],
        SyntheticDocTables {
            chpx_runs: Some(&runs),
            plcf_sed_cps: sections,
            data: Some(&data),
            ..SyntheticDocTables::default()
        },
    )
}

/// Whether each picture in `blocks` has its bytes.
fn filled(blocks: &[Block]) -> Vec<bool> {
    let mut filled = Vec::new();
    crate::model::for_each_image_mut(&mut blocks.to_vec(), &mut |image| {
        filled.push(image.bytes.is_some());
    });
    filled
}

#[test]
fn legacy_pictures_over_the_repeat_limit_are_reported() {
    use crate::assemble::MODEL_BUILDS;
    use crate::model::{RepeatLimits, TEST_REPEAT_LIMITS};

    // A logo larger than the rest of the file keeps its bytes wherever it is shown.
    let bytes = legacy_doc_with_pictures("\u{1}\r\u{1}\u{1}\r\u{1}\u{1}\u{1}\r", 0, None, 1 << 20);
    let document = Document::open(&bytes).unwrap();
    let (warnings, built) = count_during(&MODEL_BUILDS, || document.content_warnings());
    assert_eq!(warnings, []);
    assert_eq!(built, 0);
    assert_eq!(filled(&document.model().blocks), [true; 6]);

    let before = TEST_REPEAT_LIMITS.get();
    TEST_REPEAT_LIMITS.set(RepeatLimits {
        pictures: (2 << 20) + 1,
        ..before
    });
    let document = Document::open(&bytes).unwrap();
    let warnings = document.content_warnings();
    let model = document.model();
    TEST_REPEAT_LIMITS.set(before);
    assert_eq!(warnings, [ContentWarning::OmittedPictures { count: 3 }]);
    assert_eq!(
        filled(&model.blocks),
        [true, true, true, false, false, false]
    );
}

#[test]
fn legacy_sections_over_the_picture_limit_keep_the_header_text() {
    use crate::model::{RepeatLimits, TEST_REPEAT_LIMITS};

    let bytes = legacy_doc_with_pictures("a\rb\rc\rd\rLogo\u{1}\r", 6, Some(&[0, 2, 4, 6, 8]), 0);
    let headers = |document: &Document| {
        let model = document.model();
        let sections = model.blocks.into_iter().filter_map(|block| match block {
            Block::SectionBreak(setup) => Some(setup.header),
            _ => None,
        });
        sections.chain([model.setup.header]).collect::<Vec<_>>()
    };
    let all = headers(&Document::open(&bytes).unwrap());
    assert_eq!(all.len(), 4);
    assert!(all.iter().all(|header| filled(header) == [true]));

    let before = TEST_REPEAT_LIMITS.get();
    TEST_REPEAT_LIMITS.set(RepeatLimits {
        pictures: tiny_png().len(),
        ..before
    });
    let document = Document::open(&bytes).unwrap();
    let warnings = document.content_warnings();
    let limited = headers(&document);
    TEST_REPEAT_LIMITS.set(before);
    assert_eq!(warnings, [ContentWarning::OmittedPictures { count: 2 }]);
    assert_eq!(
        limited.iter().map(|h| filled(h)).collect::<Vec<_>>(),
        [[true], [true], [false], [false]]
    );
    let text = |header: &Vec<Block>| match &header[..] {
        [Block::Paragraph(paragraph)] => paragraph.text(),
        other => panic!("{other:?}"),
    };
    assert!(limited.iter().all(|header| text(header) == "Logo"));
}

#[test]
fn legacy_doc_truncated_plcfsed_keeps_single_section_setup() {
    let bytes = two_section_legacy_header_footer_doc(Some(8));
    let doc = Document::open(&bytes).unwrap();
    let model = doc.model();

    assert_eq!(
        model
            .blocks
            .iter()
            .filter(|block| matches!(block, Block::SectionBreak(_)))
            .count(),
        0
    );
    assert_eq!(single_paragraph_text(&model.setup.header), "O0");
    assert_eq!(single_paragraph_text(&model.setup.even_header), "E0");
    assert_eq!(
        doc.header_footers()
            .iter()
            .filter(|record| record.section == Some(1))
            .count(),
        6
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_fresh_conversion_keeps_unselected_running_fallback_stories() {
    let bytes = two_section_legacy_header_footer_doc(Some(8));
    let doc = Document::open(&bytes).unwrap();
    let converted = doc.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    for marker in ["E0", "O0", "e0", "o0", "F0", "f0"] {
        assert!(
            !document_xml.contains(&format!(">{marker}</w:t>")),
            "promoted first-owner story {marker:?} leaked into the body: {document_xml}"
        );
    }
    for marker in ["E1", "O1", "e1", "o1", "F1", "f1"] {
        assert!(
            document_xml.contains(&format!(">{marker}</w:t>")),
            "unselected fallback story {marker:?} was dropped: {document_xml}"
        );
    }

    let running_parts = docx_running_parts(&converted);
    assert!(
        running_parts
            .iter()
            .any(|(_, xml)| xml.contains(">O0</w:t>")),
        "selected first-owner header missing: {running_parts:?}"
    );
    assert!(
        running_parts
            .iter()
            .all(|(_, xml)| !xml.contains(">O1</w:t>")),
        "unselected story was incorrectly promoted: {running_parts:?}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn docx_header_footer_parts_are_exposed_with_exact_kinds() {
    let model = DocBuilder::new()
        .header("DOCX HEAD")
        .footer("DOCX FOOT")
        .paragraph("Body")
        .build();
    let doc = Document::open(&write_docx(&model)).unwrap();

    let header_footers = doc.header_footers();
    assert_eq!(header_footers.len(), 2);
    assert_eq!(header_footers[0].id, "word/header1.xml#default");
    assert_eq!(header_footers[0].kind, HeaderFooterKind::Header);
    assert_eq!(header_footers[0].text, "DOCX HEAD");
    assert_eq!(header_footers[1].id, "word/footer1.xml#default");
    assert_eq!(header_footers[1].kind, HeaderFooterKind::Footer);
    assert_eq!(header_footers[1].text, "DOCX FOOT");
}

#[test]
fn refuses_encrypted_document() {
    // fEncrypted = bit 8 (0x0100); fObfuscated = bit 15 (0x8000).
    let bytes = synth_doc_ex("x", "y", 0x00C1, 0, 0x0100 | 0x8000);
    assert!(matches!(
        Document::open(&bytes),
        Err(Error::Encrypted { obfuscated: true })
    ));
}

#[test]
fn refuses_pre_word97_version() {
    // nFib 0x0065 = Word 6.0 (< 0x00C1).
    let bytes = synth_doc_ex("x", "y", 0x0065, 0, 0);
    assert!(matches!(
        Document::open(&bytes),
        Err(Error::UnsupportedVersion(0x0065))
    ));
}

#[test]
fn lid_selects_korean_codepage() {
    // Korean lid 0x0412 -> cp949 -> EUC_KR; default lid -> cp1252.
    let kr = synth_doc_ex("본문", "", 0x00C1, 0x0412, 0);
    let doc = Document::open(&kr).unwrap();
    // The codepage surfaces on the model metadata (fib is now backend-private).
    assert_eq!(doc.model().meta.codepage, 949);
    assert!(std::ptr::eq(
        text::encoding_for_codepage(949),
        encoding_rs::EUC_KR
    ));
    assert!(std::ptr::eq(
        text::encoding_for_codepage(0),
        encoding_rs::WINDOWS_1252
    ));
}

#[test]
fn rejects_non_ole2() {
    assert!(matches!(extract_text(b"not a doc"), Err(Error::NotOle2)));
}

/// A `.doc` whose paragraphs are all numbered from 5, each number followed by
/// `suffix` and a space.
fn bulleted_legacy_doc(text: &str, font: Option<u8>, glyph: u16) -> Vec<u8> {
    let mut level = vec![0u8; 28];
    level[0] = 1;
    level[4] = 0x17;
    // sprmPJc80 precedes the character properties.
    level[25] = 3;
    level.extend([0x03, 0x24, 0]);
    if let Some(font) = font {
        level[24] = 4;
        level.extend([0x4F, 0x4A, font, 0]);
    }
    level.extend(1u16.to_le_bytes());
    level.extend(glyph.to_le_bytes());
    listed_legacy_doc(text, &level)
}

fn numbered_legacy_doc(text: &str, suffix: char) -> Vec<u8> {
    let mut list_level = vec![0u8; 28];
    list_level[0..4].copy_from_slice(&1i32.to_le_bytes());
    list_level[6] = 1;
    list_level[15] = 1;
    list_level.extend_from_slice(&2u16.to_le_bytes());
    list_level.extend_from_slice(&0u16.to_le_bytes());
    list_level.extend_from_slice(&(suffix as u16).to_le_bytes());
    listed_legacy_doc(text, &list_level)
}

fn listed_legacy_doc(text: &str, list_level: &[u8]) -> Vec<u8> {
    let text_end = text.encode_utf16().count() as u32;
    let runs = [SyntheticPapxRun {
        cp_lim: text_end,
        grpprl: vec![
            0x0A, 0x26, 0x00, // sprmPIlvl = 0
            0x0B, 0x46, 0x01, 0x00, // sprmPIlfo = 1
        ],
    }];

    let mut list_header = Vec::new();
    list_header.extend_from_slice(&1i16.to_le_bytes());
    let mut lstf = [0u8; 28];
    lstf[0..4].copy_from_slice(&42i32.to_le_bytes());
    lstf[26] = 0x01;
    list_header.extend_from_slice(&lstf);

    let mut list_overrides = Vec::new();
    list_overrides.extend_from_slice(&1u32.to_le_bytes());
    let mut lfo = [0u8; 16];
    lfo[0..4].copy_from_slice(&42i32.to_le_bytes());
    lfo[12] = 1;
    list_overrides.extend_from_slice(&lfo);
    list_overrides.extend_from_slice(&0u32.to_le_bytes());
    list_overrides.extend_from_slice(&5i32.to_le_bytes());
    list_overrides.extend_from_slice(&(1u32 << 4).to_le_bytes());

    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            fonts: Some(SYMBOL_FONTS),
            list_definition: Some((&list_header, list_level)),
            list_overrides: Some(&list_overrides),
            ..SyntheticDocTables::default()
        },
    )
}

#[test]
fn opened_legacy_doc_uses_lfolvl_start_override() {
    let bytes = numbered_legacy_doc("alpha\rbeta\r", '.');
    let document = Document::open(&bytes).expect("synthetic legacy list document opens");

    assert_eq!(document.text(), "5. alpha\n6. beta");
    let model = document.model();
    let labels: Vec<_> = model
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => paragraph
                .props
                .list
                .as_ref()
                .map(|list| list.label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["5. ", "6. "]);
}

#[test]
fn missing_word_document_stream_errors() {
    let mut comp = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
    comp.create_stream("/1Table")
        .unwrap()
        .write_all(b"x")
        .unwrap();
    comp.flush().unwrap();
    let bytes = comp.into_inner().into_inner();
    assert!(matches!(
        Document::open(&bytes),
        Err(Error::MissingStream("WordDocument"))
    ));
}

/// Build a minimal `.docx` (ZIP of OOXML parts) in memory and read it
/// end-to-end through the *same* public API as `.doc`, proving format
/// detection and that both backends feed the shared model/exporters.
#[cfg(feature = "docx")]
#[test]
fn reads_a_minimal_docx_through_the_shared_model() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let png = [0x89u8, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    let text_parts = [
        (
            "word/_rels/document.xml.rels",
            r#"<Relationships><Relationship Id="rId1" Type="http://x/image" Target="media/image1.png"/></Relationships>"#,
        ),
        (
            "word/styles.xml",
            r#"<w:styles><w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style></w:styles>"#,
        ),
        (
            "word/numbering.xml",
            r#"<w:numbering><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document><w:body>
                <w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>제목</w:t></w:r></w:p>
                <w:p><w:r><w:rPr><w:b/></w:rPr><w:t>굵게</w:t></w:r><w:r><w:t> 보통</w:t></w:r></w:p>
                <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:r><w:t>항목</w:t></w:r></w:p>
                <w:p><w:r><w:drawing><a:blip r:embed="rId1"/></w:drawing></w:r></w:p>
                <w:tbl>
                    <w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr>
                    <w:tr><w:tc><w:p><w:r><w:t>1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>2</w:t></w:r></w:p></w:tc></w:tr>
                </w:tbl>
            </w:body></w:document>"#,
        ),
    ];
    for (name, body) in text_parts {
        zw.start_file(name, opt).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
    }
    zw.start_file("word/media/image1.png", opt).unwrap();
    zw.write_all(&png).unwrap();
    let bytes = zw.finish().unwrap().into_inner();

    let doc = Document::open(&bytes).unwrap();

    // Flat text: heading, emphasis run merge, list item, tab-joined table row.
    let text = doc.text();
    assert!(text.contains("제목"), "{text:?}");
    assert!(text.contains("굵게 보통"), "{text:?}");
    assert!(text.contains("항목"), "{text:?}");
    assert!(text.contains("A\tB"), "{text:?}");

    // Markdown via the shared exporter.
    let md = doc.to_markdown();
    assert!(md.contains("# 제목"), "{md}");
    assert!(md.contains("**굵게**"), "{md}");
    assert!(md.contains("1. 항목"), "{md}"); // numbering → ordered list
    assert!(md.contains("| A | B |"), "{md}");

    // HTML via the shared exporter.
    let html = doc.to_html();
    assert!(html.contains("<h1>제목</h1>"), "{html}");
    assert!(html.contains("<strong>굵게</strong>"), "{html}");

    // Image extraction through the shared accessor.
    let imgs = doc.images();
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].mime.as_deref(), Some("image/png"));
    assert_eq!(imgs[0].bytes.as_deref(), Some(&png[..]));

    assert!(!doc.is_complex());
    assert!(doc.model().meta.stats.tables >= 1);
}

#[cfg(feature = "docx")]
#[test]
fn docx_magic_routes_to_docx_backend() {
    // A truncated/garbage ZIP is a clean Docx error, never an OLE2 error.
    assert!(matches!(
        Document::open(b"PK\x03\x04garbage"),
        Err(Error::Docx(_))
    ));
}

/// Unzip a `.docx` into a name→bytes map for byte-level part comparison.
#[cfg(feature = "docx")]
fn unzip_parts(bytes: &[u8]) -> std::collections::BTreeMap<String, Vec<u8>> {
    use std::io::Read;
    let mut z = zip::ZipArchive::new(Cursor::new(bytes.to_vec())).unwrap();
    let mut m = std::collections::BTreeMap::new();
    for i in 0..z.len() {
        let mut f = z.by_index(i).unwrap();
        let n = f.name().unwrap().into_owned();
        let mut b = Vec::new();
        f.read_to_end(&mut b).unwrap();
        m.insert(n, b);
    }
    m
}

/// PR2: a `.docx` (with **unique** part names) opened then saved is byte-stable for
/// every part (the package-preserving no-op round-trip — nothing the model doesn't
/// carry is touched or dropped). Duplicate-part-name normalization is a separate,
/// documented behavior (collapsed to the single entry the ZIP reader exposes) covered
/// by `opc::tests::duplicate_part_names_collapse_deterministically`.
#[cfg(feature = "docx")]
#[test]
fn roundtrip_preserves_unmodeled_parts() {
    // A heading + body ⇒ several parts: document.xml, styles.xml, rels, CT.
    let model = DocModel {
        blocks: vec![
            Block::Paragraph(Paragraph {
                props: ParaProps {
                    heading_level: Some(1),
                    ..Default::default()
                },
                runs: vec![Run {
                    text: "제목".into(),
                    ..Default::default()
                }],
            }),
            Block::Paragraph(Paragraph {
                runs: vec![Run {
                    text: "본문".into(),
                    ..Default::default()
                }],
                ..Default::default()
            }),
        ],
        ..Default::default()
    };
    // Inject parts rwml does NOT model — a custom XML item and an entirely
    // unknown binary part — to prove the round-trip preserves arbitrary content,
    // not just the parts the writer happens to emit.
    let orig = {
        use std::io::{Read, Write};
        use zip::write::SimpleFileOptions;
        let gen = write_docx(&model);
        let mut zin = zip::ZipArchive::new(Cursor::new(gen)).unwrap();
        let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opt = SimpleFileOptions::default();
        for i in 0..zin.len() {
            let mut f = zin.by_index(i).unwrap();
            let name = f.name().unwrap().into_owned();
            let mut b = Vec::new();
            f.read_to_end(&mut b).unwrap();
            // Type the unmodeled binary part so it's a valid Word-openable OPC part
            // (not just an untyped extra entry): add a `bin` Default to [Content_Types].
            if name == "[Content_Types].xml" {
                let s = String::from_utf8(b).unwrap().replace(
                    "</Types>",
                    r#"<Default Extension="bin" ContentType="application/octet-stream"/></Types>"#,
                );
                b = s.into_bytes();
            }
            zw.start_file(name, opt).unwrap();
            zw.write_all(&b).unwrap();
        }
        zw.start_file("customXml/item1.xml", opt).unwrap();
        zw.write_all(br#"<?xml version="1.0"?><root note="keep me"/>"#)
            .unwrap();
        zw.start_file("word/unknownPart.bin", opt).unwrap();
        zw.write_all(&[0u8, 1, 2, 3, 255, 254]).unwrap();
        zw.finish().unwrap().into_inner()
    };
    let saved = Document::open(&orig).unwrap().save().unwrap();

    let a = unzip_parts(&orig);
    let b = unzip_parts(&saved);
    assert_eq!(
        a.keys().collect::<Vec<_>>(),
        b.keys().collect::<Vec<_>>(),
        "part set changed on no-op save"
    );
    for (name, bytes) in &a {
        assert_eq!(bytes, &b[name], "part {name} not byte-stable on no-op save");
    }
    assert!(a.contains_key("word/styles.xml"), "fixture lacked styles");
    // The unmodeled parts survived byte-for-byte.
    assert_eq!(
        b.get("customXml/item1.xml").map(|v| v.as_slice()),
        Some(&br#"<?xml version="1.0"?><root note="keep me"/>"#[..]),
        "custom XML part not preserved"
    );
    assert_eq!(
        b.get("word/unknownPart.bin").map(|v| v.as_slice()),
        Some(&[0u8, 1, 2, 3, 255, 254][..]),
        "unknown binary part not preserved"
    );
    // And the saved package still types both unmodeled parts (content-type
    // correctness, not just byte passthrough), with [Content_Types].xml byte-stable.
    let pkg = crate::opc::Package::from_zip(&saved).unwrap();
    assert!(pkg.part_has_content_type("word/unknownPart.bin"));
    assert!(pkg.part_has_content_type("customXml/item1.xml"));
    assert_eq!(
        a.get("[Content_Types].xml"),
        b.get("[Content_Types].xml"),
        "[Content_Types].xml not byte-stable on no-op save"
    );
}

/// PR2: `Document::new()` is a valid blank package that saves and re-opens.
#[cfg(feature = "docx")]
#[test]
fn new_from_template_saves_and_reopens() {
    let doc = Document::new();
    assert!(
        doc.text().trim().is_empty(),
        "blank template should have no body text, got {:?}",
        doc.text()
    );
    let bytes = doc.save().unwrap();
    let reopened = Document::open(&bytes).unwrap();
    assert!(reopened.text().trim().is_empty());
    assert!(unzip_parts(&bytes).contains_key("word/document.xml"));
}

/// Build a `.docx` whose body carries exactly what the lossy model drops — a
/// content control, a field, an mc:AlternateContent shape, and a comment
/// reference — plus a comments.xml satellite, to prove B preserves them.
#[cfg(feature = "docx")]
fn docx_rich_body() -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    let parts: [(&str, &str); 5] = [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/comments.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p><w:sdt><w:sdtContent><w:p><w:r><w:t>SDT-CONTENT</w:t></w:r></w:p></w:sdtContent></w:sdt><w:p><w:fldSimple w:instr=" PAGE "><w:r><w:t>1</w:t></w:r></w:fldSimple></w:p><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing/></mc:Choice></mc:AlternateContent><w:p><w:commentRangeStart w:id="0"/><w:r><w:t>commented</w:t></w:r><w:commentRangeEnd w:id="0"/><w:r><w:commentReference w:id="0"/></w:r></w:p></w:body></w:document>"#,
        ),
        (
            "word/comments.xml",
            r#"<w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:comment w:id="0" w:author="A"><w:p><w:r><w:t>note</w:t></w:r></w:p></w:comment></w:comments>"#,
        ),
    ];
    for (name, body) in parts {
        zw.start_file(name, opt).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

/// A genuinely valid 2×3 RGB PNG (correct chunk CRCs + a real zlib `IDAT`) for
/// image-insertion tests — passes [`is_png`]'s full CRC-checked validation.
pub(crate) fn tiny_png() -> Vec<u8> {
    vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x08, 0x02, 0x00, 0x00, 0x00, 0x36,
        0x88, 0x49, 0xD6, 0x00, 0x00, 0x00, 0x0B, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0x60,
        0xC0, 0x02, 0x00, 0x00, 0x15, 0x00, 0x01, 0x39, 0xC1, 0xE0, 0x23, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ]
}

/// Wrap a `document.xml` body in a minimal valid package (CT + root rels). The
/// caller supplies the full `<w:document>…</w:document>` string.
#[cfg(feature = "docx")]
fn minimal_docx(document_xml: &str) -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    for (n, b) in [
        ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.to_string()),
        ("_rels/.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_string()),
        ("word/document.xml", document_xml.to_string()),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(b.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

#[cfg(feature = "docx")]
fn minimal_docx_with_styles(document_xml: &str, styles_xml: &str) -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    for (name, body) in [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
        ),
        ("word/document.xml", document_xml),
        ("word/styles.xml", styles_xml),
    ] {
        zw.start_file(name, opt).unwrap();
        zw.write_all(body.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

fn prm0(isprm: u8, value: u8) -> u16 {
    (u16::from(value) << 8) | (u16::from(isprm) << 1)
}

fn prm1(index: u16) -> u16 {
    assert!(index <= 0x7FFF);
    (index << 1) | 1
}

fn legacy_pcd_prm0_doc(
    text_utf16: &str,
    ansi_tail: &str,
    piece_prms: [u16; 2],
    chpx_runs: Option<&[SyntheticChpxRun]>,
) -> Vec<u8> {
    let ccp_text = text_utf16
        .encode_utf16()
        .count()
        .saturating_add(ansi_tail.len()) as u32;
    synth_doc_with_ccp_and_tables(
        text_utf16,
        ansi_tail,
        0x00C1,
        0,
        0,
        [ccp_text, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            piece_prms,
            chpx_runs,
            ..SyntheticDocTables::default()
        },
    )
}

fn legacy_pcd_prm1_doc(
    text_utf16: &str,
    ansi_tail: &str,
    piece_prms: [u16; 2],
    prcs: &[&[u8]],
    chpx_runs: Option<&[SyntheticChpxRun]>,
) -> Vec<u8> {
    let ccp_text = text_utf16
        .encode_utf16()
        .count()
        .saturating_add(ansi_tail.len()) as u32;
    synth_doc_with_ccp_and_tables(
        text_utf16,
        ansi_tail,
        0x00C1,
        0,
        0,
        [ccp_text, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            prcs: Some(prcs),
            piece_prms,
            chpx_runs,
            ..SyntheticDocTables::default()
        },
    )
}

fn paragraph_run_toggles(model: &DocModel) -> Vec<(&str, [bool; 6])> {
    let Block::Paragraph(paragraph) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a paragraph");
    };
    paragraph
        .runs
        .iter()
        .map(|run| {
            (
                run.text.as_str(),
                [
                    run.props.bold,
                    run.props.italic,
                    run.props.strike,
                    run.props.small_caps,
                    run.props.caps,
                    run.props.hidden,
                ],
            )
        })
        .collect()
}

#[test]
fn opened_legacy_doc_applies_literal_pcd_prm0_character_toggles() {
    for (isprm, expected) in [
        (0x55, [true, false, false, false, false, false]),
        (0x56, [false, true, false, false, false, false]),
        (0x57, [false, false, true, false, false, false]),
        (0x5A, [false, false, false, true, false, false]),
        (0x5B, [false, false, false, false, true, false]),
        (0x5C, [false, false, false, false, false, true]),
    ] {
        let bytes = legacy_pcd_prm0_doc("X\r", "", [prm0(isprm, 1), 0], None);
        let document = Document::open(&bytes).unwrap();
        let model = document.model();

        assert_eq!(
            paragraph_run_toggles(&model),
            vec![("X", expected)],
            "literal Prm0 isprm 0x{isprm:02X} was not applied"
        );
    }
}

#[test]
fn opened_legacy_doc_applies_bounded_pcd_prm1_character_formatting() {
    let formatting = [
        0x35, 0x08, 1, // bold
        0x36, 0x08, 1, // italic
        0x37, 0x08, 1, // strike
        0x3C, 0x08, 1, // hidden
        0x3A, 0x08, 1, // small caps
        0x3B, 0x08, 1, // caps
        0x5A, 0x08, 1, // RTL
        0x3E, 0x2A, 1, // underline
        0x0C, 0x2A, 7, // yellow highlight
        0x48, 0x2A, 1, // superscript
    ];
    let prcs = [&formatting[..]];
    let bytes = legacy_pcd_prm1_doc("Complex\r", "", [prm1(0), 0], &prcs, None);
    let model = Document::open(&bytes).unwrap().model();

    assert_eq!(paragraph_run_toggles(&model), vec![("Complex", [true; 6])]);
    let Block::Paragraph(paragraph) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a paragraph");
    };
    let props = &paragraph.runs[0].props;
    assert!(props.underline);
    assert!(props.rtl);
    assert_eq!(props.highlight.as_deref(), Some("yellow"));
    assert_eq!(props.vert_align, VertAlign::Super);
}

#[test]
fn legacy_doc_pcd_prm1_stays_aligned_across_piece_encodings_and_surrogates() {
    let bold = [0x35, 0x08, 1];
    let italic = [0x36, 0x08, 1];
    let prcs = [&bold[..], &italic[..]];
    let bytes = legacy_pcd_prm1_doc("A\u{1F600}", "Tail\r", [prm1(0), prm1(1)], &prcs, None);
    let document = Document::open(&bytes).unwrap();

    assert_eq!(document.text(), "A\u{1F600}Tail");
    assert_eq!(
        paragraph_run_toggles(&document.model()),
        vec![
            ("A\u{1F600}", [true, false, false, false, false, false]),
            ("Tail", [false, true, false, false, false, false]),
        ]
    );
}

#[test]
fn legacy_doc_pcd_prm1_overrides_chpx_and_preserves_unmodified_properties() {
    let chpx = [SyntheticChpxRun {
        cp_lim: 4,
        grpprl: vec![
            0x35, 0x08, 1, // bold
            0x0C, 0x2A, 7, // yellow highlight
        ],
    }];
    let overlay = [
        0x35, 0x08, 0, // bold off
        0x36, 0x08, 1, // italic on
    ];
    let prcs = [&overlay[..]];
    let bytes = legacy_pcd_prm1_doc("Mix\r", "", [prm1(0), 0], &prcs, Some(&chpx));
    let model = Document::open(&bytes).unwrap().model();

    assert_eq!(
        paragraph_run_toggles(&model),
        vec![("Mix", [false, true, false, false, false, false])]
    );
    let Block::Paragraph(paragraph) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a paragraph");
    };
    assert_eq!(paragraph.runs[0].props.highlight.as_deref(), Some("yellow"));
}

#[test]
fn missing_or_style_dependent_pcd_prm1_keeps_chpx_formatting() {
    let bold_chpx = [SyntheticChpxRun {
        cp_lim: 4,
        grpprl: vec![0x35, 0x08, 1],
    }];
    let style_relative = [0x35, 0x08, 0x80];
    let prcs = [&style_relative[..]];
    for raw_prm in [prm1(0), prm1(1)] {
        let bytes = legacy_pcd_prm1_doc("Keep\r", "", [raw_prm, 0], &prcs, Some(&bold_chpx));
        assert_eq!(
            paragraph_run_toggles(&Document::open(&bytes).unwrap().model()),
            vec![("Keep", [true, false, false, false, false, false])]
        );
    }
}

#[test]
fn equal_effective_pcd_prm1_properties_coalesce_across_piece_boundaries() {
    let bold_a = [0x35, 0x08, 1];
    let bold_b = [0x35, 0x08, 1];
    let prcs = [&bold_a[..], &bold_b[..]];
    let bytes = legacy_pcd_prm1_doc("A\u{1F600}", "Tail\r", [prm1(0), prm1(1)], &prcs, None);

    assert_eq!(
        paragraph_run_toggles(&Document::open(&bytes).unwrap().model()),
        vec![("A\u{1F600}Tail", [true, false, false, false, false, false])]
    );
}

#[test]
fn legacy_doc_pcd_prm1_stays_aligned_across_story_regions() {
    let bold = [0x35, 0x08, 1];
    let italic = [0x36, 0x08, 1];
    let prcs = [&bold[..], &italic[..]];
    let bytes = synth_doc_with_ccp_and_tables(
        "Main\r",
        "Note\r",
        0x00C1,
        0,
        0,
        [5, 5, 0, 0, 0, 0],
        SyntheticDocTables {
            prcs: Some(&prcs),
            piece_prms: [prm1(0), prm1(1)],
            ..SyntheticDocTables::default()
        },
    );
    let model = Document::open(&bytes).unwrap().model();

    for (kind, text, expected) in [
        (
            SourceRegionKind::Main,
            "Main",
            [true, false, false, false, false, false],
        ),
        (
            SourceRegionKind::Footnote,
            "Note",
            [false, true, false, false, false, false],
        ),
    ] {
        let region = model
            .regions
            .iter()
            .find(|region| region.kind == kind)
            .expect("synthetic source region");
        let Block::Paragraph(paragraph) = &model.blocks[region.block_start] else {
            panic!("synthetic source region must contain a paragraph");
        };
        assert_eq!(paragraph.runs.len(), 1);
        assert_eq!(paragraph.runs[0].text, text);
        assert_eq!(
            [
                paragraph.runs[0].props.bold,
                paragraph.runs[0].props.italic,
                paragraph.runs[0].props.strike,
                paragraph.runs[0].props.small_caps,
                paragraph.runs[0].props.caps,
                paragraph.runs[0].props.hidden,
            ],
            expected
        );
    }
}

#[test]
fn legacy_doc_pcd_prm1_reaches_every_modeled_story_region() {
    let bold = [0x35, 0x08, 1];
    let prcs = [&bold[..]];
    let bytes = synth_doc_with_ccp_and_tables(
        "BODYFTNHEADANNENDBOX",
        "",
        0x00C1,
        0,
        0,
        [4, 3, 4, 3, 3, 3],
        SyntheticDocTables {
            prcs: Some(&prcs),
            piece_prms: [prm1(0), 0],
            ..SyntheticDocTables::default()
        },
    );
    let model = Document::open(&bytes).unwrap().model();

    for (kind, text) in [
        (SourceRegionKind::Main, "BODY"),
        (SourceRegionKind::Footnote, "FTN"),
        (SourceRegionKind::HeaderFooter, "HEAD"),
        (SourceRegionKind::Annotation, "ANN"),
        (SourceRegionKind::Endnote, "END"),
        (SourceRegionKind::TextBox, "BOX"),
    ] {
        let region = model
            .regions
            .iter()
            .find(|region| region.kind == kind)
            .expect("synthetic source region");
        let Block::Paragraph(paragraph) = &model.blocks[region.block_start] else {
            panic!("synthetic source region must contain a paragraph");
        };
        assert_eq!(paragraph.runs.len(), 1);
        assert_eq!(paragraph.runs[0].text, text);
        assert!(paragraph.runs[0].props.bold);
    }
}

#[test]
fn explicit_clear_pcd_prm1_properties_coalesce_with_implicit_defaults() {
    let clears = [
        0x35, 0x08, 0, // bold
        0x36, 0x08, 0, // italic
        0x37, 0x08, 0, // strike
        0x3C, 0x08, 0, // hidden
        0x3A, 0x08, 0, // small caps
        0x3B, 0x08, 0, // caps
        0x5A, 0x08, 0, // RTL
        0x3E, 0x2A, 0, // underline
        0x0C, 0x2A, 0, // highlight
        0x48, 0x2A, 0, // baseline
    ];
    let prcs = [&clears[..]];
    let bytes = legacy_pcd_prm1_doc("A\u{1F600}", "Tail\r", [prm1(0), 0], &prcs, None);
    let model = Document::open(&bytes).unwrap().model();

    assert_eq!(
        paragraph_run_toggles(&model),
        vec![("A\u{1F600}Tail", [false; 6])]
    );
    let Block::Paragraph(paragraph) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a paragraph");
    };
    let props = &paragraph.runs[0].props;
    assert!(!props.underline);
    assert!(!props.rtl);
    assert_eq!(props.highlight, None);
    assert_eq!(props.vert_align, VertAlign::Baseline);
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_pcd_prm1_character_formatting_roundtrips_to_docx() {
    let formatting = [
        0x35, 0x08, 1, // bold
        0x36, 0x08, 1, // italic
        0x37, 0x08, 1, // strike
        0x3C, 0x08, 1, // hidden
        0x3A, 0x08, 1, // small caps
        0x3B, 0x08, 1, // caps
        0x5A, 0x08, 1, // RTL
        0x3E, 0x2A, 1, // underline
        0x0C, 0x2A, 7, // yellow highlight
        0x48, 0x2A, 2, // subscript
    ];
    let prcs = [&formatting[..]];
    let legacy =
        Document::open(&legacy_pcd_prm1_doc("X\r", "", [prm1(0), 0], &prcs, None)).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_eq!(
        paragraph_run_toggles(&reopened.model()),
        vec![("X", [true; 6])]
    );
    let Block::Paragraph(paragraph) = &reopened.model().blocks[0] else {
        panic!("reopened DOCX must contain a paragraph");
    };
    let props = &paragraph.runs[0].props;
    assert!(props.underline);
    assert!(props.rtl);
    assert_eq!(props.highlight.as_deref(), Some("yellow"));
    assert_eq!(props.vert_align, VertAlign::Sub);
}

#[test]
fn legacy_doc_pcd_prm0_stays_aligned_across_piece_encodings_and_surrogates() {
    let bytes = legacy_pcd_prm0_doc("A\u{1F600}", "Tail\r", [prm0(0x55, 1), prm0(0x56, 1)], None);
    let document = Document::open(&bytes).unwrap();
    assert_eq!(document.text(), "A\u{1F600}Tail");

    assert_eq!(
        paragraph_run_toggles(&document.model()),
        vec![
            ("A\u{1F600}", [true, false, false, false, false, false]),
            ("Tail", [false, true, false, false, false, false]),
        ]
    );
}

#[test]
fn legacy_doc_pcd_prm0_stays_aligned_across_story_regions() {
    let bytes = synth_doc_with_ccp_and_tables(
        "Main\r",
        "Note\r",
        0x00C1,
        0,
        0,
        [5, 5, 0, 0, 0, 0],
        SyntheticDocTables {
            piece_prms: [prm0(0x55, 1), prm0(0x56, 1)],
            ..SyntheticDocTables::default()
        },
    );
    let model = Document::open(&bytes).unwrap().model();

    for (kind, text, expected) in [
        (
            SourceRegionKind::Main,
            "Main",
            [true, false, false, false, false, false],
        ),
        (
            SourceRegionKind::Footnote,
            "Note",
            [false, true, false, false, false, false],
        ),
    ] {
        let region = model
            .regions
            .iter()
            .find(|region| region.kind == kind)
            .expect("synthetic source region");
        let Block::Paragraph(paragraph) = &model.blocks[region.block_start] else {
            panic!("synthetic source region must contain a paragraph");
        };
        assert_eq!(paragraph.runs.len(), 1);
        assert_eq!(paragraph.runs[0].text, text);
        assert_eq!(
            [
                paragraph.runs[0].props.bold,
                paragraph.runs[0].props.italic,
                paragraph.runs[0].props.strike,
                paragraph.runs[0].props.small_caps,
                paragraph.runs[0].props.caps,
                paragraph.runs[0].props.hidden,
            ],
            expected
        );
    }
}

#[test]
fn legacy_doc_pcd_prm0_overrides_chpx_but_preserves_other_properties() {
    let bold = [SyntheticChpxRun {
        cp_lim: 4,
        grpprl: vec![0x35, 0x08, 1],
    }];

    let explicit_off = legacy_pcd_prm0_doc("Off\r", "", [prm0(0x55, 0), 0], Some(&bold));
    assert_eq!(
        paragraph_run_toggles(&Document::open(&explicit_off).unwrap().model()),
        vec![("Off", [false; 6])]
    );

    let additive = legacy_pcd_prm0_doc("Add\r", "", [prm0(0x56, 1), 0], Some(&bold));
    assert_eq!(
        paragraph_run_toggles(&Document::open(&additive).unwrap().model()),
        vec![("Add", [true, true, false, false, false, false])]
    );
}

#[test]
fn unsupported_pcd_prm_values_leave_chpx_formatting_unchanged() {
    let bold = [SyntheticChpxRun {
        cp_lim: 5,
        grpprl: vec![0x35, 0x08, 1],
    }];
    for raw_prm in [
        0,
        1,
        prm0(0x54, 1),
        prm0(0x55, 0x80),
        prm0(0x55, 0x81),
        prm0(0x55, 2),
    ] {
        let bytes = legacy_pcd_prm0_doc("Keep\r", "", [raw_prm, 0], Some(&bold));
        assert_eq!(
            paragraph_run_toggles(&Document::open(&bytes).unwrap().model()),
            vec![("Keep", [true, false, false, false, false, false])],
            "unsupported raw PRM 0x{raw_prm:04X} changed CHPX formatting"
        );
    }
}

#[test]
fn equal_effective_pcd_prm0_properties_coalesce_across_piece_boundaries() {
    let bytes = legacy_pcd_prm0_doc("A\u{1F600}", "Tail\r", [prm0(0x55, 1), prm0(0x55, 1)], None);
    assert_eq!(
        paragraph_run_toggles(&Document::open(&bytes).unwrap().model()),
        vec![("A\u{1F600}Tail", [true, false, false, false, false, false])]
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_pcd_prm0_character_toggles_roundtrip_to_docx() {
    for (isprm, expected) in [
        (0x55, [true, false, false, false, false, false]),
        (0x56, [false, true, false, false, false, false]),
        (0x57, [false, false, true, false, false, false]),
        (0x5A, [false, false, false, true, false, false]),
        (0x5B, [false, false, false, false, true, false]),
        (0x5C, [false, false, false, false, false, true]),
    ] {
        let legacy =
            Document::open(&legacy_pcd_prm0_doc("X\r", "", [prm0(isprm, 1), 0], None)).unwrap();
        let reopened = Document::open(&legacy.to_docx()).unwrap();

        assert_eq!(
            paragraph_run_toggles(&reopened.model()),
            vec![("X", expected)],
            "literal Prm0 isprm 0x{isprm:02X} did not survive DOCX reopen"
        );
    }
}

fn legacy_chpx_highlight_doc() -> Vec<u8> {
    let text = "YellowPlainDark";
    let runs = [
        SyntheticChpxRun {
            cp_lim: 6,
            grpprl: vec![0x0C, 0x2A, 7],
        },
        SyntheticChpxRun {
            cp_lim: 11,
            grpprl: vec![0x0C, 0x2A, 0],
        },
        SyntheticChpxRun {
            cp_lim: 15,
            grpprl: vec![0x0C, 0x2A, 14],
        },
    ];
    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [text.encode_utf16().count() as u32, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            chpx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn paragraph_run_highlights(model: &DocModel) -> Vec<(&str, Option<&str>)> {
    let Block::Paragraph(paragraph) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a paragraph");
    };
    paragraph
        .runs
        .iter()
        .map(|run| (run.text.as_str(), run.props.highlight.as_deref()))
        .collect()
}

#[test]
fn opened_legacy_doc_preserves_chpx_text_highlighting() {
    let document = Document::open(&legacy_chpx_highlight_doc()).unwrap();
    let model = document.model();

    assert_eq!(
        paragraph_run_highlights(&model),
        vec![
            ("Yellow", Some("yellow")),
            ("Plain", None),
            ("Dark", Some("darkYellow")),
        ]
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_chpx_text_highlighting_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_chpx_highlight_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();
    let model = reopened.model();

    assert_eq!(
        paragraph_run_highlights(&model),
        vec![
            ("Yellow", Some("yellow")),
            ("Plain", None),
            ("Dark", Some("darkYellow")),
        ]
    );
}

fn legacy_chpx_vertical_align_doc() -> Vec<u8> {
    let text = "SuperBaseSub";
    let runs = [
        SyntheticChpxRun {
            cp_lim: 5,
            grpprl: vec![0x48, 0x2A, 1],
        },
        SyntheticChpxRun {
            cp_lim: 9,
            grpprl: vec![0x48, 0x2A, 0],
        },
        SyntheticChpxRun {
            cp_lim: 12,
            grpprl: vec![0x48, 0x2A, 2],
        },
    ];
    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [text.encode_utf16().count() as u32, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            chpx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn paragraph_run_vertical_alignments(model: &DocModel) -> Vec<(&str, VertAlign)> {
    let Block::Paragraph(paragraph) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a paragraph");
    };
    paragraph
        .runs
        .iter()
        .map(|run| (run.text.as_str(), run.props.vert_align))
        .collect()
}

#[test]
fn opened_legacy_doc_preserves_chpx_vertical_alignment() {
    let document = Document::open(&legacy_chpx_vertical_align_doc()).unwrap();
    let model = document.model();

    assert_eq!(
        paragraph_run_vertical_alignments(&model),
        vec![
            ("Super", VertAlign::Super),
            ("Base", VertAlign::Baseline),
            ("Sub", VertAlign::Sub),
        ]
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_chpx_vertical_alignment_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_chpx_vertical_align_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();
    let model = reopened.model();

    assert_eq!(
        paragraph_run_vertical_alignments(&model),
        vec![
            ("Super", VertAlign::Super),
            ("Base", VertAlign::Baseline),
            ("Sub", VertAlign::Sub),
        ]
    );
}

fn legacy_chpx_capitalization_doc() -> Vec<u8> {
    let text = "SmallPlainCapsBoth";
    let runs = [
        SyntheticChpxRun {
            cp_lim: 5,
            grpprl: vec![0x3A, 0x08, 1],
        },
        SyntheticChpxRun {
            cp_lim: 10,
            grpprl: vec![0x3A, 0x08, 0, 0x3B, 0x08, 0],
        },
        SyntheticChpxRun {
            cp_lim: 14,
            grpprl: vec![0x3B, 0x08, 1],
        },
        SyntheticChpxRun {
            cp_lim: 18,
            grpprl: vec![0x3A, 0x08, 1, 0x3B, 0x08, 1],
        },
    ];
    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [text.encode_utf16().count() as u32, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            chpx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn paragraph_run_capitalization(model: &DocModel) -> Vec<(&str, bool, bool)> {
    let Block::Paragraph(paragraph) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a paragraph");
    };
    paragraph
        .runs
        .iter()
        .map(|run| (run.text.as_str(), run.props.small_caps, run.props.caps))
        .collect()
}

#[test]
fn opened_legacy_doc_preserves_chpx_capitalization() {
    let document = Document::open(&legacy_chpx_capitalization_doc()).unwrap();
    let model = document.model();

    assert_eq!(
        paragraph_run_capitalization(&model),
        vec![
            ("Small", true, false),
            ("Plain", false, false),
            ("Caps", false, true),
            ("Both", true, true),
        ]
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_chpx_capitalization_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_chpx_capitalization_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();
    let model = reopened.model();

    assert_eq!(
        paragraph_run_capitalization(&model),
        vec![
            ("Small", true, false),
            ("Plain", false, false),
            ("Caps", false, true),
            ("Both", true, true),
        ]
    );
}

fn legacy_chpx_run_rtl_doc() -> Vec<u8> {
    let text = "RtlPlainRtl";
    let runs = [
        SyntheticChpxRun {
            cp_lim: 3,
            grpprl: vec![0x5A, 0x08, 1],
        },
        SyntheticChpxRun {
            cp_lim: 8,
            grpprl: vec![0x5A, 0x08, 0],
        },
        SyntheticChpxRun {
            cp_lim: 11,
            grpprl: vec![0x5A, 0x08, 1],
        },
    ];
    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [text.encode_utf16().count() as u32, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            chpx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn paragraph_run_directions(model: &DocModel) -> Vec<(&str, bool)> {
    let Block::Paragraph(paragraph) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a paragraph");
    };
    paragraph
        .runs
        .iter()
        .map(|run| (run.text.as_str(), run.props.rtl))
        .collect()
}

#[test]
fn opened_legacy_doc_preserves_chpx_run_rtl() {
    let document = Document::open(&legacy_chpx_run_rtl_doc()).unwrap();

    assert_eq!(
        paragraph_run_directions(&document.model()),
        vec![("Rtl", true), ("Plain", false), ("Rtl", true)]
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_chpx_run_rtl_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_chpx_run_rtl_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_eq!(
        paragraph_run_directions(&reopened.model()),
        vec![("Rtl", true), ("Plain", false), ("Rtl", true)]
    );
}

fn legacy_paragraph_bidi_doc() -> Vec<u8> {
    let paragraphs = [
        ("RtlNoDirectJc", vec![0x41, 0x24, 0x01]),
        ("RtlPhysicalLeft", vec![0x41, 0x24, 0x01, 0x03, 0x24, 0x00]),
        ("RtlLogicalEnd", vec![0x41, 0x24, 0x01, 0x61, 0x24, 0x02]),
        ("LtrLogicalStart", vec![0x41, 0x24, 0x00, 0x61, 0x24, 0x00]),
        ("RtlLogicalStart", vec![0x41, 0x24, 0x01, 0x61, 0x24, 0x00]),
        ("RtlCenter", vec![0x41, 0x24, 0x01, 0x61, 0x24, 0x01]),
        ("RtlJustify", vec![0x41, 0x24, 0x01, 0x61, 0x24, 0x07]),
        ("RtlIndented", vec![0x41, 0x24, 0x01, 0x61, 0x24, 0x06]),
        ("LtrLogicalEnd", vec![0x41, 0x24, 0x00, 0x61, 0x24, 0x02]),
    ];
    let mut text = String::new();
    let mut runs = Vec::new();
    for (label, grpprl) in paragraphs {
        text.push_str(label);
        text.push('\r');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    let text_end = text.encode_utf16().count() as u32;
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn paragraph_layouts(model: &DocModel) -> Vec<(String, bool, Align)> {
    model
        .blocks
        .iter()
        .map(|block| {
            let Block::Paragraph(paragraph) = block else {
                panic!("synthetic legacy block must be a paragraph");
            };
            (
                paragraph.text(),
                paragraph.props.bidi,
                paragraph.props.align,
            )
        })
        .collect()
}

fn expected_legacy_paragraph_layouts() -> Vec<(String, bool, Align)> {
    vec![
        ("RtlNoDirectJc".to_string(), true, Align::Right),
        ("RtlPhysicalLeft".to_string(), true, Align::Left),
        ("RtlLogicalEnd".to_string(), true, Align::Left),
        ("LtrLogicalStart".to_string(), false, Align::Left),
        ("RtlLogicalStart".to_string(), true, Align::Right),
        ("RtlCenter".to_string(), true, Align::Center),
        ("RtlJustify".to_string(), true, Align::Justify),
        ("RtlIndented".to_string(), true, Align::Right),
        ("LtrLogicalEnd".to_string(), false, Align::Right),
    ]
}

fn legacy_paragraph_indent_doc() -> Vec<u8> {
    let paragraphs = [
        (
            "LtrFirst",
            false,
            [(0x845Eu16, 720i16), (0x845D, 1440), (0x465F, 120)],
            240i16,
            false,
            false,
        ),
        (
            "RtlFirst",
            true,
            [(0x845E, 720), (0x845D, 1440), (0x465F, 120)],
            240,
            false,
            false,
        ),
        (
            "RtlHanging",
            true,
            [(0x845E, 720), (0x845D, 360), (0x465F, 0)],
            -360,
            false,
            false,
        ),
        (
            "LastValid",
            false,
            [(0x845E, 400), (0x845E, 32000), (0x465F, 0)],
            0,
            true,
            false,
        ),
        (
            "RtlLate",
            true,
            [(0x845E, 720), (0x845D, 1440), (0x465F, 120)],
            240,
            false,
            true,
        ),
    ];
    let mut text = String::new();
    let mut runs = Vec::new();
    for (label, bidi, indents, first_line, truncate_suffix, bidi_after) in paragraphs {
        text.push_str(label);
        text.push('\r');
        let mut grpprl = Vec::new();
        if !bidi_after {
            grpprl.extend_from_slice(&[0x41, 0x24, u8::from(bidi)]);
        }
        for (sprm, value) in indents {
            grpprl.extend_from_slice(&sprm.to_le_bytes());
            grpprl.extend_from_slice(&value.to_le_bytes());
        }
        grpprl.extend_from_slice(&0x8460u16.to_le_bytes());
        grpprl.extend_from_slice(&first_line.to_le_bytes());
        if truncate_suffix {
            grpprl.extend_from_slice(&0x845Du16.to_le_bytes());
        }
        if bidi_after {
            grpprl.extend_from_slice(&[0x41, 0x24, u8::from(bidi)]);
        }
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    for (label, grpprl) in [
        (
            "StyleRtl",
            vec![
                0x00, 0x46, 0x01, 0x00, // paragraph style 1 supplies RTL
                0x5E, 0x84, 0xE8, 0x03, // direct logical left = 1000
                0x5D, 0x84, 0x58, 0x02, // direct logical right = 600
                0x5F, 0x46, 0x78, 0x00, // direct nest = 120
                0x60, 0x84, 0xF0, 0x00, // direct first line = 240
            ],
        ),
        (
            "StyleNestOnly",
            vec![
                0x00, 0x46, 0x01, 0x00, // style supplies direction and indent base
                0x5F, 0x46, 0x78, 0x00, // nest without a direct left base
            ],
        ),
        (
            "StyleOnly",
            vec![
                0x00, 0x46, 0x01, 0x00, // style supplies all paragraph properties
            ],
        ),
        (
            "StyleDirectLtr",
            vec![
                0x00, 0x46, 0x01, 0x00, // style supplies RTL indents
                0x41, 0x24, 0x00, // final direct direction is LTR
            ],
        ),
    ] {
        text.push_str(label);
        text.push('\r');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    let text_end = text.encode_utf16().count() as u32;
    let stylesheet = synthetic_paragraph_stylesheet_grpprl(&[
        0x41, 0x24, 0x01, // style RTL
        0x5E, 0x84, 0xD0, 0x02, // style logical left = 720
        0x5D, 0x84, 0xA0, 0x05, // style logical right = 1440
        0x60, 0x84, 0x98, 0xFE, // style hanging indent = -360
    ]);
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            stylesheet: Some(&stylesheet),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

type ParagraphIndentSignature = (
    String,
    bool,
    Option<f32>,
    Option<f32>,
    Option<f32>,
    Option<f32>,
);

fn paragraph_indent_signature(model: &DocModel) -> Vec<ParagraphIndentSignature> {
    model
        .blocks
        .iter()
        .map(|block| {
            let Block::Paragraph(paragraph) = block else {
                panic!("synthetic legacy block must be a paragraph");
            };
            (
                paragraph.text(),
                paragraph.props.bidi,
                paragraph.props.indent.left_pt,
                paragraph.props.indent.right_pt,
                paragraph.props.indent.first_line_pt,
                paragraph.props.indent.hanging_pt,
            )
        })
        .collect()
}

fn expected_legacy_paragraph_indent_signature() -> Vec<ParagraphIndentSignature> {
    vec![
        (
            "LtrFirst".to_string(),
            false,
            Some(42.0),
            Some(72.0),
            Some(12.0),
            None,
        ),
        (
            "RtlFirst".to_string(),
            true,
            Some(72.0),
            Some(42.0),
            Some(12.0),
            None,
        ),
        (
            "RtlHanging".to_string(),
            true,
            Some(18.0),
            Some(36.0),
            None,
            Some(18.0),
        ),
        ("LastValid".to_string(), false, Some(20.0), None, None, None),
        (
            "RtlLate".to_string(),
            true,
            Some(72.0),
            Some(42.0),
            Some(12.0),
            None,
        ),
        (
            "StyleRtl".to_string(),
            true,
            Some(30.0),
            Some(56.0),
            Some(12.0),
            None,
        ),
        (
            "StyleNestOnly".to_string(),
            true,
            Some(72.0),
            Some(42.0),
            None,
            Some(18.0),
        ),
        (
            "StyleOnly".to_string(),
            true,
            Some(72.0),
            Some(36.0),
            None,
            Some(18.0),
        ),
        (
            "StyleDirectLtr".to_string(),
            false,
            Some(36.0),
            Some(72.0),
            None,
            Some(18.0),
        ),
    ]
}

#[test]
fn opened_legacy_doc_preserves_modern_logical_paragraph_indents() {
    let document = Document::open(&legacy_paragraph_indent_doc()).unwrap();

    assert_eq!(
        paragraph_indent_signature(&document.model()),
        expected_legacy_paragraph_indent_signature()
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_modern_logical_paragraph_indents_roundtrip_to_docx() {
    let legacy = Document::open(&legacy_paragraph_indent_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_eq!(
        paragraph_indent_signature(&reopened.model()),
        expected_legacy_paragraph_indent_signature()
    );
}

fn push_paragraph_spacing_twips(grpprl: &mut Vec<u8>, sprm: u16, value: u16) {
    grpprl.extend_from_slice(&sprm.to_le_bytes());
    grpprl.extend_from_slice(&value.to_le_bytes());
}

fn push_paragraph_line_spacing(grpprl: &mut Vec<u8>, dya_line: u16, multiple: u16) {
    grpprl.extend_from_slice(&0x6412u16.to_le_bytes());
    grpprl.extend_from_slice(&dya_line.to_le_bytes());
    grpprl.extend_from_slice(&multiple.to_le_bytes());
}

#[cfg(any(feature = "docx", feature = "render"))]
fn push_legacy_tab_change(
    grpprl: &mut Vec<u8>,
    sprm: u16,
    deletions: &[(i16, Option<u16>)],
    additions: &[(i16, u8)],
) {
    let mut operand = Vec::new();
    operand.push(deletions.len() as u8);
    for &(position, _) in deletions {
        operand.extend_from_slice(&position.to_le_bytes());
    }
    if sprm == 0xC615 {
        for &(_, close) in deletions {
            operand.extend_from_slice(&close.unwrap_or(26).to_le_bytes());
        }
    }
    operand.push(additions.len() as u8);
    for &(position, _) in additions {
        operand.extend_from_slice(&position.to_le_bytes());
    }
    for &(_, descriptor) in additions {
        operand.push(descriptor);
    }
    grpprl.extend_from_slice(&sprm.to_le_bytes());
    grpprl.push(operand.len() as u8);
    grpprl.extend_from_slice(&operand);
}

#[cfg(feature = "docx")]
fn legacy_body_and_table_cell_tabs_doc() -> Vec<u8> {
    legacy_body_and_table_cell_tabs_doc_with_tabs(true)
}

#[cfg(feature = "docx")]
fn legacy_body_and_table_cell_tabs_doc_with_tabs(include_tabs: bool) -> Vec<u8> {
    let mut style_tabs = Vec::new();
    if include_tabs {
        push_legacy_tab_change(&mut style_tabs, 0xC60D, &[], &[(720, 0x09), (1440, 0x12)]);
    }
    let stylesheet = synthetic_paragraph_stylesheet_grpprl(&style_tabs);

    let mut body_grpprl = vec![0x00, 0x46, 0x01, 0x00];
    if include_tabs {
        push_legacy_tab_change(
            &mut body_grpprl,
            0xC615,
            &[(720, Some(26))],
            &[(1080, 0x1B)],
        );
    }

    let mut cell_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x00, 0x46, 0x01, 0x00, // sprmPIstd = tabbed style
    ];
    if include_tabs {
        push_legacy_tab_change(&mut cell_grpprl, 0xC60D, &[(1440, None)], &[(1800, 0x24)]);
    }

    let text = "Body\tTail\rCell\tTail\u{7}\u{7}";
    let body_end = "Body\tTail\r".encode_utf16().count() as u32;
    let cell_end = "Body\tTail\rCell\tTail\u{7}".encode_utf16().count() as u32;
    let row_end = text.encode_utf16().count() as u32;
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
        0x01, // one cell
        0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
    ];
    row_grpprl.extend_from_slice(&[0u8; 20]);
    let runs = [
        SyntheticPapxRun {
            cp_lim: body_end,
            grpprl: body_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: cell_end,
            grpprl: cell_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: row_end,
            grpprl: row_grpprl,
        },
    ];

    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [row_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            stylesheet: Some(&stylesheet),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn legacy_paragraph_spacing_doc() -> Vec<u8> {
    const SPRM_P_DYA_BEFORE: u16 = 0xA413;
    const SPRM_P_DYA_AFTER: u16 = 0xA414;

    let mut style_grpprl = Vec::new();
    push_paragraph_spacing_twips(&mut style_grpprl, SPRM_P_DYA_BEFORE, 360);
    push_paragraph_spacing_twips(&mut style_grpprl, SPRM_P_DYA_AFTER, 180);
    push_paragraph_line_spacing(&mut style_grpprl, 360, 1);
    let stylesheet = synthetic_paragraph_stylesheet_grpprl(&style_grpprl);

    let mut paragraphs = Vec::new();
    paragraphs.push(("Default", Vec::new()));

    let mut direct = Vec::new();
    push_paragraph_spacing_twips(&mut direct, SPRM_P_DYA_BEFORE, 240);
    push_paragraph_spacing_twips(&mut direct, SPRM_P_DYA_AFTER, 120);
    push_paragraph_line_spacing(&mut direct, 360, 1);
    paragraphs.push(("Direct", direct));

    let mut last_valid = Vec::new();
    push_paragraph_spacing_twips(&mut last_valid, SPRM_P_DYA_BEFORE, 200);
    push_paragraph_spacing_twips(&mut last_valid, SPRM_P_DYA_BEFORE, 32_000);
    push_paragraph_spacing_twips(&mut last_valid, SPRM_P_DYA_AFTER, 100);
    push_paragraph_spacing_twips(&mut last_valid, SPRM_P_DYA_AFTER, 32_000);
    push_paragraph_line_spacing(&mut last_valid, 480, 1);
    push_paragraph_line_spacing(&mut last_valid, 32_000, 1);
    paragraphs.push(("LastValid", last_valid));

    let mut at_least = Vec::new();
    push_paragraph_line_spacing(&mut at_least, 240, 0);
    paragraphs.push(("AtLeast", at_least));

    paragraphs.push(("StyleOnly", vec![0x00, 0x46, 0x01, 0x00]));

    let mut style_direct = vec![0x00, 0x46, 0x01, 0x00];
    push_paragraph_spacing_twips(&mut style_direct, SPRM_P_DYA_AFTER, 0);
    push_paragraph_line_spacing(&mut style_direct, 480, 1);
    paragraphs.push(("StyleDirect", style_direct));

    let mut style_at_least = vec![0x00, 0x46, 0x01, 0x00];
    push_paragraph_line_spacing(&mut style_at_least, 240, 0);
    paragraphs.push(("StyleAtLeast", style_at_least));

    let mut style_exact = vec![0x00, 0x46, 0x01, 0x00];
    push_paragraph_line_spacing(&mut style_exact, 0xFF10, 0);
    paragraphs.push(("StyleExact", style_exact));

    let mut style_zero_line = vec![0x00, 0x46, 0x01, 0x00];
    push_paragraph_line_spacing(&mut style_zero_line, 0, 1);
    paragraphs.push(("StyleZeroLine", style_zero_line));

    let mut style_invalid_line = vec![0x00, 0x46, 0x01, 0x00];
    push_paragraph_line_spacing(&mut style_invalid_line, 480, 2);
    paragraphs.push(("StyleInvalidLine", style_invalid_line));

    let mut style_reset = Vec::new();
    push_paragraph_spacing_twips(&mut style_reset, SPRM_P_DYA_BEFORE, 240);
    push_paragraph_line_spacing(&mut style_reset, 480, 1);
    style_reset.extend_from_slice(&[0x00, 0x46, 0x01, 0x00]);
    push_paragraph_spacing_twips(&mut style_reset, SPRM_P_DYA_AFTER, 60);
    paragraphs.push(("StyleReset", style_reset));

    let mut valid_prefix = Vec::new();
    push_paragraph_spacing_twips(&mut valid_prefix, SPRM_P_DYA_BEFORE, 300);
    valid_prefix.extend_from_slice(&SPRM_P_DYA_AFTER.to_le_bytes());
    paragraphs.push(("ValidPrefix", valid_prefix));

    let mut text = String::new();
    let mut runs = Vec::new();
    for (label, grpprl) in paragraphs {
        text.push_str(label);
        text.push('\r');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    let text_end = text.encode_utf16().count() as u32;
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            stylesheet: Some(&stylesheet),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "docx")]
fn legacy_paragraph_pagination_conversion_doc() -> Vec<u8> {
    const KEEP_LINES: u16 = 0x2405;
    const KEEP_NEXT: u16 = 0x2406;
    const PAGE_BREAK_BEFORE: u16 = 0x2407;
    const WIDOW_CONTROL: u16 = 0x2431;

    let mut style_grpprl = Vec::new();
    for (sprm, value) in [
        (KEEP_LINES, 1),
        (KEEP_NEXT, 1),
        (PAGE_BREAK_BEFORE, 1),
        (WIDOW_CONTROL, 0),
    ] {
        style_grpprl.extend_from_slice(&sprm.to_le_bytes());
        style_grpprl.push(value);
    }
    let stylesheet = synthetic_paragraph_stylesheet_grpprl(&style_grpprl);

    let direct = |properties: &[(u16, u8)]| {
        let mut grpprl = Vec::with_capacity(properties.len() * 3);
        for &(sprm, value) in properties {
            grpprl.extend_from_slice(&sprm.to_le_bytes());
            grpprl.push(value);
        }
        grpprl
    };
    let mut style_cleared = vec![0x00, 0x46, 0x01, 0x00];
    style_cleared.extend(direct(&[
        (KEEP_LINES, 0),
        (KEEP_NEXT, 0),
        (PAGE_BREAK_BEFORE, 0),
        (WIDOW_CONTROL, 1),
    ]));
    let paragraphs = [
        ("Default", Vec::new()),
        ("KeepNext", direct(&[(KEEP_NEXT, 1)])),
        ("KeepLines", direct(&[(KEEP_LINES, 1)])),
        ("WidowOff", direct(&[(WIDOW_CONTROL, 0)])),
        ("StyleAll", vec![0x00, 0x46, 0x01, 0x00]),
        ("StyleCleared", style_cleared),
    ];
    let mut text = String::new();
    let mut runs = Vec::new();
    for (label, grpprl) in paragraphs {
        text.push_str(label);
        text.push('\r');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    let text_end = text.encode_utf16().count() as u32;
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            stylesheet: Some(&stylesheet),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

type ParagraphSpacingSignature = (String, Option<f32>, Option<f32>, Option<f32>);

fn paragraph_spacing_signature(model: &DocModel) -> Vec<ParagraphSpacingSignature> {
    model
        .blocks
        .iter()
        .map(|block| {
            let Block::Paragraph(paragraph) = block else {
                panic!("synthetic legacy block must be a paragraph");
            };
            (
                paragraph.text(),
                paragraph.props.spacing.before_pt,
                paragraph.props.spacing.after_pt,
                paragraph.props.spacing.line_pct,
            )
        })
        .collect()
}

fn expected_legacy_paragraph_spacing_signature() -> Vec<ParagraphSpacingSignature> {
    vec![
        ("Default".to_string(), Some(0.0), Some(0.0), Some(1.0)),
        ("Direct".to_string(), Some(12.0), Some(6.0), Some(1.5)),
        ("LastValid".to_string(), Some(10.0), Some(5.0), Some(2.0)),
        ("AtLeast".to_string(), Some(0.0), Some(0.0), None),
        ("StyleOnly".to_string(), Some(18.0), Some(9.0), Some(1.5)),
        ("StyleDirect".to_string(), Some(18.0), Some(0.0), Some(2.0)),
        ("StyleAtLeast".to_string(), Some(18.0), Some(9.0), None),
        ("StyleExact".to_string(), Some(18.0), Some(9.0), None),
        ("StyleZeroLine".to_string(), Some(18.0), Some(9.0), None),
        (
            "StyleInvalidLine".to_string(),
            Some(18.0),
            Some(9.0),
            Some(1.5),
        ),
        ("StyleReset".to_string(), Some(18.0), Some(3.0), Some(1.5)),
        ("ValidPrefix".to_string(), Some(15.0), Some(0.0), Some(1.0)),
    ]
}

#[test]
fn opened_legacy_doc_preserves_bounded_paragraph_spacing() {
    let document = Document::open(&legacy_paragraph_spacing_doc()).unwrap();

    assert_eq!(
        paragraph_spacing_signature(&document.model()),
        expected_legacy_paragraph_spacing_signature()
    );
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_retains_absolute_line_spacing_render_hints() {
    let document = Document::open(&legacy_paragraph_spacing_doc()).unwrap();
    let Backend::Doc(state) = &document.backend else {
        panic!("synthetic legacy document must use the DOC backend");
    };
    let hints = legacy_build_output_from_doc_state(state).line_spacing_hints;

    assert_eq!(hints.len(), document.model().blocks.len());
    assert_eq!(hints[3], Some(crate::model::LineSpacingHint::AtLeast(12.0)));
    assert_eq!(hints[6], Some(crate::model::LineSpacingHint::AtLeast(12.0)));
    assert_eq!(hints[7], Some(crate::model::LineSpacingHint::Exact(12.0)));
    assert_eq!(hints[8], None, "zero multiplier only clears inheritance");
    assert_eq!(hints[9], None, "invalid direct LSPD keeps style multiplier");
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_bounded_paragraph_spacing_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_paragraph_spacing_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_eq!(
        paragraph_spacing_signature(&reopened.model()),
        expected_legacy_paragraph_spacing_signature()
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_absolute_line_spacing_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_paragraph_spacing_doc()).unwrap();
    let converted = legacy.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    let default = docx_paragraph_with_text(&document_xml, "Default");
    assert!(default.contains(r#"w:line="240" w:lineRule="auto""#));
    let at_least = docx_paragraph_with_text(&document_xml, "AtLeast");
    assert!(at_least
        .contains(r#"<w:spacing w:before="0" w:after="0" w:line="240" w:lineRule="atLeast"/>"#));
    let style_at_least = docx_paragraph_with_text(&document_xml, "StyleAtLeast");
    assert!(style_at_least.contains(
        r#"<w:spacing w:before="360" w:after="180" w:line="240" w:lineRule="atLeast"/>"#
    ));
    let style_exact = docx_paragraph_with_text(&document_xml, "StyleExact");
    assert!(style_exact.contains(r#"w:line="240" w:lineRule="exact""#));
    let zero = docx_paragraph_with_text(&document_xml, "StyleZeroLine");
    assert!(!zero.contains("w:line="), "{zero}");
    let invalid = docx_paragraph_with_text(&document_xml, "StyleInvalidLine");
    assert!(invalid.contains(r#"w:line="360" w:lineRule="auto""#));
    assert_eq!(converted, legacy.to_docx());

    let model_only_xml = docx_part(&write_docx(&legacy.model()), "word/document.xml");
    assert!(!model_only_xml.contains(r#"w:lineRule="atLeast""#));
    assert!(!model_only_xml.contains(r#"w:lineRule="exact""#));

    let reopened = Document::open(&converted).unwrap();
    assert_eq!(
        paragraph_spacing_signature(&reopened.model()),
        expected_legacy_paragraph_spacing_signature()
    );
    #[cfg(feature = "render")]
    {
        let Backend::Docx(state) = &reopened.backend else {
            panic!("converted document must use the DOCX backend");
        };
        assert_eq!(
            state.line_spacing_hints[3],
            Some(crate::model::LineSpacingHint::AtLeast(12.0))
        );
        assert_eq!(
            state.line_spacing_hints[6],
            Some(crate::model::LineSpacingHint::AtLeast(12.0))
        );
        assert_eq!(
            state.line_spacing_hints[7],
            Some(crate::model::LineSpacingHint::Exact(12.0))
        );
        assert_eq!(state.line_spacing_hints[8], None);
        assert_eq!(state.line_spacing_hints[9], None);
    }
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_body_and_table_cell_tabs_roundtrip_to_docx() {
    let legacy = Document::open(&legacy_body_and_table_cell_tabs_doc()).unwrap();
    let control = Document::open(&legacy_body_and_table_cell_tabs_doc_with_tabs(false)).unwrap();
    assert_eq!(
        legacy.model(),
        control.model(),
        "legacy custom tabs must remain outside the public model"
    );
    let converted = legacy.to_docx();
    assert_eq!(converted, legacy.to_docx());
    assert_ne!(converted, control.to_docx());
    let document_xml = docx_part(&converted, "word/document.xml");

    let body = docx_paragraph_with_text(&document_xml, "Body");
    assert!(
        body.contains(concat!(
            r#"<w:tabs><w:tab w:val="decimal" w:pos="1080" w:leader="underscore"/>"#,
            r#"<w:tab w:val="right" w:pos="1440" w:leader="hyphen"/></w:tabs>"#,
        )),
        "{body}"
    );
    let cell = docx_paragraph_with_text(&document_xml, "Cell");
    assert!(
        cell.contains(concat!(
            r#"<w:tabs><w:tab w:val="center" w:pos="720" w:leader="dot"/>"#,
            r#"<w:tab w:val="bar" w:pos="1800"/></w:tabs>"#,
        )),
        "{cell}"
    );

    let model_only_xml = docx_part(&write_docx(&legacy.model()), "word/document.xml");
    assert!(!model_only_xml.contains("<w:tabs>"));

    let reopened = Document::open(&converted).unwrap();
    let reopened_xml = docx_part(&reopened.to_docx(), "word/document.xml");
    assert_eq!(reopened_xml.matches("<w:tabs>").count(), 2);
    assert!(reopened_xml.contains(r#"w:val="decimal" w:pos="1080""#));
    assert!(reopened_xml.contains(r#"w:val="bar" w:pos="1800""#));
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_legacy_doc_body_and_table_cell_tabs_change_preview_deterministically() {
    let legacy = Document::open(&legacy_body_and_table_cell_tabs_doc()).unwrap();
    let control = Document::open(&legacy_body_and_table_cell_tabs_doc_with_tabs(false)).unwrap();
    assert_eq!(legacy.model(), control.model());

    let Backend::Doc(state) = &legacy.backend else {
        panic!("synthetic legacy document must use the DOC backend");
    };
    let assembled = legacy_build_output_from_doc_state(state);
    assert_eq!(
        assembled.tab_stops[0],
        vec![
            crate::model::TabStop {
                position_pt: 54.0,
                alignment: crate::model::TabAlignment::Decimal,
                leader: crate::model::TabLeader::Underscore,
            },
            crate::model::TabStop {
                position_pt: 72.0,
                alignment: crate::model::TabAlignment::Right,
                leader: crate::model::TabLeader::Hyphen,
            },
        ]
    );
    assert_eq!(
        assembled.table_cell_tab_stops[1][0][0][0],
        vec![
            crate::model::TabStop {
                position_pt: 36.0,
                alignment: crate::model::TabAlignment::Center,
                leader: crate::model::TabLeader::Dot,
            },
            crate::model::TabStop {
                position_pt: 90.0,
                alignment: crate::model::TabAlignment::Bar,
                leader: crate::model::TabLeader::None,
            },
        ]
    );

    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let rendered = legacy.to_pdf_with_fonts(&fonts);
    let control_rendered = control.to_pdf_with_fonts(&fonts);
    assert!(rendered.starts_with(b"%PDF-"));
    assert_ne!(rendered, control_rendered);
    assert_eq!(rendered, legacy.to_pdf_with_fonts(&fonts));
    assert_eq!(
        control_rendered,
        render_pdf_with_fonts(&legacy.model(), &fonts)
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_top_level_pagination_controls_roundtrip_to_docx() {
    let legacy = Document::open(&legacy_paragraph_pagination_conversion_doc()).unwrap();
    let converted = legacy.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    let default = docx_paragraph_with_text(&document_xml, "Default");
    assert!(!default.contains("<w:keepNext"), "{default}");
    assert!(!default.contains("<w:keepLines"), "{default}");
    assert!(!default.contains("<w:widowControl"), "{default}");
    let keep_next = docx_paragraph_with_text(&document_xml, "KeepNext");
    assert!(keep_next.contains("<w:keepNext/>"), "{keep_next}");
    let keep_lines = docx_paragraph_with_text(&document_xml, "KeepLines");
    assert!(keep_lines.contains("<w:keepLines/>"), "{keep_lines}");
    let widow_off = docx_paragraph_with_text(&document_xml, "WidowOff");
    assert!(
        widow_off.contains(r#"<w:widowControl w:val="0"/>"#),
        "{widow_off}"
    );
    let style_all = docx_paragraph_with_text(&document_xml, "StyleAll");
    assert!(
        style_all.contains(concat!(
            r#"<w:pPr><w:pStyle w:val="Heading1"/><w:keepNext/><w:keepLines/>"#,
            r#"<w:pageBreakBefore/><w:widowControl w:val="0"/>"#,
        )),
        "{style_all}"
    );
    let style_cleared = docx_paragraph_with_text(&document_xml, "StyleCleared");
    assert!(!style_cleared.contains("<w:keepNext"), "{style_cleared}");
    assert!(!style_cleared.contains("<w:keepLines"), "{style_cleared}");
    assert!(
        !style_cleared.contains("<w:pageBreakBefore"),
        "{style_cleared}"
    );
    assert!(
        !style_cleared.contains("<w:widowControl"),
        "{style_cleared}"
    );
    assert_eq!(converted, legacy.to_docx());

    let model_only_xml = docx_part(&write_docx(&legacy.model()), "word/document.xml");
    assert!(!model_only_xml.contains("<w:keepNext"));
    assert!(!model_only_xml.contains("<w:keepLines"));
    assert!(!model_only_xml.contains("<w:widowControl"));

    #[cfg(feature = "render")]
    {
        let reopened = Document::open(&converted).unwrap();
        let Backend::Docx(state) = &reopened.backend else {
            panic!("converted document must use the DOCX backend");
        };
        assert_eq!(
            state.pagination_hints,
            vec![
                crate::model::PaginationHint {
                    widow_control: true,
                    ..crate::model::PaginationHint::default()
                },
                crate::model::PaginationHint {
                    keep_next: true,
                    widow_control: true,
                    ..crate::model::PaginationHint::default()
                },
                crate::model::PaginationHint {
                    keep_lines: true,
                    widow_control: true,
                    ..crate::model::PaginationHint::default()
                },
                crate::model::PaginationHint::default(),
                crate::model::PaginationHint {
                    keep_next: true,
                    keep_lines: true,
                    widow_control: false,
                    after_blank: false,
                },
                crate::model::PaginationHint {
                    widow_control: true,
                    ..crate::model::PaginationHint::default()
                },
            ]
        );
    }
}

#[cfg(feature = "render")]
fn legacy_paragraph_spacing_layout_doc(
    paragraph_count: usize,
    line_spacing: Option<(u16, u16)>,
) -> Vec<u8> {
    let mut text = String::new();
    for index in 0..paragraph_count {
        text.push_str(&format!("line {index}\r"));
    }
    let text_end = text.encode_utf16().count() as u32;
    let mut grpprl = Vec::new();
    if let Some((line_twips, multiple)) = line_spacing {
        push_paragraph_line_spacing(&mut grpprl, line_twips, multiple);
    }
    let runs = [SyntheticPapxRun {
        cp_lim: text_end,
        grpprl,
    }];
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_paragraph_spacing_changes_preview_layout() {
    const PARAGRAPH_COUNT: usize = 40;
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let single = Document::open(&legacy_paragraph_spacing_layout_doc(PARAGRAPH_COUNT, None))
        .unwrap()
        .model();
    let double = Document::open(&legacy_paragraph_spacing_layout_doc(
        PARAGRAPH_COUNT,
        Some((480, 1)),
    ))
    .unwrap()
    .model();
    let mut unset_fallback = single.clone();
    for block in &mut unset_fallback.blocks {
        let Block::Paragraph(paragraph) = block else {
            panic!("synthetic legacy block must be a paragraph");
        };
        paragraph.props.spacing = Default::default();
    }

    let single_layout = layout_pages_with_fonts(&single, &fonts).unwrap();
    let double_layout = layout_pages_with_fonts(&double, &fonts).unwrap();
    let unset_layout = layout_pages_with_fonts(&unset_fallback, &fonts).unwrap();

    assert_eq!(single.blocks.len(), PARAGRAPH_COUNT);
    assert_eq!(
        (
            single_layout.pages,
            single_layout.block_pages[PARAGRAPH_COUNT - 1],
            double_layout.pages,
            double_layout.block_pages[PARAGRAPH_COUNT - 1],
            unset_layout.pages,
            unset_layout.block_pages[PARAGRAPH_COUNT - 1],
        ),
        (1, Some(1), 2, Some(2), 2, Some(2))
    );
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_absolute_line_spacing_changes_preview_layout() {
    const PARAGRAPH_COUNT: usize = 40;
    const EXACT_FIVE_POINTS: u16 = 0xFF9C;
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let exact = Document::open(&legacy_paragraph_spacing_layout_doc(
        PARAGRAPH_COUNT,
        Some((EXACT_FIVE_POINTS, 0)),
    ))
    .unwrap();
    let minimum = Document::open(&legacy_paragraph_spacing_layout_doc(
        PARAGRAPH_COUNT,
        Some((800, 0)),
    ))
    .unwrap();

    assert_eq!(
        exact.model(),
        minimum.model(),
        "legacy absolute line spacing must remain outside the public model"
    );
    let exact_layout = exact.layout_pages_with_fonts(&fonts).unwrap();
    let minimum_layout = minimum.layout_pages_with_fonts(&fonts).unwrap();
    assert!(minimum_layout.pages > exact_layout.pages);

    let exact_pdf = exact.to_pdf_with_fonts(&fonts);
    let minimum_pdf = minimum.to_pdf_with_fonts(&fonts);
    assert!(exact_pdf.starts_with(b"%PDF-"));
    assert!(minimum_pdf.starts_with(b"%PDF-"));
    assert_ne!(exact_pdf, minimum_pdf);
    assert_eq!(exact_pdf, exact.to_pdf_with_fonts(&fonts));
    assert_eq!(minimum_pdf, minimum.to_pdf_with_fonts(&fonts));
}

fn push_legacy_paragraph_shd80(grpprl: &mut Vec<u8>, foreground: u8, background: u8, pattern: u8) {
    assert!(foreground < 32 && background < 32 && pattern < 64);
    grpprl.extend_from_slice(&0x442Du16.to_le_bytes());
    let value = u16::from(foreground) | (u16::from(background) << 5) | (u16::from(pattern) << 10);
    grpprl.extend_from_slice(&value.to_le_bytes());
}

fn push_legacy_paragraph_shd(
    grpprl: &mut Vec<u8>,
    foreground: Option<Color>,
    background: Option<Color>,
    pattern: u16,
) {
    grpprl.extend_from_slice(&0xC64Du16.to_le_bytes());
    grpprl.push(10);
    for color in [foreground, background] {
        if let Some(color) = color {
            grpprl.extend_from_slice(&[color.r, color.g, color.b, 0]);
        } else {
            grpprl.extend_from_slice(&[0, 0, 0, 0xFF]);
        }
    }
    grpprl.extend_from_slice(&pattern.to_le_bytes());
}

fn legacy_paragraph_shading_doc() -> Vec<u8> {
    let clear = Color::rgb(0x11, 0x22, 0x33);
    let solid = Color::rgb(0x44, 0x55, 0x66);
    let equal = Color::rgb(0x24, 0x68, 0xAC);

    let mut paragraphs = vec![("Default", Vec::new())];

    let mut shd80_clear = Vec::new();
    push_legacy_paragraph_shd80(&mut shd80_clear, 0, 7, 0);
    paragraphs.push(("Shd80Clear", shd80_clear));

    let mut shd80_solid = Vec::new();
    push_legacy_paragraph_shd80(&mut shd80_solid, 6, 0, 1);
    paragraphs.push(("Shd80Solid", shd80_solid));

    let mut modern_clear = Vec::new();
    push_legacy_paragraph_shd(&mut modern_clear, None, Some(clear), 0);
    paragraphs.push(("ModernClear", modern_clear));

    let mut modern_solid = Vec::new();
    push_legacy_paragraph_shd(&mut modern_solid, Some(solid), None, 1);
    paragraphs.push(("ModernSolid", modern_solid));

    let mut equal_pattern = Vec::new();
    push_legacy_paragraph_shd(&mut equal_pattern, Some(equal), Some(equal), 8);
    paragraphs.push(("EqualPattern", equal_pattern));

    let mut patterned = Vec::new();
    push_legacy_paragraph_shd80(&mut patterned, 0, 7, 0);
    push_legacy_paragraph_shd(
        &mut patterned,
        Some(Color::rgb(0x10, 0x20, 0x30)),
        Some(Color::rgb(0xA0, 0xB0, 0xC0)),
        8,
    );
    paragraphs.push(("Patterned", patterned));

    let mut automatic = Vec::new();
    push_legacy_paragraph_shd80(&mut automatic, 0, 7, 0);
    push_legacy_paragraph_shd(&mut automatic, None, None, 0);
    paragraphs.push(("Automatic", automatic));

    let mut nil = Vec::new();
    push_legacy_paragraph_shd80(&mut nil, 0, 7, 0);
    nil.extend_from_slice(&0xC64Du16.to_le_bytes());
    nil.extend_from_slice(&[10, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0, 0]);
    paragraphs.push(("Nil", nil));

    let mut style_reset = Vec::new();
    push_legacy_paragraph_shd80(&mut style_reset, 0, 7, 0);
    style_reset.extend_from_slice(&[0x00, 0x46, 0x0A, 0x00]);
    paragraphs.push(("StyleReset", style_reset));

    let mut style_then_direct = vec![0x00, 0x46, 0x0A, 0x00];
    push_legacy_paragraph_shd(&mut style_then_direct, None, Some(clear), 0);
    paragraphs.push(("StyleThenDirect", style_then_direct));

    let mut invalid = Vec::new();
    push_legacy_paragraph_shd80(&mut invalid, 0, 7, 0);
    invalid.extend_from_slice(&0xC64Du16.to_le_bytes());
    invalid.extend_from_slice(&[10, 0, 0, 0, 1, 0x11, 0x22, 0x33, 0, 0, 0]);
    paragraphs.push(("Invalid", invalid));

    let mut truncated = Vec::new();
    push_legacy_paragraph_shd80(&mut truncated, 0, 7, 0);
    truncated.extend_from_slice(&[0x4D, 0xC6, 10, 0, 0]);
    paragraphs.push(("Truncated", truncated));

    let mut text = String::new();
    let mut runs = Vec::new();
    for (label, grpprl) in paragraphs {
        text.push_str(label);
        text.push('\r');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    let text_end = text.encode_utf16().count() as u32;
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn legacy_paragraph_style_shading_doc() -> Vec<u8> {
    let inherited = Color::rgb(0x18, 0x52, 0x86);
    let recovered = Color::rgb(0x24, 0x68, 0xAC);
    let direct = Color::rgb(0x44, 0x55, 0x66);

    let mut root_style = Vec::new();
    push_legacy_paragraph_shd(&mut root_style, None, Some(inherited), 0);
    let inherited_style = Vec::new();
    let mut suppressed_style = Vec::new();
    push_legacy_paragraph_shd(&mut suppressed_style, None, None, 0);
    let mut recovered_style = Vec::new();
    push_legacy_paragraph_shd(&mut recovered_style, None, Some(recovered), 0);
    let stylesheet = synthetic_paragraph_stylesheet_from_styles(&[
        (0, 0, 0x0FFF, "Normal", &root_style),
        (1, 0x0FFE, 0, "Inherited", &inherited_style),
        (2, 0x0FFE, 1, "Suppressed", &suppressed_style),
        (3, 0x0FFE, 2, "Recovered", &recovered_style),
    ]);

    let style = |istd: u16| {
        let mut grpprl = Vec::from(0x4600u16.to_le_bytes());
        grpprl.extend_from_slice(&istd.to_le_bytes());
        grpprl
    };
    let mut direct_valid = style(1);
    push_legacy_paragraph_shd(&mut direct_valid, Some(direct), None, 1);
    let mut direct_suppress = style(1);
    push_legacy_paragraph_shd(&mut direct_suppress, None, None, 0);
    let mut direct_before_style = Vec::new();
    push_legacy_paragraph_shd(&mut direct_before_style, Some(direct), None, 1);
    direct_before_style.extend_from_slice(&style(1));
    let mut direct_recovery = style(2);
    push_legacy_paragraph_shd(&mut direct_recovery, Some(direct), None, 1);
    let mut direct_invalid = style(1);
    direct_invalid.extend_from_slice(&0xC64Du16.to_le_bytes());
    direct_invalid.extend_from_slice(&[10, 0, 0, 0, 1, 0x11, 0x22, 0x33, 0, 0, 0]);
    let mut direct_truncated = style(1);
    direct_truncated.extend_from_slice(&[0x4D, 0xC6, 10, 0, 0]);

    let paragraphs = [
        ("RootStyle", Vec::new()),
        ("InheritedStyle", style(1)),
        ("SuppressedStyle", style(2)),
        ("RecoveredStyle", style(3)),
        ("DirectValid", direct_valid),
        ("DirectSuppress", direct_suppress),
        ("DirectBeforeStyle", direct_before_style),
        ("DirectRecovery", direct_recovery),
        ("DirectInvalid", direct_invalid),
        ("DirectTruncated", direct_truncated),
    ];
    let mut text = String::new();
    let mut runs = Vec::new();
    for (label, grpprl) in paragraphs {
        text.push_str(label);
        text.push('\r');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    let text_end = text.encode_utf16().count() as u32;

    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            stylesheet: Some(&stylesheet),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn expected_legacy_paragraph_style_shading_signature() -> Vec<(String, Option<Color>)> {
    let inherited = Some(Color::rgb(0x18, 0x52, 0x86));
    let recovered = Some(Color::rgb(0x24, 0x68, 0xAC));
    let direct = Some(Color::rgb(0x44, 0x55, 0x66));
    vec![
        ("RootStyle".to_string(), inherited),
        ("InheritedStyle".to_string(), inherited),
        ("SuppressedStyle".to_string(), None),
        ("RecoveredStyle".to_string(), recovered),
        ("DirectValid".to_string(), direct),
        ("DirectSuppress".to_string(), None),
        ("DirectBeforeStyle".to_string(), inherited),
        ("DirectRecovery".to_string(), direct),
        ("DirectInvalid".to_string(), None),
        ("DirectTruncated".to_string(), None),
    ]
}

fn paragraph_shading_signature(model: &DocModel) -> Vec<(String, Option<Color>)> {
    model
        .blocks
        .iter()
        .map(|block| {
            let Block::Paragraph(paragraph) = block else {
                panic!("synthetic legacy block must be a paragraph");
            };
            (paragraph.text(), paragraph.props.shading)
        })
        .collect()
}

fn expected_legacy_paragraph_shading_signature() -> Vec<(String, Option<Color>)> {
    vec![
        ("Default".to_string(), None),
        ("Shd80Clear".to_string(), Some(Color::rgb(0xFF, 0xFF, 0))),
        ("Shd80Solid".to_string(), Some(Color::rgb(0xFF, 0, 0))),
        (
            "ModernClear".to_string(),
            Some(Color::rgb(0x11, 0x22, 0x33)),
        ),
        (
            "ModernSolid".to_string(),
            Some(Color::rgb(0x44, 0x55, 0x66)),
        ),
        (
            "EqualPattern".to_string(),
            Some(Color::rgb(0x24, 0x68, 0xAC)),
        ),
        ("Patterned".to_string(), None),
        ("Automatic".to_string(), None),
        ("Nil".to_string(), None),
        ("StyleReset".to_string(), None),
        (
            "StyleThenDirect".to_string(),
            Some(Color::rgb(0x11, 0x22, 0x33)),
        ),
        ("Invalid".to_string(), None),
        ("Truncated".to_string(), None),
    ]
}

#[test]
fn opened_legacy_doc_preserves_bounded_direct_paragraph_shading() {
    let document = Document::open(&legacy_paragraph_shading_doc()).unwrap();

    assert_eq!(
        paragraph_shading_signature(&document.model()),
        expected_legacy_paragraph_shading_signature()
    );
}

#[test]
fn opened_legacy_doc_resolves_paragraph_style_shading_before_direct_overrides() {
    let document = Document::open(&legacy_paragraph_style_shading_doc()).unwrap();

    assert_eq!(
        paragraph_shading_signature(&document.model()),
        expected_legacy_paragraph_style_shading_signature()
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_style_derived_paragraph_shading_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_paragraph_style_shading_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_eq!(
        paragraph_shading_signature(&reopened.model()),
        expected_legacy_paragraph_style_shading_signature()
    );
}

#[cfg(feature = "render")]
#[test]
fn legacy_doc_style_derived_shading_changes_pdf_without_changing_layout() {
    let recovered = Document::open(&legacy_paragraph_style_shading_doc())
        .unwrap()
        .model();
    let mut baseline = recovered.clone();
    for block in &mut baseline.blocks {
        let Block::Paragraph(paragraph) = block else {
            panic!("synthetic legacy block must be a paragraph");
        };
        paragraph.props.shading = None;
    }

    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let recovered_pdf = render_pdf_with_fonts(&recovered, &fonts);
    let baseline_pdf = render_pdf_with_fonts(&baseline, &fonts);

    assert_ne!(recovered_pdf, baseline_pdf);
    assert_eq!(recovered_pdf, render_pdf_with_fonts(&recovered, &fonts));
    assert_eq!(
        layout_pages_with_fonts(&recovered, &fonts).unwrap(),
        layout_pages_with_fonts(&baseline, &fonts).unwrap()
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_bounded_direct_paragraph_shading_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_paragraph_shading_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_eq!(
        paragraph_shading_signature(&reopened.model()),
        expected_legacy_paragraph_shading_signature()
    );
}

#[cfg(feature = "render")]
#[test]
fn legacy_doc_paragraph_shading_changes_pdf_without_changing_layout() {
    let recovered = Document::open(&legacy_paragraph_shading_doc())
        .unwrap()
        .model();
    let mut baseline = recovered.clone();
    for block in &mut baseline.blocks {
        let Block::Paragraph(paragraph) = block else {
            panic!("synthetic legacy block must be a paragraph");
        };
        paragraph.props.shading = None;
    }

    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let recovered_pdf = render_pdf_with_fonts(&recovered, &fonts);
    let baseline_pdf = render_pdf_with_fonts(&baseline, &fonts);

    assert_ne!(recovered_pdf, baseline_pdf);
    assert_eq!(recovered_pdf, render_pdf_with_fonts(&recovered, &fonts));
    assert_eq!(
        layout_pages_with_fonts(&recovered, &fonts).unwrap(),
        layout_pages_with_fonts(&baseline, &fonts).unwrap()
    );
}

#[test]
fn opened_legacy_doc_preserves_direct_paragraph_bidi_and_justification() {
    let document = Document::open(&legacy_paragraph_bidi_doc()).unwrap();

    assert_eq!(
        paragraph_layouts(&document.model()),
        expected_legacy_paragraph_layouts()
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_direct_paragraph_bidi_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_paragraph_bidi_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_eq!(
        paragraph_layouts(&reopened.model()),
        expected_legacy_paragraph_layouts()
    );
}

fn legacy_paragraph_style_bidi_doc(style_properties: &[(u16, u8)]) -> Vec<u8> {
    let paragraphs = [
        ("StyleOnly", vec![0x00, 0x46, 0x01, 0x00]),
        ("DirectLtr", vec![0x00, 0x46, 0x01, 0x00, 0x41, 0x24, 0x00]),
        (
            "DirectPhysicalLeft",
            vec![0x00, 0x46, 0x01, 0x00, 0x03, 0x24, 0x00],
        ),
    ];
    let mut text = String::new();
    let mut runs = Vec::new();
    for (label, grpprl) in paragraphs {
        text.push_str(label);
        text.push('\r');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    let text_end = text.encode_utf16().count() as u32;
    let stylesheet = synthetic_paragraph_stylesheet(style_properties);
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            stylesheet: Some(&stylesheet),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn expected_legacy_paragraph_style_layouts() -> Vec<(String, bool, Align)> {
    vec![
        ("StyleOnly".to_string(), true, Align::Right),
        ("DirectLtr".to_string(), false, Align::Left),
        ("DirectPhysicalLeft".to_string(), true, Align::Left),
    ]
}

#[test]
fn opened_legacy_doc_resolves_paragraph_style_bidi_before_direct_overrides() {
    let document = Document::open(&legacy_paragraph_style_bidi_doc(&[
        (0x2441, 1),
        (0x2461, 0),
    ]))
    .unwrap();

    assert_eq!(
        paragraph_layouts(&document.model()),
        expected_legacy_paragraph_style_layouts()
    );
}

#[test]
fn opened_legacy_doc_resolves_physical_justification_from_paragraph_style() {
    let document = Document::open(&legacy_paragraph_style_bidi_doc(&[
        (0x2441, 1),
        (0x2403, 0),
    ]))
    .unwrap();

    assert_eq!(
        paragraph_layouts(&document.model())[0],
        ("StyleOnly".to_string(), true, Align::Left)
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_paragraph_style_bidi_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_paragraph_style_bidi_doc(&[
        (0x2441, 1),
        (0x2461, 0),
    ]))
    .unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_eq!(
        paragraph_layouts(&reopened.model()),
        expected_legacy_paragraph_style_layouts()
    );
}

fn legacy_table_cell_paragraph_bidi_doc() -> Vec<u8> {
    let text = "First\u{7}Second\u{7}\u{7}";
    let first_cell_end = "First\u{7}".encode_utf16().count() as u32;
    let second_cell_end = "First\u{7}Second\u{7}".encode_utf16().count() as u32;
    let row_end = text.encode_utf16().count() as u32;
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x30, 0x00, // sprmTDefTable, cb=48
        0x02, // two cells
        0x00, 0x00, 0xE8, 0x03, 0xD0, 0x07, // boundaries 0..1000..2000
    ];
    row_grpprl.extend_from_slice(&[0u8; 40]);
    let runs = [
        SyntheticPapxRun {
            cp_lim: first_cell_end,
            grpprl: vec![
                0x16, 0x24, 0x01, // sprmPFInTable
                0x41, 0x24, 0x01, // sprmPFBiDi
                0x03, 0x24, 0x00, // sprmPJc80 physical left
            ],
        },
        SyntheticPapxRun {
            cp_lim: second_cell_end,
            grpprl: vec![0x16, 0x24, 0x01],
        },
        SyntheticPapxRun {
            cp_lim: row_end,
            grpprl: row_grpprl,
        },
    ];
    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [row_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn assert_rtl_paragraph_inside_ltr_table(model: &DocModel) {
    let Block::Table(table) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a table");
    };
    assert!(!table.bidi_visual);
    assert_eq!(table.rows[0].cells.len(), 2);
    let Block::Paragraph(first) = &table.rows[0].cells[0].blocks[0] else {
        panic!("synthetic first table cell must contain a paragraph");
    };
    let Block::Paragraph(second) = &table.rows[0].cells[1].blocks[0] else {
        panic!("synthetic second table cell must contain a paragraph");
    };
    assert_eq!(first.text(), "First");
    assert!(first.props.bidi);
    assert_eq!(first.props.align, Align::Left);
    assert_eq!(second.text(), "Second");
    assert!(!second.props.bidi);
    assert_eq!(second.props.align, Align::Left);
}

#[test]
fn opened_legacy_doc_keeps_paragraph_bidi_independent_from_table_direction() {
    let document = Document::open(&legacy_table_cell_paragraph_bidi_doc()).unwrap();

    assert_rtl_paragraph_inside_ltr_table(&document.model());
}

#[cfg(feature = "docx")]
#[test]
fn legacy_table_cell_paragraph_bidi_roundtrips_without_mirroring_table() {
    let legacy = Document::open(&legacy_table_cell_paragraph_bidi_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_rtl_paragraph_inside_ltr_table(&reopened.model());
}

#[cfg(feature = "render")]
fn legacy_inherited_table_cell_spacing_doc(paragraph_count: usize) -> Vec<u8> {
    const SPRM_P_DYA_BEFORE: u16 = 0xA413;
    const SPRM_P_DYA_AFTER: u16 = 0xA414;

    let mut style_spacing = Vec::new();
    push_paragraph_spacing_twips(&mut style_spacing, SPRM_P_DYA_BEFORE, 220);
    push_paragraph_spacing_twips(&mut style_spacing, SPRM_P_DYA_AFTER, 140);
    let stylesheet = synthetic_paragraph_stylesheet_from_styles(&[
        (0, 0, 0x0FFF, "Normal", &[]),
        (1, 0x0FFE, 0, "CellSpacing", &style_spacing),
        (2, 0x0FFD, 1, "CellSpacingChild", &[]),
    ]);

    let mut text = String::new();
    for index in 0..paragraph_count {
        text.push_str(&format!("cell paragraph {index}"));
        text.push(if index + 1 == paragraph_count {
            '\u{7}'
        } else {
            '\r'
        });
    }
    let cell_end = text.encode_utf16().count() as u32;
    let mut runs = vec![SyntheticPapxRun {
        cp_lim: cell_end,
        grpprl: vec![
            0x16, 0x24, 0x01, // sprmPFInTable
            0x00, 0x46, 0x02, 0x00, // sprmPIstd = child style 2
        ],
    }];
    text.push('\u{7}');
    let row_end = text.encode_utf16().count() as u32;
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
        0x01, // one cell
        0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
    ];
    row_grpprl.extend_from_slice(&[0u8; 20]);
    runs.push(SyntheticPapxRun {
        cp_lim: row_end,
        grpprl: row_grpprl,
    });

    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [row_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            stylesheet: Some(&stylesheet),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_absolute_table_cell_spacing_doc(
    paragraph_count: usize,
    line_spacing: (u16, u16),
) -> Vec<u8> {
    let mut text = String::new();
    for index in 0..paragraph_count {
        text.push_str(&format!("cell paragraph {index}"));
        text.push(if index + 1 == paragraph_count {
            '\u{7}'
        } else {
            '\r'
        });
    }
    let cell_end = text.encode_utf16().count() as u32;
    let mut cell_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
    ];
    push_paragraph_line_spacing(&mut cell_grpprl, line_spacing.0, line_spacing.1);
    let mut runs = vec![SyntheticPapxRun {
        cp_lim: cell_end,
        grpprl: cell_grpprl,
    }];
    text.push('\u{7}');
    let row_end = text.encode_utf16().count() as u32;
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
        0x01, // one cell
        0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
    ];
    row_grpprl.extend_from_slice(&[0u8; 20]);
    runs.push(SyntheticPapxRun {
        cp_lim: row_end,
        grpprl: row_grpprl,
    });

    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [row_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_inherited_cell_spacing_changes_preview_deterministically() {
    const PARAGRAPH_COUNT: usize = 40;
    let recovered = Document::open(&legacy_inherited_table_cell_spacing_doc(PARAGRAPH_COUNT))
        .unwrap()
        .model();
    let Block::Table(table) = &recovered.blocks[0] else {
        panic!("synthetic legacy block must be a table");
    };
    let paragraphs = table.rows[0].cells[0]
        .blocks
        .iter()
        .map(|block| {
            let Block::Paragraph(paragraph) = block else {
                panic!("synthetic legacy cell block must be a paragraph");
            };
            paragraph
        })
        .collect::<Vec<_>>();
    assert_eq!(paragraphs.len(), PARAGRAPH_COUNT);
    assert!(paragraphs.iter().all(|paragraph| {
        paragraph.props.spacing.before_pt == Some(11.0)
            && paragraph.props.spacing.after_pt == Some(7.0)
    }));

    let mut compact = recovered.clone();
    let Block::Table(compact_table) = &mut compact.blocks[0] else {
        panic!("synthetic legacy block must remain a table");
    };
    for block in &mut compact_table.rows[0].cells[0].blocks {
        let Block::Paragraph(paragraph) = block else {
            panic!("synthetic legacy cell block must remain a paragraph");
        };
        paragraph.props.spacing.before_pt = Some(0.0);
        paragraph.props.spacing.after_pt = Some(0.0);
    }

    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let compact_layout = layout_pages_with_fonts(&compact, &fonts).unwrap();
    let recovered_layout = layout_pages_with_fonts(&recovered, &fonts).unwrap();
    assert_eq!(
        recovered_layout,
        layout_pages_with_fonts(&recovered, &fonts).unwrap()
    );
    assert!(recovered_layout.pages > compact_layout.pages);

    let compact_pdf = render_pdf_with_fonts(&compact, &fonts);
    let recovered_pdf = render_pdf_with_fonts(&recovered, &fonts);
    assert_ne!(recovered_pdf, compact_pdf);
    assert_eq!(recovered_pdf, render_pdf_with_fonts(&recovered, &fonts));
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_absolute_table_cell_spacing_changes_preview_layout() {
    const PARAGRAPH_COUNT: usize = 40;
    const EXACT_FIVE_POINTS: u16 = 0xFF9C;
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let exact = Document::open(&legacy_absolute_table_cell_spacing_doc(
        PARAGRAPH_COUNT,
        (EXACT_FIVE_POINTS, 0),
    ))
    .unwrap();
    let minimum = Document::open(&legacy_absolute_table_cell_spacing_doc(
        PARAGRAPH_COUNT,
        (800, 0),
    ))
    .unwrap();

    assert_eq!(
        exact.model(),
        minimum.model(),
        "legacy table-cell absolute spacing must remain outside the public model"
    );
    let Backend::Doc(exact_state) = &exact.backend else {
        panic!("synthetic legacy document must use the DOC backend");
    };
    let Backend::Doc(minimum_state) = &minimum.backend else {
        panic!("synthetic legacy document must use the DOC backend");
    };
    let exact_hints = legacy_build_output_from_doc_state(exact_state).table_cell_line_spacing;
    let minimum_hints = legacy_build_output_from_doc_state(minimum_state).table_cell_line_spacing;
    assert_eq!(exact_hints.len(), 1);
    assert_eq!(exact_hints[0].len(), 1);
    assert_eq!(exact_hints[0][0].len(), 1);
    assert_eq!(exact_hints[0][0][0].len(), PARAGRAPH_COUNT);
    assert_eq!(minimum_hints.len(), 1);
    assert_eq!(minimum_hints[0].len(), 1);
    assert_eq!(minimum_hints[0][0].len(), 1);
    assert_eq!(minimum_hints[0][0][0].len(), PARAGRAPH_COUNT);
    assert!(exact_hints[0][0][0]
        .iter()
        .all(|hint| *hint == Some(crate::model::LineSpacingHint::Exact(5.0))));
    assert!(minimum_hints[0][0][0]
        .iter()
        .all(|hint| *hint == Some(crate::model::LineSpacingHint::AtLeast(40.0))));
    let exact_layout = exact.layout_pages_with_fonts(&fonts).unwrap();
    let minimum_layout = minimum.layout_pages_with_fonts(&fonts).unwrap();
    assert!(minimum_layout.pages > exact_layout.pages);

    let exact_pdf = exact.to_pdf_with_fonts(&fonts);
    let minimum_pdf = minimum.to_pdf_with_fonts(&fonts);
    assert!(exact_pdf.starts_with(b"%PDF-"));
    assert!(minimum_pdf.starts_with(b"%PDF-"));
    assert_ne!(exact_pdf, minimum_pdf);
    assert_eq!(exact_pdf, exact.to_pdf_with_fonts(&fonts));
    assert_eq!(minimum_pdf, minimum.to_pdf_with_fonts(&fonts));
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_table_cell_absolute_line_spacing_roundtrips_to_docx() {
    let convert = |line_spacing| {
        let legacy =
            Document::open(&legacy_absolute_table_cell_spacing_doc(2, line_spacing)).unwrap();
        let converted = legacy.to_docx();
        let document_xml = docx_part(&converted, "word/document.xml");
        (legacy, converted, document_xml)
    };

    let (exact, exact_docx, exact_xml) = convert((0xFF9C, 0));
    assert_eq!(
        exact_xml
            .matches(r#"w:line="100" w:lineRule="exact""#)
            .count(),
        2,
        "{exact_xml}"
    );
    assert_eq!(exact_docx, exact.to_docx());

    let (minimum, minimum_docx, minimum_xml) = convert((800, 0));
    assert_eq!(
        minimum_xml
            .matches(r#"w:line="800" w:lineRule="atLeast""#)
            .count(),
        2,
        "{minimum_xml}"
    );
    assert_eq!(minimum_docx, minimum.to_docx());

    let model_only_xml = docx_part(&write_docx(&exact.model()), "word/document.xml");
    assert!(!model_only_xml.contains(r#"w:lineRule="exact""#));
    assert!(!model_only_xml.contains(r#"w:lineRule="atLeast""#));

    let docx_backed = Document::open(&exact_docx).unwrap();
    let docx_backed_xml = docx_part(&docx_backed.to_docx(), "word/document.xml");
    assert_eq!(docx_backed_xml.matches(r#"w:lineRule="exact""#).count(), 2);
    assert!(!docx_backed_xml.contains(r#"w:lineRule="atLeast""#));

    #[cfg(feature = "render")]
    {
        let reopened_hints = |bytes: &[u8]| {
            let reopened = Document::open(bytes).unwrap();
            let Backend::Docx(state) = reopened.backend else {
                panic!("converted document must use the DOCX backend");
            };
            state
                .table_cell_line_spacing
                .into_iter()
                .find(|table| !table.is_empty())
                .and_then(|table| table.first().cloned())
                .and_then(|row| row.first().cloned())
                .expect("converted table-cell line-spacing hints")
        };
        assert_eq!(
            reopened_hints(&exact_docx),
            vec![
                Some(crate::model::LineSpacingHint::Exact(5.0)),
                Some(crate::model::LineSpacingHint::Exact(5.0)),
            ]
        );
        assert_eq!(
            reopened_hints(&minimum_docx),
            vec![
                Some(crate::model::LineSpacingHint::AtLeast(40.0)),
                Some(crate::model::LineSpacingHint::AtLeast(40.0)),
            ]
        );
    }
}

fn legacy_table_bidi_doc() -> Vec<u8> {
    let rows = [
        (
            "A1",
            "A2",
            [(0x560Bu16, 1u16), (0x5664u16, 0u16)],
            [0i16, 1000, 2000],
        ),
        (
            "B1",
            "B2",
            [(0x5664u16, 1u16), (0x560Bu16, 0u16)],
            [0i16, 1000, 2000],
        ),
        (
            "C1",
            "C2",
            [(0x560Bu16, 0u16), (0x5664u16, 0u16)],
            [0i16, 1000, 4000],
        ),
    ];
    let mut text = String::new();
    let mut runs = Vec::new();
    for (first, second, direction, boundaries) in rows {
        text.push_str(first);
        text.push('\u{7}');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl: vec![0x16, 0x24, 0x01],
        });
        text.push_str(second);
        text.push('\u{7}');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl: vec![0x16, 0x24, 0x01],
        });
        text.push('\u{7}');
        let mut row_grpprl = vec![
            0x16, 0x24, 0x01, // sprmPFInTable
            0x17, 0x24, 0x01, // sprmPFTtp
        ];
        for (sprm, value) in direction {
            row_grpprl.extend_from_slice(&sprm.to_le_bytes());
            row_grpprl.extend_from_slice(&value.to_le_bytes());
        }
        row_grpprl.extend_from_slice(&[
            0x08, 0xD6, 0x30, 0x00, // sprmTDefTable, cb=48
            0x02, // two cells
        ]);
        for boundary in boundaries {
            row_grpprl.extend_from_slice(&boundary.to_le_bytes());
        }
        row_grpprl.extend_from_slice(&[0u8; 40]);
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl: row_grpprl,
        });
    }
    let text_end = text.encode_utf16().count() as u32;
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn legacy_table_bidi_signature(model: &DocModel) -> Vec<(bool, Vec<Vec<String>>)> {
    model
        .blocks
        .iter()
        .map(|block| {
            let Block::Table(table) = block else {
                panic!("synthetic legacy block must be a table");
            };
            (
                table.bidi_visual,
                table
                    .rows
                    .iter()
                    .map(|row| row.cells.iter().map(Cell::text).collect())
                    .collect(),
            )
        })
        .collect()
}

fn expected_legacy_table_bidi_signature() -> Vec<(bool, Vec<Vec<String>>)> {
    vec![
        (
            true,
            vec![
                vec!["A1".to_string(), "A2".to_string()],
                vec!["B1".to_string(), "B2".to_string()],
            ],
        ),
        (false, vec![vec!["C1".to_string(), "C2".to_string()]]),
    ]
}

#[test]
fn opened_legacy_doc_preserves_direct_table_bidi_and_direction_boundaries() {
    let document = Document::open(&legacy_table_bidi_doc()).unwrap();
    let model = document.model();

    assert_eq!(
        legacy_table_bidi_signature(&model),
        expected_legacy_table_bidi_signature()
    );
    let [Block::Table(rtl), Block::Table(ltr)] = model.blocks.as_slice() else {
        panic!("direction change must split the synthetic tables");
    };
    assert_eq!(rtl.col_widths_pct, vec![0.5, 0.5]);
    assert_eq!(ltr.col_widths_pct, vec![0.25, 0.75]);
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_table_bidi_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_table_bidi_doc()).unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();

    assert_eq!(
        legacy_table_bidi_signature(&reopened.model()),
        expected_legacy_table_bidi_signature()
    );
}

#[derive(Clone, Copy)]
enum SyntheticLegacyTableBorderSource {
    EmbeddedTc80,
    DirectCompatibility,
    DirectModern,
}

fn legacy_table_borders_doc(
    bidi_visual: bool,
    source: SyntheticLegacyTableBorderSource,
    auto_color: bool,
) -> Vec<u8> {
    let mut borders80 = [
        [2, 0x01, 2, 0],
        [4, 0x03, 3, 0],
        [6, 0x06, 4, 0],
        [8, 0x07, 5, 0],
        [10, 0x01, 6, 0],
        [12, 0x03, 7, 0],
    ];
    if auto_color {
        for border in &mut borders80 {
            border[2] = 0;
        }
    }
    let mut text = String::new();
    let mut runs = Vec::new();
    for (row_index, (first, second)) in [("A1", "A2"), ("B1", "B2")].into_iter().enumerate() {
        text.push_str(first);
        text.push('\u{7}');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl: vec![0x16, 0x24, 0x01],
        });
        text.push_str(second);
        text.push('\u{7}');
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl: vec![0x16, 0x24, 0x01],
        });
        text.push('\u{7}');
        let mut row_grpprl = vec![
            0x16, 0x24, 0x01, // sprmPFInTable
            0x17, 0x24, 0x01, // sprmPFTtp
        ];
        if bidi_visual {
            row_grpprl.extend_from_slice(&[
                0x0B, 0x56, 0x01, 0x00, // sprmTFBiDi
            ]);
        }
        row_grpprl.extend_from_slice(&[
            0x08, 0xD6, 0x30, 0x00, // sprmTDefTable, cb=48
            0x02, // two cells
            0x00, 0x00, 0xE8, 0x03, 0xD0, 0x07, // boundaries 0..1000..2000
        ]);
        match source {
            SyntheticLegacyTableBorderSource::EmbeddedTc80 => {
                let cell_borders = if row_index == 0 {
                    [
                        [borders80[0], borders80[1], borders80[4], borders80[5]],
                        [borders80[0], borders80[5], borders80[4], borders80[3]],
                    ]
                } else {
                    [
                        [borders80[4], borders80[1], borders80[2], borders80[5]],
                        [borders80[4], borders80[5], borders80[2], borders80[3]],
                    ]
                };
                for borders in cell_borders {
                    row_grpprl.extend_from_slice(&[0u8; 4]);
                    for border in borders {
                        row_grpprl.extend_from_slice(&border);
                    }
                }
            }
            SyntheticLegacyTableBorderSource::DirectCompatibility
            | SyntheticLegacyTableBorderSource::DirectModern => {
                row_grpprl.extend_from_slice(&[0u8; 40]);
            }
        }
        match source {
            SyntheticLegacyTableBorderSource::EmbeddedTc80 => {}
            SyntheticLegacyTableBorderSource::DirectCompatibility => {
                row_grpprl.extend_from_slice(&[
                    0x05, 0xD6, 0x18, // sprmTTableBorders80, cb=24
                ]);
                for border in borders80 {
                    row_grpprl.extend_from_slice(&border);
                }
            }
            SyntheticLegacyTableBorderSource::DirectModern => {
                row_grpprl.extend_from_slice(&[
                    0x13, 0xD6, 0x30, // sprmTTableBorders, cb=48
                ]);
                for (border, color) in borders80.into_iter().zip([
                    Color::rgb(0, 0, 0xFF),
                    Color::rgb(0, 0xFF, 0xFF),
                    Color::rgb(0, 0xFF, 0),
                    Color::rgb(0xFF, 0, 0xFF),
                    Color::rgb(0xFF, 0, 0),
                    Color::rgb(0xFF, 0xFF, 0),
                ]) {
                    row_grpprl.extend_from_slice(&[
                        color.r, color.g, color.b, 0, border[0], border[1], 0, 0,
                    ]);
                }
            }
        }
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl: row_grpprl,
        });
    }
    let text_end = text.encode_utf16().count() as u32;
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

fn legacy_table_borders80_doc(bidi_visual: bool) -> Vec<u8> {
    legacy_table_borders_doc(
        bidi_visual,
        SyntheticLegacyTableBorderSource::DirectCompatibility,
        false,
    )
}

type LegacyTableBorderSignature = Vec<(
    TableBorderSide,
    Option<Color>,
    Option<u16>,
    Option<TableBorderStyle>,
)>;

fn legacy_table_border_signature(model: &DocModel) -> LegacyTableBorderSignature {
    let Block::Table(table) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a table");
    };
    [
        TableBorderSide::Top,
        TableBorderSide::Left,
        TableBorderSide::Bottom,
        TableBorderSide::Right,
        TableBorderSide::InsideHorizontal,
        TableBorderSide::InsideVertical,
    ]
    .into_iter()
    .map(|side| {
        (
            side,
            table.border_colors.get(side).or(table.border_color),
            table.border_sizes.get(side).or(table.border_size_eighths),
            table.border_styles.get(side).or(table.border_style),
        )
    })
    .collect()
}

fn expected_legacy_table_border_signature(bidi_visual: bool) -> LegacyTableBorderSignature {
    let logical_left = (
        Some(Color::rgb(0, 0xFF, 0xFF)),
        Some(4),
        Some(TableBorderStyle::Double),
    );
    let logical_right = (
        Some(Color::rgb(0xFF, 0, 0xFF)),
        Some(8),
        Some(TableBorderStyle::Dashed),
    );
    let (left, right) = if bidi_visual {
        (logical_right, logical_left)
    } else {
        (logical_left, logical_right)
    };
    vec![
        (
            TableBorderSide::Top,
            Some(Color::rgb(0, 0, 0xFF)),
            Some(2),
            Some(TableBorderStyle::Single),
        ),
        (TableBorderSide::Left, left.0, left.1, left.2),
        (
            TableBorderSide::Bottom,
            Some(Color::rgb(0, 0xFF, 0)),
            Some(6),
            Some(TableBorderStyle::Dotted),
        ),
        (TableBorderSide::Right, right.0, right.1, right.2),
        (
            TableBorderSide::InsideHorizontal,
            Some(Color::rgb(0xFF, 0, 0)),
            Some(10),
            Some(TableBorderStyle::Single),
        ),
        (
            TableBorderSide::InsideVertical,
            Some(Color::rgb(0xFF, 0xFF, 0)),
            Some(12),
            Some(TableBorderStyle::Double),
        ),
    ]
}

#[test]
fn opened_legacy_doc_recovers_coherent_direct_table_borders80() {
    let document = Document::open(&legacy_table_borders80_doc(false)).unwrap();

    assert_eq!(
        legacy_table_border_signature(&document.model()),
        expected_legacy_table_border_signature(false)
    );
}

#[test]
fn opened_legacy_doc_recovers_coherent_embedded_tc80_table_borders() {
    for bidi_visual in [false, true] {
        let document = Document::open(&legacy_table_borders_doc(
            bidi_visual,
            SyntheticLegacyTableBorderSource::EmbeddedTc80,
            false,
        ))
        .unwrap();

        assert_eq!(
            legacy_table_border_signature(&document.model()),
            expected_legacy_table_border_signature(bidi_visual)
        );
    }
}

#[test]
fn opened_legacy_doc_maps_logical_table_borders80_to_physical_rtl_sides() {
    let document = Document::open(&legacy_table_borders80_doc(true)).unwrap();

    assert_eq!(
        legacy_table_border_signature(&document.model()),
        expected_legacy_table_border_signature(true)
    );
}

#[test]
fn opened_legacy_doc_recovers_coherent_direct_modern_table_borders() {
    for bidi_visual in [false, true] {
        let document = Document::open(&legacy_table_borders_doc(
            bidi_visual,
            SyntheticLegacyTableBorderSource::DirectModern,
            false,
        ))
        .unwrap();

        assert_eq!(
            legacy_table_border_signature(&document.model()),
            expected_legacy_table_border_signature(bidi_visual)
        );
    }
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_table_borders_roundtrip_to_docx() {
    for source in [
        SyntheticLegacyTableBorderSource::EmbeddedTc80,
        SyntheticLegacyTableBorderSource::DirectCompatibility,
        SyntheticLegacyTableBorderSource::DirectModern,
    ] {
        for bidi_visual in [false, true] {
            let legacy =
                Document::open(&legacy_table_borders_doc(bidi_visual, source, false)).unwrap();
            let reopened = Document::open(&legacy.to_docx()).unwrap();

            assert_eq!(
                legacy_table_border_signature(&reopened.model()),
                expected_legacy_table_border_signature(bidi_visual)
            );
        }
    }

    let legacy = Document::open(&legacy_table_borders_doc(
        false,
        SyntheticLegacyTableBorderSource::EmbeddedTc80,
        true,
    ))
    .unwrap();
    let reopened = Document::open(&legacy.to_docx()).unwrap();
    assert_eq!(
        legacy_table_border_signature(&reopened.model()),
        legacy_table_border_signature(&legacy.model())
    );
    assert!(legacy_table_border_signature(&reopened.model())
        .iter()
        .all(|(_, color, _, _)| color.is_none()));
}

#[cfg(feature = "render")]
#[test]
fn legacy_doc_table_border_recovery_changes_pdf_without_changing_layout() {
    for source in [
        SyntheticLegacyTableBorderSource::EmbeddedTc80,
        SyntheticLegacyTableBorderSource::DirectCompatibility,
        SyntheticLegacyTableBorderSource::DirectModern,
    ] {
        for bidi_visual in [false, true] {
            let document =
                Document::open(&legacy_table_borders_doc(bidi_visual, source, false)).unwrap();
            let recovered = document.model();
            let mut baseline = recovered.clone();
            let Block::Table(table) = &mut baseline.blocks[0] else {
                panic!("synthetic legacy block must be a table");
            };
            table.border_color = None;
            table.border_colors = TableBorderColors::default();
            table.border_size_eighths = None;
            table.border_sizes = TableBorderSizes::default();
            table.border_style = None;
            table.border_styles = TableBorderStyles::default();

            let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
            let recovered_pdf = render_pdf_with_fonts(&recovered, &fonts);
            let baseline_pdf = render_pdf_with_fonts(&baseline, &fonts);

            assert_ne!(recovered_pdf, baseline_pdf);
            assert_eq!(recovered_pdf, render_pdf_with_fonts(&recovered, &fonts));
            assert_eq!(
                layout_pages_with_fonts(&recovered, &fonts).unwrap(),
                layout_pages_with_fonts(&baseline, &fonts).unwrap()
            );
        }
    }
}

#[test]
fn opened_legacy_doc_preserves_tdef_table_column_proportions() {
    let text = "left\u{7}right\u{7}\u{7}";
    let first_cell_end = "left\u{7}".encode_utf16().count() as u32;
    let second_cell_end = "left\u{7}right\u{7}".encode_utf16().count() as u32;
    let row_end = text.encode_utf16().count() as u32;
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x30, 0x00, // sprmTDefTable, cb=48
        0x02, // two cells
    ];
    for boundary in [-500i16, 500, 3500] {
        row_grpprl.extend_from_slice(&boundary.to_le_bytes());
    }
    row_grpprl.extend_from_slice(&[0u8; 40]); // two TC80 records
    let runs = [
        SyntheticPapxRun {
            cp_lim: first_cell_end,
            grpprl: vec![0x16, 0x24, 0x01],
        },
        SyntheticPapxRun {
            cp_lim: second_cell_end,
            grpprl: vec![0x16, 0x24, 0x01],
        },
        SyntheticPapxRun {
            cp_lim: row_end,
            grpprl: row_grpprl,
        },
    ];
    let bytes = synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [row_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    );

    let document = Document::open(&bytes).unwrap();
    let model = document.model();
    let Block::Table(table) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a table");
    };
    assert_eq!(table.rows[0].cells.len(), 2);
    assert_eq!(table.col_widths_pct.len(), 2);
    assert!((table.col_widths_pct[0] - 0.25).abs() < f32::EPSILON);
    assert!((table.col_widths_pct[1] - 0.75).abs() < f32::EPSILON);
}

#[test]
fn malformed_partial_tc80_doc_preserves_table_structure_without_projecting_borders() {
    let text = "left\u{7}right\u{7}\u{7}";
    let first_cell_end = "left\u{7}".encode_utf16().count() as u32;
    let second_cell_end = "left\u{7}right\u{7}".encode_utf16().count() as u32;
    let row_end = text.encode_utf16().count() as u32;
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x1F, 0x00, // sprmTDefTable, cb=31
        0x02, // two cells
        0x00, 0x00, 0xE8, 0x03, 0xD0, 0x07, // boundaries 0..1000..2000
    ];
    row_grpprl.extend_from_slice(&[0u8; 23]); // one TC80 plus a malformed tail
    let runs = [
        SyntheticPapxRun {
            cp_lim: first_cell_end,
            grpprl: vec![0x16, 0x24, 0x01],
        },
        SyntheticPapxRun {
            cp_lim: second_cell_end,
            grpprl: vec![0x16, 0x24, 0x01],
        },
        SyntheticPapxRun {
            cp_lim: row_end,
            grpprl: row_grpprl,
        },
    ];
    let bytes = synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [row_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    );

    let document = Document::open(&bytes).unwrap();
    let model = document.model();
    let Block::Table(table) = &model.blocks[0] else {
        panic!("synthetic legacy block must be a table");
    };
    assert_eq!(
        table.rows[0]
            .cells
            .iter()
            .map(Cell::text)
            .collect::<Vec<_>>(),
        ["left", "right"]
    );
    assert_eq!(table.col_widths_pct, vec![0.5, 0.5]);
    assert!(legacy_table_border_signature(&model)
        .iter()
        .all(|(_, color, size, style)| color.is_none() && size.is_none() && style.is_none()));
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_layout_uses_private_keep_lines_hints() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:spacing w:line="800" w:lineRule="exact"/></w:pPr><w:r><w:t>seed</w:t></w:r></w:p>
            <w:p><w:pPr><w:keepLines/><w:widowControl w:val="off"/><w:spacing w:line="200" w:lineRule="exact"/></w:pPr>
                <w:r><w:t>one</w:t><w:br/><w:t>two</w:t><w:br/><w:t>three</w:t></w:r>
            </w:p>
            <w:sectPr><w:pgSz w:w="4400" w:h="2000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    let raw_model_layout = layout_pages_with_fonts(&document.model(), &fonts).unwrap();
    let opened_document_layout = document.layout_pages_with_fonts(&fonts).unwrap();

    assert_eq!(raw_model_layout.block_pages, vec![Some(1), Some(1)]);
    assert_eq!(opened_document_layout.block_pages, vec![Some(1), Some(2)]);
    assert_eq!(opened_document_layout.pages, 2);
}

#[cfg(feature = "docx")]
#[test]
fn opened_docx_to_docx_preserves_private_running_surface_distances() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:pPr><w:sectPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:pgMar w:header="0" w:footer="400"/></mc:Choice>
                <mc:Fallback><w:pgMar w:header="100" w:footer="200"/></mc:Fallback>
            </mc:AlternateContent></w:sectPr></w:pPr>
                <w:r><w:t>ending section</w:t></w:r>
            </w:p>
            <w:p><w:pPr><w:sectPr><w:pgMar w:header="1000" w:footer="4294967295"/></w:sectPr></w:pPr>
                <w:r><w:t>bounded section</w:t></w:r>
            </w:p>
            <w:p><w:r><w:t>final section</w:t></w:r></w:p>
            <w:sectPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:pgMar w:header="bad" w:footer="0"/></mc:Choice>
                <mc:Fallback><w:pgMar w:header="300" w:footer="500"/></mc:Fallback>
            </mc:AlternateContent></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();

    let converted = document.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");
    let page_margins = docx_page_margin_tags(&document_xml);

    assert_eq!(page_margins.len(), 3, "{document_xml}");
    assert!(page_margins[0].contains(r#"w:header="0""#));
    assert!(page_margins[0].contains(r#"w:footer="400""#));
    assert!(page_margins[1].contains(r#"w:header="1000""#));
    assert!(page_margins[1].contains(r#"w:footer="708""#));
    assert!(page_margins[2].contains(r#"w:header="708""#));
    assert!(page_margins[2].contains(r#"w:footer="0""#));
    assert!(!document_xml.contains(r#"w:header="100""#));
    assert!(!document_xml.contains(r#"w:footer="200""#));
    assert!(!document_xml.contains(r#"w:header="300""#));
    assert!(!document_xml.contains(r#"w:footer="500""#));
    assert_eq!(converted, document.to_docx());

    let reopened = Document::open(&converted).unwrap();
    let Backend::Docx(state) = &reopened.backend else {
        panic!("converted document must use the DOCX backend");
    };
    assert_eq!(
        state.running_surface_distances,
        [
            crate::model::RunningSurfaceDistanceHints {
                header_pt: Some(0.0),
                footer_pt: Some(20.0),
            },
            crate::model::RunningSurfaceDistanceHints {
                header_pt: Some(50.0),
                footer_pt: Some(35.4),
            },
            crate::model::RunningSurfaceDistanceHints {
                header_pt: Some(35.4),
                footer_pt: Some(0.0),
            },
        ]
    );

    let model_only_xml = docx_part(&write_docx(&document.model()), "word/document.xml");
    assert_eq!(
        docx_page_margin_tags(&model_only_xml)
            .iter()
            .filter(|tag| tag.contains(r#"w:header="708" w:footer="708""#))
            .count(),
        3
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_doc_to_docx_preserves_private_running_surface_distances() {
    let section_cps = [0, 5, 10, 15];
    let mut first = Vec::new();
    first.extend_from_slice(&0xB017u16.to_le_bytes());
    first.extend_from_slice(&0u16.to_le_bytes());
    first.extend_from_slice(&0xB018u16.to_le_bytes());
    first.extend_from_slice(&400u16.to_le_bytes());
    let malformed = [0x17];
    let mut final_section = Vec::new();
    final_section.extend_from_slice(&0xB017u16.to_le_bytes());
    final_section.extend_from_slice(&900u16.to_le_bytes());
    final_section.extend_from_slice(&0xB018u16.to_le_bytes());
    final_section.extend_from_slice(&0u16.to_le_bytes());
    let sepx_grpprls = [
        first.as_slice(),
        malformed.as_slice(),
        final_section.as_slice(),
    ];
    let bytes =
        legacy_doc_with_section_page_grpprls("AAAAABBBBBCCCCC", &section_cps, &sepx_grpprls);
    let document = Document::open(&bytes).unwrap();

    let converted = document.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");
    let page_margins = docx_page_margin_tags(&document_xml);
    assert_eq!(page_margins.len(), 3, "{document_xml}");
    assert!(page_margins[0].contains(r#"w:header="0""#));
    assert!(page_margins[0].contains(r#"w:footer="400""#));
    assert!(page_margins[1].contains(r#"w:header="708""#));
    assert!(page_margins[1].contains(r#"w:footer="708""#));
    assert!(page_margins[2].contains(r#"w:header="900""#));
    assert!(page_margins[2].contains(r#"w:footer="0""#));
    assert_eq!(converted, document.to_docx());

    let reopened = Document::open(&converted).unwrap();
    let Backend::Docx(state) = &reopened.backend else {
        panic!("converted document must use the DOCX backend");
    };
    assert_eq!(
        state.running_surface_distances,
        [
            crate::model::RunningSurfaceDistanceHints {
                header_pt: Some(0.0),
                footer_pt: Some(20.0),
            },
            crate::model::RunningSurfaceDistanceHints {
                header_pt: Some(35.4),
                footer_pt: Some(35.4),
            },
            crate::model::RunningSurfaceDistanceHints {
                header_pt: Some(45.0),
                footer_pt: Some(0.0),
            },
        ]
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_docx_to_docx_preserves_private_section_column_semantics() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:sectPr><w:cols w:num="2" w:space="800" w:sep="1"/></w:sectPr></w:pPr>
                <w:r><w:t>ending section</w:t></w:r>
            </w:p>
            <w:p><w:r><w:t>final section</w:t></w:r></w:p>
            <w:sectPr><w:cols w:equalWidth="0">
                <w:col w:w="3000" w:space="200"/><w:col w:w="5000"/>
            </w:cols><w:bidi/></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();

    let converted = document.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");
    let ending_columns = document_xml
        .find(r#"<w:cols w:num="2" w:space="800" w:sep="1"/>"#)
        .unwrap_or_else(|| panic!("ending-section column hints were lost: {document_xml}"));
    let final_columns = document_xml
        .find(
            r#"<w:cols w:num="2" w:equalWidth="0"><w:col w:w="3000" w:space="200"/><w:col w:w="5000"/></w:cols>"#,
        )
        .unwrap_or_else(|| panic!("final-section column hints were lost: {document_xml}"));
    assert!(ending_columns < final_columns, "{document_xml}");
    assert!(document_xml.contains("<w:bidi/>"), "{document_xml}");
    assert_eq!(converted, document.to_docx());

    let reopened = Document::open(&converted).unwrap();
    assert_eq!(reopened.model().setup.columns, Some(2));
    #[cfg(feature = "render")]
    reopened.with_render_model_and_hints(|model, hints| {
        let boundary = model
            .blocks
            .iter()
            .position(|block| matches!(block, Block::SectionBreak(_)))
            .expect("converted section boundary");
        assert_eq!(hints.section_column_gap_pt[boundary], Some(40.0));
        assert!(hints.section_column_separators[boundary]);
        let layout = hints
            .final_section_column_layout
            .expect("converted final custom columns");
        assert_eq!(layout.columns[0].width_pt, 150.0);
        assert_eq!(layout.columns[0].space_after_pt, 10.0);
        assert_eq!(layout.columns[1].width_pt, 250.0);
        assert!(hints.final_section_column_rtl);
    });

    let model_only = write_docx(&document.model());
    let model_only_xml = docx_part(&model_only, "word/document.xml");
    assert_eq!(model_only_xml.matches(r#"<w:cols w:num="2"/>"#).count(), 2);
    assert!(!model_only_xml.contains("w:equalWidth"));
    assert!(!model_only_xml.contains("<w:bidi/>"));
}

#[cfg(feature = "docx")]
#[test]
fn opened_docx_to_docx_selects_column_branch_and_isolates_bad_geometry() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:pPr><w:sectPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:cols w:num="2" w:space="600" w:sep="1"/></mc:Choice>
                <mc:Fallback><w:cols w:num="3" w:space="1200"/></mc:Fallback>
            </mc:AlternateContent></w:sectPr></w:pPr><w:r><w:t>choice</w:t></w:r></w:p>
            <w:p><w:pPr><w:sectPr><w:cols w:equalWidth="0" w:sep="1">
                <w:col w:w="0" w:space="400"/><w:col w:w="4000"/>
            </w:cols><w:bidi/></w:sectPr></w:pPr><w:r><w:t>malformed</w:t></w:r></w:p>
            <w:p><w:r><w:t>final</w:t></w:r></w:p>
            <w:sectPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:cols w:num="2" w:space="200"/></mc:Choice>
                <mc:Fallback><w:cols w:num="4" w:space="1400"/></mc:Fallback>
            </mc:AlternateContent></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();

    let document_xml = docx_part(&document.to_docx(), "word/document.xml");
    let selected = document_xml
        .find(r#"<w:cols w:num="2" w:space="600" w:sep="1"/>"#)
        .expect("selected column branch");
    let malformed = document_xml[selected + 1..]
        .find(r#"<w:cols w:sep="1"/>"#)
        .map(|index| selected + 1 + index)
        .expect("malformed section fallback");
    let final_section = document_xml[malformed + 1..]
        .find(r#"<w:cols w:num="2" w:space="200"/>"#)
        .map(|index| malformed + 1 + index)
        .expect("final section columns");

    assert!(selected < malformed && malformed < final_section);
    assert!(!document_xml.contains(r#"w:num="3""#));
    assert!(!document_xml.contains(r#"w:num="4""#));
    assert!(!document_xml.contains(r#"w:space="1200""#));
    assert!(!document_xml.contains(r#"w:space="1400""#));
    assert!(!document_xml.contains("w:equalWidth"));
    assert_eq!(document_xml.matches("<w:bidi/>").count(), 1);

    let reopened = Document::open(&document.to_docx()).unwrap();
    let section_columns = reopened
        .model()
        .blocks
        .into_iter()
        .filter_map(|block| match block {
            Block::SectionBreak(section) => Some(section.columns),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(section_columns, [Some(2), None]);
    assert_eq!(reopened.model().setup.columns, Some(2));
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_carries_section_local_equal_column_spacing_hints() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:sectPr><w:cols w:num="2" w:space="800"/></w:sectPr></w:pPr>
                <w:r><w:t>ending section</w:t></w:r>
            </w:p>
            <w:p><w:r><w:t>final section</w:t></w:r></w:p>
            <w:sectPr><w:cols w:num="2" w:space="200"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 3);
        assert_eq!(hints.section_column_gap_pt, &[None, Some(40.0), None]);
        assert_eq!(hints.final_section_column_gap_pt, Some(10.0));
    });
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_carries_section_local_unequal_column_geometry_hints() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:sectPr><w:cols w:equalWidth="0">
                <w:col w:w="2000" w:space="400"/><w:col w:w="4000"/>
            </w:cols></w:sectPr></w:pPr><w:r><w:t>ending section</w:t></w:r></w:p>
            <w:p><w:r><w:t>final section</w:t></w:r></w:p>
            <w:sectPr><w:cols w:equalWidth="false">
                <w:col w:w="3000" w:space="200"/><w:col w:w="5000"/>
            </w:cols></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 3);
        assert_eq!(model.setup.columns, Some(2));
        let ending = hints.section_column_layouts[1]
            .as_ref()
            .expect("ending-section geometry");
        assert_eq!(ending.columns[0].width_pt, 100.0);
        assert_eq!(ending.columns[0].space_after_pt, 20.0);
        assert_eq!(ending.columns[1].width_pt, 200.0);
        assert!(hints.section_column_layouts[0].is_none());
        assert!(hints.section_column_layouts[2].is_none());

        let final_layout = hints
            .final_section_column_layout
            .expect("final-section geometry");
        assert_eq!(final_layout.columns[0].width_pt, 150.0);
        assert_eq!(final_layout.columns[0].space_after_pt, 10.0);
        assert_eq!(final_layout.columns[1].width_pt, 250.0);
    });
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_carries_section_local_column_separator_hints() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:sectPr><w:cols w:num="2" w:sep="on"/></w:sectPr></w:pPr>
                <w:r><w:t>ending section</w:t></w:r>
            </w:p>
            <w:p><w:r><w:t>final section</w:t></w:r></w:p>
            <w:sectPr><w:cols w:num="2" w:sep="true"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 3);
        assert_eq!(hints.section_column_separators, &[false, true, false]);
        assert!(hints.final_section_column_separator);
    });
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_carries_section_local_rtl_column_hints() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:sectPr><w:cols w:num="2"/><w:bidi w:val="off"/><w:bidi/></w:sectPr></w:pPr>
                <w:r><w:t>ending section</w:t></w:r>
            </w:p>
            <w:p><w:r><w:t>final section</w:t></w:r></w:p>
            <w:sectPr><w:cols w:num="2"/><w:bidi w:val="true"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 3);
        assert_eq!(hints.section_column_rtl, &[false, true, false]);
        assert!(hints.final_section_column_rtl);
    });
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_unequal_columns_change_preview_pdf_deterministically() {
    let text = (0..24)
        .map(|index| format!("word{index}"))
        .collect::<Vec<_>>()
        .join(" ");
    let xml = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:r><w:t>{text}</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="4400" w:h="3000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/>
                <w:cols w:equalWidth="0"><w:col w:w="1200" w:space="400"/><w:col w:w="2000"/></w:cols>
            </w:sectPr>
        </w:body></w:document>"#
    );
    let document = Document::open(&minimal_docx(&xml)).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    let opened_pdf = document.try_to_pdf_with_fonts(&fonts).unwrap();
    let model_only_pdf = render_pdf_with_fonts(&document.model(), &fonts);

    assert!(opened_pdf.starts_with(b"%PDF-"));
    assert_eq!(opened_pdf, document.try_to_pdf_with_fonts(&fonts).unwrap());
    assert_ne!(
        opened_pdf, model_only_pdf,
        "the public model intentionally omits unequal-column geometry"
    );
    assert_eq!(
        document.layout_pages_with_fonts(&fonts).unwrap(),
        document.layout_pages_with_fonts(&fonts).unwrap()
    );
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_column_separator_changes_preview_pdf_without_layout_change() {
    let document_xml = |separator: &str| {
        format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:r><w:t>first column content</w:t></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="3000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/>
                    <w:cols w:num="2" w:space="400"{separator}/>
                </w:sectPr>
            </w:body></w:document>"#
        )
    };
    let without_separator =
        Document::open(&minimal_docx(&document_xml(""))).expect("baseline DOCX");
    let with_separator =
        Document::open(&minimal_docx(&document_xml(r#" w:sep="1""#))).expect("separated DOCX");
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    assert_eq!(without_separator.model(), with_separator.model());
    assert_eq!(
        without_separator.layout_pages_with_fonts(&fonts).unwrap(),
        with_separator.layout_pages_with_fonts(&fonts).unwrap()
    );
    let baseline_pdf = without_separator.try_to_pdf_with_fonts(&fonts).unwrap();
    let separated_pdf = with_separator.try_to_pdf_with_fonts(&fonts).unwrap();
    assert_eq!(
        separated_pdf,
        with_separator.try_to_pdf_with_fonts(&fonts).unwrap()
    );
    assert_ne!(baseline_pdf, separated_pdf);
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_rtl_section_populates_columns_from_right_without_layout_change() {
    let document_xml = |section_bidi: &str| {
        format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:r><w:t>first logical column</w:t></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="3000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/>
                    <w:cols w:num="2" w:space="400"/>{section_bidi}
                </w:sectPr>
            </w:body></w:document>"#
        )
    };
    let ltr = Document::open(&minimal_docx(&document_xml(""))).expect("LTR DOCX");
    let rtl = Document::open(&minimal_docx(&document_xml("<w:bidi/>"))).expect("RTL DOCX");
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    assert_eq!(ltr.model(), rtl.model());
    assert_eq!(
        ltr.layout_pages_with_fonts(&fonts).unwrap(),
        rtl.layout_pages_with_fonts(&fonts).unwrap()
    );
    let ltr_pdf = ltr.try_to_pdf_with_fonts(&fonts).unwrap();
    let rtl_pdf = rtl.try_to_pdf_with_fonts(&fonts).unwrap();
    assert_eq!(rtl_pdf, rtl.try_to_pdf_with_fonts(&fonts).unwrap());
    assert_ne!(ltr_pdf, rtl_pdf);
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_one_column_separator_is_paint_inert() {
    let document_xml = |separator: &str| {
        format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:r><w:t>single column</w:t></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="3000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/>
                    <w:cols w:num="1"{separator}/>
                </w:sectPr>
            </w:body></w:document>"#
        )
    };
    let baseline = Document::open(&minimal_docx(&document_xml(""))).unwrap();
    let separated = Document::open(&minimal_docx(&document_xml(r#" w:sep="1""#))).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    assert_eq!(baseline.model(), separated.model());
    assert_eq!(
        baseline.layout_pages_with_fonts(&fonts).unwrap(),
        separated.layout_pages_with_fonts(&fonts).unwrap()
    );
    assert_eq!(
        baseline.try_to_pdf_with_fonts(&fonts).unwrap(),
        separated.try_to_pdf_with_fonts(&fonts).unwrap()
    );
}

#[test]
fn legacy_doc_promotes_internal_page_breaks_without_duplicating_section_breaks() {
    let single_text = "before\u{000c}after\r";
    let single_end = single_text.encode_utf16().count() as u32;
    let single = Document::open(&legacy_doc_with_section_page_grpprls(
        single_text,
        &[0, single_end],
        &[&[]],
    ))
    .unwrap()
    .model();
    let [Block::Paragraph(before), Block::PageBreak, Block::Paragraph(after)] =
        single.blocks.as_slice()
    else {
        panic!(
            "manual page break must split the legacy paragraph: {:?}",
            single.blocks
        );
    };
    assert_eq!(before.text(), "before");
    assert_eq!(after.text(), "after");

    let first_section = "first\u{000c}";
    let final_section = "second\u{000c}third\r";
    let combined = format!("{first_section}{final_section}");
    let first_end = first_section.encode_utf16().count() as u32;
    let combined_end = combined.encode_utf16().count() as u32;
    let sectioned = Document::open(&legacy_doc_with_section_page_grpprls(
        &combined,
        &[0, first_end, combined_end],
        &[&[], &[]],
    ))
    .unwrap()
    .model();
    let [Block::Paragraph(first), Block::SectionBreak(_), Block::Paragraph(second), Block::PageBreak, Block::Paragraph(third)] =
        sectioned.blocks.as_slice()
    else {
        panic!(
            "section terminator and manual page break must stay distinct: {:?}",
            sectioned.blocks
        );
    };
    assert_eq!(first.text(), "first");
    assert_eq!(second.text(), "second");
    assert_eq!(third.text(), "third");

    let main = "main\u{000c}body\r";
    let footnote = "note\u{000c}body\r";
    let stories_text = format!("{main}{footnote}");
    let main_len = main.encode_utf16().count() as u32;
    let footnote_len = footnote.encode_utf16().count() as u32;
    let stories = Document::open(&synth_doc_with_ccp_and_tables(
        &stories_text,
        "",
        0x00C1,
        0,
        0,
        [main_len, footnote_len, 0, 0, 0, 0],
        SyntheticDocTables::default(),
    ))
    .unwrap()
    .model();
    let [Block::Paragraph(main_before), Block::PageBreak, Block::Paragraph(main_after), Block::Paragraph(note)] =
        stories.blocks.as_slice()
    else {
        panic!(
            "only the main story page break may be promoted: {:?}",
            stories.blocks
        );
    };
    assert_eq!(main_before.text(), "main");
    assert_eq!(main_after.text(), "body");
    assert_eq!(note.text(), "note\nbody");
}

#[cfg(feature = "docx")]
#[test]
fn legacy_manual_page_breaks_survive_fresh_docx_conversion() {
    let text = "before\u{000c}after\r";
    let text_end = text.encode_utf16().count() as u32;
    let legacy = Document::open(&legacy_doc_with_section_page_grpprls(
        text,
        &[0, text_end],
        &[&[]],
    ))
    .unwrap();

    let reopened = Document::open(&legacy.to_docx()).unwrap().model();
    let [Block::Paragraph(before), Block::PageBreak, Block::Paragraph(after)] =
        reopened.blocks.as_slice()
    else {
        panic!("fresh DOCX conversion must retain the promoted page break");
    };
    assert_eq!(before.text(), "before");
    assert_eq!(after.text(), "after");
}

#[cfg(feature = "render")]
fn legacy_manual_column_break_layout_doc() -> Vec<u8> {
    let text = "left\u{000e}right\u{000e}page two\r\u{000e}\rafter orphan\r";
    let text_end = text.encode_utf16().count() as u32;
    let mut section = section_page_grpprl(4400, 3000, 400, 400, 400, 400, false);
    push_section_column_count(&mut section, 1);
    legacy_doc_with_section_page_grpprls(text, &[0, text_end], &[&section])
}

#[cfg(feature = "docx")]
fn legacy_table_cell_column_break_conversion_doc() -> Vec<u8> {
    let text = "A\u{000e}B\rC\u{000e}D\u{0007}\u{0007}TAIL\r";
    let first_paragraph_end = "A\u{000e}B\r".encode_utf16().count() as u32;
    let cell_end = "A\u{000e}B\rC\u{000e}D\u{0007}".encode_utf16().count() as u32;
    let row_end = cell_end + 1;
    let text_end = text.encode_utf16().count() as u32;
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
        0x01, // one cell
        0x00, 0x00, 0xD0, 0x07, // boundaries 0..2000 twips
    ];
    row_grpprl.extend_from_slice(&[0u8; 20]);
    let runs = [
        SyntheticPapxRun {
            cp_lim: first_paragraph_end,
            grpprl: vec![0x16, 0x24, 0x01],
        },
        SyntheticPapxRun {
            cp_lim: cell_end,
            grpprl: vec![0x16, 0x24, 0x01],
        },
        SyntheticPapxRun {
            cp_lim: row_end,
            grpprl: row_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: text_end,
            grpprl: Vec::new(),
        },
    ];
    synth_doc_with_ccp_and_tables(
        text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_manual_column_breaks_reach_preview_flow() {
    let document = Document::open(&legacy_manual_column_break_layout_doc()).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    assert_eq!(document.model().blocks.len(), 3);
    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 3);
        assert_eq!(hints.column_break_offsets, &[vec![4, 10], vec![0], vec![]]);
    });

    let model_only = layout_pages_with_fonts(&document.model(), &fonts).unwrap();
    let opened = document.layout_pages_with_fonts(&fonts).unwrap();
    assert_eq!(model_only.pages, 1);
    assert_eq!(model_only.block_pages, vec![Some(1), Some(1), Some(1)]);
    assert_eq!(opened.pages, 2);
    assert_eq!(opened.block_pages, vec![Some(1), Some(2), Some(2)]);
    assert_eq!(opened, document.layout_pages_with_fonts(&fonts).unwrap());
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_column_break_capture_is_visible_main_story_only() {
    let hidden_text = "A\u{000e}B\u{000e}C\r";
    let hidden_text_end = hidden_text.encode_utf16().count() as u32;
    let mut section = section_page_grpprl(4400, 3000, 400, 400, 400, 400, false);
    push_section_column_count(&mut section, 1);
    let section_cps = [0, hidden_text_end];
    let section_grpprls = [section.as_slice()];
    let chpx_runs = [
        SyntheticChpxRun {
            cp_lim: 3,
            grpprl: Vec::new(),
        },
        SyntheticChpxRun {
            cp_lim: 4,
            grpprl: vec![0x3C, 0x08, 0x01],
        },
        SyntheticChpxRun {
            cp_lim: hidden_text_end,
            grpprl: Vec::new(),
        },
    ];
    let hidden = Document::open(&synth_doc_with_ccp_and_tables(
        hidden_text,
        "",
        0x00C1,
        0,
        0,
        [hidden_text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            plcf_sed_cps: Some(&section_cps),
            plcf_sed_sepx_grpprls: Some(&section_grpprls),
            chpx_runs: Some(&chpx_runs),
            ..SyntheticDocTables::default()
        },
    ))
    .unwrap();
    hidden.with_render_model_and_hints(|model, hints| {
        assert_eq!(single_paragraph_text(&model.blocks), "A\nB\nC");
        assert_eq!(hints.column_break_offsets, &[vec![1]]);
    });

    let main = "M\u{000e}N\r";
    let footnote = "F\u{000e}G\r";
    let combined = format!("{main}{footnote}");
    let main_len = main.encode_utf16().count() as u32;
    let footnote_len = footnote.encode_utf16().count() as u32;
    let stories = Document::open(&synth_doc_with_ccp_and_tables(
        &combined,
        "",
        0x00C1,
        0,
        0,
        [main_len, footnote_len, 0, 0, 0, 0],
        SyntheticDocTables::default(),
    ))
    .unwrap();
    stories.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 2);
        assert_eq!(hints.column_break_offsets, &[vec![1], vec![]]);
    });
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_manual_column_breaks_reach_preview_flow() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:r><w:t>left</w:t><w:br w:type=" column "/><w:t>right</w:t><w:br w:type="column"/><w:t>page two</w:t></w:r></w:p>
            <w:p><w:r><w:br w:type="column"/></w:r></w:p>
            <w:p><w:r><w:t>after orphan</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="4400" w:h="3000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/><w:cols w:num="2"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    assert_eq!(document.model().blocks.len(), 3);
    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 3);
        assert_eq!(hints.column_break_offsets, &[vec![4, 10], vec![0], vec![]]);
    });

    let model_only = layout_pages_with_fonts(&document.model(), &fonts).unwrap();
    let opened = document.layout_pages_with_fonts(&fonts).unwrap();
    assert_eq!(model_only.pages, 1);
    assert_eq!(model_only.block_pages, vec![Some(1), Some(1), Some(1)]);
    assert_eq!(opened.pages, 2);
    assert_eq!(opened.block_pages, vec![Some(1), Some(2), Some(2)]);
    assert_eq!(opened, document.layout_pages_with_fonts(&fonts).unwrap());
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_column_break_capture_is_visible_top_level_body_only() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:r><w:t>A</w:t><w:br w:type="column"/><w:t>B</w:t></w:r></w:p>
            <w:p><w:r><w:t>C</w:t><w:br/><w:t>D</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:br w:type="column"/></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>E</w:t><w:br w:type="column"/><w:t>F</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:r><w:t>G</w:t><w:br w:type="column"/><w:t>H</w:t><w:br w:type="page"/><w:t>I</w:t><w:br w:type="column"/><w:t>J</w:t></w:r></w:p>
            <w:sectPr><w:cols w:num="2"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 6);
        assert_eq!(
            hints.column_break_offsets,
            &[vec![1], vec![], vec![], vec![1], vec![], vec![1]]
        );
    });
    let model = document.model();
    let Block::Paragraph(first) = &model.blocks[0] else {
        panic!("first body block must be a paragraph");
    };
    let Block::Paragraph(second) = &model.blocks[1] else {
        panic!("second body block must be a paragraph");
    };
    assert_eq!(first.text(), "A\nB");
    assert_eq!(second.text(), "C\nD\n");
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_absolute_line_spacing_reaches_preview_flow() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:spacing w:line="800" w:lineRule="exact"/></w:pPr><w:r><w:t>exact</w:t></w:r></w:p>
            <w:p><w:pPr><w:spacing w:line="600" w:lineRule="atLeast"/></w:pPr><w:r><w:t>minimum</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:pPr><w:spacing w:line="1000" w:lineRule="exact"/></w:pPr><w:r><w:t>cell ceiling</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r><w:t>before</w:t><w:br w:type="page"/><w:t>after</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="4400" w:h="3000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    document.with_render_model_and_hints(|model, hints| {
        assert_eq!(model.blocks.len(), 6);
        assert_eq!(
            hints.line_spacing,
            &[
                Some(crate::model::LineSpacingHint::Exact(40.0)),
                Some(crate::model::LineSpacingHint::AtLeast(30.0)),
                None,
                Some(crate::model::LineSpacingHint::Exact(20.0)),
                None,
                Some(crate::model::LineSpacingHint::Exact(20.0)),
            ]
        );
        for paragraph in model.blocks.iter().filter_map(|block| match block {
            Block::Paragraph(paragraph) => Some(paragraph),
            _ => None,
        }) {
            assert_eq!(paragraph.props.spacing.line_pct, None);
        }
    });

    let opened_pdf = document.try_to_pdf_with_fonts(&fonts).unwrap();
    assert!(opened_pdf.starts_with(b"%PDF-"));
    assert_eq!(opened_pdf, document.try_to_pdf_with_fonts(&fonts).unwrap());
    assert_ne!(
        opened_pdf,
        render_pdf_with_fonts(&document.model(), &fonts),
        "the public model intentionally has no absolute line-spacing representation"
    );
    assert_eq!(
        document.layout_pages_with_fonts(&fonts).unwrap(),
        document.layout_pages_with_fonts(&fonts).unwrap()
    );
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_tabs_keep_page_margin_coordinates_under_paragraph_indents() {
    let make_document = |indent: &str| {
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:pPr>{indent}<w:tabs><w:tab w:val="left" w:pos="2000"/></w:tabs></w:pPr>
                    <w:r><w:tab/><w:t>B</w:t></w:r>
                </w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="2200"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
            </w:body></w:document>"#
        );
        Document::open(&minimal_docx(&xml)).unwrap()
    };
    let baseline = make_document("");
    let first_line = make_document(r#"<w:ind w:left="400" w:firstLine="200"/>"#);
    let hanging = make_document(r#"<w:ind w:left="800" w:hanging="400"/>"#);
    let Block::Paragraph(first_line_paragraph) = &first_line.model().blocks[0] else {
        panic!("synthetic DOCX must contain a paragraph");
    };
    assert_eq!(first_line_paragraph.props.indent.left_pt, Some(20.0));
    assert_eq!(first_line_paragraph.props.indent.first_line_pt, Some(10.0));
    let Block::Paragraph(hanging_paragraph) = &hanging.model().blocks[0] else {
        panic!("synthetic DOCX must contain a paragraph");
    };
    assert_eq!(hanging_paragraph.props.indent.left_pt, Some(40.0));
    assert_eq!(hanging_paragraph.props.indent.hanging_pt, Some(20.0));

    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let baseline_layout = baseline.layout_pages_with_fonts(&fonts).unwrap();
    for document in [&baseline, &first_line, &hanging] {
        let opened_layout = document.layout_pages_with_fonts(&fonts).unwrap();
        assert_eq!(opened_layout, baseline_layout);
        assert_eq!(
            opened_layout,
            document.layout_pages_with_fonts(&fonts).unwrap()
        );

        let opened_pdf = document.try_to_pdf_with_fonts(&fonts).unwrap();
        assert_eq!(opened_pdf, document.try_to_pdf_with_fonts(&fonts).unwrap());
        assert_ne!(
            opened_pdf,
            render_pdf_with_fonts(&document.model(), &fonts),
            "model-only rendering has no opened-document custom-tab sidecar"
        );
    }
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_rtl_start_tabs_reach_deterministic_rendering() {
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:pPr><w:bidi/><w:jc w:val="start"/><w:ind w:start="400" w:end="200"/>
            <w:tabs><w:tab w:val="start" w:pos="2000"/></w:tabs></w:pPr>
            <w:r><w:rPr><w:rtl/></w:rPr><w:t>א</w:t><w:tab/><w:t>ב</w:t></w:r>
        </w:p>
        <w:sectPr><w:pgSz w:w="4400" w:h="2200"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
    </w:body></w:document>"#;
    let document = Document::open(&minimal_docx(xml)).unwrap();
    let Block::Paragraph(paragraph) = &document.model().blocks[0] else {
        panic!("synthetic DOCX must contain a paragraph");
    };
    assert!(paragraph.props.bidi);
    assert_eq!(paragraph.props.align, Align::Right);
    assert_eq!(paragraph.props.indent.right_pt, Some(20.0));
    assert_eq!(paragraph.props.indent.left_pt, Some(10.0));
    let fonts = vec![rwml_fonts::noto_sans_hebrew_subset().to_vec()];

    let opened_pdf = document.try_to_pdf_with_fonts(&fonts).unwrap();
    assert_eq!(opened_pdf, document.try_to_pdf_with_fonts(&fonts).unwrap());
    assert_ne!(
        opened_pdf,
        render_pdf_with_fonts(&document.model(), &fonts),
        "model-only rendering has no opened-document custom-tab sidecar"
    );
    assert_eq!(
        document.layout_pages_with_fonts(&fonts).unwrap(),
        document.layout_pages_with_fonts(&fonts).unwrap()
    );
}

fn synthetic_paragraph_stylesheet(properties: &[(u16, u8)]) -> Vec<u8> {
    let mut grpprl = Vec::with_capacity(properties.len() * 3);
    for &(sprm, value) in properties {
        grpprl.extend_from_slice(&sprm.to_le_bytes());
        grpprl.push(value);
    }
    synthetic_paragraph_stylesheet_grpprl(&grpprl)
}

fn synthetic_paragraph_stylesheet_grpprl(properties: &[u8]) -> Vec<u8> {
    synthetic_paragraph_stylesheet_from_styles(&[
        (0, 0, 0x0FFF, "Normal", &[]),
        (1, 0x0FFE, 0, "Pagination", properties),
    ])
}

fn synthetic_paragraph_stylesheet_from_styles(styles: &[(u16, u16, u16, &str, &[u8])]) -> Vec<u8> {
    fn push_style(
        stylesheet: &mut Vec<u8>,
        istd: u16,
        sti: u16,
        base: u16,
        name: &str,
        properties: &[u8],
    ) {
        let mut std = vec![0u8; 10];
        std[0..2].copy_from_slice(&(sti & 0x0FFF).to_le_bytes());
        std[2..4].copy_from_slice(&(1 | ((base & 0x0FFF) << 4)).to_le_bytes());
        std[4..6].copy_from_slice(&2u16.to_le_bytes());

        let name_units: Vec<u16> = name.encode_utf16().collect();
        std.extend_from_slice(&(name_units.len() as u16).to_le_bytes());
        for unit in name_units {
            std.extend_from_slice(&unit.to_le_bytes());
        }
        std.extend_from_slice(&0u16.to_le_bytes());

        let mut papx = Vec::with_capacity(2 + properties.len());
        papx.extend_from_slice(&istd.to_le_bytes());
        papx.extend_from_slice(properties);
        std.extend_from_slice(&(papx.len() as u16).to_le_bytes());
        std.extend_from_slice(&papx);
        if papx.len() % 2 == 1 {
            std.push(0);
        }
        std.extend_from_slice(&0u16.to_le_bytes());

        let cb_std = std.len() as u16;
        std[6..8].copy_from_slice(&cb_std.to_le_bytes());
        stylesheet.extend_from_slice(&cb_std.to_le_bytes());
        stylesheet.extend_from_slice(&std);
    }

    let mut stylesheet = vec![0u8; 20];
    stylesheet[0..2].copy_from_slice(&18u16.to_le_bytes());
    stylesheet[2..4].copy_from_slice(&(styles.len() as u16).to_le_bytes());
    stylesheet[4..6].copy_from_slice(&10u16.to_le_bytes());
    stylesheet[6..8].copy_from_slice(&1u16.to_le_bytes());
    for &(istd, sti, base, name, properties) in styles {
        push_style(&mut stylesheet, istd, sti, base, name, properties);
    }
    stylesheet
}

#[cfg(any(feature = "docx", feature = "render"))]
fn push_legacy_pagination_fixture_spacing(grpprl: &mut Vec<u8>) {
    push_paragraph_spacing_twips(grpprl, 0xA414, 120);
    // Fix the advance at 14.85pt (11pt * the model-only 1.35 fallback) so
    // these fixtures isolate pagination controls from automatic font metrics.
    push_paragraph_line_spacing(grpprl, (-297_i16) as u16, 0);
}

#[cfg(feature = "render")]
fn legacy_paragraph_style_pagination_doc(
    line_count: usize,
    style_properties: &[(u16, u8)],
    direct_properties: &[(u16, u8)],
) -> Vec<u8> {
    const SEED_COUNT: usize = 32;
    let mut text = String::new();
    for index in 0..SEED_COUNT {
        text.push_str(&format!("seed {index}\r"));
    }
    let seed_end = text.encode_utf16().count() as u32;
    for line_index in 0..line_count {
        if line_index > 0 {
            text.push('\u{b}');
        }
        text.push_str(&format!("target line {line_index}"));
    }
    text.push('\r');
    let target_end = text.encode_utf16().count() as u32;
    for index in 0..25 {
        text.push_str(&format!("after {index}\r"));
    }
    let text_end = text.encode_utf16().count() as u32;

    let mut target_grpprl = vec![0x00, 0x46, 0x01, 0x00];
    push_legacy_pagination_fixture_spacing(&mut target_grpprl);
    for &(sprm, value) in direct_properties {
        target_grpprl.extend_from_slice(&sprm.to_le_bytes());
        target_grpprl.push(value);
    }
    let mut seed_grpprl = vec![0x31, 0x24, 0x00];
    push_legacy_pagination_fixture_spacing(&mut seed_grpprl);
    let mut after_grpprl = vec![0x31, 0x24, 0x00];
    push_legacy_pagination_fixture_spacing(&mut after_grpprl);
    let runs = [
        SyntheticPapxRun {
            cp_lim: seed_end,
            grpprl: seed_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: target_end,
            grpprl: target_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: text_end,
            grpprl: after_grpprl,
        },
    ];
    let stylesheet = synthetic_paragraph_stylesheet(style_properties);
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            stylesheet: Some(&stylesheet),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(any(feature = "docx", feature = "render"))]
fn legacy_row_pagination_doc(row_properties: &[(u16, u8)]) -> Vec<u8> {
    let mut text = String::new();
    for index in 0..32 {
        text.push_str(&format!("seed {index}\r"));
    }
    let table_start = text.encode_utf16().count() as u32;
    for index in 0..12 {
        text.push_str(&format!("row {index}\r"));
    }
    text.push('\u{7}');
    let cell_end = text.encode_utf16().count() as u32;
    text.push('\u{7}');
    let row_end = text.encode_utf16().count() as u32;
    for index in 0..25 {
        text.push_str(&format!("after {index}\r"));
    }
    let text_end = text.encode_utf16().count() as u32;

    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
        0x01, // one cell
        0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
    ];
    row_grpprl.extend_from_slice(&[0u8; 20]); // one TC80
    for &(sprm, value) in row_properties {
        row_grpprl.extend_from_slice(&sprm.to_le_bytes());
        row_grpprl.push(value);
    }

    let mut seed_grpprl = Vec::new();
    push_legacy_pagination_fixture_spacing(&mut seed_grpprl);
    let mut cell_grpprl = vec![0x16, 0x24, 0x01];
    push_paragraph_line_spacing(&mut cell_grpprl, (-297_i16) as u16, 0);
    let mut after_grpprl = Vec::new();
    push_legacy_pagination_fixture_spacing(&mut after_grpprl);
    let runs = [
        SyntheticPapxRun {
            cp_lim: table_start,
            grpprl: seed_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: cell_end,
            grpprl: cell_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: row_end,
            grpprl: row_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: text_end,
            grpprl: after_grpprl,
        },
    ];
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
fn legacy_paragraph_pagination_doc(
    seed_count: usize,
    paragraphs: &[(usize, &[(u16, u8)])],
    after_count: usize,
) -> Vec<u8> {
    let mut text = String::new();
    for index in 0..seed_count {
        text.push_str(&format!("seed {index}\r"));
    }
    let seed_end = text.encode_utf16().count() as u32;
    let mut seed_grpprl = vec![0x31, 0x24, 0x00];
    push_legacy_pagination_fixture_spacing(&mut seed_grpprl);
    let mut runs = vec![SyntheticPapxRun {
        cp_lim: seed_end,
        grpprl: seed_grpprl,
    }];

    for (paragraph_index, &(line_count, properties)) in paragraphs.iter().enumerate() {
        for line_index in 0..line_count {
            if line_index > 0 {
                text.push('\u{b}');
            }
            text.push_str(&format!("target {paragraph_index} line {line_index}"));
        }
        text.push('\r');
        let mut grpprl = Vec::with_capacity(properties.len() * 3);
        push_legacy_pagination_fixture_spacing(&mut grpprl);
        for &(sprm, value) in properties {
            grpprl.extend_from_slice(&sprm.to_le_bytes());
            grpprl.push(value);
        }
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }

    for index in 0..after_count {
        text.push_str(&format!("after {index}\r"));
    }
    let text_end = text.encode_utf16().count() as u32;
    let mut after_grpprl = vec![0x31, 0x24, 0x00];
    push_legacy_pagination_fixture_spacing(&mut after_grpprl);
    runs.push(SyntheticPapxRun {
        cp_lim: text_end,
        grpprl: after_grpprl,
    });
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
fn legacy_table_cell_pagination_doc(
    seed_count: usize,
    line_count: usize,
    cell_properties: &[(u16, u8)],
    after_count: usize,
) -> Vec<u8> {
    let mut text = String::new();
    for index in 0..seed_count {
        text.push_str(&format!("seed {index}\r"));
    }
    let seed_end = text.encode_utf16().count() as u32;
    for line_index in 0..line_count {
        if line_index > 0 {
            text.push('\u{b}');
        }
        text.push_str(&format!("cell line {line_index}"));
    }
    text.push('\u{7}');
    let cell_end = text.encode_utf16().count() as u32;
    text.push('\u{7}');
    let row_end = text.encode_utf16().count() as u32;
    for index in 0..after_count {
        text.push_str(&format!("after {index}\r"));
    }
    let text_end = text.encode_utf16().count() as u32;

    let mut seed_grpprl = vec![0x31, 0x24, 0x00];
    push_legacy_pagination_fixture_spacing(&mut seed_grpprl);
    let mut cell_grpprl = vec![0x16, 0x24, 0x01];
    push_paragraph_line_spacing(&mut cell_grpprl, (-297_i16) as u16, 0);
    for &(sprm, value) in cell_properties {
        cell_grpprl.extend_from_slice(&sprm.to_le_bytes());
        cell_grpprl.push(value);
    }
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
        0x01, // one cell
        0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
    ];
    row_grpprl.extend_from_slice(&[0u8; 20]);
    let mut after_grpprl = vec![0x31, 0x24, 0x00];
    push_legacy_pagination_fixture_spacing(&mut after_grpprl);
    let runs = [
        SyntheticPapxRun {
            cp_lim: seed_end,
            grpprl: seed_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: cell_end,
            grpprl: cell_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: row_end,
            grpprl: row_grpprl,
        },
        SyntheticPapxRun {
            cp_lim: text_end,
            grpprl: after_grpprl,
        },
    ];
    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "docx")]
fn legacy_table_cell_pagination_conversion_doc() -> Vec<u8> {
    const KEEP_LINES: u16 = 0x2405;
    const KEEP_NEXT: u16 = 0x2406;
    const PAGE_BREAK_BEFORE: u16 = 0x2407;
    const WIDOW_CONTROL: u16 = 0x2431;

    let properties = |values: &[(u16, u8)]| {
        let mut grpprl = Vec::with_capacity(values.len() * 3);
        for &(sprm, value) in values {
            grpprl.extend_from_slice(&sprm.to_le_bytes());
            grpprl.push(value);
        }
        grpprl
    };
    let style_properties = properties(&[
        (KEEP_LINES, 1),
        (KEEP_NEXT, 1),
        (PAGE_BREAK_BEFORE, 1),
        (WIDOW_CONTROL, 0),
    ]);
    let stylesheet = synthetic_paragraph_stylesheet_grpprl(&style_properties);

    let mut combined = properties(&[
        (KEEP_LINES, 1),
        (KEEP_NEXT, 1),
        (PAGE_BREAK_BEFORE, 1),
        (WIDOW_CONTROL, 0),
    ]);
    push_paragraph_line_spacing(&mut combined, 0xFF9C, 0);
    let mut style_cleared = vec![0x00, 0x46, 0x01, 0x00];
    style_cleared.extend(properties(&[
        (KEEP_LINES, 0),
        (KEEP_NEXT, 0),
        (PAGE_BREAK_BEFORE, 0),
        (WIDOW_CONTROL, 1),
    ]));
    let paragraphs = [
        ("Default", Vec::new()),
        ("KeepNext", properties(&[(KEEP_NEXT, 1)])),
        ("KeepLines", properties(&[(KEEP_LINES, 1)])),
        ("WidowOff", properties(&[(WIDOW_CONTROL, 0)])),
        ("Combined", combined),
        ("StyleAll", vec![0x00, 0x46, 0x01, 0x00]),
        ("StyleCleared", style_cleared),
    ];

    let mut text = String::new();
    let mut runs = Vec::new();
    let paragraph_count = paragraphs.len();
    for (index, (label, properties)) in paragraphs.into_iter().enumerate() {
        text.push_str(label);
        text.push(if index + 1 == paragraph_count {
            '\u{7}'
        } else {
            '\r'
        });
        let mut grpprl = vec![0x16, 0x24, 0x01];
        grpprl.extend(properties);
        runs.push(SyntheticPapxRun {
            cp_lim: text.encode_utf16().count() as u32,
            grpprl,
        });
    }
    text.push('\u{7}');
    let text_end = text.encode_utf16().count() as u32;
    let mut row_grpprl = vec![
        0x16, 0x24, 0x01, // sprmPFInTable
        0x17, 0x24, 0x01, // sprmPFTtp
        0x08, 0xD6, 0x1A, 0x00, // sprmTDefTable, cb=26
        0x01, // one cell
        0x00, 0x00, 0xD0, 0x07, // cell boundaries 0..2000 twips
    ];
    row_grpprl.extend_from_slice(&[0u8; 20]);
    row_grpprl.extend_from_slice(&[0x66, 0x34, 0x01]); // sprmTFCantSplit
    runs.push(SyntheticPapxRun {
        cp_lim: text_end,
        grpprl: row_grpprl,
    });

    synth_doc_with_ccp_and_tables(
        &text,
        "",
        0x00C1,
        0,
        0,
        [text_end, 0, 0, 0, 0, 0],
        SyntheticDocTables {
            stylesheet: Some(&stylesheet),
            papx_runs: Some(&runs),
            ..SyntheticDocTables::default()
        },
    )
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_layout_uses_inherited_style_pagination_with_direct_off() {
    const TARGET_INDEX: usize = 32;
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let inherited_break = Document::open(&legacy_paragraph_style_pagination_doc(
        1,
        &[(0x2407, 1), (0x2431, 0)],
        &[],
    ))
    .unwrap();
    let direct_break_off = Document::open(&legacy_paragraph_style_pagination_doc(
        1,
        &[(0x2407, 1), (0x2431, 0)],
        &[(0x2407, 0)],
    ))
    .unwrap();
    let inherited_keep = Document::open(&legacy_paragraph_style_pagination_doc(
        12,
        &[(0x2405, 1), (0x2431, 0)],
        &[],
    ))
    .unwrap();
    let direct_keep_off = Document::open(&legacy_paragraph_style_pagination_doc(
        12,
        &[(0x2405, 1), (0x2431, 0)],
        &[(0x2405, 0), (0x2431, 0)],
    ))
    .unwrap();

    let break_on_model = inherited_break.model();
    let break_off_model = direct_break_off.model();
    let Block::Paragraph(break_on) = &break_on_model.blocks[TARGET_INDEX] else {
        panic!("target must be a paragraph");
    };
    let Block::Paragraph(break_off) = &break_off_model.blocks[TARGET_INDEX] else {
        panic!("target must be a paragraph");
    };
    assert!(break_on.props.page_break_before);
    assert!(!break_off.props.page_break_before);

    let layout = |document: &Document| document.layout_pages_with_fonts(&fonts).unwrap();
    assert_eq!(
        (
            layout(&inherited_break).block_pages[TARGET_INDEX],
            layout(&direct_break_off).block_pages[TARGET_INDEX],
            layout(&inherited_keep).block_pages[TARGET_INDEX],
            layout(&direct_keep_off).block_pages[TARGET_INDEX],
        ),
        (Some(2), Some(1), Some(2), Some(1))
    );
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_layout_uses_direct_paragraph_pagination_hints() {
    const SEED_COUNT: usize = 32;
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let split = Document::open(&legacy_paragraph_pagination_doc(
        SEED_COUNT,
        &[(12, &[(0x2405, 0), (0x2431, 0)])],
        25,
    ))
    .unwrap();
    let kept = Document::open(&legacy_paragraph_pagination_doc(
        SEED_COUNT,
        &[(12, &[(0x2405, 1), (0x2431, 0)])],
        25,
    ))
    .unwrap();
    let widow_off = Document::open(&legacy_paragraph_pagination_doc(
        SEED_COUNT,
        &[(3, &[(0x2431, 0)])],
        25,
    ))
    .unwrap();
    let widow_default = Document::open(&legacy_paragraph_pagination_doc(
        SEED_COUNT,
        &[(3, &[])],
        25,
    ))
    .unwrap();
    let follow_off = Document::open(&legacy_paragraph_pagination_doc(
        SEED_COUNT,
        &[
            (1, &[(0x2406, 0), (0x2431, 0)]),
            (12, &[(0x2405, 1), (0x2431, 0)]),
        ],
        25,
    ))
    .unwrap();
    let follow_on = Document::open(&legacy_paragraph_pagination_doc(
        SEED_COUNT,
        &[
            (1, &[(0x2406, 1), (0x2431, 0)]),
            (12, &[(0x2405, 1), (0x2431, 0)]),
        ],
        25,
    ))
    .unwrap();
    let page_break_off = Document::open(&legacy_paragraph_pagination_doc(
        SEED_COUNT,
        &[(1, &[(0x2407, 0), (0x2431, 0)])],
        25,
    ))
    .unwrap();
    let page_break_on = Document::open(&legacy_paragraph_pagination_doc(
        SEED_COUNT,
        &[(1, &[(0x2407, 1), (0x2431, 0)])],
        25,
    ))
    .unwrap();

    let layout = |document: &Document| document.layout_pages_with_fonts(&fonts).unwrap();
    let split_layout = layout(&split);
    let kept_layout = layout(&kept);
    let widow_off_layout = layout(&widow_off);
    let widow_default_layout = layout(&widow_default);
    let follow_off_layout = layout(&follow_off);
    let follow_on_layout = layout(&follow_on);
    let page_break_off_layout = layout(&page_break_off);
    let page_break_on_layout = layout(&page_break_on);

    assert_eq!(
        (
            split_layout.pages,
            split_layout.block_pages[SEED_COUNT],
            kept_layout.pages,
            kept_layout.block_pages[SEED_COUNT],
        ),
        (2, Some(1), 3, Some(2))
    );
    assert_eq!(
        (
            widow_off_layout.pages,
            widow_off_layout.block_pages[SEED_COUNT],
            widow_default_layout.pages,
            widow_default_layout.block_pages[SEED_COUNT],
        ),
        (2, Some(1), 2, Some(2))
    );
    assert_eq!(
        (
            follow_off_layout.pages,
            follow_off_layout.block_pages[SEED_COUNT],
            follow_on_layout.pages,
            follow_on_layout.block_pages[SEED_COUNT],
        ),
        (3, Some(1), 3, Some(2))
    );
    assert_eq!(
        (
            page_break_off_layout.block_pages[SEED_COUNT],
            page_break_on_layout.block_pages[SEED_COUNT],
        ),
        (Some(1), Some(2))
    );

    let raw_kept_layout = layout_pages_with_fonts(&kept.model(), &fonts).unwrap();
    let raw_widow_layout = layout_pages_with_fonts(&widow_default.model(), &fonts).unwrap();
    let raw_follow_layout = layout_pages_with_fonts(&follow_on.model(), &fonts).unwrap();
    assert_eq!(raw_kept_layout.block_pages[SEED_COUNT], Some(1));
    assert_eq!(raw_widow_layout.block_pages[SEED_COUNT], Some(1));
    assert_eq!(raw_follow_layout.block_pages[SEED_COUNT], Some(1));

    let page_break_off_model = page_break_off.model();
    let page_break_on_model = page_break_on.model();
    let Block::Paragraph(off_paragraph) = &page_break_off_model.blocks[SEED_COUNT] else {
        panic!("target must be a paragraph");
    };
    let Block::Paragraph(on_paragraph) = &page_break_on_model.blocks[SEED_COUNT] else {
        panic!("target must be a paragraph");
    };
    assert!(!off_paragraph.props.page_break_before);
    assert!(on_paragraph.props.page_break_before);
    let raw_page_break_layout = layout_pages_with_fonts(&page_break_on_model, &fonts).unwrap();
    assert_eq!(raw_page_break_layout.block_pages[SEED_COUNT], Some(2));
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_layout_uses_direct_table_cell_pagination_hints() {
    const SEED_COUNT: usize = 32;
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let split = Document::open(&legacy_table_cell_pagination_doc(
        SEED_COUNT,
        12,
        &[(0x2405, 0), (0x2431, 0)],
        25,
    ))
    .unwrap();
    let kept = Document::open(&legacy_table_cell_pagination_doc(
        SEED_COUNT,
        12,
        &[(0x2405, 1), (0x2431, 0)],
        25,
    ))
    .unwrap();
    let over_tall = Document::open(&legacy_table_cell_pagination_doc(
        0,
        100,
        &[(0x2405, 1), (0x2431, 0)],
        0,
    ))
    .unwrap();

    let first_cell_hint = |document: &Document| match &document.backend {
        Backend::Doc(state) => legacy_build_output_from_doc_state(state)
            .table_cell_pagination
            .into_iter()
            .find(|table| !table.is_empty())
            .and_then(|table| {
                table
                    .first()
                    .and_then(|row| row.first())
                    .and_then(|cell| cell.first())
                    .copied()
                    .flatten()
            })
            .expect("synthetic legacy table-cell hint"),
        #[cfg(feature = "docx")]
        Backend::Docx(_) => unreachable!("synthetic fixture is OLE"),
        Backend::Word6(_) | Backend::Rtf(_) => unreachable!("synthetic fixture is OLE"),
    };
    assert_eq!(
        first_cell_hint(&split),
        crate::model::PaginationHint {
            widow_control: false,
            ..crate::model::PaginationHint::default()
        }
    );
    assert_eq!(
        first_cell_hint(&kept),
        crate::model::PaginationHint {
            keep_lines: true,
            widow_control: false,
            ..crate::model::PaginationHint::default()
        }
    );

    let model_pages = layout_pages_with_fonts(&split.model(), &fonts)
        .unwrap()
        .pages;
    let split_pages = split.layout_pages_with_fonts(&fonts).unwrap().pages;
    let kept_pages = kept.layout_pages_with_fonts(&fonts).unwrap().pages;
    assert_eq!((model_pages, split_pages, kept_pages), (3, 2, 3));

    let over_tall_layout = over_tall.layout_pages_with_fonts(&fonts).unwrap();
    assert!(
        over_tall_layout.pages > 1,
        "an over-tall kept cell paragraph must split and make progress"
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_table_cell_pagination_roundtrips_to_docx() {
    let legacy = Document::open(&legacy_table_cell_pagination_conversion_doc()).unwrap();
    let converted = legacy.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    let default = docx_paragraph_with_text(&document_xml, "Default");
    assert!(!default.contains("<w:keepNext"), "{default}");
    assert!(!default.contains("<w:keepLines"), "{default}");
    assert!(!default.contains("<w:widowControl"), "{default}");
    let keep_next = docx_paragraph_with_text(&document_xml, "KeepNext");
    assert!(keep_next.contains("<w:keepNext/>"), "{keep_next}");
    let keep_lines = docx_paragraph_with_text(&document_xml, "KeepLines");
    assert!(keep_lines.contains("<w:keepLines/>"), "{keep_lines}");
    let widow_off = docx_paragraph_with_text(&document_xml, "WidowOff");
    assert!(
        widow_off.contains(r#"<w:widowControl w:val="0"/>"#),
        "{widow_off}"
    );
    let combined = docx_paragraph_with_text(&document_xml, "Combined");
    assert!(
        combined.contains(concat!(
            "<w:pPr><w:keepNext/><w:keepLines/><w:pageBreakBefore/>",
            r#"<w:widowControl w:val="0"/>"#,
            r#"<w:spacing w:before="0" w:after="0" w:line="100" w:lineRule="exact"/>"#,
        )),
        "{combined}"
    );
    let style_all = docx_paragraph_with_text(&document_xml, "StyleAll");
    assert!(
        style_all.contains(concat!(
            r#"<w:pPr><w:pStyle w:val="Heading1"/><w:keepNext/><w:keepLines/>"#,
            r#"<w:pageBreakBefore/><w:widowControl w:val="0"/>"#,
        )),
        "{style_all}"
    );
    let style_cleared = docx_paragraph_with_text(&document_xml, "StyleCleared");
    assert!(!style_cleared.contains("<w:keepNext"), "{style_cleared}");
    assert!(!style_cleared.contains("<w:keepLines"), "{style_cleared}");
    assert!(
        !style_cleared.contains("<w:pageBreakBefore"),
        "{style_cleared}"
    );
    assert!(
        !style_cleared.contains("<w:widowControl"),
        "{style_cleared}"
    );
    assert!(
        document_xml.contains("<w:tr><w:trPr><w:cantSplit/></w:trPr>"),
        "{document_xml}"
    );
    assert_eq!(converted, legacy.to_docx());

    let model_only_xml = docx_part(&write_docx(&legacy.model()), "word/document.xml");
    assert!(!model_only_xml.contains("<w:keepNext"));
    assert!(!model_only_xml.contains("<w:keepLines"));
    assert!(!model_only_xml.contains("<w:widowControl"));
    assert!(!model_only_xml.contains("<w:cantSplit"));
    assert!(!model_only_xml.contains(r#"w:lineRule="exact""#));

    let docx_backed = Document::open(&converted).unwrap();
    let docx_backed_xml = docx_part(&docx_backed.to_docx(), "word/document.xml");
    assert_eq!(docx_backed_xml.matches("<w:keepNext").count(), 3);
    assert_eq!(docx_backed_xml.matches("<w:keepLines").count(), 3);
    assert_eq!(docx_backed_xml.matches("<w:widowControl").count(), 3);
    assert_eq!(docx_backed_xml.matches("<w:cantSplit").count(), 1);
    assert_eq!(docx_backed_xml.matches(r#"w:lineRule="exact""#).count(), 1);

    #[cfg(feature = "render")]
    {
        let Backend::Docx(state) = docx_backed.backend else {
            panic!("converted document must use the DOCX backend");
        };
        let hints = state
            .table_cell_pagination
            .into_iter()
            .find(|table| !table.is_empty())
            .and_then(|table| table.first().cloned())
            .and_then(|row| row.first().cloned())
            .expect("converted table-cell pagination hints");
        let widow_on = crate::model::PaginationHint {
            widow_control: true,
            ..crate::model::PaginationHint::default()
        };
        assert_eq!(
            hints,
            vec![
                Some(widow_on),
                Some(crate::model::PaginationHint {
                    keep_next: true,
                    ..widow_on
                }),
                Some(crate::model::PaginationHint {
                    keep_lines: true,
                    ..widow_on
                }),
                Some(crate::model::PaginationHint::default()),
                Some(crate::model::PaginationHint {
                    keep_next: true,
                    keep_lines: true,
                    widow_control: false,
                    after_blank: false,
                }),
                Some(crate::model::PaginationHint {
                    keep_next: true,
                    keep_lines: true,
                    widow_control: false,
                    after_blank: false,
                }),
                Some(widow_on),
            ]
        );
    }
}

#[cfg(feature = "docx")]
#[test]
fn opened_docx_body_layout_hints_roundtrip_through_fresh_conversion() {
    let source = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:keepNext/><w:keepLines/><w:widowControl w:val="0"/><w:spacing w:line="200" w:lineRule="exact"/></w:pPr><w:r><w:t>top</w:t></w:r></w:p>
            <w:tbl><w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc>
                <w:p><w:pPr><w:keepNext/><w:keepLines/><w:widowControl w:val="0"/><w:spacing w:line="400" w:lineRule="atLeast"/></w:pPr><w:r><w:t>cell</w:t><w:br w:type="page"/><w:t>cell after</w:t></w:r></w:p>
                <w:tbl><w:tr><w:tc><w:p><w:pPr><w:keepNext/><w:spacing w:line="600" w:lineRule="exact"/></w:pPr><w:r><w:t>nested</w:t><w:br w:type="page"/><w:t>nested after</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            </w:tc></w:tr></w:tbl>
            <w:sectPr/>
        </w:body></w:document>"#,
    );
    let opened = Document::open(&source).unwrap();
    let source_model = opened.model();
    let model_only = write_docx(&source_model);
    let normalized_blocks = Document::open(&model_only).unwrap().model().blocks;
    let converted = opened.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");
    let top = docx_paragraph_with_text(&document_xml, "top");

    assert!(top.contains("<w:keepNext/>"), "{top}");
    assert!(top.contains("<w:keepLines/>"), "{top}");
    assert!(top.contains(r#"<w:widowControl w:val="0"/>"#), "{top}");
    assert!(top.contains(r#"w:line="200" w:lineRule="exact""#), "{top}");
    assert!(document_xml.contains("<w:cantSplit/>"), "{document_xml}");
    let cell = docx_paragraph_with_text(&document_xml, "cell");
    assert!(cell.contains("<w:keepNext/>"), "{cell}");
    assert!(cell.contains("<w:keepLines/>"), "{cell}");
    assert!(cell.contains(r#"<w:widowControl w:val="0"/>"#), "{cell}");
    assert!(
        cell.contains(r#"w:line="400" w:lineRule="atLeast""#),
        "{cell}"
    );
    let nested = docx_paragraph_with_text(&document_xml, "nested");
    assert!(nested.contains("<w:keepNext/>"), "{nested}");
    assert!(
        nested.contains(r#"w:line="600" w:lineRule="exact""#),
        "{nested}"
    );
    assert_eq!(
        document_xml.matches(r#"<w:br w:type="page"/>"#).count(),
        2,
        "{document_xml}"
    );
    assert!(!document_xml.contains("<w:tabs>"), "{document_xml}");
    assert_eq!(converted, opened.to_docx());
    assert_eq!(opened.model(), source_model);

    let model_only_xml = docx_part(&model_only, "word/document.xml");
    assert_eq!(
        model_only_xml.matches(r#"<w:br w:type="page"/>"#).count(),
        2,
        "{model_only_xml}"
    );
    assert!(!model_only_xml.contains("<w:keepNext"));
    assert!(!model_only_xml.contains("<w:keepLines"));
    assert!(!model_only_xml.contains("<w:widowControl"));
    assert!(!model_only_xml.contains("<w:cantSplit"));
    assert!(!model_only_xml.contains(r#"w:lineRule="exact""#));
    assert!(!model_only_xml.contains(r#"w:lineRule="atLeast""#));
    assert!(!model_only_xml.contains("<w:tabs>"));

    let reopened = Document::open(&converted).unwrap();
    let Backend::Docx(state) = reopened.backend else {
        panic!("converted document must use the DOCX backend");
    };
    assert_eq!(state.model.blocks, normalized_blocks);
    assert_eq!(
        state.pagination_hints[0],
        crate::model::PaginationHint {
            keep_next: true,
            keep_lines: true,
            widow_control: false,
            after_blank: false,
        }
    );
    assert_eq!(
        state.line_spacing_hints[0],
        Some(crate::model::LineSpacingHint::Exact(10.0))
    );
    let table_index = state
        .model
        .blocks
        .iter()
        .position(|block| matches!(block, Block::Table(_)))
        .expect("converted top-level table");
    assert!(state.table_row_pagination[table_index][0].cant_split);
    assert_eq!(
        state.table_cell_pagination[table_index][0][0][0],
        Some(crate::model::PaginationHint {
            keep_next: true,
            keep_lines: true,
            widow_control: false,
            after_blank: false,
        })
    );
    assert_eq!(
        state.table_cell_line_spacing[table_index][0][0][0],
        Some(crate::model::LineSpacingHint::AtLeast(20.0))
    );
    let nested_hints = state.table_nested_pagination[table_index][0][0][3]
        .as_ref()
        .expect("converted nested table hints");
    assert!(nested_hints.cells[0][0][0]
        .as_ref()
        .is_some_and(|hint| hint.keep_next));
    assert_eq!(
        nested_hints.cell_line_spacing[0][0][0],
        Some(crate::model::LineSpacingHint::Exact(30.0))
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_docx_direct_body_tab_stops_roundtrip_through_fresh_conversion() {
    let source = minimal_docx_with_styles(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Normal"/><w:keepNext/><w:shd w:val="clear" w:fill="DDEEFF"/><w:tabs>
                <w:tab w:val="clear" w:pos="720"/>
                <w:tab w:val="right" w:pos="2160" w:leader="underscore"/>
                <w:tab w:val="decimal" w:pos="2880" w:leader="heavy"/>
                <w:tab w:val="bar" w:pos="3600" w:leader="middleDot"/>
                <w:tab w:val="left" w:pos="4320" w:leader="dot"/>
            </w:tabs><w:bidi/><w:spacing w:line="240" w:lineRule="auto"/><w:ind w:left="360"/><w:jc w:val="right"/></w:pPr><w:r><w:t>top-tabs</w:t><w:tab/><w:t>tail</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc>
                <w:p><w:pPr><w:tabs><w:tab w:val="clear" w:pos="720"/><w:tab w:val="center" w:pos="900"/><w:tab w:val="clear" w:pos="1440"/></w:tabs></w:pPr><w:r><w:t>cell-tabs</w:t><w:tab/><w:t>tail</w:t></w:r></w:p>
                <w:tbl><w:tr><w:tc><w:p><w:pPr><w:tabs><w:tab w:val="right" w:pos="1800" w:leader="dot"/></w:tabs></w:pPr><w:r><w:t>nested-tabs</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            </w:tc></w:tr></w:tbl>
            <w:sectPr/>
        </w:body></w:document>"#,
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:pPr><w:tabs>
                <w:tab w:val="left" w:pos="720" w:leader="dot"/>
                <w:tab w:val="center" w:pos="1440" w:leader="hyphen"/>
            </w:tabs></w:pPr></w:style>
        </w:styles>"#,
    );
    let opened = Document::open(&source).unwrap();
    let converted = opened.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");
    let top = docx_paragraph_with_text(&document_xml, "top-tabs");

    let top_tabs = concat!(
        r#"<w:tabs><w:tab w:val="center" w:pos="1440" w:leader="hyphen"/>"#,
        r#"<w:tab w:val="right" w:pos="2160" w:leader="underscore"/>"#,
        r#"<w:tab w:val="decimal" w:pos="2880" w:leader="heavy"/>"#,
        r#"<w:tab w:val="bar" w:pos="3600" w:leader="middleDot"/>"#,
        r#"<w:tab w:val="left" w:pos="4320" w:leader="dot"/></w:tabs>"#,
    );
    assert!(top.contains(top_tabs), "{top}");
    let positions = [
        "<w:pStyle",
        "<w:keepNext",
        "<w:shd",
        "<w:tabs>",
        "<w:bidi",
        "<w:spacing",
        "<w:ind",
        "<w:jc",
    ]
    .map(|marker| {
        top.find(marker)
            .unwrap_or_else(|| panic!("missing {marker}: {top}"))
    });
    assert!(positions.windows(2).all(|pair| pair[0] < pair[1]), "{top}");

    let cell = docx_paragraph_with_text(&document_xml, "cell-tabs");
    assert!(
        cell.contains(r#"<w:tabs><w:tab w:val="center" w:pos="900"/></w:tabs>"#),
        "{cell}"
    );
    let nested = docx_paragraph_with_text(&document_xml, "nested-tabs");
    assert!(
        nested.contains(r#"<w:tab w:val="right" w:pos="1800" w:leader="dot"/>"#),
        "{nested}"
    );
    assert_eq!(converted, opened.to_docx());

    let model_only_xml = docx_part(&write_docx(&opened.model()), "word/document.xml");
    assert!(!model_only_xml.contains("<w:tabs>"), "{model_only_xml}");

    let reopened = Document::open(&converted).unwrap();
    let Backend::Docx(state) = reopened.backend else {
        panic!("converted document must use the DOCX backend");
    };
    assert_eq!(
        state.tab_stops[0],
        vec![
            crate::model::TabStop {
                position_pt: 72.0,
                alignment: crate::model::TabAlignment::Center,
                leader: crate::model::TabLeader::Hyphen,
            },
            crate::model::TabStop {
                position_pt: 108.0,
                alignment: crate::model::TabAlignment::Right,
                leader: crate::model::TabLeader::Underscore,
            },
            crate::model::TabStop {
                position_pt: 144.0,
                alignment: crate::model::TabAlignment::Decimal,
                leader: crate::model::TabLeader::Heavy,
            },
            crate::model::TabStop {
                position_pt: 180.0,
                alignment: crate::model::TabAlignment::Bar,
                leader: crate::model::TabLeader::MiddleDot,
            },
            crate::model::TabStop {
                position_pt: 216.0,
                alignment: crate::model::TabAlignment::Left,
                leader: crate::model::TabLeader::Dot,
            },
        ]
    );
    let table_index = state
        .model
        .blocks
        .iter()
        .position(|block| matches!(block, Block::Table(_)))
        .expect("converted top-level table");
    assert_eq!(
        state.table_cell_tab_stops[table_index][0][0][0],
        vec![crate::model::TabStop {
            position_pt: 45.0,
            alignment: crate::model::TabAlignment::Center,
            leader: crate::model::TabLeader::None,
        }]
    );
    let nested_hints = state.table_nested_pagination[table_index][0][0][1]
        .as_ref()
        .expect("converted nested table hints");
    assert_eq!(
        nested_hints.cell_tabs[0][0][0],
        vec![
            crate::model::TabStop {
                position_pt: 36.0,
                alignment: crate::model::TabAlignment::Left,
                leader: crate::model::TabLeader::Dot,
            },
            crate::model::TabStop {
                position_pt: 72.0,
                alignment: crate::model::TabAlignment::Center,
                leader: crate::model::TabLeader::Hyphen,
            },
            crate::model::TabStop {
                position_pt: 90.0,
                alignment: crate::model::TabAlignment::Right,
                leader: crate::model::TabLeader::Dot,
            },
        ]
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_docx_table_cell_column_break_roundtrips_through_fresh_conversion() {
    let source = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblBorders><w:top w:val="single" w:sz="4" w:color="auto"/><w:left w:val="single" w:sz="4" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:color="auto"/><w:right w:val="single" w:sz="4" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:color="auto"/></w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="9000"/></w:tblGrid><w:tr><w:tc><w:p><w:r><w:t>A</w:t><w:br w:type="column"/><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:sectPr><w:cols w:num="2"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let opened = Document::open(&source).unwrap();
    let source_blocks = opened.model().blocks;
    let converted = opened.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    assert_eq!(
        document_xml.matches(r#"<w:br w:type="column"/>"#).count(),
        1,
        "{document_xml}"
    );
    assert!(!document_xml.contains("<w:br/>"), "{document_xml}");
    assert_eq!(converted, opened.to_docx());
    assert_eq!(
        Document::open(&converted).unwrap().model().blocks,
        source_blocks
    );

    let model_only_xml = docx_part(&write_docx(&opened.model()), "word/document.xml");
    assert!(!model_only_xml.contains(r#"<w:br w:type="column"/>"#));
}

#[cfg(feature = "docx")]
#[test]
fn opened_docx_table_cell_column_breaks_follow_wrappers_and_merge_survivors() {
    let source = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblBorders><w:top w:val="single" w:sz="4" w:color="auto"/><w:left w:val="single" w:sz="4" w:color="auto"/><w:bottom w:val="single" w:sz="4" w:color="auto"/><w:right w:val="single" w:sz="4" w:color="auto"/><w:insideH w:val="single" w:sz="4" w:color="auto"/><w:insideV w:val="single" w:sz="4" w:color="auto"/></w:tblBorders></w:tblPr><w:tblGrid><w:gridCol w:w="4500"/><w:gridCol w:w="4500"/></w:tblGrid>
                <w:tr>
                    <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>A</w:t><w:br w:type="column"/><w:t>B</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:br w:type="column"/><w:t>HIDDEN</w:t></w:r></w:p><w:p><w:sdt><w:sdtPr><w:tag w:val="cell-break"/></w:sdtPr><w:sdtContent><w:r><w:t>C</w:t><w:br w:type=" column "/><w:t>D</w:t></w:r></w:sdtContent></w:sdt></w:p></w:tc>
                    <w:tc><w:p><w:r><w:t>E</w:t><w:br/><w:t>F</w:t><w:br w:type="column"/><w:t>G</w:t></w:r></w:p></w:tc>
                </w:tr>
                <w:tr>
                    <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p><w:r><w:t>DROP</w:t><w:br w:type="column"/><w:t>LEAK</w:t></w:r></w:p></w:tc>
                    <w:tc><w:p><w:r><w:t>TAIL</w:t></w:r></w:p></w:tc>
                </w:tr>
            </w:tbl>
            <w:sectPr><w:cols w:num="2"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let opened = Document::open(&source).unwrap();
    let Backend::Docx(state) = &opened.backend else {
        panic!("fixture must open through the DOCX backend");
    };
    assert_eq!(
        state.table_cell_column_break_offsets,
        vec![vec![
            vec![vec![vec![1], vec![1]], vec![vec![3]]],
            vec![vec![vec![]]],
        ]]
    );
    let source_blocks = opened.model().blocks;
    let converted = opened.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    assert_eq!(
        document_xml.matches(r#"<w:br w:type="column"/>"#).count(),
        3,
        "{document_xml}"
    );
    assert_eq!(document_xml.matches("<w:br/>").count(), 2, "{document_xml}");
    assert!(document_xml.contains("<w:sdt>"), "{document_xml}");
    assert!(!document_xml.contains("DROP"), "{document_xml}");
    assert!(!document_xml.contains("LEAK"), "{document_xml}");
    assert_eq!(converted, opened.to_docx());
    assert_eq!(
        Document::open(&converted).unwrap().model().blocks,
        source_blocks
    );

    let model_only_xml = docx_part(&write_docx(&opened.model()), "word/document.xml");
    assert!(!model_only_xml.contains(r#"<w:br w:type="column"/>"#));
}

#[cfg(feature = "docx")]
#[test]
fn opened_docx_nested_table_layout_hints_roundtrip_through_fresh_conversion() {
    let source = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:tbl><w:tr><w:tc>
                <w:tbl><w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc>
                    <w:p><w:pPr><w:keepNext/><w:keepLines/><w:widowControl w:val="off"/><w:spacing w:line="240" w:lineRule="exact"/><w:tabs><w:tab w:val="right" w:pos="1440" w:leader="dot"/></w:tabs></w:pPr>
                        <w:r><w:t>A</w:t><w:tab/><w:t>B</w:t><w:br w:type="column"/><w:t>C</w:t></w:r>
                    </w:p>
                </w:tc></w:tr></w:tbl>
                <w:p><w:r><w:t>outer tail</w:t></w:r></w:p>
            </w:tc></w:tr></w:tbl>
            <w:sectPr><w:cols w:num="2"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let opened = Document::open(&source).unwrap();
    let converted = opened.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    assert!(document_xml.contains("<w:cantSplit/>"), "{document_xml}");
    assert!(document_xml.contains("<w:keepNext/>"), "{document_xml}");
    assert!(document_xml.contains("<w:keepLines/>"), "{document_xml}");
    assert!(
        document_xml.contains(r#"<w:widowControl w:val="0"/>"#),
        "{document_xml}"
    );
    assert!(
        document_xml.contains(r#"w:line="240" w:lineRule="exact""#),
        "{document_xml}"
    );
    assert!(
        document_xml.contains(r#"<w:tab w:val="right" w:pos="1440" w:leader="dot"/>"#),
        "{document_xml}"
    );
    assert_eq!(
        document_xml.matches(r#"<w:br w:type="column"/>"#).count(),
        1,
        "{document_xml}"
    );
    assert_eq!(converted, opened.to_docx());

    let model_only = write_docx(&opened.model());
    let model_only_xml = docx_part(&model_only, "word/document.xml");
    for marker in [
        "<w:cantSplit/>",
        "<w:keepNext/>",
        "<w:keepLines/>",
        r#"w:lineRule="exact""#,
        r#"w:leader="dot""#,
        r#"<w:br w:type="column"/>"#,
    ] {
        assert!(!model_only_xml.contains(marker), "{model_only_xml}");
    }
    assert_eq!(model_only_xml.matches("<w:br/>").count(), 1);
    assert_eq!(
        Document::open(&converted).unwrap().model().blocks,
        Document::open(&model_only).unwrap().model().blocks
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_docx_deep_nested_table_hints_follow_wrappers_and_merge_survivors() {
    let source = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:tbl><w:tr><w:tc>
                <w:tbl>
                    <w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr>
                        <w:sdt><w:sdtContent><w:tbl><w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc>
                            <w:p><w:pPr><w:keepNext/><w:spacing w:line="280" w:lineRule="atLeast"/><w:tabs><w:tab w:val="center" w:pos="1080" w:leader="hyphen"/></w:tabs></w:pPr>
                                <w:r><w:t>D</w:t><w:tab/><w:t>E</w:t><w:br w:type="column"/><w:t>F</w:t></w:r>
                            </w:p>
                        </w:tc></w:tr></w:tbl></w:sdtContent></w:sdt>
                        <w:p><w:r><w:t>survivor tail</w:t></w:r></w:p>
                    </w:tc></w:tr>
                    <w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr>
                        <w:tbl><w:tr><w:tc><w:p><w:pPr><w:keepLines/><w:spacing w:line="999" w:lineRule="exact"/></w:pPr><w:r><w:t>LEAK</w:t><w:br w:type="column"/><w:t>DROP</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
                    </w:tc></w:tr>
                </w:tbl>
                <w:p><w:r><w:t>outer tail</w:t></w:r></w:p>
            </w:tc></w:tr></w:tbl>
            <w:sectPr><w:cols w:num="2"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let opened = Document::open(&source).unwrap();
    let converted = opened.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");

    assert_eq!(document_xml.matches("<w:cantSplit/>").count(), 1);
    assert_eq!(document_xml.matches("<w:keepNext/>").count(), 1);
    assert!(
        document_xml.contains(r#"w:line="280" w:lineRule="atLeast""#),
        "{document_xml}"
    );
    assert!(
        document_xml.contains(r#"<w:tab w:val="center" w:pos="1080" w:leader="hyphen"/>"#),
        "{document_xml}"
    );
    assert_eq!(
        document_xml.matches(r#"<w:br w:type="column"/>"#).count(),
        1,
        "{document_xml}"
    );
    assert!(!document_xml.contains("LEAK"), "{document_xml}");
    assert!(!document_xml.contains("DROP"), "{document_xml}");
    assert!(!document_xml.contains(r#"w:line="999""#), "{document_xml}");
    assert_eq!(converted, opened.to_docx());

    let model_only = write_docx(&opened.model());
    let model_only_xml = docx_part(&model_only, "word/document.xml");
    assert!(!model_only_xml.contains("<w:cantSplit/>"));
    assert!(!model_only_xml.contains("<w:keepNext/>"));
    assert!(!model_only_xml.contains(r#"w:lineRule="atLeast""#));
    assert!(!model_only_xml.contains(r#"w:leader="hyphen""#));
    assert!(!model_only_xml.contains(r#"<w:br w:type="column"/>"#));
    assert_eq!(
        Document::open(&converted).unwrap().model().blocks,
        Document::open(&model_only).unwrap().model().blocks
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_legacy_table_cell_column_breaks_roundtrip_through_fresh_conversion() {
    let legacy = Document::open(&legacy_table_cell_column_break_conversion_doc()).unwrap();
    let assembled = legacy_build_output_from_doc_state(match &legacy.backend {
        Backend::Doc(state) => state,
        Backend::Word6(_) | Backend::Docx(_) | Backend::Rtf(_) => {
            panic!("fixture must open through the legacy backend")
        }
    });
    assert_eq!(
        assembled.table_cell_column_break_offsets,
        vec![vec![vec![vec![vec![1], vec![1]]]], Vec::new()]
    );

    let converted = legacy.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");
    assert_eq!(
        document_xml.matches(r#"<w:br w:type="column"/>"#).count(),
        2,
        "{document_xml}"
    );
    assert!(!document_xml.contains("<w:br/>"), "{document_xml}");
    assert_eq!(converted, legacy.to_docx());

    let model_only = write_docx(&legacy.model());
    let model_only_xml = docx_part(&model_only, "word/document.xml");
    assert!(!model_only_xml.contains(r#"<w:br w:type="column"/>"#));
    assert_eq!(model_only_xml.matches("<w:br/>").count(), 2);
    assert_eq!(
        Document::open(&converted).unwrap().model().blocks,
        Document::open(&model_only).unwrap().model().blocks
    );
}

#[cfg(feature = "docx")]
#[test]
fn opened_document_manual_column_breaks_roundtrip_through_fresh_conversion() {
    let source = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p><w:r><w:t>A</w:t><w:br w:type="column"/><w:t>B</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:br w:type=" column "/><w:t>C</w:t><w:br/><w:t>D</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:br w:type="column"/><w:t>hidden</w:t></w:r></w:p>
            <w:sectPr><w:cols w:num="2"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let opened = Document::open(&source).unwrap();
    let source_blocks = opened.model().blocks;
    let converted = opened.to_docx();
    let document_xml = docx_part(&converted, "word/document.xml");
    assert_eq!(
        document_xml.matches(r#"<w:br w:type="column"/>"#).count(),
        2,
        "{document_xml}"
    );
    assert_eq!(document_xml.matches("<w:br/>").count(), 2, "{document_xml}");
    assert_eq!(converted, opened.to_docx());

    let model_only = write_docx(&opened.model());
    let model_only_xml = docx_part(&model_only, "word/document.xml");
    assert!(!model_only_xml.contains(r#"<w:br w:type="column"/>"#));

    let reopened = Document::open(&converted).unwrap();
    assert_eq!(reopened.model().blocks, source_blocks);
    #[cfg(feature = "render")]
    {
        let Backend::Docx(state) = reopened.backend else {
            panic!("converted document must use the DOCX backend");
        };
        assert_eq!(state.column_break_offsets[0], vec![1, 3]);
    }

    let legacy_text = "L\u{000e}M\u{000e}N\r";
    let legacy_end = legacy_text.encode_utf16().count() as u32;
    let mut legacy_section = Vec::new();
    push_section_column_count(&mut legacy_section, 1);
    let legacy_bytes = legacy_doc_with_section_page_grpprls(
        legacy_text,
        &[0, legacy_end],
        &[legacy_section.as_slice()],
    );
    let legacy = Document::open(&legacy_bytes).unwrap();
    let legacy_blocks = legacy.model().blocks;
    let legacy_converted = legacy.to_docx();
    let legacy_xml = docx_part(&legacy_converted, "word/document.xml");
    assert_eq!(
        legacy_xml.matches(r#"<w:br w:type="column"/>"#).count(),
        2,
        "{legacy_xml}"
    );
    assert_eq!(legacy_converted, legacy.to_docx());
    assert_eq!(
        Document::open(&legacy_converted).unwrap().model().blocks,
        legacy_blocks
    );
}

#[cfg(feature = "docx")]
#[test]
fn legacy_doc_row_no_split_roundtrips_to_docx() {
    let convert = |properties: &[(u16, u8)]| {
        let legacy = Document::open(&legacy_row_pagination_doc(properties)).unwrap();
        let converted = legacy.to_docx();
        let document_xml = docx_part(&converted, "word/document.xml");
        (legacy, converted, document_xml)
    };
    let (modern, modern_docx, modern_xml) = convert(&[(0x3466, 1)]);
    assert!(
        modern_xml.contains("<w:tr><w:trPr><w:cantSplit/></w:trPr>"),
        "{modern_xml}"
    );
    assert_eq!(modern_docx, modern.to_docx());

    let (_, _, compatibility_xml) = convert(&[(0x3403, 1)]);
    assert!(
        compatibility_xml.contains("<w:tr><w:trPr><w:cantSplit/></w:trPr>"),
        "{compatibility_xml}"
    );
    let (modern_off, modern_off_docx, modern_off_xml) = convert(&[(0x3403, 1), (0x3466, 0)]);
    assert!(!modern_off_xml.contains("<w:cantSplit"), "{modern_off_xml}");
    assert_eq!(modern_off_docx, modern_off.to_docx());

    let model_only_xml = docx_part(&write_docx(&modern.model()), "word/document.xml");
    assert!(!model_only_xml.contains("<w:cantSplit"));

    #[cfg(feature = "render")]
    {
        let reopened_hint = |bytes: &[u8]| {
            let reopened = Document::open(bytes).unwrap();
            let Backend::Docx(state) = reopened.backend else {
                panic!("converted document must use the DOCX backend");
            };
            state
                .table_row_pagination
                .into_iter()
                .find(|rows| !rows.is_empty())
                .and_then(|rows| rows.first().copied())
                .expect("converted table row hint")
        };
        assert!(reopened_hint(&modern_docx).cant_split);
        assert!(!reopened_hint(&modern_off_docx).cant_split);
    }
}

/// Paragraphs and one-cell table rows of a synthetic legacy document.
#[cfg(feature = "render")]
#[derive(Default)]
struct LegacyFlowFixture {
    text: String,
    runs: Vec<SyntheticPapxRun>,
}

#[cfg(feature = "render")]
impl LegacyFlowFixture {
    const KEEP: &'static [u8] = &[0x06, 0x24, 0x01]; // sprmPFKeepFollow
    const HEADER: &'static [u8] = &[0x04, 0x34, 0x01]; // sprmTTableHeader
    const CANT_SPLIT: &'static [u8] = &[0x66, 0x34, 0x01]; // sprmTFCantSplit

    fn push(&mut self, content: &str, properties: &[u8], in_table: bool) {
        self.text.push_str(content);
        let mut grpprl = Vec::new();
        if in_table {
            grpprl.extend_from_slice(&[0x16, 0x24, 0x01]); // sprmPFInTable
        }
        push_legacy_pagination_fixture_spacing(&mut grpprl);
        grpprl.extend_from_slice(properties);
        self.runs.push(SyntheticPapxRun {
            cp_lim: self.text.encode_utf16().count() as u32,
            grpprl,
        });
    }

    fn paragraph(&mut self, text: &str, properties: &[u8]) {
        self.push(&format!("{text}\r"), properties, false);
    }

    fn row(&mut self, cell: &str, paragraph: &[u8], row: &[u8]) {
        self.push(&format!("{cell}\u{7}"), paragraph, true);
        let mut row_end = vec![0x17, 0x24, 0x01]; // sprmPFTtp
        row_end.extend_from_slice(&[0x08, 0xD6, 0x1A, 0x00, 0x01, 0x00, 0x00, 0xD0, 0x07]);
        row_end.extend_from_slice(&[0; 20]); // sprmTDefTable: one 2000-twip cell
        row_end.extend_from_slice(row);
        self.push("\u{7}", &row_end, true);
    }

    fn finish(self) -> Vec<u8> {
        let text_end = self.text.encode_utf16().count() as u32;
        synth_doc_with_ccp_and_tables(
            &self.text,
            "",
            0x00C1,
            0,
            0,
            [text_end, 0, 0, 0, 0, 0],
            SyntheticDocTables {
                papx_runs: Some(&self.runs),
                ..SyntheticDocTables::default()
            },
        )
    }
}

/// `seeds` paragraphs, a caption, then a repeated header row and a body row
/// that cannot split.
#[cfg(feature = "render")]
fn legacy_captioned_table_doc(seeds: usize, keep_caption: bool) -> Vec<u8> {
    let mut doc = LegacyFlowFixture::default();
    doc.push(&"seed\r".repeat(seeds), &[], false);
    let keep: &[u8] = if keep_caption {
        LegacyFlowFixture::KEEP
    } else {
        &[]
    };
    doc.paragraph("caption", keep);
    doc.row("head", &[], LegacyFlowFixture::HEADER);
    doc.row("one\rtwo\rthree", &[], LegacyFlowFixture::CANT_SPLIT);
    doc.paragraph("after", &[]);
    doc.finish()
}

#[cfg(feature = "render")]
#[test]
fn legacy_doc_ends_a_kept_group_at_an_empty_paragraph() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    // How often a page break separates two tables whose rows are all kept.
    let separated = |blank: &[u8]| {
        let lengths = 20..45;
        lengths
            .filter(|seeds| {
                let mut doc = LegacyFlowFixture::default();
                doc.push(&"seed\r".repeat(*seeds), &[], false);
                doc.row("first", LegacyFlowFixture::KEEP, &[]);
                doc.row("first", LegacyFlowFixture::KEEP, &[]);
                doc.paragraph("", blank);
                doc.row("second", LegacyFlowFixture::KEEP, &[]);
                doc.paragraph("after", &[]);
                let doc = Document::open(&doc.finish()).unwrap();
                assert_eq!(doc.model().blocks.len(), seeds + 3);
                let pages = doc.layout_pages_with_fonts(&fonts).unwrap().block_pages;
                pages[*seeds].unwrap() < pages[seeds + 1].unwrap()
            })
            .count()
    };
    assert!(separated(&[]) > 0);
    assert_eq!(separated(LegacyFlowFixture::KEEP), 0);
}

#[cfg(feature = "render")]
#[test]
fn legacy_doc_keeps_a_caption_but_not_a_header_with_the_table_body() {
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let mut plain_captions_left = 0;
    let mut headers_left = 0;
    for seeds in 20..45 {
        // Pages of the caption and of the first table row.
        let first_pages = |layout: LayoutPages| {
            let page = |index: usize| layout.block_pages[index].unwrap();
            (page(seeds), page(seeds + 1))
        };
        let open = |keep| Document::open(&legacy_captioned_table_doc(seeds, keep)).unwrap();
        let kept = open(true);
        assert_eq!(kept.model().blocks.len(), seeds + 3);
        let (caption, header) = first_pages(kept.layout_pages_with_fonts(&fonts).unwrap());
        assert_eq!(caption, header, "{seeds} seeds");
        let (caption, header) = first_pages(open(false).layout_pages_with_fonts(&fonts).unwrap());
        plain_captions_left += usize::from(caption < header);
        // A model carries no compatibility mode, so it follows current Word.
        let (_, model_header) =
            first_pages(layout_pages_with_fonts(&kept.model(), &fonts).unwrap());
        headers_left += usize::from(header < model_header);
    }
    assert!(plain_captions_left > 0, "a plain caption can stay behind");
    assert!(headers_left > 0, "Word leaves the header in older layouts");
}

#[cfg(feature = "render")]
#[test]
fn opened_legacy_doc_layout_uses_direct_row_pagination_hints() {
    let splittable = Document::open(&legacy_row_pagination_doc(&[])).unwrap();
    let modern = Document::open(&legacy_row_pagination_doc(&[(0x3466, 1)])).unwrap();
    let compatibility = Document::open(&legacy_row_pagination_doc(&[(0x3403, 1)])).unwrap();
    let modern_off =
        Document::open(&legacy_row_pagination_doc(&[(0x3403, 1), (0x3466, 0)])).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let first_table_hint = |document: &Document| match &document.backend {
        Backend::Doc(state) => {
            assert!(!state.papx.is_empty(), "synthetic PAPX must parse");
            legacy_build_output_from_doc_state(state)
                .table_row_pagination
                .into_iter()
                .find(|rows| !rows.is_empty())
                .and_then(|rows| rows.first().copied())
                .expect("synthetic legacy table row hint")
        }
        #[cfg(feature = "docx")]
        Backend::Docx(_) => unreachable!("synthetic fixture is OLE"),
        Backend::Word6(_) | Backend::Rtf(_) => unreachable!("synthetic fixture is OLE"),
    };

    assert!(!first_table_hint(&splittable).cant_split);
    assert!(first_table_hint(&modern).cant_split);
    assert!(first_table_hint(&compatibility).cant_split);
    assert!(!first_table_hint(&modern_off).cant_split);

    let model = splittable.model();
    let model_layout = layout_pages_with_fonts(&model, &fonts).unwrap();
    let splittable_layout = splittable.layout_pages_with_fonts(&fonts).unwrap();
    let modern_layout = modern.layout_pages_with_fonts(&fonts).unwrap();
    let compatibility_layout = compatibility.layout_pages_with_fonts(&fonts).unwrap();
    let modern_off_layout = modern_off.layout_pages_with_fonts(&fonts).unwrap();

    assert_eq!(
        (
            model_layout.pages,
            splittable_layout.pages,
            modern_layout.pages,
            compatibility_layout.pages,
            modern_off_layout.pages,
        ),
        (3, 2, 3, 3, 2),
        "model-only and explicit no-split rows keep together; default and modern-off \
         legacy source rows split"
    );
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_layout_uses_private_table_row_pagination_hints() {
    let make_document = |row_properties: &str| {
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:r><w:t>seed</w:t></w:r></w:p>
                <w:tbl><w:tr>{row_properties}<w:tc>
                    <w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>
                    <w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r><w:t>two</w:t></w:r></w:p>
                    <w:p><w:pPr><w:spacing w:line="400" w:lineRule="exact"/></w:pPr><w:r><w:t>three</w:t></w:r></w:p>
                    <w:p><w:r><w:t>four</w:t></w:r></w:p>
                    <w:p><w:r><w:t>five</w:t></w:r></w:p>
                </w:tc></w:tr></w:tbl>
                <w:p><w:r><w:t>after</w:t></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="2400"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
            </w:body></w:document>"#
        );
        Document::open(&minimal_docx(&xml)).unwrap()
    };
    let splittable = make_document("");
    let kept = make_document("<w:trPr><w:cantSplit/></w:trPr>");
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    let model_pages = layout_pages_with_fonts(&splittable.model(), &fonts)
        .unwrap()
        .pages;
    let splittable_pages = splittable.layout_pages_with_fonts(&fonts).unwrap().pages;
    let kept_pages = kept.layout_pages_with_fonts(&fonts).unwrap().pages;

    assert_eq!(
        (model_pages, splittable_pages, kept_pages),
        (3, 2, 3),
        "model-only and direct cantSplit rows keep together; the default source row splits"
    );
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_layout_uses_private_table_cell_pagination_hints() {
    let make_document = |pagination: &str| {
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:pPr><w:spacing w:line="480"/></w:pPr><w:r><w:t>seed</w:t></w:r></w:p>
                <w:tbl><w:tr><w:tc>
                    <w:p><w:pPr>{pagination}<w:widowControl w:val="off"/></w:pPr>
                        <w:r><w:t>one</w:t><w:br/><w:t>two</w:t><w:br/><w:t>three</w:t></w:r>
                    </w:p>
                </w:tc></w:tr></w:tbl>
                <w:p><w:pPr><w:widowControl w:val="off"/></w:pPr><w:r><w:t>after</w:t></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="2000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
            </w:body></w:document>"#
        );
        Document::open(&minimal_docx(&xml)).unwrap()
    };
    let splittable = make_document(r#"<w:keepLines w:val="off"/>"#);
    let kept = make_document("<w:keepLines/>");
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    let model_pages = layout_pages_with_fonts(&splittable.model(), &fonts)
        .unwrap()
        .pages;
    let splittable_pages = splittable.layout_pages_with_fonts(&fonts).unwrap().pages;
    let kept_pages = kept.layout_pages_with_fonts(&fonts).unwrap().pages;

    assert_eq!(
        (model_pages, splittable_pages, kept_pages),
        (3, 2, 3),
        "model-only and kept rows stay together; explicit keepLines off permits splitting"
    );
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_cell_spacing_moves_table_and_modeled_page_field_deterministically() {
    let make_document = |spacing: &str| {
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:r><w:t>seed one</w:t></w:r></w:p>
                <w:p><w:r><w:t>seed two</w:t></w:r></w:p>
                <w:tbl><w:tr><w:tc><w:p><w:pPr>{spacing}</w:pPr>
                    <w:r><w:t>cell</w:t></w:r>
                </w:p></w:tc></w:tr></w:tbl>
                <w:sectPr><w:pgSz w:w="4400" w:h="2200"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
            </w:body></w:document>"#
        );
        Document::open(&minimal_docx(&xml)).unwrap()
    };
    let compact = make_document("");
    let spaced = make_document(r#"<w:spacing w:before="220" w:after="140"/>"#);
    let Block::Table(spaced_table) = &spaced.model().blocks[2] else {
        panic!("third block must be the synthetic DOCX table");
    };
    let Block::Paragraph(spaced_cell_paragraph) = &spaced_table.rows[0].cells[0].blocks[0] else {
        panic!("synthetic DOCX cell must contain a paragraph");
    };
    assert_eq!(spaced_cell_paragraph.props.spacing.before_pt, Some(11.0));
    assert_eq!(spaced_cell_paragraph.props.spacing.after_pt, Some(7.0));

    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];
    let compact_layout = compact.layout_pages_with_fonts(&fonts).unwrap();
    let spaced_layout = spaced.layout_pages_with_fonts(&fonts).unwrap();
    assert_eq!(
        spaced_layout,
        spaced.layout_pages_with_fonts(&fonts).unwrap()
    );
    assert_eq!(compact_layout.block_pages[2], Some(1));
    assert_eq!(spaced_layout.block_pages[2], Some(2));

    let compact_pdf = compact
        .try_to_pdf_with_fonts_and_report(&fonts)
        .unwrap()
        .pdf;
    let spaced_pdf = spaced.try_to_pdf_with_fonts_and_report(&fonts).unwrap().pdf;
    assert_ne!(spaced_pdf, compact_pdf);
    assert_eq!(
        spaced_pdf,
        spaced.try_to_pdf_with_fonts_and_report(&fonts).unwrap().pdf
    );

    let mut compact_page_model = compact.model();
    let mut spaced_page_model = spaced.model();
    for model in [&mut compact_page_model, &mut spaced_page_model] {
        let Block::Table(table) = &mut model.blocks[2] else {
            panic!("third block must remain the synthetic DOCX table");
        };
        let Block::Paragraph(paragraph) = &mut table.rows[0].cells[0].blocks[0] else {
            panic!("synthetic DOCX cell must remain a paragraph");
        };
        paragraph.runs[0].field = FieldRole::Simple {
            instruction: "PAGE".to_string(),
        };
        paragraph.runs[0].text = "stale".to_string();
    }
    assert_eq!(
        layout_pages_with_fonts(&compact_page_model, &fonts)
            .unwrap()
            .page_fields,
        [Some(1)]
    );
    assert_eq!(
        layout_pages_with_fonts(&spaced_page_model, &fonts)
            .unwrap()
            .page_fields,
        [Some(2)]
    );
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_layout_uses_private_wrapped_table_cell_pagination_hints() {
    let make_document = |pagination: &str| {
        let xml = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
                <w:p><w:pPr><w:spacing w:line="480"/></w:pPr><w:r><w:t>seed</w:t></w:r></w:p>
                <w:tbl><w:tr><w:tc><w:sdt><w:sdtContent>
                    <w:p><w:pPr>{pagination}<w:widowControl w:val="off"/></w:pPr>
                        <w:r><w:t>one</w:t><w:br/><w:t>two</w:t><w:br/><w:t>three</w:t></w:r>
                    </w:p>
                </w:sdtContent></w:sdt></w:tc></w:tr></w:tbl>
                <w:p><w:pPr><w:widowControl w:val="off"/></w:pPr><w:r><w:t>after</w:t></w:r></w:p>
                <w:sectPr><w:pgSz w:w="4400" w:h="2000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
            </w:body></w:document>"#
        );
        Document::open(&minimal_docx(&xml)).unwrap()
    };
    let splittable = make_document(r#"<w:keepLines w:val="off"/>"#);
    let kept = make_document("<w:keepLines/>");
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    let splittable_pages = splittable.layout_pages_with_fonts(&fonts).unwrap().pages;
    let kept_pages = kept.layout_pages_with_fonts(&fonts).unwrap().pages;

    assert_eq!(
        (splittable_pages, kept_pages),
        (2, 3),
        "wrapped cell paragraphs must retain the same keepLines behavior as direct ones"
    );
}

#[cfg(all(feature = "docx", feature = "render"))]
#[test]
fn opened_docx_layout_applies_bounded_top_and_bottom_wrap() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><w:body>
            <w:p><w:r><w:t>anchor</w:t><w:drawing><wp:anchor simplePos="0" behindDoc="0" layoutInCell="1">
                <wp:positionH relativeFrom="page"><wp:posOffset>0</wp:posOffset></wp:positionH>
                <wp:positionV relativeFrom="page"><wp:posOffset>571500</wp:posOffset></wp:positionV>
                <wp:extent cx="254000" cy="317500"/><wp:wrapTopAndBottom/><wp:docPr id="1" name="Wrapped"/>
                <a:graphic><a:graphicData/></a:graphic>
            </wp:anchor></w:drawing></w:r></w:p>
            <w:p><w:r><w:t>following</w:t></w:r></w:p>
            <w:sectPr><w:pgSz w:w="4400" w:h="2000"/><w:pgMar w:top="400" w:right="400" w:bottom="400" w:left="400"/></w:sectPr>
        </w:body></w:document>"#,
    );
    let document = Document::open(&bytes).unwrap();
    let fonts = vec![rwml_fonts::noto_sans_kr_subset().to_vec()];

    assert_eq!(document.floating_shapes().len(), 1);
    assert_eq!(
        document.floating_shapes()[0]
            .wrapping
            .as_ref()
            .map(|wrapping| wrapping.kind.as_str()),
        Some("topAndBottom")
    );
    let raw_model_layout = layout_pages_with_fonts(&document.model(), &fonts).unwrap();
    let opened_document_layout = document.layout_pages_with_fonts(&fonts).unwrap();
    let rendered = document.try_to_pdf_with_fonts_and_report(&fonts).unwrap();

    assert_eq!(raw_model_layout.block_pages, vec![Some(1), Some(1)]);
    assert_eq!(opened_document_layout.block_pages, vec![Some(1), Some(2)]);
    assert_eq!(rendered.report.pages, opened_document_layout.pages);
    assert!(rendered.pdf.starts_with(b"%PDF-"));
}

#[cfg(feature = "docx")]
#[test]
fn edit_session_refresh_failure_restores_package_and_read_views() {
    let mut document = Document::try_new().unwrap();
    let before_parts = unzip_parts(&document.save().unwrap());
    let before_text = document.main_text().to_string();

    let edits = document.edit_session().unwrap();
    let Backend::Docx(state) = &mut edits.document.backend else {
        unreachable!("try_new creates a DOCX backend");
    };
    state.package.ensure_relationship(
        "",
        "https://example.invalid/relationships/missing",
        "missing-part.bin",
    );
    let error = edits.commit().unwrap_err();

    assert!(
        error.to_string().contains("targets missing part"),
        "{error}"
    );
    assert_eq!(unzip_parts(&document.save().unwrap()), before_parts);
    assert_eq!(document.main_text(), before_text);
    assert!(document.edited_parts().is_empty());
    document.refresh_read_view().unwrap();
}

#[cfg(feature = "docx")]
#[test]
fn explicit_refresh_failure_preserves_package_and_read_views() {
    let mut document = Document::try_new().unwrap();
    let before_text = document.main_text().to_string();
    let Backend::Docx(state) = &mut document.backend else {
        unreachable!("try_new creates a DOCX backend");
    };
    let missing_relationship_id = state.package.ensure_relationship(
        "",
        "https://example.invalid/relationships/missing",
        "missing-part.bin",
    );
    let touched = state.package.touched_parts();

    let error = document.refresh_read_view().unwrap_err();

    assert!(
        error.to_string().contains("targets missing part"),
        "{error}"
    );
    assert_eq!(document.main_text(), before_text);
    let Backend::Docx(state) = &document.backend else {
        unreachable!("try_new creates a DOCX backend");
    };
    assert_eq!(state.package.touched_parts(), touched);
    assert!(state
        .package
        .rels_for("")
        .iter()
        .any(|relationship| relationship.id == missing_relationship_id));
}

#[cfg(feature = "docx")]
#[test]
fn atomic_body_block_edits_preserve_package_and_reopen_in_order() {
    let bytes = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
            <w:p data-id="A"><w:r><w:t>A</w:t></w:r><w:unknown keep="1"/></w:p>
            <w:tbl data-id="B"><w:tr><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            <w:sdt data-id="C"><w:sdtPr/><w:sdtContent><w:p><w:r><w:t>C</w:t></w:r></w:p></w:sdtContent></w:sdt>
            <w:sectPr/>
        </w:body></w:document>"#,
    );
    let original_parts = unzip_parts(&bytes);
    let mut document = Document::open(&bytes).unwrap();

    assert_eq!(
        document.body_blocks().unwrap(),
        vec![
            BodyBlockInfo {
                index: 0,
                kind: BodyBlockKind::Paragraph,
            },
            BodyBlockInfo {
                index: 1,
                kind: BodyBlockKind::Table,
            },
            BodyBlockInfo {
                index: 2,
                kind: BodyBlockKind::ContentControl,
            },
        ]
    );

    document.move_body_block(0, 2).unwrap();
    assert_eq!(document.edited_parts(), vec!["word/document.xml"]);
    assert_eq!(document.main_text(), "A\nB\nC");
    assert_eq!(
        document
            .body_blocks()
            .unwrap()
            .into_iter()
            .map(|block| block.kind)
            .collect::<Vec<_>>(),
        vec![
            BodyBlockKind::Table,
            BodyBlockKind::ContentControl,
            BodyBlockKind::Paragraph,
        ]
    );
    let moved = document.save().unwrap();
    let moved_parts = unzip_parts(&moved);
    for (name, payload) in &original_parts {
        if name != "word/document.xml" {
            assert_eq!(moved_parts.get(name), Some(payload), "changed part {name}");
        }
    }
    let moved_xml = String::from_utf8(moved_parts["word/document.xml"].clone()).unwrap();
    let b = moved_xml.find("data-id=\"B\"").unwrap();
    let c = moved_xml.find("data-id=\"C\"").unwrap();
    let a = moved_xml.find("data-id=\"A\"").unwrap();
    assert!(b < c && c < a, "unexpected body order: {moved_xml}");
    assert!(moved_xml.contains("<w:unknown keep=\"1\"/>"));

    let mut reopened = Document::open(&moved).unwrap();
    assert_eq!(reopened.main_text(), "B\nC\nA");
    reopened.remove_body_block(1).unwrap();
    let removed = reopened.save().unwrap();
    let removed_xml =
        String::from_utf8(unzip_parts(&removed)["word/document.xml"].clone()).unwrap();
    assert!(!removed_xml.contains("data-id=\"C\""));
    assert_eq!(Document::open(&removed).unwrap().main_text(), "B\nA");
}

#[cfg(feature = "docx")]
#[test]
fn atomic_body_block_edits_are_transactional_and_noop_stays_raw() {
    let safe = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:t>B</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#,
    );
    let safe_xml = unzip_parts(&safe)["word/document.xml"].clone();
    let mut noop = Document::open(&safe).unwrap();
    noop.move_body_block(0, 0).unwrap();
    assert!(noop.edited_parts().is_empty());
    assert_eq!(
        unzip_parts(&noop.save().unwrap())["word/document.xml"],
        safe_xml
    );

    let hazardous = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:bookmarkStart w:id="7"/><w:r><w:t>A</w:t></w:r></w:p><w:p><w:r><w:t>B</w:t></w:r><w:bookmarkEnd w:id="7"/></w:p><w:sectPr/></w:body></w:document>"#,
    );
    let hazardous_xml = unzip_parts(&hazardous)["word/document.xml"].clone();
    let mut document = Document::open(&hazardous).unwrap();
    assert!(document.body_blocks().is_err());
    assert!(document.remove_body_block(0).is_err());
    assert!(document.move_body_block(0, 9).is_err());
    assert!(document.edited_parts().is_empty());
    assert_eq!(
        unzip_parts(&document.save().unwrap())["word/document.xml"],
        hazardous_xml
    );
}

#[cfg(feature = "docx")]
#[test]
fn body_paragraph_insertion_rolls_back_on_probe_node_budget_failure() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>A</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    let mut document = Document::open(&bytes).unwrap();
    let document_nodes = xmltree::XmlTree::parse(doc_xml.as_bytes())
        .unwrap()
        .node_count();
    xmltree::set_test_node_budget(document_nodes + 1);

    let result = document.insert_body_paragraph(1, "Too many nodes");

    xmltree::reset_test_node_budget();
    assert!(result.is_err());
    assert!(document.edited_parts().is_empty());
    assert_eq!(unzip_parts(&document.save().unwrap()), before);
}

#[cfg(feature = "docx")]
#[test]
fn body_paragraph_insertion_rolls_back_on_second_pass_graft_failure() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>A</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    let mut document = Document::open(&bytes).unwrap();
    xmltree::set_test_fail_commit_after(1);

    let result = document.insert_body_paragraph(1, "Clone must not commit");

    xmltree::reset_test_fail_commit();
    assert!(result.is_err());
    assert!(document.edited_parts().is_empty());
    assert_eq!(unzip_parts(&document.save().unwrap()), before);
}

#[cfg(feature = "docx")]
#[test]
fn body_paragraph_insertion_rolls_back_on_part_size_failure() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>A</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    let max_original_part = before.values().map(Vec::len).max().unwrap();
    let oversized_text = "x".repeat(max_original_part + 1);
    let mut document = Document::open(&bytes).unwrap();
    crate::opc::set_test_max_part(max_original_part as u64);

    let result = document.insert_body_paragraph(1, &oversized_text);

    crate::opc::reset_test_max_part();
    let error = result.unwrap_err();
    assert!(
        error
            .to_string()
            .contains("word/document.xml exceeds the per-part size budget"),
        "{error}"
    );
    assert!(document.edited_parts().is_empty());
    assert_eq!(unzip_parts(&document.save().unwrap()), before);
}

#[cfg(feature = "docx")]
#[test]
fn edit_reuses_case_variant_document_override() {
    use zip::write::SimpleFileOptions;

    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    let ct = format!(
        r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/Document.xml" ContentType="{CT_DOCUMENT_MAIN}"/></Types>"#
    );
    for (n, b) in [
        ("[Content_Types].xml", ct.as_str()),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document>"#,
        ),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(b.as_bytes()).unwrap();
    }
    let bytes = zw.finish().unwrap().into_inner();
    let mut doc = Document::open(&bytes).unwrap();

    assert_eq!(doc.replace_body_text("OLD", "NEW").unwrap(), 1);

    let saved = doc.save().unwrap();
    let parts = unzip_parts(&saved);
    let ct = String::from_utf8(parts["[Content_Types].xml"].clone()).unwrap();
    assert_eq!(
        ct.to_ascii_lowercase()
            .matches(r#"partname="/word/document.xml""#)
            .count(),
        1,
        "edit duplicated a case-variant document Override: {ct}"
    );
    assert!(Document::open(&saved).is_ok(), "saved output must reopen");
}

/// Body & `sectPr` anchoring is **namespace-aware**, so a
/// foreign `<x:body>` / `<x:sectPr>` cannot misdirect an image insert.
#[cfg(feature = "docx")]
#[test]
fn add_image_anchors_are_namespace_aware() {
    // (a) A document with only a FOREIGN <x:body> (no WML body) must be rejected,
    // not treated as a body.
    let foreign_body = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:x="urn:x"><x:body><x:p/></x:body></w:document>"#,
    );
    let mut d = Document::open(&foreign_body).unwrap();
    assert!(
        d.add_image_png(&tiny_png(), "image1.png").is_err(),
        "foreign <x:body> wrongly accepted as a body"
    );

    // (b) A WML body whose LAST child is a foreign <x:sectPr> after the real
    // <w:sectPr>: the image must land before the real w:sectPr, not the x:sectPr.
    let mixed = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:x="urn:x"><w:body><w:p><w:r><w:t>t</w:t></w:r></w:p><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr><x:sectPr/></w:body></w:document>"#,
    );
    let mut d2 = Document::open(&mixed).unwrap();
    d2.add_image_png(&tiny_png(), "image1.png").unwrap();
    let body =
        String::from_utf8(unzip_parts(&d2.save().unwrap())["word/document.xml"].clone()).unwrap();
    let draw = body.find("<w:drawing").expect("drawing inserted");
    let real_sect = body.find("<w:sectPr").expect("w:sectPr present");
    assert!(
        draw < real_sect,
        "image must precede the real w:sectPr (not the foreign x:sectPr):\n{body}"
    );

    // (c) A nested WML `<w:body>` (not a child of w:document) must NOT be mistaken
    // for the real body — the image goes into the document's direct-child body.
    let nested = minimal_docx(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:foo><w:body><w:p><w:r><w:t>FAKE</w:t></w:r></w:p></w:body></w:foo><w:body><w:p><w:r><w:t>REAL</w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#,
    );
    let mut d3 = Document::open(&nested).unwrap();
    d3.add_image_png(&tiny_png(), "image1.png").unwrap();
    let body3 =
        String::from_utf8(unzip_parts(&d3.save().unwrap())["word/document.xml"].clone()).unwrap();
    let real = body3.find("REAL").expect("real body present");
    let drew = body3.find("<w:drawing").expect("drawing inserted");
    assert!(
        drew > real,
        "image went into the nested fake body, not the document's real body:\n{body3}"
    );
    assert!(body3.contains("FAKE"), "nested body content lost");
}

/// `replace_body_text` is anchored to the document body — a
/// `w:t` that is a SIBLING of `w:body` (malformed/extension input) is not edited.
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_is_scoped_to_body() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:t>OUTSIDE</w:t><w:body><w:p><w:r><w:t>INSIDE</w:t></w:r></w:p></w:body></w:document>"#;
    let mut doc = Document::open(&minimal_docx(doc_xml)).unwrap();
    // The out-of-body run is not matched (count 0, no-op).
    assert_eq!(doc.replace_body_text("OUTSIDE", "X").unwrap(), 0);
    // The in-body run is.
    assert_eq!(doc.replace_body_text("INSIDE", "EDITED").unwrap(), 1);
    let body =
        String::from_utf8(unzip_parts(&doc.save().unwrap())["word/document.xml"].clone()).unwrap();
    assert!(
        body.contains("OUTSIDE") && body.contains("EDITED"),
        "out-of-body text must be untouched, in-body text edited: {body}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn replace_body_text_only_edits_selected_alternate_content_branch() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:compat="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><compat:AlternateContent><compat:Choice Requires="w14"><w:p><w:r><w:t>OLD</w:t></w:r></w:p></compat:Choice><compat:Fallback><w:p><w:r><w:t>OLD</w:t></w:r></w:p></compat:Fallback></compat:AlternateContent></w:body></w:document>"#;
    let mut doc = Document::open(&minimal_docx(doc_xml)).unwrap();

    assert_eq!(doc.replace_body_text("OLD", "NEW").unwrap(), 1);

    let body =
        String::from_utf8(unzip_parts(&doc.save().unwrap())["word/document.xml"].clone()).unwrap();
    assert_eq!(body.matches("<w:t>NEW</w:t>").count(), 1, "{body}");
    assert_eq!(body.matches("<w:t>OLD</w:t>").count(), 1, "{body}");
}

#[cfg(feature = "docx")]
#[test]
fn replace_body_text_skips_deleted_revision_text() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:del w:id="1"><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:del><w:moveFrom w:id="2"><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:moveFrom><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document>"#;
    let mut doc = Document::open(&minimal_docx(doc_xml)).unwrap();

    assert_eq!(doc.replace_body_text("OLD", "NEW").unwrap(), 1);

    let body =
        String::from_utf8(unzip_parts(&doc.save().unwrap())["word/document.xml"].clone()).unwrap();
    assert!(
        body.contains(r#"<w:del w:id="1"><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:del>"#),
        "deleted text changed: {body}"
    );
    assert!(
        body.contains(r#"<w:moveFrom w:id="2"><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:moveFrom>"#),
        "moved-from text changed: {body}"
    );
    assert!(
        body.contains("<w:p><w:r><w:t>NEW</w:t></w:r></w:p>"),
        "current text not changed: {body}"
    );
}

/// A misplaced XML declaration makes `document.xml` malformed for editing, even if the
/// lenient read view can extract the body text. The element-tree editor must keep it
/// passthrough-only rather than serializing a still-invalid edited part.
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_rejects_late_xml_declaration() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document><?xml version="1.0"?>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    let mut doc = Document::open(&bytes).unwrap();

    assert!(
        doc.replace_body_text("OLD", "NEW").is_err(),
        "malformed document.xml must be read-only for element-tree edits"
    );

    let after = unzip_parts(&doc.save().unwrap());
    assert_eq!(
        after["word/document.xml"], before["word/document.xml"],
        "failed edit must leave malformed document.xml byte-identical"
    );
}

/// `replace_body_text` matches `w:t` text held as CDATA.
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_matches_cdata() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t><![CDATA[OLD]]></w:t></w:r></w:p></w:body></w:document>"#;
    let mut doc = Document::open(&minimal_docx(doc_xml)).unwrap();
    let n = doc.replace_body_text("OLD", "NEW").unwrap();
    assert_eq!(n, 1, "CDATA w:t text not matched");
    let body =
        String::from_utf8(unzip_parts(&doc.save().unwrap())["word/document.xml"].clone()).unwrap();
    assert!(
        body.contains("NEW") && !body.contains("OLD"),
        "CDATA text not replaced: {body}"
    );
}

/// Edited text must serialize as XML-valid character data even when caller input
/// contains Rust-valid but XML-forbidden scalar values.
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_drops_xml_forbidden_scalars() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document>"#;
    let mut doc = Document::open(&minimal_docx(doc_xml)).unwrap();
    let n = doc.replace_body_text("OLD", "A\u{FFFF}B\u{FFFE}C").unwrap();
    assert_eq!(n, 1);
    let saved = doc.save().unwrap();
    let body = String::from_utf8(unzip_parts(&saved)["word/document.xml"].clone()).unwrap();
    assert!(
        body.contains("<w:t>ABC</w:t>"),
        "forbidden XML scalar leaked into document.xml: {body:?}"
    );
    assert_eq!(Document::open(&saved).unwrap().text(), "ABC");
}

/// See [`replace_body_text_is_scoped_to_body`]; `add_image_png` is
/// transactional even when the body insertion
/// would fail. With the node budget lowered so the drawing fragment can't fit, the
/// call errors and leaves the package untouched — no media part, content-type, or
/// relationship is added.
#[cfg(feature = "docx")]
#[test]
fn add_image_png_rolls_back_on_budget_failure() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>x</w:t></w:r></w:p></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    // Budget just above the body's node count: parsing document.xml still succeeds,
    // but grafting the (multi-node) drawing fragment would exceed it.
    let doc_nodes = xmltree::XmlTree::parse(doc_xml.as_bytes())
        .unwrap()
        .node_count();
    xmltree::set_test_node_budget(doc_nodes + 1);
    let mut doc = Document::open(&bytes).unwrap();
    let r = doc.add_image_png(&tiny_png(), "image1.png");
    xmltree::reset_test_node_budget(); // back to production MAX_NODES before asserting
    assert!(r.is_err(), "over-budget image insert should error");
    let after = unzip_parts(&doc.save().unwrap());
    assert!(
        !after.contains_key("word/media/image1.png"),
        "media part leaked after a failed insert"
    );
    let rels = String::from_utf8_lossy(
        after
            .get("word/_rels/document.xml.rels")
            .map(|v| v.as_slice())
            .unwrap_or(b""),
    );
    assert!(!rels.contains("image1.png"), "image rel leaked: {rels}");
    // document.xml is unchanged (no orphaned drawing).
    assert_eq!(
        before.get("word/document.xml"),
        after.get("word/document.xml"),
        "document.xml changed despite a failed insert"
    );
}

/// `add_image_png` stays transactional even after a prior
/// `replace_body_text` left detached arena nodes — the budget is preflighted against
/// the LIVE tree, so an over-budget insert errors BEFORE the media part/rel are added
/// (no orphaned package change).
#[cfg(feature = "docx")]
#[test]
fn add_image_png_transactional_after_prior_edit() {
    // The `OLD` run has an extra element child; replacing its text detaches that
    // child (it stays in the arena, uncounted by a fresh re-parse).
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD<w:noBreakHyphen/></w:t></w:r></w:p><w:sectPr/></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let mut doc = Document::open(&bytes).unwrap();
    assert_eq!(doc.replace_body_text("OLD", "NEW").unwrap(), 1);
    // Budget = live arena count + 1: promotion is fine, but the multi-node drawing
    // fragment can't fit, so the insert must be rejected before any package mutation.
    let live = doc.docx_node_count();
    xmltree::set_test_node_budget(live + 1);
    let r = doc.add_image_png(&tiny_png(), "image1.png");
    xmltree::reset_test_node_budget();
    assert!(r.is_err(), "over-budget insert after an edit should error");
    let after = unzip_parts(&doc.save().unwrap());
    assert!(
        !after.contains_key("word/media/image1.png"),
        "media part leaked after a failed insert"
    );
    let rels = String::from_utf8_lossy(
        after
            .get("word/_rels/document.xml.rels")
            .map(|v| v.as_slice())
            .unwrap_or(b""),
    );
    assert!(!rels.contains("image1.png"), "image rel leaked: {rels}");
    let body = String::from_utf8_lossy(&after["word/document.xml"]);
    assert!(body.contains("NEW"), "prior edit lost");
    assert!(!body.contains("<w:drawing"), "drawing leaked: {body}");
}

/// An edit can't produce a part/package over the size budget that
/// the crate would later refuse to open. Staged edits validate the resulting package
/// before commit and leave the original package untouched on failure.
#[cfg(feature = "docx")]
#[test]
fn edits_respect_part_size_budget() {
    // add_image_png: oversize image rejected before mutation (budget lowered AFTER
    // open, so opening the doc itself is unaffected).
    let mut doc = Document::open(&docx_rich_body()).unwrap();
    crate::opc::set_test_max_part(8); // tiny_png is 68 bytes > 8
    let r = doc.add_image_png(&tiny_png(), "image1.png");
    crate::opc::reset_test_max_part();
    assert!(r.is_err(), "oversize image should be rejected");
    let parts = unzip_parts(&doc.save().unwrap());
    assert!(
        !parts.contains_key("word/media/image1.png"),
        "rejected image leaked"
    );

    // replace_body_text: an over-budget staged document.xml is rejected before commit.
    let original = docx_rich_body();
    let before = unzip_parts(&original);
    let mut doc2 = Document::open(&original).unwrap();
    crate::opc::set_test_max_part(8); // document.xml is far larger than 8 bytes
    let edit = doc2.replace_body_text("OLD", "NEW");
    crate::opc::reset_test_max_part();
    assert!(edit.is_err(), "over-budget edit should fail before commit");
    assert!(doc2.edited_parts().is_empty());
    let after = unzip_parts(&doc2.save().unwrap());
    assert_eq!(after, before, "failed edit changed package payloads");
}

/// add_image_png rejects a part name longer than the OPC limit,
/// so an edit can't produce a package `Document::open` would reject.
#[cfg(feature = "docx")]
#[test]
fn add_image_png_rejects_overlong_name() {
    let long = format!("{}.png", "a".repeat(5000)); // valid charset, far over MAX_NAME_LEN
    let mut doc = Document::open(&docx_rich_body()).unwrap();
    assert!(doc.add_image_png(&tiny_png(), &long).is_err());
    // A normal name still works (sanity).
    let mut ok = Document::open(&docx_rich_body()).unwrap();
    assert!(ok.add_image_png(&tiny_png(), "image1.png").is_ok());
}

/// An edit REPAIRS a mistyped `word/document.xml` content type
/// (a generic `application/xml` override) to the WML main+xml type, so the saved file
/// stays Word-openable — the documented intentional `[Content_Types].xml` rewrite.
#[cfg(feature = "docx")]
#[test]
fn edit_repairs_mistyped_document_content_type() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    for (n, b) in [
        // document.xml is mistyped as the generic application/xml (resolves, but wrong).
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document>"#,
        ),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(b.as_bytes()).unwrap();
    }
    let bytes = zw.finish().unwrap().into_inner();
    let mut doc = Document::open(&bytes).unwrap();
    assert_eq!(doc.replace_body_text("OLD", "NEW").unwrap(), 1);
    let after = unzip_parts(&doc.save().unwrap());
    let ct = String::from_utf8_lossy(&after["[Content_Types].xml"]);
    assert!(
        ct.contains("wordprocessingml.document.main+xml"),
        "document.xml content type not repaired: {ct}"
    );
}

/// A package with NO [Content_Types].xml opens read-only — the
/// body reads, but edits are refused (regenerating content types from nothing would
/// leave referenced parts untyped, producing a file Word rejects).
#[cfg(feature = "docx")]
#[test]
fn missing_content_types_is_read_only() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    // No [Content_Types].xml. document.xml references styles.xml via rels.
    for (n, b) in [
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
        ),
        (
            "word/styles.xml",
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"/>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document>"#,
        ),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(b.as_bytes()).unwrap();
    }
    let bytes = zw.finish().unwrap().into_inner();
    let mut doc = Document::open(&bytes).unwrap(); // opens for read
    assert!(doc.text().contains("OLD"));
    assert!(
        doc.add_image_png(&tiny_png(), "i.png").is_err(),
        "editing a CT-less package must be refused"
    );
    assert!(doc.replace_body_text("OLD", "NEW").is_err());
}

/// A malformed UNRELATED `.rels` doesn't block the read path —
/// `Document::open` succeeds, the body reads, a no-op save preserves the raw malformed
/// part; only EDITS (which would regenerate metadata lossily) are refused.
#[cfg(feature = "docx")]
#[test]
fn malformed_unrelated_rels_opens_read_only() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let bad_rels =
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#; // unclosed root
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    for (n, b) in [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document>"#,
        ),
        ("word/_rels/header1.xml.rels", bad_rels),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(b.as_bytes()).unwrap();
    }
    let bytes = zw.finish().unwrap().into_inner();
    let mut doc = Document::open(&bytes).unwrap(); // opens despite the malformed .rels
    assert!(doc.text().contains("OLD"), "body should still read");
    assert!(
        doc.replace_body_text("OLD", "NEW").is_err(),
        "edit must refuse"
    );
    assert!(
        doc.add_image_png(&tiny_png(), "i.png").is_err(),
        "edit must refuse"
    );
    let after = unzip_parts(&doc.save().unwrap()); // no-op save still works
    assert_eq!(
        after
            .get("word/_rels/header1.xml.rels")
            .map(|v| v.as_slice()),
        Some(bad_rels.as_bytes()),
        "malformed unrelated .rels not preserved verbatim"
    );
}

/// A same-value `replace_body_text("X","X")` is a no-op — it
/// returns 0 and leaves `document.xml` byte-identical (no canonicalizing promotion).
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_same_value_is_noop() {
    let orig = docx_rich_body();
    let before = unzip_parts(&orig);
    let mut doc = Document::open(&orig).unwrap();
    assert_eq!(doc.replace_body_text("OLD", "OLD").unwrap(), 0);
    let after = unzip_parts(&doc.save().unwrap());
    assert_eq!(
        before.get("word/document.xml"),
        after.get("word/document.xml"),
        "same-value replace canonicalized document.xml"
    );
}

/// A failed `add_image_png` preflight does NOT promote/
/// canonicalize `document.xml` — non-canonical input (single-quoted attrs) is left
/// byte-identical (the preflight reads without dirtying a still-`Raw` part).
#[cfg(feature = "docx")]
#[test]
fn failed_add_image_leaves_noncanonical_xml_byte_identical() {
    // Single-quoted xmlns + no w:body ⇒ add_image_png fails the body check.
    let doc_xml = "<w:document xmlns:w='http://schemas.openxmlformats.org/wordprocessingml/2006/main'></w:document>";
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    let mut doc = Document::open(&bytes).unwrap();
    assert!(doc.add_image_png(&tiny_png(), "i.png").is_err());
    let after = unzip_parts(&doc.save().unwrap());
    assert_eq!(
        before.get("word/document.xml"),
        after.get("word/document.xml"),
        "failed insert canonicalized document.xml"
    );
    assert!(
        String::from_utf8_lossy(&after["word/document.xml"]).contains("xmlns:w='"),
        "single-quoted attrs were rewritten despite the insert failing"
    );
}

#[cfg(feature = "docx")]
#[test]
fn fill_content_control_markers_respect_exact_node_budget_atomically() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:sdt><w:sdtPr><w:tag w:val="client-name"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Old</w:t></w:r></w:p></w:sdtContent></w:sdt></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    let doc_nodes = xmltree::XmlTree::parse(doc_xml.as_bytes())
        .unwrap()
        .node_count();
    let fragment_nodes = xmltree::wml_anchored_text_run_content_node_count("A\tB\nC").unwrap();

    xmltree::set_test_node_budget(doc_nodes + fragment_nodes - 1);
    let mut rejected = Document::open(&bytes).unwrap();
    let over = rejected.fill_content_control_by_tag("client-name", "A\tB\nC");
    xmltree::reset_test_node_budget();
    assert!(over.is_err(), "over-budget marker fill should error");
    assert_eq!(
        unzip_parts(&rejected.save().unwrap()),
        before,
        "failed marker preflight changed the package"
    );

    xmltree::set_test_node_budget(doc_nodes + fragment_nodes);
    let mut accepted = Document::open(&bytes).unwrap();
    let exact = accepted.fill_content_control_by_tag("client-name", "A\tB\nC");
    xmltree::reset_test_node_budget();
    assert_eq!(exact.unwrap(), 1, "exact node-budget boundary rejected");
    let body =
        String::from_utf8(unzip_parts(&accepted.save().unwrap())["word/document.xml"].clone())
            .unwrap();
    assert!(
        body.contains("<w:t>A</w:t><w:tab/><w:t>B</w:t><w:br/><w:t>C</w:t>"),
        "exact-boundary marker fill missing: {body}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn fill_template_fields_respects_cumulative_body_marker_budget() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:sdt><w:sdtPr><w:tag w:val="client-name"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Old client</w:t></w:r></w:p></w:sdtContent></w:sdt><w:p><w:fldSimple w:instr=" MERGEFIELD project-name "><w:r><w:t>Old project</w:t></w:r></w:fldSimple></w:p></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    let doc_nodes = xmltree::XmlTree::parse(doc_xml.as_bytes())
        .unwrap()
        .node_count();
    let values = [
        ("client-name", "Client\tValue"),
        ("project-name", "Project\nValue"),
    ];
    let fragment_nodes = values
        .iter()
        .map(|(_, value)| xmltree::wml_anchored_text_run_content_node_count(value).unwrap())
        .sum::<usize>();

    xmltree::set_test_node_budget(doc_nodes + fragment_nodes - 1);
    let mut rejected = Document::open(&bytes).unwrap();
    let over = rejected.fill_template_fields(values);
    xmltree::reset_test_node_budget();
    assert!(
        over.is_err(),
        "cumulative body marker overflow should error"
    );
    assert_eq!(
        unzip_parts(&rejected.save().unwrap()),
        before,
        "failed cumulative body preflight changed the package"
    );

    xmltree::set_test_node_budget(doc_nodes + fragment_nodes);
    let mut accepted = Document::open(&bytes).unwrap();
    let exact = accepted.fill_template_fields(values);
    xmltree::reset_test_node_budget();
    assert_eq!(exact.unwrap(), 2, "exact cumulative body budget rejected");
    let body =
        String::from_utf8(unzip_parts(&accepted.save().unwrap())["word/document.xml"].clone())
            .unwrap();
    assert!(
        body.contains("<w:tab/>") && body.contains("<w:br/>"),
        "{body}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn fill_template_fields_respects_story_marker_budget_and_attribute_cap() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let document_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><w:body><w:sectPr><w:headerReference w:type="default" r:id="rIdHeader"/></w:sectPr></w:body></w:document>"#;
    let header_xml = r#"<w:hdr xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:sdt><w:sdtPr><w:tag w:val="client-name"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t w:id="1" w:rsid="2">Old client</w:t></w:r></w:p></w:sdtContent></w:sdt><w:p><w:fldSimple w:instr=" MERGEFIELD project-name "><w:r><w:t w:id="3" w:rsid="4">Old project</w:t></w:r></w:fldSimple></w:p></w:hdr>"#;
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default();
    for (name, body) in [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/><Override PartName="/word/header1.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdHeader" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/></Relationships>"#,
        ),
        ("word/document.xml", document_xml),
        ("word/header1.xml", header_xml),
    ] {
        zip.start_file(name, options).unwrap();
        zip.write_all(body.as_bytes()).unwrap();
    }
    let bytes = zip.finish().unwrap().into_inner();
    let before = unzip_parts(&bytes);
    let document_nodes = xmltree::XmlTree::parse(document_xml.as_bytes())
        .unwrap()
        .node_count();
    let header_nodes = xmltree::XmlTree::parse(header_xml.as_bytes())
        .unwrap()
        .node_count();
    let values = [
        ("client-name", " Client\tValue "),
        ("project-name", " Project\nValue "),
    ];
    let fragment_nodes = values
        .iter()
        .map(|(_, value)| xmltree::wml_anchored_text_run_content_node_count(value).unwrap())
        .sum::<usize>();
    let rejected_budget = header_nodes + fragment_nodes - 1;
    assert!(rejected_budget >= document_nodes);

    xmltree::set_test_max_attrs(2);
    xmltree::set_test_node_budget(rejected_budget);
    let mut rejected = Document::open(&bytes).unwrap();
    let over = rejected.fill_template_fields(values);
    xmltree::reset_test_node_budget();
    xmltree::set_test_max_attrs(65_536);
    assert!(over.is_err(), "story marker overflow should error");
    assert_eq!(
        unzip_parts(&rejected.save().unwrap()),
        before,
        "failed story preflight changed the package"
    );

    xmltree::set_test_max_attrs(2);
    xmltree::set_test_node_budget(header_nodes + fragment_nodes);
    let mut accepted = Document::open(&bytes).unwrap();
    let exact = accepted.fill_template_fields(values);
    xmltree::reset_test_node_budget();
    xmltree::set_test_max_attrs(65_536);
    assert_eq!(
        exact.unwrap(),
        2,
        "exact story budget or marker attribute path rejected"
    );
    assert_eq!(accepted.edited_parts(), ["word/header1.xml"]);
    let parts = unzip_parts(&accepted.save().unwrap());
    assert_eq!(parts["word/document.xml"], before["word/document.xml"]);
    let header = String::from_utf8(parts["word/header1.xml"].clone()).unwrap();
    assert!(
        header.contains("<w:tab/>") && header.contains("<w:br/>"),
        "{header}"
    );
}

#[cfg(feature = "docx")]
#[test]
fn fill_content_control_markers_bypass_original_text_attribute_cap() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:sdt><w:sdtPr><w:tag w:val="client-name"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t w:id="1" w:rsid="2">Old</w:t></w:r></w:p></w:sdtContent></w:sdt></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);

    xmltree::set_test_max_attrs(2);
    let mut marked = Document::open(&bytes).unwrap();
    let marker_result = marked.fill_content_control_by_tag("client-name", " Leading\tTrailing ");
    xmltree::set_test_max_attrs(65_536);
    assert_eq!(
        marker_result.unwrap(),
        1,
        "marker fragments should not add xml:space to the original w:t"
    );
    let body = String::from_utf8(unzip_parts(&marked.save().unwrap())["word/document.xml"].clone())
        .unwrap();
    assert!(
        body.contains(
            r#"<w:t xml:space="preserve"> Leading</w:t><w:tab/><w:t xml:space="preserve">Trailing </w:t>"#
        ),
        "marker edge whitespace was not preserved: {body}"
    );

    let before = unzip_parts(&bytes);
    xmltree::set_test_max_attrs(2);
    let mut plain = Document::open(&bytes).unwrap();
    let plain_result = plain.fill_content_control_by_tag("client-name", " Plain ");
    xmltree::set_test_max_attrs(65_536);
    assert!(
        plain_result.is_err(),
        "plain edge whitespace should still require original xml:space capacity"
    );
    assert_eq!(
        unzip_parts(&plain.save().unwrap()),
        before,
        "failed attribute preflight changed the package"
    );
}

#[cfg(feature = "docx")]
#[test]
fn fill_content_control_rolls_back_after_marker_cleanup_failure() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:sdt><w:sdtPr><w:tag w:val="client-name"/></w:sdtPr><w:sdtContent><w:p><w:r><w:t>Old</w:t><w:tab/></w:r></w:p></w:sdtContent></w:sdt></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    let mut doc = Document::open(&bytes).unwrap();

    xmltree::set_test_fail_commit_after(1);
    let result = doc.fill_content_control_by_tag("client-name", "New\tValue");
    xmltree::reset_test_fail_commit();

    assert!(
        result.is_err(),
        "fragment insertion failure should surface after marker cleanup"
    );
    assert_eq!(
        unzip_parts(&doc.save().unwrap()),
        before,
        "failed marker replacement leaked a partial cleanup"
    );
}

/// `replace_body_text` preflights the node budget for matches
/// that lack a reusable text carrier (empty `<w:t/>`), so it can't grow the arena
/// past the budget — it errors cleanly and leaves the document untouched.
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_respects_node_budget() {
    // Two empty w:t runs: replacing "" with text would allocate a node for each.
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t/></w:r><w:r><w:t/></w:r></w:p></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    let doc_nodes = xmltree::XmlTree::parse(doc_xml.as_bytes())
        .unwrap()
        .node_count();
    // Budget allows parsing but not the 2 new text nodes the replacement needs.
    xmltree::set_test_node_budget(doc_nodes + 1);
    let mut doc = Document::open(&bytes).unwrap();
    let r = doc.replace_body_text("", "X");
    xmltree::reset_test_node_budget();
    assert!(r.is_err(), "over-budget text replace should error");
    // Untouched: a no-op save preserves document.xml verbatim.
    let after = unzip_parts(&doc.save().unwrap());
    assert_eq!(
        before.get("word/document.xml"),
        after.get("word/document.xml"),
        "document.xml changed despite a failed (over-budget) replace"
    );
}

/// `replace_body_text` preflights the *attribute* budget the
/// same way it preflights the node budget. A `w:t` already at the attribute cap whose
/// replacement needs `xml:space="preserve"` (edge whitespace) would otherwise grow to
/// cap+1 attributes — an element `XmlTree::parse` would reject. It errors cleanly up
/// front and leaves the document untouched (transactional, parse/edit symmetry).
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_respects_attribute_budget() {
    // A `w:t` with two attributes; with the cap lowered to 2 it parses but has no room
    // for a new `xml:space`. (w:document carries one xmlns attr; everything else ≤ 2.)
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t w:id="1" w:rsid="2">OLD</w:t></w:r></w:p></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    xmltree::set_test_max_attrs(2);
    let mut doc = Document::open(&bytes).unwrap();
    // Replacement WITH edge whitespace needs `xml:space` → over the attribute cap.
    let over = doc.replace_body_text("OLD", " NEW ");
    // A no-op-whitespace replacement needs no new attribute and still succeeds; it
    // finds "OLD" only because the failed attempt above left no partial edit behind.
    let within = doc.replace_body_text("OLD", "NEW");
    xmltree::set_test_max_attrs(65_536);
    assert!(over.is_err(), "over-attribute-budget replace should error");
    assert_eq!(
        within.unwrap(),
        1,
        "non-whitespace replace within budget should apply (and prove no partial edit)"
    );
}

/// The clone-and-swap path makes `add_image_png` all-or-nothing
/// even when a commit-time tree edit fails (the now-fallible `try_reserve` path). Using
/// the commit-fail seam, the fragment insert fails AFTER `add_related_part` has committed
/// the media part + relationship on the clone — and the document must be byte-identical
/// (no orphaned media part). This test FAILS if the edit mutates the package in place.
#[cfg(feature = "docx")]
#[test]
fn add_image_png_rolls_back_on_commit_failure() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p/></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    // Fail the first commit-time edit (the fragment insert) — it runs only AFTER
    // add_related_part has committed the media part + rel on the clone.
    xmltree::set_test_fail_commit_after(0);
    let mut doc = Document::open(&bytes).unwrap();
    let r = doc.add_image_png(&tiny_png(), "image1.png");
    xmltree::reset_test_fail_commit();
    assert!(r.is_err(), "a commit-time failure must surface as Err");
    let after = unzip_parts(&doc.save().unwrap());
    assert!(
        !after.contains_key("word/media/image1.png"),
        "rollback failed: media part orphaned after a failed image insert"
    );
    assert_eq!(
        before, after,
        "a failed add_image_png must leave the package byte-identical"
    );
}

/// the clone-and-swap also makes `replace_body_text` all-or-nothing.
/// With two matching runs and the second run's commit edit forced to fail, NEITHER run
/// may be rewritten — a partial "NEW" would mean the in-place mutation leaked. FAILS if
/// the loop edits the live package directly.
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_rolls_back_on_commit_failure() {
    let doc_xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document>"#;
    let bytes = minimal_docx(doc_xml);
    let before = unzip_parts(&bytes);
    // First run's edit succeeds, second fails — a mid-loop commit failure.
    xmltree::set_test_fail_commit_after(1);
    let mut doc = Document::open(&bytes).unwrap();
    let r = doc.replace_body_text("OLD", "NEW");
    xmltree::reset_test_fail_commit();
    assert!(r.is_err(), "a mid-loop commit failure must surface as Err");
    let after = unzip_parts(&doc.save().unwrap());
    let doc_after = String::from_utf8_lossy(after.get("word/document.xml").unwrap());
    assert!(
        !doc_after.contains("NEW"),
        "rollback failed: a partial edit ('NEW') leaked from a failed replace"
    );
    assert_eq!(
        before.get("word/document.xml"),
        after.get("word/document.xml"),
        "document.xml changed despite a failed replace"
    );
}

/// A malformed (truncated) `document.xml` makes element-tree
/// edits fail cleanly, and a no-op save still preserves the raw part byte-for-byte
/// (the editor never invents close tags to "repair" damaged input).
#[cfg(feature = "docx")]
#[test]
fn malformed_document_xml_edit_errs_but_passthrough_preserves() {
    // Unclosed <w:t>/<w:r>/<w:p>/<w:body>/<w:document>.
    let truncated = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD"#;
    let bytes = minimal_docx(truncated);
    let before = unzip_parts(&bytes);

    let mut doc = Document::open(&bytes).unwrap();
    assert!(
        doc.replace_body_text("OLD", "NEW").is_err(),
        "edit on malformed XML must error"
    );
    assert!(
        doc.add_image_png(&tiny_png(), "image1.png").is_err(),
        "image insert on malformed XML must error"
    );
    // No edit took hold ⇒ save is a passthrough that preserves the raw part.
    let after = unzip_parts(&doc.save().unwrap());
    assert_eq!(
        before.get("word/document.xml"),
        after.get("word/document.xml"),
        "no-op save must preserve the malformed part verbatim"
    );
}

/// A `document.xml` that is tokenizable but not a single well-formed
/// document — multiple top-level elements, or non-whitespace text outside the root — is
/// passthrough-only. Edits must NOT promote-and-rewrite it (which would leave malformed
/// multi-root XML); they error and the raw part is preserved byte-for-byte. This FAILS
/// with a fragment-tolerant body lookup (which would edit the first `w:document`).
#[cfg(feature = "docx")]
#[test]
fn multi_root_or_junk_document_xml_is_passthrough_only() {
    const NS: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let cases = [
        // Two top-level <w:document> elements.
        format!(
            r#"<w:document xmlns:w="{NS}"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document><w:document xmlns:w="{NS}"/>"#
        ),
        // Non-whitespace character data after the root element.
        format!(
            r#"<w:document xmlns:w="{NS}"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document>junk"#
        ),
    ];
    for body in cases {
        let bytes = minimal_docx(&body);
        let before = unzip_parts(&bytes);
        let mut doc = Document::open(&bytes).unwrap();
        assert!(
            doc.replace_body_text("OLD", "NEW").is_err(),
            "a non-single-document document.xml must not be editable"
        );
        assert!(
            doc.add_image_png(&tiny_png(), "image1.png").is_err(),
            "a non-single-document document.xml must not accept an image"
        );
        let after = unzip_parts(&doc.save().unwrap());
        assert_eq!(
            before.get("word/document.xml"),
            after.get("word/document.xml"),
            "passthrough must preserve the raw (malformed) document.xml"
        );
    }
}

/// PR5: element-tree edit (B) preserves unmodeled body content. Replacing a run
/// keeps the content control, field, mc:AlternateContent shape, comment
/// reference, AND the comments.xml satellite.
#[cfg(feature = "docx")]
#[test]
fn edit_preserves_unmodeled_body() {
    let orig = docx_rich_body();
    let before = unzip_parts(&orig);
    let mut doc = Document::open(&orig).unwrap();

    let changed = doc.replace_body_text("OLD", "NEW").unwrap();
    assert_eq!(changed, 1, "expected exactly one run replaced");
    let saved = doc.save().unwrap();
    let after = unzip_parts(&saved);
    let body = String::from_utf8_lossy(&after["word/document.xml"]);

    assert!(
        body.contains("NEW") && !body.contains("OLD"),
        "edit not applied: {body}"
    );
    for needle in [
        "w:sdt",
        "SDT-CONTENT",
        "w:fldSimple",
        "w:instr=\" PAGE \"",
        "mc:AlternateContent",
        "mc:Choice",
        "w:commentReference",
    ] {
        assert!(body.contains(needle), "B edit dropped {needle}: {body}");
    }
    // The comments.xml satellite is untouched, byte-for-byte.
    assert_eq!(
        after.get("word/comments.xml"),
        before.get("word/comments.xml"),
        "comments.xml not preserved"
    );
    // Re-opens cleanly.
    assert!(Document::open(&saved).is_ok());
}

/// PR5: lazy promotion — a body edit re-serializes ONLY document.xml; every
/// other part stays byte-identical.
#[cfg(feature = "docx")]
#[test]
fn lazy_parse_byte_stable() {
    let orig = docx_rich_body();
    let before = unzip_parts(&orig);
    let mut doc = Document::open(&orig).unwrap();
    doc.replace_body_text("OLD", "NEW").unwrap();
    let after = unzip_parts(&doc.save().unwrap());

    for (name, bytes) in &before {
        if name == "word/document.xml" {
            assert_ne!(bytes, &after[name], "document.xml should have changed");
        } else {
            assert_eq!(Some(bytes), after.get(name), "{name} should be byte-stable");
        }
    }
}

/// PR5: inserting an image reconciles relationships transactionally — new media
/// part + content-type + a non-colliding rId the body's blip references.
#[cfg(feature = "docx")]
#[test]
fn insert_image_reconciles_rels() {
    let png = tiny_png();
    let mut doc = Document::open(&docx_rich_body()).unwrap();
    doc.add_image_png(&png, "image1.png").unwrap();
    let saved = doc.save().unwrap();
    let parts = unzip_parts(&saved);

    assert_eq!(
        parts.get("word/media/image1.png"),
        Some(&png),
        "media not added"
    );
    let ct = String::from_utf8_lossy(&parts["[Content_Types].xml"]);
    assert!(ct.contains("image/png"), "png content-type missing: {ct}");
    let rels = String::from_utf8_lossy(&parts["word/_rels/document.xml.rels"]);
    assert!(
        rels.contains("media/image1.png"),
        "image rel missing: {rels}"
    );
    let body = String::from_utf8_lossy(&parts["word/document.xml"]);
    assert!(
        body.contains("a:blip") && body.contains("r:embed"),
        "drawing missing: {body}"
    );
    let rid = {
        let i = body.find("r:embed=\"").unwrap() + 9;
        let s = &body[i..];
        s[..s.find('"').unwrap()].to_string()
    };

    // Structural assertions via the crate's own OPC parser (not substring checks):
    let pkg = crate::opc::Package::from_zip(&saved).unwrap();
    // The media part resolves to a content type (Override or png Default).
    assert!(
        pkg.part_has_content_type("word/media/image1.png"),
        "media part has no resolvable content type"
    );
    // Exactly one image relationship, its Id is the blip's rId, and every rId on
    // document.xml is unique (no dangling/colliding reference).
    let doc_rels = pkg.rels_for("word/document.xml");
    let imgs: Vec<_> = doc_rels
        .iter()
        .filter(|r| r.rel_type.ends_with("/image") && !r.external)
        .collect();
    assert_eq!(imgs.len(), 1, "expected exactly one image rel");
    assert_eq!(imgs[0].id, rid, "blip rId does not match the image rel Id");
    assert!(
        imgs[0].target.ends_with("media/image1.png"),
        "image rel target wrong"
    );
    let mut ids: Vec<&String> = doc_rels.iter().map(|r| &r.id).collect();
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), n, "duplicate rIds on document.xml");

    // Re-opens and the image is extractable through the reader.
    let re = Document::open(&saved).unwrap();
    assert!(
        !re.images().is_empty(),
        "inserted image not extractable on reopen"
    );
}

/// An inserted image goes BEFORE the body's final `w:sectPr`,
/// which OOXML requires to stay last.
#[cfg(feature = "docx")]
#[test]
fn add_image_inserts_before_sectpr() {
    let mut doc = Document::new(); // blank template ends its body with sectPr
    doc.add_image_png(&tiny_png(), "image1.png").unwrap();
    let saved = doc.save().unwrap();
    let body = String::from_utf8(unzip_parts(&saved)["word/document.xml"].clone()).unwrap();
    let sect = body.rfind("<w:sectPr").expect("sectPr present");
    let draw = body.find("<w:drawing").expect("drawing inserted");
    assert!(draw < sect, "image must precede the final sectPr:\n{body}");
    // sectPr is still the last body-level element (nothing after its close).
    let tail = &body[body.rfind("</w:sectPr>").unwrap()..];
    assert!(
        !tail.contains("<w:p"),
        "a paragraph follows sectPr (invalid order): {tail}"
    );
    assert_eq!(Document::open(&saved).unwrap().images().len(), 1);
}

/// `replace_body_text` edits WordprocessingML `w:t` only, not
/// DrawingML `a:t` inside shapes/charts.
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_skips_drawingml_text() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    for (n, b) in [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p><w:p><w:r><w:drawing><a:t>OLD</a:t></w:drawing></w:r></w:p></w:body></w:document>"#,
        ),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(b.as_bytes()).unwrap();
    }
    let bytes = zw.finish().unwrap().into_inner();
    let mut doc = Document::open(&bytes).unwrap();
    let n = doc.replace_body_text("OLD", "NEW").unwrap();
    assert_eq!(n, 1, "should edit only the w:t run");
    let body =
        String::from_utf8(unzip_parts(&doc.save().unwrap())["word/document.xml"].clone()).unwrap();
    assert!(body.contains("<w:t>NEW</w:t>"), "w:t not edited: {body}");
    assert!(
        body.contains("<a:t>OLD</a:t>"),
        "a:t wrongly edited: {body}"
    );
}

/// `try_new` is a non-panicking constructor.
#[cfg(feature = "docx")]
#[test]
fn try_new_yields_valid_blank() {
    let doc = Document::try_new().unwrap();
    assert!(doc.text().trim().is_empty());
    assert!(Document::open(&doc.save().unwrap()).is_ok());
}

/// Helper: a one-part `.docx` wrapping the given `<w:body>` inner XML.
#[cfg(feature = "docx")]
fn docx_with_body_xml(document_xml: &str) -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    for (n, b) in [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        ("word/document.xml", document_xml),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(b.as_bytes()).unwrap();
    }
    zw.finish().unwrap().into_inner()
}

/// `replace_body_text` resolves namespaces — it
/// skips a bare `<t>` under a `w:drawing` that binds DrawingML as the DEFAULT
/// namespace, while still editing the real `w:t`.
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_skips_default_ns_drawingml() {
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p><w:p><w:r><w:drawing xmlns="http://schemas.openxmlformats.org/drawingml/2006/main"><t>OLD</t></w:drawing></w:r></w:p></w:body></w:document>"#;
    let mut doc = Document::open(&docx_with_body_xml(xml)).unwrap();
    let n = doc.replace_body_text("OLD", "NEW").unwrap();
    assert_eq!(n, 1, "should edit only the WordprocessingML w:t");
    let body =
        String::from_utf8(unzip_parts(&doc.save().unwrap())["word/document.xml"].clone()).unwrap();
    assert!(body.contains("<w:t>NEW</w:t>"), "w:t not edited: {body}");
    assert!(
        body.contains("<t>OLD</t>"),
        "default-ns DrawingML text wrongly edited: {body}"
    );
}

/// Namespace resolution edits genuine `w:t` even inside a text
/// box nested under `w:drawing` (which the earlier blanket-skip approach missed).
#[cfg(feature = "docx")]
#[test]
fn replace_body_text_edits_textbox_wml() {
    let xml = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:drawing><wps:txbx xmlns:wps="urn:wps"><w:txbxContent><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:txbxContent></wps:txbx></w:drawing></w:r></w:p></w:body></w:document>"#;
    let mut doc = Document::open(&docx_with_body_xml(xml)).unwrap();
    let n = doc.replace_body_text("OLD", "NEW").unwrap();
    assert_eq!(n, 1, "text-box w:t should be editable");
    let body =
        String::from_utf8(unzip_parts(&doc.save().unwrap())["word/document.xml"].clone()).unwrap();
    assert!(
        body.contains("<w:t>NEW</w:t>"),
        "text-box w:t not edited: {body}"
    );
}

/// `add_image_png` rejects non-PNG, forged-framing, AND
/// CRC-correct-but-semantically-invalid PNG bytes (the validator checks chunk CRCs,
/// IHDR fields, and non-empty IDAT — a correct signature/CRC is not enough).
#[cfg(feature = "docx")]
#[test]
fn add_image_png_rejects_non_png() {
    const SIG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    // A correctly-framed, correctly-CRC'd chunk builder (uses the crate's own crc32).
    fn chunk(typ: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut c = (data.len() as u32).to_be_bytes().to_vec();
        c.extend_from_slice(typ);
        c.extend_from_slice(data);
        let crc = crate::document::crc32(&[&typ[..], data].concat());
        c.extend_from_slice(&crc.to_be_bytes());
        c
    }
    // The 11-byte zlib IDAT payload from a real 2×3 PNG.
    let real_idat = &[
        0x78u8, 0xDA, 0x63, 0x60, 0xC0, 0x02, 0x00, 0x00, 0x15, 0x00, 0x01,
    ];

    let mut bad: Vec<Vec<u8>> = vec![
        b"this is not a png".to_vec(),
        SIG.to_vec(), // signature only
        // first chunk spells IHDR but wrong length (5 ≠ 13)
        [SIG, &[0, 0, 0, 5], b"IHDR", &[0; 9]].concat(),
    ];
    // Bad CRC on an otherwise well-framed IHDR.
    {
        let mut v = SIG.to_vec();
        v.extend_from_slice(&[0, 0, 0, 13]);
        v.extend_from_slice(b"IHDR");
        v.extend_from_slice(&[0, 0, 0, 2, 0, 0, 0, 3, 8, 2, 0, 0, 0]);
        v.extend_from_slice(&[0xDE, 0xAD, 0xBE, 0xEF]); // wrong CRC
        bad.push(v);
    }
    // CRC-CORRECT but IMPOSSIBLE color type (99): every CRC valid, still not a PNG.
    {
        let mut v = SIG.to_vec();
        v.extend(chunk(b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 3, 8, 99, 0, 0, 0]));
        v.extend(chunk(b"IDAT", real_idat));
        v.extend(chunk(b"IEND", &[]));
        bad.push(v);
    }
    // CRC-CORRECT valid IHDR but EMPTY IDAT (no image data).
    {
        let mut v = SIG.to_vec();
        v.extend(chunk(b"IHDR", &[0, 0, 0, 2, 0, 0, 0, 3, 8, 2, 0, 0, 0]));
        v.extend(chunk(b"IDAT", &[]));
        v.extend(chunk(b"IEND", &[]));
        bad.push(v);
    }
    // A real PNG with trailing junk after IEND.
    let mut trailing = tiny_png();
    trailing.extend_from_slice(b"junk");
    bad.push(trailing);

    for (i, b) in bad.iter().enumerate() {
        let mut doc = Document::open(&docx_rich_body()).unwrap();
        assert!(
            doc.add_image_png(b, "x.png").is_err(),
            "invalid PNG #{i} was accepted"
        );
    }
    // A genuinely valid PNG is accepted.
    let mut ok = Document::open(&docx_rich_body()).unwrap();
    assert!(ok.add_image_png(&tiny_png(), "x.png").is_ok());
}

/// `add_image_png` rejects unsafe names and existing parts.
#[cfg(feature = "docx")]
#[test]
fn add_image_rejects_bad_names() {
    let png = tiny_png();
    for bad in ["../evil.png", "a/b.png", "dir/", "no-ext", "img.jpg", ""] {
        let mut doc = Document::open(&docx_rich_body()).unwrap();
        assert!(
            doc.add_image_png(&png, bad).is_err(),
            "accepted bad name {bad:?}"
        );
    }
    // Existing media name is rejected (no overwrite).
    let mut doc = Document::open(&docx_rich_body()).unwrap();
    doc.add_image_png(&png, "image1.png").unwrap();
    assert!(
        doc.add_image_png(&png, "image1.png").is_err(),
        "overwrote existing media"
    );
}

#[cfg(feature = "docx")]
#[test]
fn add_image_rejects_case_variant_existing_media_part() {
    use zip::write::SimpleFileOptions;

    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    for (n, b) in [
        (
            "[Content_Types].xml",
            format!(
                r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/word/document.xml" ContentType="{CT_DOCUMENT_MAIN}"/></Types>"#
            )
            .into_bytes(),
        ),
        (
            "_rels/.rels",
            br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_vec(),
        ),
        (
            "word/document.xml",
            br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>OLD</w:t></w:r></w:p></w:body></w:document>"#.to_vec(),
        ),
        ("word/media/Image1.png", tiny_png()),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(&b).unwrap();
    }
    let bytes = zw.finish().unwrap().into_inner();
    let mut doc = Document::open(&bytes).unwrap();

    assert!(
        doc.add_image_png(&tiny_png(), "image1.png").is_err(),
        "case-variant media part must be treated as an existing part"
    );

    let parts = unzip_parts(&doc.save().unwrap());
    assert!(parts.contains_key("word/media/Image1.png"));
    assert!(
        !parts.contains_key("word/media/image1.png"),
        "failed insert left a case-variant duplicate media part"
    );
}

/// A failed `add_image_png` (no `w:body`) leaves the package
/// unchanged — no orphaned media part or relationship.
#[cfg(feature = "docx")]
#[test]
fn add_image_rolls_back_without_body() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    for (n, b) in [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"></w:document>"#,
        ),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(b.as_bytes()).unwrap();
    }
    let bytes = zw.finish().unwrap().into_inner();
    let mut doc = Document::open(&bytes).unwrap();
    assert!(doc.add_image_png(&tiny_png(), "image1.png").is_err());
    // No orphaned media part nor image relationship was persisted.
    let parts = unzip_parts(&doc.save().unwrap());
    assert!(
        !parts.contains_key("word/media/image1.png"),
        "orphaned media"
    );
    let rels = parts
        .get("word/_rels/document.xml.rels")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    assert!(!rels.contains("media/image1.png"), "orphaned rel: {rels}");
}

/// Two inserted images get distinct drawing ids, and insertion
/// works when the host binds WordprocessingML as the default namespace (no `w:`).
#[cfg(feature = "docx")]
#[test]
fn add_image_unique_ids_and_default_ns_host() {
    use std::io::Write;
    use zip::write::SimpleFileOptions;
    let mut zw = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let opt = SimpleFileOptions::default();
    // Host binds the main namespace as DEFAULT (elements have no `w:` prefix).
    for (n, b) in [
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            r#"<document xmlns="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><body><p><r><t>hi</t></r></p></body></document>"#,
        ),
    ] {
        zw.start_file(n, opt).unwrap();
        zw.write_all(b.as_bytes()).unwrap();
    }
    let bytes = zw.finish().unwrap().into_inner();
    let mut doc = Document::open(&bytes).unwrap();
    doc.add_image_png(&tiny_png(), "image1.png").unwrap();
    doc.add_image_png(&tiny_png(), "image2.png").unwrap();
    let saved = doc.save().unwrap();
    let parts = unzip_parts(&saved);
    let body = String::from_utf8_lossy(&parts["word/document.xml"]);
    // Two distinct docPr ids (1 and 2), not duplicated "1".
    assert!(body.contains(r#"docPr id="1""#), "first drawing id: {body}");
    assert!(
        body.contains(r#"docPr id="2""#),
        "second drawing id not unique: {body}"
    );
    // python-docx-grade validity: re-opens and both images extract.
    assert_eq!(Document::open(&saved).unwrap().images().len(), 2);
}

/// `set_part` corrects a stale/mismatched content-type override
/// rather than leaving the wrong one.
#[cfg(feature = "docx")]
#[test]
fn set_part_updates_mismatched_content_type() {
    let mut pkg = crate::opc::Package::from_zip(&docx_rich_body()).unwrap();
    // Re-type document.xml with a (deliberately wrong then) corrected override.
    pkg.set_part(
        "word/document.xml",
        b"<w:document/>".to_vec(),
        Some("application/xml"),
    );
    pkg.set_part(
        "word/document.xml",
        b"<w:document/>".to_vec(),
        Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"),
    );
    let ct = String::from_utf8(pkg.part("[Content_Types].xml").unwrap()).unwrap();
    assert_eq!(
        ct.matches("/word/document.xml").count(),
        1,
        "duplicate override for the same part: {ct}"
    );
    assert!(
        ct.contains("document.main+xml"),
        "override not corrected: {ct}"
    );
    assert!(!ct.contains(r#"PartName="/word/document.xml" ContentType="application/xml""#));
}
