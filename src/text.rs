//! Piece decoding, control-mark handling, and line normalization.

use encoding_rs::{
    Encoding, BIG5, EUC_KR, GBK, MACINTOSH, SHIFT_JIS, WINDOWS_1250, WINDOWS_1251, WINDOWS_1252,
    WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256, WINDOWS_1257, WINDOWS_1258,
    WINDOWS_874,
};

use crate::assemble::LegacySymbols;
use crate::clx::Piece;
use crate::list::Numberer;
use crate::papx::PapxTable;

/// Map a Windows ANSI codepage number to its `encoding_rs` codec. Used to
/// decode compressed (8-bit) pieces in the document's language codepage rather
/// than blindly as cp1252.
pub(crate) fn encoding_for_codepage(cp: u16) -> &'static Encoding {
    match cp {
        949 => EUC_KR, // Windows-949 / UHC (covers all 11,172 Hangul)
        932 => SHIFT_JIS,
        936 => GBK,
        950 => BIG5,
        1250 => WINDOWS_1250,
        1251 => WINDOWS_1251,
        1253 => WINDOWS_1253,
        1254 => WINDOWS_1254,
        1255 => WINDOWS_1255,
        1256 => WINDOWS_1256,
        1257 => WINDOWS_1257,
        874 => WINDOWS_874,
        1258 => WINDOWS_1258,
        10000 => MACINTOSH,
        _ => WINDOWS_1252,
    }
}

/// Output of [`decode_pieces`]: a CP-aligned stream (`raw`, for sub-document
/// slicing) and the full render (`labeled`, with reconstructed list autonumbers).
pub(crate) struct Decoded {
    /// Decoded char stream aligned 1:1 with Word's CP space (no generated text).
    pub raw: String,
    /// Same stream plus reconstructed list-autonumber prefixes (e.g. `1.\t`).
    pub labeled: String,
}

/// Decode every piece (in CP order) into the document's char stream.
///
/// Uncompressed pieces are UTF-16LE (Korean body text); `fCompressed` pieces are
/// 8-bit in the document's ANSI codepage (`enc`). Paragraph/cell marks are
/// resolved against `papx`: table cell marks (`0x07`) become a tab between cells
/// and a newline at the row terminator; each list paragraph gets its computed
/// autonumber (`numberer`) prefixed — in `labeled` only, so `raw` stays aligned
/// with Word's CP counts for sub-document slicing. Symbols become the Unicode character
/// they show.
#[cfg(test)]
pub(crate) fn decode_pieces(
    word: &[u8],
    pieces: &[Piece],
    enc: &'static Encoding,
    papx: &PapxTable,
    numberer: &mut Numberer<'_>,
) -> Decoded {
    decode_pieces_with_limit(
        word,
        pieces,
        enc,
        papx,
        numberer,
        &LegacySymbols {
            chpx: &crate::chpx::ChpxTable::default(),
            prm1_patches: &[],
            fonts: &[],
        },
        crate::limits::DEFAULT_MAX_TEXT_BYTES,
    )
    .0
}

