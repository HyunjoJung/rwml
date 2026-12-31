//! Word 6.0 / Word 95 (`nFib` 101–104) binary `.doc` reader.
//!
//! Pre-Word-97 `.doc` files live inside an OLE2/CFB compound file whose
//! `WordDocument` stream starts with `wIdent = 0xA5DC` (standard 8-bit ANSI /
//! DBCS Word 6.0 / Word 95) or `wIdent = 0xA699` (Word 95 FarEast/Unicode with
//! `fExtChar` set in FIB flags, storing 2-byte UTF-16LE characters). Unlike
//! Word 97–2003 (`0xA5EC`), there is no separate `0Table`/`1Table` stream:
//! the CLX piece table (when `fComplex` is set), font table (`Sttbfffn`),
//! character-property FKPs (`PlcfbteChpx`), and paragraph-property FKPs
//! (`PlcfbtePapx`) all reside directly inside the `WordDocument` stream.

use std::sync::OnceLock;

use encoding_rs::Encoding;

use crate::annotation::hyperlink_field_target;
use crate::chpx::ico_color;
use crate::error::{Error, Result};
use crate::limits::{DocumentLimits, TextBudget};
use crate::model::{
    normalize_field_instruction, Align, Block, Cell, CharProps, Color, DocMeta, DocModel, DocSetup,
    FieldRole, ParaProps, Paragraph, Row, Run, SourceRegion, SourceRegionKind, Stats, Table,
    VertAlign,
};
use crate::ole;
use crate::text;
use crate::util::{u16le, u32le};

/// Standard Word 6.0 / Word 95 FIB magic (`wIdent`).
const WIDENT_WORD6: u16 = 0xA5DC;
/// Word 95 FarEast/Unicode FIB magic (`wIdent`), paired with `fExtChar` (`0x1000`).
const WIDENT_WORD95_UNICODE: u16 = 0xA699;

/// Minimum FIB length covering `wIdent` through `ccpHdrTxbx` (`0x54`).
const MIN_FIB_LEN: usize = 0x54;
/// Minimum FIB length when `fcClx`/`lcbClx` (`0x160..0x168`) is accessed.
const MIN_COMPLEX_FIB_LEN: usize = 0x168;

/// FKP page size in bytes.
const FKP_SIZE: usize = 512;
/// Upper bound on pieces materialized from a Word 6/95 `PlcPcd`.
const MAX_PIECES: usize = 1 << 20;
/// Upper bound on `Prc` blocks before `Pcdt` in a CLX.
const MAX_PRCS: usize = 1 << 15;
/// Upper bound on one `Prc` grpprl payload length.
const MAX_PRC_GRPPRL_LEN: usize = 0x3FA2;
/// Upper bound on FKP runs collected from `PlcfbteChpx` or `PlcfbtePapx`.
const MAX_FKP_ENTRIES: usize = 1 << 20;
/// Upper bound on fonts parsed from Word 6/95 `Sttbfffn`.
const MAX_FONTS: usize = 4096;
/// Upper bound on nested field markers (`\x13`..`\x15`).
const MAX_FIELD_DEPTH: usize = 32;
/// Upper bound on cells per table row.
const MAX_TABLE_COLS: usize = 1024;
/// Upper bound on total cells across one document's tables.
const MAX_TABLE_CELLS: usize = 1_000_000;

/// Maximum bytes decoded per streaming chunk in flat 8-bit extraction (bounds peak memory).
const DECODE_CHUNK_BYTES: usize = 4096;
/// Maximum UTF-16 code units decoded per chunk in flat `fExtChar` extraction.
const DECODE_CHUNK_UNITS: usize = 2048;

/// Fast two-byte probe for a Word 6.0 / Word 95 `WordDocument` header.
pub(crate) fn is_word6_header(word: &[u8]) -> bool {
    matches!(u16le(word, 0), Some(WIDENT_WORD6 | WIDENT_WORD95_UNICODE))
}

/// Parsed Word 6.0 / Word 95 File Information Block fields.
#[derive(Debug, Clone)]
pub(crate) struct Word6Fib {
    /// Document language id (`lid` at FIB offset `0x06`).
    pub lid: u16,
    /// `fComplex` (bit 2 of flags at `0x0A`).
    pub complex: bool,
    /// `fExtChar` (bit 12 of flags at `0x0A`): text is 2-byte UTF-16LE.
    pub ext_char: bool,
    /// Resolved default ANSI/Mac codepage for 8-bit text.
    pub codepage: u16,
    /// Start byte offset of text in `WordDocument` (non-complex documents).
    pub fc_min: usize,
    /// End byte offset of text in `WordDocument` (non-complex documents).
    pub fc_mac: usize,
    /// Character counts across subdocuments (`ccpText`..`ccpTxbx`).
    pub ccp_text: u32,
    pub ccp_ftn: u32,
    pub ccp_hdd: u32,
    pub ccp_mcr: u32,
    pub ccp_atn: u32,
    pub ccp_edn: u32,
    pub ccp_txbx: u32,
    /// `PlcfbteChpx` offset/length inside `WordDocument`.
    pub fc_plcf_bte_chpx: usize,
    pub lcb_plcf_bte_chpx: usize,
    /// `PlcfbtePapx` offset/length inside `WordDocument`.
    pub fc_plcf_bte_papx: usize,
    pub lcb_plcf_bte_papx: usize,
    /// `Sttbfffn` font table offset/length inside `WordDocument`.
    pub fc_sttbfffn: usize,
    pub lcb_sttbfffn: usize,
    /// `CLX` offset/length inside `WordDocument`.
    pub fc_clx: usize,
    pub lcb_clx: usize,
}

impl Word6Fib {
    /// Total characters across all subdocuments (saturating in `usize`).
    pub(crate) fn total_cp(&self) -> usize {
        [
            self.ccp_text,
            self.ccp_ftn,
            self.ccp_hdd,
            self.ccp_atn,
            self.ccp_edn,
            self.ccp_txbx,
        ]
        .into_iter()
        .fold(0usize, |acc, c| acc.saturating_add(c as usize))
    }

    fn parse(word: &[u8], summary_codepage: Option<u16>) -> Result<Self> {
        let w_ident = u16le(word, 0).ok_or(Error::Fib("truncated Word 6/95 header"))?;
        if !matches!(w_ident, WIDENT_WORD6 | WIDENT_WORD95_UNICODE) {
            return Err(Error::Fib("bad Word 6/95 wIdent"));
        }
        let nfib = u16le(word, 2).ok_or(Error::Fib("truncated Word 6/95 nFib"))?;
        let flags = u16le(word, 0x0A).ok_or(Error::Fib("truncated Word 6/95 flags"))?;
        let encrypted = (flags & 0x0100) != 0;
        if encrypted {
            return Err(Error::Encrypted { obfuscated: true });
        }
        if !(101..=104).contains(&nfib) {
            return Err(Error::UnsupportedVersion(nfib));
        }
        let ext_char = (flags & 0x1000) != 0;
        if w_ident == WIDENT_WORD95_UNICODE && !ext_char {
            return Err(Error::Fib(
                "invalid Word 6/95 0xA699 header without fExtChar",
            ));
        }
        if word.len() < MIN_FIB_LEN {
            return Err(Error::Fib("truncated Word 6/95 FIB"));
        }

        let lid = u16le(word, 0x06).unwrap_or(0);
        let complex = (flags & 0x0004) != 0;
        let chse = u16le(word, 0x14).unwrap_or(0);
        let fc_min = u32le(word, 0x18).ok_or(Error::Fib("truncated Word 6/95 fcMin"))? as usize;
        let fc_mac = u32le(word, 0x1C).ok_or(Error::Fib("truncated Word 6/95 fcMac"))? as usize;

        let ccp_text = u32le(word, 0x34).unwrap_or(0);
        let ccp_ftn = u32le(word, 0x38).unwrap_or(0);
        let ccp_hdd = u32le(word, 0x3C).unwrap_or(0);
        let ccp_mcr = u32le(word, 0x40).unwrap_or(0);
        let ccp_atn = u32le(word, 0x44).unwrap_or(0);
        let ccp_edn = u32le(word, 0x48).unwrap_or(0);
        let ccp_txbx = u32le(word, 0x4C).unwrap_or(0);

        let fc_plcf_bte_chpx = u32le(word, 0xB8).unwrap_or(0) as usize;
        let lcb_plcf_bte_chpx = u32le(word, 0xBC).unwrap_or(0) as usize;
        let fc_plcf_bte_papx = u32le(word, 0xC0).unwrap_or(0) as usize;
        let lcb_plcf_bte_papx = u32le(word, 0xC4).unwrap_or(0) as usize;
        let fc_sttbfffn = u32le(word, 0xD0).unwrap_or(0) as usize;
        let lcb_sttbfffn = u32le(word, 0xD4).unwrap_or(0) as usize;

        let (fc_clx, lcb_clx) = if complex {
            if word.len() < MIN_COMPLEX_FIB_LEN {
                return Err(Error::Fib("truncated Word 6/95 complex FIB"));
            }
            let fc = u32le(word, 0x160).ok_or(Error::Fib("missing Word 6/95 fcClx"))? as usize;
            let lcb = u32le(word, 0x164).ok_or(Error::Fib("missing Word 6/95 lcbClx"))? as usize;
            (fc, lcb)
        } else {
            (
                u32le(word, 0x160).unwrap_or(0) as usize,
                u32le(word, 0x164).unwrap_or(0) as usize,
            )
        };

        let codepage = resolve_default_codepage(chse, lid, summary_codepage);
        Ok(Self {
            lid,
            complex,
            ext_char,
            codepage,
            fc_min,
            fc_mac,
            ccp_text,
            ccp_ftn,
            ccp_hdd,
            ccp_mcr,
            ccp_atn,
            ccp_edn,
            ccp_txbx,
            fc_plcf_bte_chpx,
            lcb_plcf_bte_chpx,
            fc_plcf_bte_papx,
            lcb_plcf_bte_papx,
            fc_sttbfffn,
            lcb_sttbfffn,
            fc_clx,
            lcb_clx,
        })
    }
}

/// One text piece in a Word 6.0 / Word 95 document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Word6Piece {
    /// Character count of this piece.
    cch: usize,
    /// Raw byte offset into `WordDocument`.
    fc: usize,
}

/// One font entry from Word 6.0 / Word 95 `Sttbfffn`.
#[derive(Debug, Clone)]
struct Word6Font {
    name: String,
    chs: u8,
}

/// Subset of Word 6.0 / Word 95 character properties parsed from CHPX FKPs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Word6Chp {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    hidden: bool,
    small_caps: bool,
    caps: bool,
    ftc: Option<u16>,
    lid: Option<u16>,
    size_half_pt: Option<u16>,
    color: Option<Color>,
    vert_align: VertAlign,
}

#[derive(Debug, Clone, Copy)]
struct Word6ChpRun {
    fc_start: u32,
    fc_end: u32,
    chp: Word6Chp,
    codepage: Option<u16>,
}

/// Subset of Word 6.0 / Word 95 paragraph properties parsed from PAPX FKPs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Word6Pap {
    in_table: bool,
    row_end: bool,
    align: Align,
    page_break_before: bool,
}

#[derive(Debug, Clone, Copy)]
struct Word6PapRun {
    fc_start: u32,
    fc_end: u32,
    pap: Word6Pap,
}

/// Parsed Word 6.0 / Word 95 document state behind `Backend::Word6`.
#[derive(Debug)]
pub(crate) struct Word6State {
    pub(crate) text: String,
    pub(crate) fib: Word6Fib,
    word: Vec<u8>,
    pieces: Vec<Word6Piece>,
    fonts: Vec<Word6Font>,
    chpx: Vec<Word6ChpRun>,
    papx: Vec<Word6PapRun>,
    has_non_default_cp_runs: bool,
    pub(crate) damaged_stream: Option<String>,
    model: OnceLock<DocModel>,
}

impl Word6State {
    /// Open and decode a Word 6.0 / Word 95 `.doc` from an already-opened OLE2 container.
    pub(crate) fn open_from_container(
        mut container: ole::Container,
        word: Vec<u8>,
        limits: &DocumentLimits,
    ) -> Result<Self> {
        let summary_cp = container
            .stream("\u{0005}SummaryInformation")
            .ok()
            .flatten()
            .as_deref()
            .and_then(read_summary_codepage);
        let damaged_stream = container.damaged_stream();
        let fib = Word6Fib::parse(&word, summary_cp)?;

        let pieces = if fib.complex {
            let clx_end = fib
                .fc_clx
                .checked_add(fib.lcb_clx)
                .ok_or_else(|| Error::PieceTable("Word 6/95 CLX offset overflow".into()))?;
            if fib.lcb_clx == 0 || clx_end > word.len() {
                return Err(Error::PieceTable(
                    "Word 6/95 CLX out of WordDocument bounds".into(),
                ));
            }
            parse_word6_clx(&word[fib.fc_clx..clx_end], word.len(), fib.ext_char)?
        } else {
            if fib.fc_min > fib.fc_mac || fib.fc_mac > word.len() {
                return Err(Error::Fib("Word 6/95 fcMin/fcMac out of bounds"));
            }
            let byte_len = fib.fc_mac - fib.fc_min;
            let cch = if fib.ext_char { byte_len / 2 } else { byte_len };
            if cch == 0 {
                Vec::new()
            } else {
                vec![Word6Piece {
                    cch,
                    fc: fib.fc_min,
                }]
            }
        };

        let fonts = parse_word6_ffn(&word, fib.fc_sttbfffn, fib.lcb_sttbfffn);
        let chpx = parse_word6_chpx(&word, fib.fc_plcf_bte_chpx, fib.lcb_plcf_bte_chpx, &fonts);
        let papx = parse_word6_papx(&word, fib.fc_plcf_bte_papx, fib.lcb_plcf_bte_papx);
        let has_non_default_cp_runs = !fib.ext_char
            && chpx
                .iter()
                .any(|r| r.codepage.is_some_and(|cp| cp != fib.codepage));

        let text = decode_flat_text(
            &word,
            &pieces,
            &fib,
            &chpx,
            &papx,
            has_non_default_cp_runs,
            limits.max_text_bytes,
        )?;

        Ok(Self {
            text,
            fib,
            word,
            pieces,
            fonts,
            chpx,
            papx,
            has_non_default_cp_runs,
            damaged_stream,
            model: OnceLock::new(),
        })
    }

    /// Lazily assemble and cache the shared [`DocModel`].
    pub(crate) fn model(&self) -> &DocModel {
        self.model.get_or_init(|| self.build_model())
    }

    fn build_model(&self) -> DocModel {
        let mut units: Vec<(char, u32)> = Vec::new();
        let source_budget = self.word.len().saturating_add(16);
        let mut consumed = 0usize;
        let default_enc = text::encoding_for_codepage(self.fib.codepage);

        for piece in &self.pieces {
            if consumed >= source_budget {
                break;
            }
            if piece.cch == 0 {
                continue;
            }
            if self.fib.ext_char {
                let Some(byte_len) = piece.cch.checked_mul(2) else {
                    break;
                };
                let end = piece.fc.saturating_add(byte_len).min(self.word.len());
                let Some(slice) = self.word.get(piece.fc..end) else {
                    continue;
                };
                consumed = consumed.saturating_add(slice.len());
                for (i, chunk) in slice.chunks_exact(2).enumerate() {
                    let u = u16::from_le_bytes([chunk[0], chunk[1]]);
                    let ch = char::from_u32(u32::from(u)).unwrap_or('\u{FFFD}');
                    let fc = piece.fc.saturating_add(i.saturating_mul(2)) as u32;
                    units.push((ch, fc));
                }
            } else {
                let end = piece.fc.saturating_add(piece.cch).min(self.word.len());
                let Some(slice) = self.word.get(piece.fc..end) else {
                    continue;
                };
                consumed = consumed.saturating_add(slice.len());
                decode_8bit_piece_chars(
                    slice,
                    piece.fc,
                    default_enc,
                    &self.chpx,
                    self.has_non_default_cp_runs,
                    &mut units,
                );
            }
        }

        let mut blocks = Vec::new();
        let mut regions = Vec::new();
        let mut text_offset = 0usize;
        let mut total_cells = 0usize;

        let region_specs = build_region_specs(&self.fib, units.len());
        for (kind, start, len) in region_specs {
            let end = start.saturating_add(len).min(units.len());
            if start >= end && kind != SourceRegionKind::Main {
                continue;
            }
            let slice = units.get(start..end).unwrap_or_default();
            let block_start = blocks.len();
            assemble_region_blocks(
                slice,
                &self.chpx,
                &self.papx,
                &self.fonts,
                &mut blocks,
                &mut total_cells,
            );
            let block_end = blocks.len();
            let text_len = count_blocks_chars(&blocks[block_start..block_end]);
            if block_end > block_start || kind == SourceRegionKind::Main {
                regions.push(SourceRegion {
                    kind,
                    source_story_index: None,
                    block_start,
                    block_end,
                    source_start_cp: start,
                    source_len_cp: len,
                    text_start: text_offset,
                    text_len,
                });
                text_offset = text_offset.saturating_add(text_len);
            }
        }

        let stats = compute_stats(&blocks);
        DocModel {
            blocks,
            regions,
            meta: DocMeta {
                codepage: self.fib.codepage,
                lid: self.fib.lid,
                stats,
            },
            custom_properties: Default::default(),
            custom_xml_items: Vec::new(),
            setup: DocSetup::default(),
        }
    }
}