/// Like [`decode_pieces`], stopping early and returning `true` when the visible
/// text clearly exceeds `max_text_bytes`. Callers still check the exact byte
/// length after [`finalize`] for boundary accuracy.
pub(crate) fn decode_pieces_with_limit(
    word: &[u8],
    pieces: &[Piece],
    enc: &'static Encoding,
    papx: &PapxTable,
    numberer: &mut Numberer<'_>,
    symbols: &LegacySymbols<'_>,
    max_text_bytes: usize,
) -> (Decoded, bool) {
    let mut d = Decoded {
        raw: String::new(),
        labeled: String::new(),
    };
    let mut para_start = 0usize; // byte index in `labeled` of the current paragraph
    let mut visible_non_ws = 0usize;
    let raw_ceiling = max_text_bytes.saturating_mul(4).saturating_add(64 << 10);

    // Bound cumulative decoded bytes: valid pieces partition the stream (total ≤ word.len()),
    // but a crafted table with overlapping pieces re-decodes it per piece — O(pieces × word.len())
    // memory/CPU. The per-piece `.min(word.len())` clamp can't catch overlap, so stop at a budget.
    let budget = word.len().saturating_add(16);
    let mut consumed = 0usize;
    for p in pieces {
        if p.cch == 0 {
            continue;
        }
        if consumed >= budget {
            break;
        }
        if p.compressed {
            let end = p.fc.saturating_add(p.cch).min(word.len());
            let Some(slice) = word.get(p.fc..end) else {
                continue;
            };
            consumed = consumed.saturating_add(slice.len());
            let mut buf: Vec<u8> = Vec::new();
            for (j, &b) in slice.iter().enumerate() {
                if b == 0x07 || b == 0x0D {
                    flush_bytes(&mut d, &mut buf, enc, &mut visible_non_ws);
                    emit_mark(
                        &mut d,
                        &mut para_start,
                        papx,
                        numberer,
                        (p.fc + j) as u32,
                        b,
                    );
                    if visible_non_ws > max_text_bytes || d.labeled.len() > raw_ceiling {
                        return (d, true);
                    }
                } else if let Some(ch) =
                    symbols.char_at(u16::from(b), (p.fc.saturating_add(j)) as u32, p.prm)
                {
                    flush_bytes(&mut d, &mut buf, enc, &mut visible_non_ws);
                    push_text(&mut d, ch.encode_utf8(&mut [0; 4]), &mut visible_non_ws);
                } else {
                    buf.push(b);
                }
            }
            flush_bytes(&mut d, &mut buf, enc, &mut visible_non_ws);
            if visible_non_ws > max_text_bytes || d.labeled.len() > raw_ceiling {
                return (d, true);
            }
        } else {
            let byte_len = p.cch.saturating_mul(2);
            let end = p.fc.saturating_add(byte_len).min(word.len());
            let Some(slice) = word.get(p.fc..end) else {
                continue;
            };
            consumed = consumed.saturating_add(slice.len());
            let mut buf: Vec<u16> = Vec::new();
            for (i, c) in slice.chunks_exact(2).enumerate() {
                let u = u16::from_le_bytes([c[0], c[1]]);
                if u == 0x0007 || u == 0x000D {
                    flush_units(&mut d, &mut buf, &mut visible_non_ws);
                    emit_mark(
                        &mut d,
                        &mut para_start,
                        papx,
                        numberer,
                        (p.fc + i * 2) as u32,
                        u as u8,
                    );
                    if visible_non_ws > max_text_bytes || d.labeled.len() > raw_ceiling {
                        return (d, true);
                    }
                } else if let Some(ch) =
                    symbols.char_at(u, (p.fc.saturating_add(i * 2)) as u32, p.prm)
                {
                    buf.extend_from_slice(ch.encode_utf16(&mut [0; 2]));
                } else {
                    buf.push(u);
                }
            }
            flush_units(&mut d, &mut buf, &mut visible_non_ws);
            if visible_non_ws > max_text_bytes || d.labeled.len() > raw_ceiling {
                return (d, true);
            }
        }
    }
    (d, false)
}

fn count_visible_non_ws(s: &str) -> usize {
    let mut n = 0usize;
    for ch in s.chars() {
        if !ch.is_whitespace() && !ch.is_control() {
            n = n.saturating_add(ch.len_utf8());
        }
    }
    n
}

fn push_text(d: &mut Decoded, s: &str, visible_non_ws: &mut usize) {
    *visible_non_ws = visible_non_ws.saturating_add(count_visible_non_ws(s));
    d.raw.push_str(s);
    d.labeled.push_str(s);
}

fn flush_bytes(
    d: &mut Decoded,
    buf: &mut Vec<u8>,
    enc: &'static Encoding,
    visible_non_ws: &mut usize,
) {
    if !buf.is_empty() {
        push_text(d, &enc.decode(buf).0, visible_non_ws);
        buf.clear();
    }
}

fn flush_units(d: &mut Decoded, buf: &mut Vec<u16>, visible_non_ws: &mut usize) {
    if !buf.is_empty() {
        push_text(d, &String::from_utf16_lossy(buf), visible_non_ws);
        buf.clear();
    }
}