/// Partition the decoded character stream into FIB subdocument spans.
fn build_region_specs(fib: &Word6Fib, total_chars: usize) -> Vec<(SourceRegionKind, usize, usize)> {
    let mut specs = Vec::new();
    let mut cp = 0usize;
    let main_len = if fib.ccp_text > 0 {
        (fib.ccp_text as usize).min(total_chars)
    } else {
        total_chars
    };
    specs.push((SourceRegionKind::Main, 0, main_len));
    cp = cp.saturating_add(main_len);

    let extras = [
        (SourceRegionKind::Footnote, fib.ccp_ftn as usize),
        (SourceRegionKind::HeaderFooter, fib.ccp_hdd as usize),
    ];
    for (kind, len) in extras {
        if len > 0 && cp < total_chars {
            let clamped = len.min(total_chars - cp);
            specs.push((kind, cp, clamped));
            cp = cp.saturating_add(clamped);
        }
    }
    // Skip ccpMcr (macros), which sit between HeaderFooter and Annotation in the CP stream.
    cp = cp.saturating_add(fib.ccp_mcr as usize);
    let tail = [
        (SourceRegionKind::Annotation, fib.ccp_atn as usize),
        (SourceRegionKind::Endnote, fib.ccp_edn as usize),
        (SourceRegionKind::TextBox, fib.ccp_txbx as usize),
    ];
    for (kind, len) in tail {
        if len > 0 && cp < total_chars {
            let clamped = len.min(total_chars - cp);
            specs.push((kind, cp, clamped));
            cp = cp.saturating_add(clamped);
        }
    }
    specs
}

/// Parse a Word 6.0 / Word 95 CLX (located inside `WordDocument` at `fcClx..fcClx+lcbClx`).
fn parse_word6_clx(clx: &[u8], word_len: usize, ext_char: bool) -> Result<Vec<Word6Piece>> {
    let mut pos = 0usize;
    let mut prc_count = 0usize;
    loop {
        let marker = *clx
            .get(pos)
            .ok_or_else(|| Error::PieceTable("Word 6/95 CLX truncated before Pcdt".into()))?;
        match marker {
            0x01 => {
                // Prc: 1-byte marker + 2-byte cbGrpprl + cbGrpprl bytes.
                let cb_i16 = u16le(clx, pos + 1)
                    .ok_or_else(|| Error::PieceTable("truncated Word 6/95 Prc".into()))?
                    as i16;
                let cb = usize::try_from(cb_i16)
                    .map_err(|_| Error::PieceTable("negative Word 6/95 Prc length".into()))?;
                if cb > MAX_PRC_GRPPRL_LEN {
                    return Err(Error::PieceTable(format!(
                        "Prc grpprl length {cb} exceeds limit {MAX_PRC_GRPPRL_LEN}"
                    )));
                }
                if prc_count >= MAX_PRCS {
                    return Err(Error::PieceTable(format!(
                        "Prc count exceeds limit {MAX_PRCS}"
                    )));
                }
                let end = pos
                    .checked_add(3)
                    .and_then(|s| s.checked_add(cb))
                    .ok_or_else(|| Error::PieceTable("Word 6/95 Prc length overflow".into()))?;
                if end > clx.len() {
                    return Err(Error::PieceTable("Word 6/95 Prc out of CLX bounds".into()));
                }
                prc_count += 1;
                pos = end;
            }
            0x02 => {
                // Pcdt: 1-byte marker + 4-byte lcb + PlcPcd[lcb].
                let lcb = u32le(clx, pos + 1)
                    .ok_or_else(|| Error::PieceTable("truncated Word 6/95 Pcdt".into()))?
                    as usize;
                let start = pos
                    .checked_add(5)
                    .ok_or_else(|| Error::PieceTable("Word 6/95 Pcdt offset overflow".into()))?;
                let end = start
                    .checked_add(lcb)
                    .ok_or_else(|| Error::PieceTable("Word 6/95 Pcdt length overflow".into()))?;
                let plc = clx.get(start..end).ok_or_else(|| {
                    Error::PieceTable("Word 6/95 PlcPcd out of CLX bounds".into())
                })?;
                return parse_word6_plcpcd(plc, word_len, ext_char);
            }
            other => {
                return Err(Error::PieceTable(format!(
                    "unexpected Word 6/95 CLX marker 0x{other:02x}"
                )));
            }
        }
    }
}

/// Parse Word 6.0 / Word 95 `PlcPcd`: `(n+1)` `u32` CPs followed by `n` 8-byte `Pcd` entries.
/// Unlike Word 97+, `Pcd.fc` is a direct byte offset into `WordDocument` (no bit-30 flag).
fn parse_word6_plcpcd(plc: &[u8], word_len: usize, ext_char: bool) -> Result<Vec<Word6Piece>> {
    if plc.len() < 4 || !(plc.len() - 4).is_multiple_of(12) {
        return Err(Error::PieceTable(format!(
            "bad Word 6/95 PlcPcd length {}",
            plc.len()
        )));
    }
    let declared_n = (plc.len() - 4) / 12;
    if declared_n == 0 {
        return Err(Error::PieceTable("empty Word 6/95 piece table".into()));
    }
    let processed_n = declared_n.min(MAX_PIECES);
    let pcd_base = declared_n
        .checked_add(1)
        .and_then(|v| v.checked_mul(4))
        .ok_or_else(|| Error::PieceTable("Word 6/95 PlcPcd offset overflow".into()))?;

    let mut pieces = Vec::with_capacity(processed_n);
    for i in 0..processed_n {
        let cp0 = u32le(plc, i * 4)
            .ok_or_else(|| Error::PieceTable("truncated Word 6/95 CP array".into()))?;
        let cp1 = u32le(plc, (i + 1) * 4)
            .ok_or_else(|| Error::PieceTable("truncated Word 6/95 CP array".into()))?;
        if cp1 < cp0 {
            return Err(Error::PieceTable(
                "non-monotonic CP in Word 6/95 piece table".into(),
            ));
        }
        let cch = (cp1 - cp0) as usize;
        let pcd_off = pcd_base
            .checked_add(i * 8)
            .ok_or_else(|| Error::PieceTable("Word 6/95 PCD offset overflow".into()))?;
        let fc = u32le(plc, pcd_off + 2)
            .ok_or_else(|| Error::PieceTable("truncated Word 6/95 PCD".into()))?
            as usize;
        let byte_len = if ext_char {
            cch.checked_mul(2)
                .ok_or_else(|| Error::PieceTable("Word 6/95 piece byte length overflow".into()))?
        } else {
            cch
        };
        let end = fc
            .checked_add(byte_len)
            .ok_or_else(|| Error::PieceTable("Word 6/95 piece offset overflow".into()))?;
        if end > word_len {
            return Err(Error::PieceTable(
                "Word 6/95 piece out of WordDocument bounds".into(),
            ));
        }
        pieces.push(Word6Piece { cch, fc });
    }
    Ok(pieces)
}

struct FlatDecodeCtx<'a> {
    default_enc: &'static Encoding,
    chpx: &'a [Word6ChpRun],
    papx: &'a [Word6PapRun],
    has_non_default_cp_runs: bool,
    budget: &'a TextBudget,
}