/// Handle a paragraph-ending mark (`0x0D` paragraph or `0x07` cell): prefix the
/// list autonumber (into `labeled`), then emit the separator char (tab between
/// table cells, newline otherwise).
fn emit_mark(
    d: &mut Decoded,
    para_start: &mut usize,
    papx: &PapxTable,
    numberer: &mut Numberer<'_>,
    fc: u32,
    mark: u8,
) {
    if !numberer.is_empty() {
        let (ilfo, ilvl) = papx.list_at(fc);
        if ilfo > 0 {
            if let Some(label) = numberer.label(ilfo, ilvl) {
                d.labeled.insert_str(*para_start, &label);
            }
        }
    }
    let ch = if mark == 0x07 && !papx.is_empty() {
        let (in_table, row_end) = papx.at(fc);
        if in_table && !row_end {
            '\t'
        } else {
            '\n'
        }
    } else {
        '\n'
    };
    d.raw.push(ch);
    d.labeled.push(ch);
    *para_start = d.labeled.len();
}

/// Convert Word control marks to plain text.
///
///   * `0x0D`/`0x0B`/`0x07`/`0x0C`/`0x0E` → newline (paragraph / line / cell /
///     page / column break)
///   * `0x1E` non-breaking hyphen → visible `-` (keeps identifiers like
///     `2024-1234` intact); `0x1F` optional hyphen dropped (zero-width)
///   * `0xA0` non-breaking space → normalized to a regular space
///   * field markers `0x13`/`0x14`/`0x15` removed, field *text* kept (matches
///     POI `WordExtractor.getText()`, which keeps HYPERLINK/PAGE field text)
///   * NUL and other C0 controls dropped
#[cfg(test)]
pub(crate) fn strip_controls(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\u{13}' | '\u{14}' | '\u{15}' => {}
            // 0x09 tab is real content (kept). 0x07 cell marks are already
            // resolved to tab/newline during piece decoding (see `cell_mark`).
            '\t' => out.push('\t'),
            '\r' | '\u{0B}' | '\u{0C}' | '\u{0E}' | '\n' => out.push('\n'),
            '\u{1E}' => out.push('-'),
            '\u{A0}' => out.push(' '),
            '\u{00}' => {}
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out
}

/// Collapse newlines, trim each line and drop empty lines. A line that repeats
/// the previous one is authored content and is always kept: text alone cannot
/// tell a repeated answer from a source that was read twice, so a reader that
/// can reach the same source twice has to skip it by identity instead.
pub(crate) fn normalize_lines(text: &str) -> String {
    let unified = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<&str> = Vec::new();
    for line in unified.split('\n') {
        // Trim trailing whitespace (including the spurious last-cell tab) and
        // leading spaces, but keep a leading tab — it is an empty first table
        // cell whose column position would otherwise be lost.
        let trimmed_end = if line.chars().all(|ch| ch == '\t') {
            line
        } else {
            line.trim_end()
        };
        let trimmed = trimmed_end.trim_start_matches(' ');
        if trimmed.is_empty() {
            continue;
        }
        lines.push(trimmed);
    }
    lines.join("\n")
}

/// Emit one normalized line (matching [`normalize_lines`]) directly into `out`.
fn push_normalized_line(out: &mut String, line: &str) {
    if line.is_empty() {
        return;
    }
    // Trim trailing whitespace (including the spurious last-cell tab) and
    // leading spaces, but keep a leading tab — it is an empty first table
    // cell whose column position would otherwise be lost.
    let trimmed_end = if line.as_bytes().iter().all(|&b| b == b'\t') {
        line
    } else {
        line.trim_end()
    };
    let trimmed = trimmed_end.trim_start_matches(' ');
    if trimmed.is_empty() {
        return;
    }
    if !out.is_empty() {
        out.push('\n');
    }
    out.push_str(trimmed);
}