/// Fast-path flat text extraction enforcing `DocumentLimits::max_text_bytes` via `TextBudget`.
fn decode_flat_text(
    word: &[u8],
    pieces: &[Word6Piece],
    fib: &Word6Fib,
    chpx: &[Word6ChpRun],
    papx: &[Word6PapRun],
    has_non_default_cp_runs: bool,
    max_text_bytes: usize,
) -> Result<String> {
    let budget = TextBudget::new(max_text_bytes);
    let source_budget = word.len().saturating_add(16);
    let mut consumed = 0usize;
    let mut cp = 0usize;
    let mcr_range = if fib.ccp_mcr > 0 {
        let start = (fib.ccp_text as usize)
            .saturating_add(fib.ccp_ftn as usize)
            .saturating_add(fib.ccp_hdd as usize);
        Some((start, start.saturating_add(fib.ccp_mcr as usize)))
    } else {
        None
    };
    let default_enc = text::encoding_for_codepage(fib.codepage);
    let ctx = FlatDecodeCtx {
        default_enc,
        chpx,
        papx,
        has_non_default_cp_runs,
        budget: &budget,
    };
    let mut out = String::new();
    let mut field_stack: Vec<bool> = Vec::new(); // true = inside instruction (hidden), false = in result

    for piece in pieces {
        if consumed >= source_budget {
            break;
        }
        if piece.cch == 0 {
            continue;
        }
        let unit_size = if fib.ext_char { 2usize } else { 1usize };
        let Some(byte_len) = piece.cch.checked_mul(unit_size) else {
            break;
        };
        let end = piece.fc.saturating_add(byte_len).min(word.len());
        let Some(slice) = word.get(piece.fc..end) else {
            continue;
        };
        let piece_chars = slice.len() / unit_size;
        let piece_cp_start = cp;
        let piece_cp_end = cp.saturating_add(piece_chars);
        cp = piece_cp_end;
        consumed = consumed.saturating_add(slice.len());

        // Split out any overlap with the macro subdocument (`ccpMcr`) so `doc.text()`
        // stays consistent with `build_region_specs` / `doc.main_text()`.
        let visible_spans =
            visible_piece_subranges(piece_cp_start, piece_cp_end, mcr_range, &budget)?;
        for (rel_start, rel_end) in visible_spans {
            let sub_byte_start = rel_start.saturating_mul(unit_size);
            let sub_byte_end = rel_end.saturating_mul(unit_size);
            let Some(sub_slice) = slice.get(sub_byte_start..sub_byte_end) else {
                continue;
            };
            let sub_fc = piece.fc.saturating_add(sub_byte_start);
            if fib.ext_char {
                decode_utf16_piece_flat(
                    sub_slice,
                    sub_fc,
                    papx,
                    &mut field_stack,
                    &mut out,
                    &budget,
                )?;
            } else {
                decode_8bit_piece_flat(sub_slice, sub_fc, &ctx, &mut field_stack, &mut out)?;
            }
        }
    }

    let finalized = text::normalize_lines(&out);
    if finalized.len() > max_text_bytes {
        return Err(text_limit_error(max_text_bytes));
    }
    Ok(finalized)
}

/// Return up to two `(rel_char_start, rel_char_end)` subranges of a piece that lie outside
/// the optional macro subdocument (`ccpMcr`), charging skipped macro chars to `budget`.
fn visible_piece_subranges(
    piece_start: usize,
    piece_end: usize,
    mcr_range: Option<(usize, usize)>,
    budget: &TextBudget,
) -> Result<Vec<(usize, usize)>> {
    let len = piece_end.saturating_sub(piece_start);
    let Some((mcr_start, mcr_end)) = mcr_range else {
        return Ok(vec![(0, len)]);
    };
    if piece_end <= mcr_start || piece_start >= mcr_end {
        return Ok(vec![(0, len)]);
    }
    let overlap_start = piece_start.max(mcr_start);
    let overlap_end = piece_end.min(mcr_end);
    let skipped = overlap_end.saturating_sub(overlap_start);
    if skipped > 0 && !budget.charge_raw_bytes(skipped) {
        return Err(text_limit_error(budget.max_bytes()));
    }
    let mut spans = Vec::with_capacity(2);
    if piece_start < mcr_start {
        spans.push((0, mcr_start - piece_start));
    }
    if piece_end > mcr_end {
        spans.push((mcr_end - piece_start, len));
    }
    Ok(spans)
}

/// Stream-decode a UTF-16LE (`fExtChar`) piece in fixed chunks so `TextBudget` aborts
/// immediately on oversized single pieces or hidden field/control floods.
fn decode_utf16_piece_flat(
    slice: &[u8],
    base_fc: usize,
    papx: &[Word6PapRun],
    field_stack: &mut Vec<bool>,
    out: &mut String,
    budget: &TextBudget,
) -> Result<()> {
    let mut unit_buf: Vec<u16> = Vec::new();
    for (i, chunk) in slice.chunks_exact(2).enumerate() {
        let u = u16::from_le_bytes([chunk[0], chunk[1]]);
        if u < 0x20 {
            if !unit_buf.is_empty() {
                flush_utf16_chunk(&mut unit_buf, out, budget, true)?;
            }
            let fc = base_fc.saturating_add(i.saturating_mul(2)) as u32;
            if !handle_flat_control(u, fc, papx, field_stack, out, budget) {
                return Err(text_limit_error(budget.max_bytes()));
            }
        } else if field_is_visible(field_stack) {
            unit_buf.push(u);
            if unit_buf.len() >= DECODE_CHUNK_UNITS {
                flush_utf16_chunk(&mut unit_buf, out, budget, false)?;
            }
        } else if !budget.charge_raw_bytes(2) {
            return Err(text_limit_error(budget.max_bytes()));
        }
    }
    if !unit_buf.is_empty() {
        flush_utf16_chunk(&mut unit_buf, out, budget, true)?;
    }
    Ok(())
}

fn flush_utf16_chunk(
    unit_buf: &mut Vec<u16>,
    out: &mut String,
    budget: &TextBudget,
    final_flush: bool,
) -> Result<()> {
    // Keep a trailing lone high surrogate for the next chunk so valid surrogate pairs
    // across chunk boundaries are not replaced with U+FFFD.
    let carry = if !final_flush {
        unit_buf
            .last()
            .copied()
            .filter(|&u| (0xD800..=0xDBFF).contains(&u))
    } else {
        None
    };
    if carry.is_some() {
        unit_buf.pop();
    }
    if !unit_buf.is_empty() {
        let decoded = String::from_utf16_lossy(unit_buf);
        append_decoded_flat(&decoded, out, budget)?;
        unit_buf.clear();
    }
    if let Some(hi) = carry {
        unit_buf.push(hi);
    }
    Ok(())
}

/// Normalize decoded Unicode NBSP (`U+00A0` -> `' '`), enforce `TextBudget`, and append.
fn append_decoded_flat(decoded: &str, out: &mut String, budget: &TextBudget) -> Result<()> {
    if decoded.contains('\u{00A0}') {
        let normalized = decoded.replace('\u{00A0}', " ");
        if !budget.charge_str(&normalized) {
            return Err(text_limit_error(budget.max_bytes()));
        }
        out.push_str(&normalized);
    } else {
        if !budget.charge_str(decoded) {
            return Err(text_limit_error(budget.max_bytes()));
        }
        out.push_str(decoded);
    }
    Ok(())
}

/// Feed one bounded slice into an active `encoding_rs::Decoder`, checking `TextBudget`
/// before appending so oversized single pieces abort within one chunk.
fn decode_8bit_chunk_with_decoder(
    decoder: &mut encoding_rs::Decoder,
    mut slice: &[u8],
    last: bool,
    buf: &mut String,
    out: &mut String,
    budget: &TextBudget,
) -> Result<()> {
    loop {
        buf.clear();
        let needed = decoder
            .max_utf8_buffer_length(slice.len())
            .unwrap_or(slice.len().saturating_mul(4).saturating_add(16));
        if buf.capacity() < needed {
            buf.reserve(needed - buf.len());
        }
        let (res, read, _had_errors) = decoder.decode_to_string(slice, buf, last);
        if !buf.is_empty() {
            append_decoded_flat(buf, out, budget)?;
        }
        slice = &slice[read..];
        match res {
            encoding_rs::CoderResult::InputEmpty => break,
            encoding_rs::CoderResult::OutputFull => {}
        }
    }
    Ok(())
}

fn decode_8bit_piece_flat(
    slice: &[u8],
    base_fc: usize,
    ctx: &FlatDecodeCtx<'_>,
    field_stack: &mut Vec<bool>,
    out: &mut String,
) -> Result<()> {
    let mut off = 0usize;
    let mut chpx_idx = if ctx.has_non_default_cp_runs {
        find_chpx_run_start(ctx.chpx, base_fc)
    } else {
        ctx.chpx.len()
    };

    while off < slice.len() {
        let fc_now = base_fc.saturating_add(off);
        let (enc, run_end_off) = if ctx.has_non_default_cp_runs {
            next_encoding_span(
                ctx.chpx,
                &mut chpx_idx,
                fc_now,
                base_fc,
                slice.len(),
                ctx.default_enc,
            )
        } else {
            (ctx.default_enc, slice.len())
        };
        let sub = &slice[off..run_end_off];
        let mut decoder: Option<encoding_rs::Decoder> = None;
        let mut chunk_buf = String::new();
        let mut pos = 0usize;
        while pos < sub.len() {
            let scan_end = pos.saturating_add(DECODE_CHUNK_BYTES).min(sub.len());
            // Only split on C0 control bytes (< 0x20): all DBCS trail bytes are >= 0x40,
            // and 0xA0 must be decoded by `enc` before normalizing Unicode U+00A0.
            let ctrl_rel = sub[pos..scan_end].iter().position(|&b| b < 0x20);
            let seg_end = ctrl_rel.map_or(scan_end, |rel| pos + rel);
            let seg = &sub[pos..seg_end];
            let flush_decoder = ctrl_rel.is_some() || seg_end == sub.len();

            if !seg.is_empty() || (flush_decoder && decoder.is_some()) {
                if field_is_visible(field_stack) {
                    let dec = decoder.get_or_insert_with(|| enc.new_decoder());
                    decode_8bit_chunk_with_decoder(
                        dec,
                        seg,
                        flush_decoder,
                        &mut chunk_buf,
                        out,
                        ctx.budget,
                    )?;
                    if flush_decoder {
                        decoder = None;
                    }
                } else {
                    decoder = None;
                    if !seg.is_empty() && !ctx.budget.charge_raw_bytes(seg.len()) {
                        return Err(text_limit_error(ctx.budget.max_bytes()));
                    }
                }
            }

            if let Some(rel) = ctrl_rel {
                let ctrl_idx = pos + rel;
                let fc = base_fc.saturating_add(off).saturating_add(ctrl_idx) as u32;
                if !handle_flat_control(
                    u16::from(sub[ctrl_idx]),
                    fc,
                    ctx.papx,
                    field_stack,
                    out,
                    ctx.budget,
                ) {
                    return Err(text_limit_error(ctx.budget.max_bytes()));
                }
                pos = ctrl_idx + 1;
            } else {
                pos = seg_end;
            }
        }
        off = run_end_off;
    }
    Ok(())
}

fn field_is_visible(field_stack: &[bool]) -> bool {
    !field_stack.iter().any(|&in_instr| in_instr)
}

fn handle_flat_control(
    code: u16,
    fc: u32,
    papx: &[Word6PapRun],
    field_stack: &mut Vec<bool>,
    out: &mut String,
    budget: &TextBudget,
) -> bool {
    match code {
        0x13 => {
            if field_stack.len() < MAX_FIELD_DEPTH {
                field_stack.push(true);
            }
            budget.charge_raw_bytes(1)
        }
        0x14 => {
            if let Some(top) = field_stack.last_mut() {
                *top = false;
            }
            budget.charge_raw_bytes(1)
        }
        0x15 => {
            field_stack.pop();
            budget.charge_raw_bytes(1)
        }
        _ if !field_is_visible(field_stack) => budget.charge_raw_bytes(1),
        0x07 => {
            let pap = lookup_pap(papx, fc);
            let ch = if pap.in_table && !pap.row_end {
                '\t'
            } else {
                '\n'
            };
            out.push(ch);
            budget.charge_raw_bytes(1)
        }
        0x09 => {
            out.push('\t');
            budget.charge_raw_bytes(1)
        }
        0x0B..=0x0E => {
            out.push('\n');
            budget.charge_raw_bytes(1)
        }
        0x1E => {
            out.push('-');
            budget.charge_str("-")
        }
        _ => budget.charge_raw_bytes(1),
    }
}

fn text_limit_error(max_text_bytes: usize) -> Error {
    Error::PieceTable(format!(
        "extracted text exceeds limit ({max_text_bytes} bytes)"
    ))
}

/// Decode an 8-bit piece into `(char, fc)` pairs for lazy `DocModel` assembly.
fn decode_8bit_piece_chars(
    slice: &[u8],
    base_fc: usize,
    default_enc: &'static Encoding,
    chpx: &[Word6ChpRun],
    has_non_default_cp_runs: bool,
    out: &mut Vec<(char, u32)>,
) {
    let mut off = 0usize;
    let mut chpx_idx = if has_non_default_cp_runs {
        find_chpx_run_start(chpx, base_fc)
    } else {
        chpx.len()
    };

    while off < slice.len() {
        let fc_now = base_fc.saturating_add(off);
        let (enc, run_end_off) = if has_non_default_cp_runs {
            next_encoding_span(
                chpx,
                &mut chpx_idx,
                fc_now,
                base_fc,
                slice.len(),
                default_enc,
            )
        } else {
            (default_enc, slice.len())
        };
        let sub = &slice[off..run_end_off];
        let mut text_start = 0usize;
        for (j, &b) in sub.iter().enumerate() {
            if b < 0x20 {
                if j > text_start {
                    let span_fc = base_fc.saturating_add(off).saturating_add(text_start) as u32;
                    let decoded = enc.decode(&sub[text_start..j]).0;
                    for (ci, ch) in decoded.chars().enumerate() {
                        out.push((ch, span_fc.saturating_add(ci as u32)));
                    }
                }
                let ctrl_fc = base_fc.saturating_add(off).saturating_add(j) as u32;
                out.push((char::from(b), ctrl_fc));
                text_start = j + 1;
            }
        }
        if text_start < sub.len() {
            let span_fc = base_fc.saturating_add(off).saturating_add(text_start) as u32;
            let decoded = enc.decode(&sub[text_start..]).0;
            for (ci, ch) in decoded.chars().enumerate() {
                out.push((ch, span_fc.saturating_add(ci as u32)));
            }
        }
        off = run_end_off;
    }
}

fn find_chpx_run_start(chpx: &[Word6ChpRun], fc: usize) -> usize {
    chpx.partition_point(|run| (run.fc_end as usize) <= fc)
}

fn next_encoding_span(
    chpx: &[Word6ChpRun],
    chpx_idx: &mut usize,
    fc_now: usize,
    base_fc: usize,
    slice_len: usize,
    default_enc: &'static Encoding,
) -> (&'static Encoding, usize) {
    while *chpx_idx < chpx.len() && (chpx[*chpx_idx].fc_end as usize) <= fc_now {
        *chpx_idx += 1;
    }
    let slice_end_fc = base_fc.saturating_add(slice_len);
    let Some(run) = chpx.get(*chpx_idx) else {
        return (default_enc, slice_len);
    };
    let run_start = run.fc_start as usize;
    let run_end = run.fc_end as usize;
    let cur_off = fc_now.saturating_sub(base_fc);
    if run_start > fc_now {
        let end_fc = run_start.min(slice_end_fc);
        let end_off = end_fc.saturating_sub(base_fc).min(slice_len);
        let next_off = end_off.max(cur_off.saturating_add(1)).min(slice_len);
        return (default_enc, next_off);
    }
    let enc = run
        .codepage
        .map(text::encoding_for_codepage)
        .unwrap_or(default_enc);
    let end_fc = run_end.min(slice_end_fc);
    let end_off = end_fc.saturating_sub(base_fc).min(slice_len);
    let next_off = end_off.max(cur_off.saturating_add(1)).min(slice_len);
    (enc, next_off)
}

/// Active field frame while assembling a `DocModel` region.
#[derive(Debug, Clone)]
struct FieldFrame {
    in_instruction: bool,
    instruction: String,
    role: FieldRole,
}