/// A run of decoded text → final normalized plain text.
///
/// Single-pass fused equivalent of `normalize_lines(&strip_controls(raw))` that
/// avoids intermediate full-text allocations and line-pointer vectors.
pub(crate) fn finalize(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut line_buf = String::new();
    for raw_line in raw.split('\n') {
        // Fast path: `strip_controls` only modifies C0 controls (except `\t`) and
        // `\u{A0}` (UTF-8 `0xC2 0xA0`). Any valid UTF-8 line without bytes `< 0x20`
        // (other than `\t`) and without `0xC2` passes through `strip_controls`
        // unchanged — including Cyrillic, Hangul, CJK, and typographic punctuation.
        let bytes = raw_line.as_bytes();
        if bytes
            .iter()
            .all(|&b| (b >= 0x20 && b != 0xC2) || b == b'\t')
        {
            push_normalized_line(&mut out, raw_line);
            continue;
        }
        line_buf.clear();
        for ch in raw_line.chars() {
            match ch {
                '\u{13}' | '\u{14}' | '\u{15}' | '\u{00}' => {}
                '\t' => line_buf.push('\t'),
                '\r' | '\u{0B}' | '\u{0C}' | '\u{0E}' => {
                    push_normalized_line(&mut out, &line_buf);
                    line_buf.clear();
                }
                '\u{1E}' => line_buf.push('-'),
                '\u{A0}' => line_buf.push(' '),
                c if (c as u32) < 0x20 => {}
                c => line_buf.push(c),
            }
        }
        push_normalized_line(&mut out, &line_buf);
    }
    out
}

pub(crate) fn has_indexable(text: &str) -> bool {
    text.chars()
        .any(|c| c.is_alphanumeric() || ('가'..='힣').contains(&c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finalize_matches_strip_controls_plus_normalize_lines() {
        let cases = [
            "",
            "   \n\t\n  hello world  \n",
            "A\r\nB\rC\u{0B}D\u{0C}E\u{0E}F",
            "\t\n\tB\t\n   \u{A0}foo\u{1E}bar\u{00}\u{13}baz\u{14}\u{15}\u{01}\u{1F}  \n",
            "한국어\u{3000}테스트\u{3000}\n\u{3000}앞공백\n\t\t\n  \t  \n",
            "Привет мир — “тест” © 2026 °C ±1\n  \u{A0}nbsp\u{A0}  \n\u{7F}del\u{00}nul\n",
            "line1\n\n\n  line2  \t \n\tcol2\t\n",
        ];
        for case in cases {
            assert_eq!(
                finalize(case),
                normalize_lines(&strip_controls(case)),
                "mismatch on {case:?}"
            );
        }
    }

    #[test]
    fn keeps_repeated_lines() {
        assert_eq!(normalize_lines("X\tY\nX\tY\n"), "X\tY\nX\tY");
        assert_eq!(normalize_lines("2\n2\n"), "2\n2");
        assert_eq!(
            normalize_lines("Yes\nYes\n\nNo\n No \n"),
            "Yes\nYes\nNo\nNo"
        );
    }

    #[test]
    fn preserves_leading_empty_cell_drops_trailing_tab() {
        // Empty first cell keeps its column; spurious last-cell tab is dropped.
        assert_eq!(normalize_lines("\tB\t\n"), "\tB");
        assert_eq!(normalize_lines("A\tB\t\n"), "A\tB");
        assert_eq!(normalize_lines("\t\n-\n"), "\t\n-");
        // Leading prose spaces are still trimmed.
        assert_eq!(normalize_lines("   hello  \n"), "hello");
    }

    #[test]
    fn overlapping_pieces_decode_is_bounded() {
        // A small word stream, but 1000 pieces ALL pointing at the same region (fc=0, full
        // length) — the overlap amplification a crafted piece table uses. Without the
        // cumulative budget this decodes 1000 × 50 = 50_000 chars; the budget (~word.len())
        // bounds it to roughly the stream size, with no hang/panic.
        let word = b"A\x00".repeat(50); // 100 bytes = 50 UTF-16 'A'
        let pieces: Vec<Piece> = (0..1000)
            .map(|_| Piece {
                cch: 50,
                fc: 0,
                compressed: false,
                prm: 0,
            })
            .collect();
        let lists = crate::list::parse(&[], 0, 0, 0, 0);
        let papx = crate::papx::parse(&[], &[], 0, 0);
        let mut numberer = Numberer::new(&lists);
        let d = decode_pieces(&word, &pieces, WINDOWS_1252, &papx, &mut numberer);
        assert!(
            d.raw.chars().count() < 1000,
            "overlapping-piece decode was not bounded: {} chars",
            d.raw.chars().count()
        );
    }
}