fn assemble_region_blocks(
    units: &[(char, u32)],
    chpx: &[Word6ChpRun],
    papx: &[Word6PapRun],
    fonts: &[Word6Font],
    blocks: &mut Vec<Block>,
    total_cells: &mut usize,
) {
    let mut field_stack: Vec<FieldFrame> = Vec::new();
    let mut cur_runs: Vec<Run> = Vec::new();
    let mut cur_table_rows: Vec<Row> = Vec::new();
    let mut cur_row_cells: Vec<Cell> = Vec::new();
    let mut cur_cell_blocks: Vec<Block> = Vec::new();

    let flush_table = |blocks: &mut Vec<Block>,
                       rows: &mut Vec<Row>,
                       row_cells: &mut Vec<Cell>,
                       cell_blocks: &mut Vec<Block>| {
        if !cell_blocks.is_empty() {
            row_cells.push(Cell {
                blocks: std::mem::take(cell_blocks),
                ..Cell::default()
            });
        }
        if !row_cells.is_empty() {
            rows.push(Row {
                cells: std::mem::take(row_cells),
            });
        }
        if !rows.is_empty() {
            blocks.push(Block::Table(Table {
                rows: std::mem::take(rows),
                ..Table::default()
            }));
        }
    };

    for &(ch, fc) in units {
        match ch {
            '\u{0013}' => {
                if field_stack.len() < MAX_FIELD_DEPTH {
                    field_stack.push(FieldFrame {
                        in_instruction: true,
                        instruction: String::new(),
                        role: FieldRole::None,
                    });
                }
                continue;
            }
            '\u{0014}' => {
                if let Some(frame) = field_stack.last_mut() {
                    if frame.in_instruction {
                        frame.in_instruction = false;
                        let normalized = normalize_field_instruction(&frame.instruction);
                        frame.role = if let Some(url) = hyperlink_field_target(&normalized) {
                            FieldRole::Hyperlink { url }
                        } else if !normalized.is_empty() {
                            FieldRole::Simple {
                                instruction: normalized,
                            }
                        } else {
                            FieldRole::Other
                        };
                    }
                }
                continue;
            }
            '\u{0015}' => {
                field_stack.pop();
                continue;
            }
            _ => {}
        }

        if let Some(top) = field_stack.iter_mut().rev().find(|f| f.in_instruction) {
            if top.instruction.len() < 4096 && !ch.is_control() {
                top.instruction.push(ch);
            }
            continue;
        }

        match ch {
            '\r' => {
                let pap = lookup_pap(papx, fc);
                let para = make_paragraph(std::mem::take(&mut cur_runs), pap);
                if pap.in_table {
                    if !para.is_blank() {
                        cur_cell_blocks.push(Block::Paragraph(para));
                    }
                } else {
                    flush_table(
                        blocks,
                        &mut cur_table_rows,
                        &mut cur_row_cells,
                        &mut cur_cell_blocks,
                    );
                    if !para.is_blank() {
                        blocks.push(Block::Paragraph(para));
                    }
                }
            }
            '\u{0007}' => {
                let pap = lookup_pap(papx, fc);
                let para = make_paragraph(std::mem::take(&mut cur_runs), pap);
                if pap.in_table && pap.row_end {
                    if !para.is_blank() {
                        cur_cell_blocks.push(Block::Paragraph(para));
                    }
                    if !cur_cell_blocks.is_empty()
                        && cur_row_cells.len() < MAX_TABLE_COLS
                        && *total_cells < MAX_TABLE_CELLS
                    {
                        cur_row_cells.push(Cell {
                            blocks: std::mem::take(&mut cur_cell_blocks),
                            ..Cell::default()
                        });
                        *total_cells = total_cells.saturating_add(1);
                    }
                    if !cur_row_cells.is_empty() {
                        cur_table_rows.push(Row {
                            cells: std::mem::take(&mut cur_row_cells),
                        });
                    }
                } else if pap.in_table {
                    if !para.is_blank() {
                        cur_cell_blocks.push(Block::Paragraph(para));
                    }
                    if cur_row_cells.len() < MAX_TABLE_COLS && *total_cells < MAX_TABLE_CELLS {
                        let cell_content = if cur_cell_blocks.is_empty() {
                            vec![Block::Paragraph(Paragraph::default())]
                        } else {
                            std::mem::take(&mut cur_cell_blocks)
                        };
                        cur_row_cells.push(Cell {
                            blocks: cell_content,
                            ..Cell::default()
                        });
                        *total_cells = total_cells.saturating_add(1);
                    } else {
                        cur_cell_blocks.clear();
                    }
                } else {
                    flush_table(
                        blocks,
                        &mut cur_table_rows,
                        &mut cur_row_cells,
                        &mut cur_cell_blocks,
                    );
                    if !para.is_blank() {
                        blocks.push(Block::Paragraph(para));
                    }
                }
            }
            '\u{000C}' => {
                let pap = lookup_pap(papx, fc);
                let para = make_paragraph(std::mem::take(&mut cur_runs), pap);
                flush_table(
                    blocks,
                    &mut cur_table_rows,
                    &mut cur_row_cells,
                    &mut cur_cell_blocks,
                );
                if !para.is_blank() {
                    blocks.push(Block::Paragraph(para));
                }
                blocks.push(Block::PageBreak);
            }
            '\u{000B}' => {
                push_char_run(&mut cur_runs, '\n', fc, chpx, fonts, &field_stack);
            }
            '\u{001E}' => {
                push_char_run(&mut cur_runs, '-', fc, chpx, fonts, &field_stack);
            }
            '\u{00A0}' => {
                push_char_run(&mut cur_runs, ' ', fc, chpx, fonts, &field_stack);
            }
            '\t' => {
                push_char_run(&mut cur_runs, '\t', fc, chpx, fonts, &field_stack);
            }
            c if (c as u32) < 0x20 => {}
            c => {
                push_char_run(&mut cur_runs, c, fc, chpx, fonts, &field_stack);
            }
        }
    }

    if !cur_runs.is_empty() {
        let para = make_paragraph(cur_runs, Word6Pap::default());
        if !para.is_blank() {
            if !cur_table_rows.is_empty() || !cur_row_cells.is_empty() {
                cur_cell_blocks.push(Block::Paragraph(para));
            } else {
                blocks.push(Block::Paragraph(para));
            }
        }
    }
    flush_table(
        blocks,
        &mut cur_table_rows,
        &mut cur_row_cells,
        &mut cur_cell_blocks,
    );
}

fn push_char_run(
    runs: &mut Vec<Run>,
    ch: char,
    fc: u32,
    chpx: &[Word6ChpRun],
    fonts: &[Word6Font],
    field_stack: &[FieldFrame],
) {
    let chp = lookup_chp(chpx, fc);
    let props = chp_to_char_props(chp, fonts);
    let field = field_stack
        .iter()
        .rev()
        .find(|f| !f.in_instruction && f.role != FieldRole::None)
        .map_or(FieldRole::None, |f| f.role.clone());

    if let Some(last) = runs.last_mut() {
        if last.props == props && last.field == field {
            last.text.push(ch);
            return;
        }
    }
    let mut text = String::new();
    text.push(ch);
    runs.push(Run {
        text,
        props,
        field,
        ..Run::default()
    });
}

fn make_paragraph(runs: Vec<Run>, pap: Word6Pap) -> Paragraph {
    Paragraph {
        props: ParaProps {
            align: pap.align,
            page_break_before: pap.page_break_before,
            ..ParaProps::default()
        },
        runs,
    }
}

fn chp_to_char_props(chp: Word6Chp, fonts: &[Word6Font]) -> CharProps {
    let font = chp
        .ftc
        .and_then(|idx| fonts.get(usize::from(idx)))
        .filter(|f| !f.name.is_empty())
        .map(|f| f.name.clone());
    CharProps {
        bold: chp.bold,
        italic: chp.italic,
        underline: chp.underline,
        strike: chp.strike,
        hidden: chp.hidden,
        font,
        size_half_pt: chp.size_half_pt,
        color: chp.color,
        highlight: None,
        vert_align: chp.vert_align,
        small_caps: chp.small_caps,
        caps: chp.caps,
        rtl: false,
    }
}

fn lookup_chp(chpx: &[Word6ChpRun], fc: u32) -> Word6Chp {
    let idx = chpx.partition_point(|r| r.fc_end <= fc);
    match chpx.get(idx) {
        Some(run) if fc >= run.fc_start && fc < run.fc_end => run.chp,
        _ => Word6Chp::default(),
    }
}

fn lookup_pap(papx: &[Word6PapRun], fc: u32) -> Word6Pap {
    let idx = papx.partition_point(|r| r.fc_end <= fc);
    match papx.get(idx) {
        Some(run) if fc >= run.fc_start && fc < run.fc_end => run.pap,
        _ => Word6Pap::default(),
    }
}

fn count_blocks_chars(blocks: &[Block]) -> usize {
    let mut total = 0usize;
    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                for run in &p.runs {
                    total = total.saturating_add(run.text.chars().count());
                }
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for cell in &row.cells {
                        total = total.saturating_add(count_blocks_chars(&cell.blocks));
                    }
                }
            }
            Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
        }
    }
    total
}

fn compute_stats(blocks: &[Block]) -> Stats {
    let mut stats = Stats::default();
    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                stats.paragraphs = stats.paragraphs.saturating_add(1);
                for run in &p.runs {
                    stats.text_chars = stats.text_chars.saturating_add(run.text.chars().count());
                }
            }
            Block::Table(t) => {
                stats.tables = stats.tables.saturating_add(1);
                for row in &t.rows {
                    for cell in &row.cells {
                        let sub = compute_stats(&cell.blocks);
                        stats.paragraphs = stats.paragraphs.saturating_add(sub.paragraphs);
                        stats.text_chars = stats.text_chars.saturating_add(sub.text_chars);
                    }
                }
            }
            Block::Image(_) => {
                stats.figures = stats.figures.saturating_add(1);
            }
            Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
        }
    }
    stats
}

/// Map a Windows `lid` (LCID) to its ANSI codepage.
pub(crate) fn lid_to_codepage(lid: u16) -> u16 {
    match lid & 0x03FF {
        0x12 => 949,                                            // Korean
        0x11 => 932,                                            // Japanese
        0x04 if matches!(lid, 0x0404 | 0x0C04 | 0x1404) => 950, // Chinese (Traditional)
        0x04 => 936,                                            // Chinese (Simplified)
        0x05 | 0x0E | 0x15 | 0x18 | 0x1B | 0x24 => 1250,        // Central European
        0x19 | 0x02 | 0x22 | 0x23 | 0x1A => 1251,               // Cyrillic
        0x08 => 1253,                                           // Greek
        0x1F => 1254,                                           // Turkish
        0x0D => 1255,                                           // Hebrew
        0x01 => 1256,                                           // Arabic
        0x25..=0x27 => 1257,                                    // Baltic
        0x1E => 874,                                            // Thai
        0x2A => 1258,                                           // Vietnamese
        _ => 1252,                                              // Western
    }
}

/// Map a Windows GDI font charset byte (`FFN.chs`) to its ANSI codepage.
fn charset_to_codepage(chs: u8) -> Option<u16> {
    match chs {
        128 => Some(932),  // SHIFTJIS_CHARSET
        129 => Some(949),  // HANGEUL_CHARSET
        134 => Some(936),  // GB2312_CHARSET
        136 => Some(950),  // CHINESEBIG5_CHARSET
        161 => Some(1253), // GREEK_CHARSET
        162 => Some(1254), // TURKISH_CHARSET
        163 => Some(1258), // VIETNAMESE_CHARSET
        177 => Some(1255), // HEBREW_CHARSET
        178 => Some(1256), // ARABIC_CHARSET
        186 => Some(1257), // BALTIC_CHARSET
        204 => Some(1251), // RUSSIAN_CHARSET
        222 => Some(874),  // THAI_CHARSET
        238 => Some(1250), // EASTEUROPE_CHARSET
        _ => None,
    }
}

fn resolve_default_codepage(chse: u16, lid: u16, summary_cp: Option<u16>) -> u16 {
    if chse == 256 {
        return 10000; // Mac Roman
    }
    let from_lid = lid_to_codepage(lid);
    if from_lid != 1252 {
        return from_lid;
    }
    if let Some(cp) = summary_cp {
        return cp;
    }
    1252
}

/// Read `PID_CODEPAGE` (property id 1, `VT_I2`) from an OLE `\x05SummaryInformation` stream.
fn read_summary_codepage(buf: &[u8]) -> Option<u16> {
    if buf.len() < 48 {
        return None;
    }
    let num_sections = u32le(buf, 24)?;
    if num_sections == 0 {
        return None;
    }
    let sec_off = u32le(buf, 44)? as usize;
    let num_props = u32le(buf, sec_off.checked_add(4)?)? as usize;
    let count = num_props.min(128);
    let table_start = sec_off.checked_add(8)?;
    for i in 0..count {
        let entry_off = table_start.checked_add(i.checked_mul(8)?)?;
        let pid = u32le(buf, entry_off)?;
        if pid == 1 {
            let prop_rel = u32le(buf, entry_off.checked_add(4)?)? as usize;
            let prop_off = sec_off.checked_add(prop_rel)?;
            let vt = u32le(buf, prop_off)?;
            if vt == 2 {
                let raw = u16le(buf, prop_off.checked_add(4)?)?;
                return match raw {
                    874 | 932 | 936 | 949 | 950 | 1250..=1258 | 10000 => Some(raw),
                    _ => None,
                };
            }
        }
    }
    None
}

/// Parse Word 6.0 / Word 95 `Sttbfffn` font table from `WordDocument`.
fn parse_word6_ffn(word: &[u8], fc: usize, lcb: usize) -> Vec<Word6Font> {
    let mut fonts = Vec::new();
    let Some(end) = fc.checked_add(lcb) else {
        return fonts;
    };
    let Some(buf) = word.get(fc..end) else {
        return fonts;
    };
    if buf.len() < 4 {
        return fonts;
    }
    // First 2 bytes are the byte length of the table (cbSttbfffn).
    let mut pos = 2usize;
    while pos < buf.len() && fonts.len() < MAX_FONTS {
        let cb = usize::from(buf[pos]);
        if cb == 0 {
            break;
        }
        let Some(entry_end) = pos.checked_add(1).and_then(|s| s.checked_add(cb)) else {
            break;
        };
        let Some(entry) = buf.get(pos + 1..entry_end) else {
            break;
        };
        // Word 6/95 FFN: [0] prq/fTrueType/ff, [1..3] wWeight, [3] chs, [4] ixchSzAlt, [5..] szFfn (NUL-terminated ANSI)
        if entry.len() >= 5 {
            let chs = entry[3];
            let name_bytes = &entry[5..];
            let nul_pos = name_bytes
                .iter()
                .position(|&b| b == 0)
                .unwrap_or(name_bytes.len());
            let enc = charset_to_codepage(chs)
                .map(text::encoding_for_codepage)
                .unwrap_or(encoding_rs::WINDOWS_1252);
            let name = enc.decode(&name_bytes[..nul_pos]).0.into_owned();
            fonts.push(Word6Font { name, chs });
        }
        pos = entry_end;
    }
    fonts
}

/// Parse Word 6.0 / Word 95 `PlcfbteChpx` (2-byte page numbers) and its 512-byte CHPX FKPs.
fn parse_word6_chpx(word: &[u8], fc: usize, lcb: usize, fonts: &[Word6Font]) -> Vec<Word6ChpRun> {
    let mut runs = Vec::new();
    let Some(end) = fc.checked_add(lcb) else {
        return runs;
    };
    let Some(plc) = word.get(fc..end) else {
        return runs;
    };
    // (n + 1) * 4 + n * 2 = 6n + 4
    if plc.len() < 10 || !(plc.len() - 4).is_multiple_of(6) {
        return runs;
    }
    let n_fkp = (plc.len() - 4) / 6;
    let pn_base = (n_fkp + 1) * 4;
    // Deduplicate 16-bit FKP page numbers (8 KiB stack bitset for all 65,536 pages) so a
    // crafted Plcfbte* table repeating one `pn` thousands of times cannot amplify memory.
    let mut visited = [0u64; 1024];

    for k in 0..n_fkp.min(MAX_FKP_ENTRIES) {
        if runs.len() >= MAX_FKP_ENTRIES {
            break;
        }
        let Some(pn) = u16le(plc, pn_base + k * 2) else {
            break;
        };
        let word_idx = usize::from(pn >> 6);
        let bit = 1u64 << (pn & 63);
        if (visited[word_idx] & bit) != 0 {
            continue;
        }
        visited[word_idx] |= bit;
        let fkp_off = usize::from(pn).saturating_mul(FKP_SIZE);
        let Some(fkp) = word.get(fkp_off..fkp_off.saturating_add(FKP_SIZE)) else {
            continue;
        };
        let crun = usize::from(fkp[FKP_SIZE - 1]);
        let rgb_base = (crun + 1).saturating_mul(4);
        if rgb_base.saturating_add(crun) > FKP_SIZE - 1 {
            continue;
        }
        for r in 0..crun {
            if runs.len() >= MAX_FKP_ENTRIES {
                break;
            }
            let Some(fc_start) = u32le(fkp, r * 4) else {
                break;
            };
            let Some(fc_end) = u32le(fkp, (r + 1) * 4) else {
                break;
            };
            if fc_end <= fc_start {
                continue;
            }
            let b_off = usize::from(fkp[rgb_base + r]);
            if b_off == 0 {
                continue;
            }
            let off = b_off * 2;
            if off >= FKP_SIZE - 1 {
                continue;
            }
            let cb = usize::from(fkp[off]);
            let grp_end = off.saturating_add(1).saturating_add(cb).min(FKP_SIZE - 1);
            let Some(grpprl) = fkp.get(off + 1..grp_end) else {
                continue;
            };
            let chp = parse_word6_chpx_grpprl(grpprl);
            let codepage = chp
                .ftc
                .and_then(|idx| fonts.get(usize::from(idx)))
                .and_then(|f| charset_to_codepage(f.chs))
                .or_else(|| chp.lid.map(lid_to_codepage).filter(|&cp| cp != 1252));
            runs.push(Word6ChpRun {
                fc_start,
                fc_end,
                chp,
                codepage,
            });
        }
    }
    runs.sort_by_key(|r| (r.fc_start, r.fc_end));
    runs
}

fn parse_word6_chpx_grpprl(grpprl: &[u8]) -> Word6Chp {
    let mut chp = Word6Chp::default();
    let mut pos = 0usize;
    while pos < grpprl.len() {
        let op = grpprl[pos];
        let Some(total_len) = ww6_sprm_len(op, grpprl, pos) else {
            break;
        };
        let operand = &grpprl[pos + 1..pos + total_len];
        match op {
            83 => chp = Word6Chp::default(), // sprmCPlain
            85 => {
                if let Some(&v) = operand.first() {
                    chp.bold = (v & 0x01) != 0;
                }
            }
            86 => {
                if let Some(&v) = operand.first() {
                    chp.italic = (v & 0x01) != 0;
                }
            }
            87 => {
                if let Some(&v) = operand.first() {
                    chp.strike = (v & 0x01) != 0;
                }
            }
            90 => {
                if let Some(&v) = operand.first() {
                    chp.small_caps = (v & 0x01) != 0;
                }
            }
            91 => {
                if let Some(&v) = operand.first() {
                    chp.caps = (v & 0x01) != 0;
                }
            }
            92 => {
                if let Some(&v) = operand.first() {
                    chp.hidden = (v & 0x01) != 0;
                }
            }
            93 => {
                if let Some(ftc) = u16le(operand, 0) {
                    chp.ftc = Some(ftc);
                }
            }
            94 => {
                if let Some(&v) = operand.first() {
                    chp.underline = v != 0;
                }
            }
            97 => {
                if let Some(lid) = u16le(operand, 0) {
                    chp.lid = Some(lid);
                }
            }
            98 => {
                if let Some(&ico) = operand.first() {
                    chp.color = ico_color(ico);
                }
            }
            99 => {
                if let Some(hps) = u16le(operand, 0) {
                    if hps > 0 {
                        chp.size_half_pt = Some(hps);
                    }
                }
            }
            104 => {
                if let Some(&iss) = operand.first() {
                    chp.vert_align = match iss {
                        1 => VertAlign::Super,
                        2 => VertAlign::Sub,
                        _ => VertAlign::Baseline,
                    };
                }
            }
            _ => {}
        }
        pos += total_len;
    }
    chp
}

/// Parse Word 6.0 / Word 95 `PlcfbtePapx` (2-byte page numbers, 7-byte `BxPap`) and its 512-byte PAPX FKPs.
fn parse_word6_papx(word: &[u8], fc: usize, lcb: usize) -> Vec<Word6PapRun> {
    let mut runs = Vec::new();
    let Some(end) = fc.checked_add(lcb) else {
        return runs;
    };
    let Some(plc) = word.get(fc..end) else {
        return runs;
    };
    if plc.len() < 10 || !(plc.len() - 4).is_multiple_of(6) {
        return runs;
    }
    let n_fkp = (plc.len() - 4) / 6;
    let pn_base = (n_fkp + 1) * 4;
    // Deduplicate 16-bit FKP page numbers (8 KiB stack bitset for all 65,536 pages) so a
    // crafted Plcfbte* table repeating one `pn` thousands of times cannot amplify memory.
    let mut visited = [0u64; 1024];

    for k in 0..n_fkp.min(MAX_FKP_ENTRIES) {
        if runs.len() >= MAX_FKP_ENTRIES {
            break;
        }
        let Some(pn) = u16le(plc, pn_base + k * 2) else {
            break;
        };
        let word_idx = usize::from(pn >> 6);
        let bit = 1u64 << (pn & 63);
        if (visited[word_idx] & bit) != 0 {
            continue;
        }
        visited[word_idx] |= bit;
        let fkp_off = usize::from(pn).saturating_mul(FKP_SIZE);
        let Some(fkp) = word.get(fkp_off..fkp_off.saturating_add(FKP_SIZE)) else {
            continue;
        };
        let crun = usize::from(fkp[FKP_SIZE - 1]);
        let bx_base = (crun + 1).saturating_mul(4);
        if bx_base.saturating_add(crun.saturating_mul(7)) > FKP_SIZE - 1 {
            continue;
        }
        for r in 0..crun {
            if runs.len() >= MAX_FKP_ENTRIES {
                break;
            }
            let Some(fc_start) = u32le(fkp, r * 4) else {
                break;
            };
            let Some(fc_end) = u32le(fkp, (r + 1) * 4) else {
                break;
            };
            if fc_end <= fc_start {
                continue;
            }
            let b_off = usize::from(fkp[bx_base + r * 7]);
            if b_off == 0 {
                continue;
            }
            let off = b_off * 2;
            if off >= FKP_SIZE - 1 {
                continue;
            }
            let cw = usize::from(fkp[off]);
            // Unlike Word 97+ `PapxInFkp` (where `cb * 2 - 1` excludes the count byte),
            // Word 6.0 / Word 95 `cw` counts 2-byte words of `istd + grpprl` directly
            // (verified against Apache POI `Bug60942.doc` and `Bug49933.doc`, where `cw=2`
            // stores 4 payload bytes `00 00 18 01` followed by a 0x00 alignment pad).
            let (data_start, byte_len) = if cw == 0 {
                let Some(&cw2) = fkp.get(off + 1) else {
                    continue;
                };
                (off + 2, usize::from(cw2) * 2)
            } else {
                (off + 1, cw * 2)
            };
            let data_end = data_start.saturating_add(byte_len).min(FKP_SIZE - 1);
            let Some(papx_bytes) = fkp.get(data_start..data_end) else {
                continue;
            };
            // First 2 bytes are istd; remaining bytes are the Word 6/95 PAPX grpprl.
            let Some(grpprl) = papx_bytes.get(2..) else {
                continue;
            };
            let pap = parse_word6_papx_grpprl(grpprl);
            runs.push(Word6PapRun {
                fc_start,
                fc_end,
                pap,
            });
        }
    }
    runs.sort_by_key(|r| (r.fc_start, r.fc_end));
    runs
}

fn parse_word6_papx_grpprl(grpprl: &[u8]) -> Word6Pap {
    let mut pap = Word6Pap::default();
    let mut pos = 0usize;
    while pos < grpprl.len() {
        let op = grpprl[pos];
        if op == 0 {
            break;
        }
        let Some(total_len) = ww6_sprm_len(op, grpprl, pos) else {
            break;
        };
        let operand = &grpprl[pos + 1..pos + total_len];
        match op {
            5 => {
                if let Some(&jc) = operand.first() {
                    pap.align = match jc {
                        1 => Align::Center,
                        2 => Align::Right,
                        3 => Align::Justify,
                        _ => Align::Left,
                    };
                }
            }
            9 => {
                if let Some(&v) = operand.first() {
                    pap.page_break_before = v != 0;
                }
            }
            24 => {
                if let Some(&v) = operand.first() {
                    pap.in_table = v != 0;
                }
            }
            25 => {
                if let Some(&v) = operand.first() {
                    pap.row_end = v != 0;
                }
            }
            _ => {}
        }
        pos += total_len;
    }
    pap
}

/// Total byte length (including the 1-byte opcode) of one Word 6.0 / Word 95 SPRM.
fn ww6_sprm_len(op: u8, buf: &[u8], pos: usize) -> Option<usize> {
    let rem = buf.len().checked_sub(pos)?;
    if rem < 1 {
        return None;
    }
    let fixed_operand: Option<usize> = match op {
        83 => Some(0),
        4..=11
        | 13
        | 14
        | 24
        | 25
        | 29
        | 37
        | 44
        | 50
        | 51
        | 65..=67
        | 71
        | 75
        | 85..=92
        | 94
        | 98
        | 100
        | 102
        | 104
        | 117
        | 118
        | 185
        | 186 => Some(1),
        2
        | 16..=19
        | 21
        | 22
        | 26..=28
        | 30..=36
        | 38..=43
        | 45..=49
        | 69
        | 72
        | 80
        | 93
        | 96
        | 97
        | 99
        | 101
        | 107
        | 109..=113
        | 182..=184
        | 189
        | 195
        | 197
        | 198 => Some(2),
        73 | 95 => Some(3),
        20 | 70 | 192 | 194 | 196 | 200 => Some(4),
        193 | 199 => Some(5),
        187 => Some(12),
        _ => None,
    };
    if let Some(op_len) = fixed_operand {
        let total = 1usize.checked_add(op_len)?;
        return (total <= rem).then_some(total);
    }
    match op {
        3 | 12 | 15 | 52 | 68 | 74 | 81 | 82 | 103 | 105 | 106 | 108 | 191 => {
            let cb = usize::from(*buf.get(pos + 1)?);
            let total = 2usize.checked_add(cb)?;
            (total <= rem).then_some(total)
        }
        23 => {
            // sprmPChgTabs: cb == 255 uses the extended delete/add count form.
            let cb = usize::from(*buf.get(pos + 1)?);
            if cb == 255 {
                let ndel = usize::from(*buf.get(pos + 2)?);
                let add_off = pos.checked_add(3)?.checked_add(ndel.checked_mul(4)?)?;
                let nadd = usize::from(*buf.get(add_off)?);
                let end = add_off.checked_add(1)?.checked_add(nadd.checked_mul(3)?)?;
                (end <= buf.len()).then_some(end - pos)
            } else {
                let total = 2usize.checked_add(cb)?;
                (total <= rem).then_some(total)
            }
        }
        188 | 190 => {
            // sprmTDefTable10 / sprmTDefTable: 2-byte length word.
            let cb = usize::from(u16le(buf, pos + 1)?);
            let total_plus_two = 2usize.checked_add(cb)?;
            if total_plus_two <= rem {
                Some(total_plus_two)
            } else {
                let total_plus_one = 1usize.checked_add(cb)?;
                (total_plus_one <= rem).then_some(total_plus_one)
            }
        }
        _ => None,
    }
}
