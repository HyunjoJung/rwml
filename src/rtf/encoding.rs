//! Codepage, character-set, font-table, and color-table decoding for RTF.

use encoding_rs::{
    CoderResult, Decoder, Encoding, BIG5, EUC_KR, GBK, MACINTOSH, SHIFT_JIS, UTF_8, WINDOWS_1250,
    WINDOWS_1251, WINDOWS_1252, WINDOWS_1253, WINDOWS_1254, WINDOWS_1255, WINDOWS_1256,
    WINDOWS_1257, WINDOWS_1258, WINDOWS_874,
};

use crate::model::Color;
use crate::symbols::SymbolFont;

/// Maximum number of entries retained in `\fonttbl` or `\colortbl`.
pub(crate) const MAX_TABLE_ENTRIES: usize = 65_536;

/// Character encoding active for 8-bit text and `\'xx` escapes in RTF.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RtfEncoding {
    /// Standard WHATWG/Windows/Mac/UTF-8 encoding backed by `encoding_rs`.
    Rs(&'static Encoding),
    /// IBM PC codepage 437 (`\pc`).
    Cp437,
    /// IBM PS/2 codepage 850 (`\pca`).
    Cp850,
}

impl Default for RtfEncoding {
    fn default() -> Self {
        Self::Rs(WINDOWS_1252)
    }
}

impl RtfEncoding {
    /// Map a numeric Windows/Mac/DOS codepage (`\ansicpgN` or `\cpgN`) to an [`RtfEncoding`].
    pub(crate) fn from_codepage(codepage: u16) -> Self {
        match codepage {
            437 => Self::Cp437,
            850 => Self::Cp850,
            874 => Self::Rs(WINDOWS_874),
            932 => Self::Rs(SHIFT_JIS),
            936 => Self::Rs(GBK),
            949 => Self::Rs(EUC_KR),
            950 => Self::Rs(BIG5),
            1250 => Self::Rs(WINDOWS_1250),
            1251 => Self::Rs(WINDOWS_1251),
            1252 => Self::Rs(WINDOWS_1252),
            1253 => Self::Rs(WINDOWS_1253),
            1254 => Self::Rs(WINDOWS_1254),
            1255 => Self::Rs(WINDOWS_1255),
            1256 => Self::Rs(WINDOWS_1256),
            1257 => Self::Rs(WINDOWS_1257),
            1258 => Self::Rs(WINDOWS_1258),
            10000 => Self::Rs(MACINTOSH),
            65001 => Self::Rs(UTF_8),
            _ => Self::Rs(WINDOWS_1252),
        }
    }

    /// Map an RTF `\fcharsetN` value to a Windows/Mac/DOS codepage, if fixed.
    ///
    /// Returns `None` for `1` (Default), `2` (Symbol — handled separately via
    /// [`SymbolFont`]), `255` (OEM), or unrecognized charset identifiers so the
    /// font inherits the document's active codepage.
    pub(crate) fn codepage_from_fcharset(charset: i32) -> Option<u16> {
        match charset {
            0 => Some(1252),
            77 => Some(10000),
            128 => Some(932),
            129 | 130 => Some(949),
            134 => Some(936),
            136 => Some(950),
            161 => Some(1253),
            162 => Some(1254),
            163 => Some(1258),
            177 => Some(1255),
            178 => Some(1256),
            186 => Some(1257),
            204 => Some(1251),
            222 => Some(874),
            238 => Some(1250),
            254 => Some(437),
            _ => None,
        }
    }

    /// Decode a complete byte slice into UTF-8 text.
    pub(crate) fn decode_bytes(self, bytes: &[u8], symbol_font: Option<SymbolFont>) -> String {
        if bytes.is_empty() {
            return String::new();
        }
        let mut out = String::new();
        let mut decoder = StreamDecoder::new(self, symbol_font);
        decoder.decode_chunk(bytes, true, &mut out);
        out
    }
}

/// Stateful streaming decoder for contiguous RTF text and `\'xx` byte runs.
///
/// Backed by [`encoding_rs::Decoder`] for standard/DBCS/UTF-8 encodings so
/// chunking at arbitrary byte boundaries preserves multi-byte characters
/// (including 4-byte GB18030 sequences) in strict O(N) time and O(1) memory.
#[derive(Debug)]
pub(crate) struct StreamDecoder {
    encoding: RtfEncoding,
    symbol_font: Option<SymbolFont>,
    rs_decoder: Option<Decoder>,
}

impl StreamDecoder {
    /// Create a new streaming decoder for `encoding` and optional `symbol_font`.
    pub(crate) fn new(encoding: RtfEncoding, symbol_font: Option<SymbolFont>) -> Self {
        let rs_decoder = if symbol_font.is_none() {
            match encoding {
                RtfEncoding::Rs(enc) => Some(enc.new_decoder_without_bom_handling()),
                RtfEncoding::Cp437 | RtfEncoding::Cp850 => None,
            }
        } else {
            None
        };
        Self {
            encoding,
            symbol_font,
            rs_decoder,
        }
    }

    /// Return `true` when this decoder was created for the exact `(encoding, symbol_font)`.
    pub(crate) fn matches(&self, encoding: RtfEncoding, symbol_font: Option<SymbolFont>) -> bool {
        self.encoding == encoding && self.symbol_font == symbol_font
    }

    /// Decode `input` into `out` (appending), flushing any buffered trailing bytes
    /// when `last` is `true`.
    pub(crate) fn decode_chunk(&mut self, input: &[u8], last: bool, out: &mut String) {
        if let Some(sf) = self.symbol_font {
            out.reserve(input.len());
            for &b in input {
                let ch = char::from(b);
                out.push(sf.to_unicode(ch).unwrap_or(ch));
            }
            return;
        }
        if let Some(decoder) = self.rs_decoder.as_mut() {
            let mut offset = 0usize;
            loop {
                let slice = &input[offset..];
                let needed = decoder
                    .max_utf8_buffer_length(slice.len())
                    .unwrap_or_else(|| slice.len().saturating_mul(4))
                    .max(64);
                out.reserve(needed);
                let (result, read, _had_errors) = decoder.decode_to_string(slice, out, last);
                offset = offset.saturating_add(read);
                match result {
                    CoderResult::InputEmpty => break,
                    CoderResult::OutputFull => {
                        out.reserve(needed.max(64));
                    }
                }
            }
            return;
        }
        match self.encoding {
            RtfEncoding::Cp437 => append_single_byte_table(input, &CP437_HIGH, out),
            RtfEncoding::Cp850 => append_single_byte_table(input, &CP850_HIGH, out),
            RtfEncoding::Rs(_) => {}
        }
    }
}

/// One parsed font entry from `\fonttbl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FontDef {
    /// Clean font family name (trimmed, trailing `;` stripped).
    pub(crate) name: String,
    /// Explicit codepage from `\cpgN` or `\fcharsetN`, if any.
    pub(crate) codepage: Option<u16>,
    /// Recognized symbol font (from font name or `\fcharset2` + font name).
    pub(crate) symbol_font: Option<SymbolFont>,
}

/// Map a resolved RTF `\colortbl` RGB color to the closest Word `w:highlight`
/// palette name understood by rwml's HTML/DOCX/PDF backends.
pub(crate) fn color_to_highlight_name(color: Color) -> &'static str {
    const PALETTE: [(&str, Color); 16] = [
        (
            "black",
            Color {
                r: 0x00,
                g: 0x00,
                b: 0x00,
            },
        ),
        (
            "blue",
            Color {
                r: 0x00,
                g: 0x00,
                b: 0xFF,
            },
        ),
        (
            "cyan",
            Color {
                r: 0x00,
                g: 0xFF,
                b: 0xFF,
            },
        ),
        (
            "green",
            Color {
                r: 0x00,
                g: 0xFF,
                b: 0x00,
            },
        ),
        (
            "magenta",
            Color {
                r: 0xFF,
                g: 0x00,
                b: 0xFF,
            },
        ),
        (
            "red",
            Color {
                r: 0xFF,
                g: 0x00,
                b: 0x00,
            },
        ),
        (
            "yellow",
            Color {
                r: 0xFF,
                g: 0xFF,
                b: 0x00,
            },
        ),
        (
            "white",
            Color {
                r: 0xFF,
                g: 0xFF,
                b: 0xFF,
            },
        ),
        (
            "darkBlue",
            Color {
                r: 0x00,
                g: 0x00,
                b: 0x80,
            },
        ),
        (
            "darkCyan",
            Color {
                r: 0x00,
                g: 0x80,
                b: 0x80,
            },
        ),
        (
            "darkGreen",
            Color {
                r: 0x00,
                g: 0x80,
                b: 0x00,
            },
        ),
        (
            "darkMagenta",
            Color {
                r: 0x80,
                g: 0x00,
                b: 0x80,
            },
        ),
        (
            "darkRed",
            Color {
                r: 0x80,
                g: 0x00,
                b: 0x00,
            },
        ),
        (
            "darkYellow",
            Color {
                r: 0x80,
                g: 0x80,
                b: 0x00,
            },
        ),
        (
            "darkGray",
            Color {
                r: 0x80,
                g: 0x80,
                b: 0x80,
            },
        ),
        (
            "lightGray",
            Color {
                r: 0xC0,
                g: 0xC0,
                b: 0xC0,
            },
        ),
    ];

    let mut best_name = "yellow";
    let mut best_dist = u32::MAX;
    for (name, candidate) in PALETTE {
        if candidate == color {
            return name;
        }
        let dr = i32::from(color.r) - i32::from(candidate.r);
        let dg = i32::from(color.g) - i32::from(candidate.g);
        let db = i32::from(color.b) - i32::from(candidate.b);
        let dist = (dr * dr + dg * dg + db * db) as u32;
        if dist < best_dist {
            best_dist = dist;
            best_name = name;
        }
    }
    best_name
}

fn append_single_byte_table(bytes: &[u8], high: &[char; 128], out: &mut String) {
    out.reserve(bytes.len());
    for &b in bytes {
        if b < 0x80 {
            out.push(char::from(b));
        } else {
            out.push(high[usize::from(b - 0x80)]);
        }
    }
}

#[rustfmt::skip]
const CP437_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å',
    'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', '¢', '£', '¥', '₧', 'ƒ',
    'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '⌐', '¬', '½', '¼', '¡', '«', '»',
    '░', '▒', '▓', '│', '┤', '╡', '╢', '╖', '╕', '╣', '║', '╗', '╝', '╜', '╛', '┐',
    '└', '┴', '┬', '├', '─', '┼', '╞', '╟', '╚', '╔', '╩', '╦', '╠', '═', '╬', '╧',
    '╨', '╤', '╥', '╙', '╘', '╒', '╓', '╫', '╪', '┘', '┌', '█', '▄', '▌', '▐', '▀',
    'α', 'ß', 'Γ', 'π', 'Σ', 'σ', 'µ', 'τ', 'Φ', 'Θ', 'Ω', 'δ', '∞', 'φ', 'ε', '∩',
    '≡', '±', '≥', '≤', '⌠', '⌡', '÷', '≈', '°', '∙', '·', '√', 'ⁿ', '²', '■', '\u{00A0}',
];

#[rustfmt::skip]
const CP850_HIGH: [char; 128] = [
    'Ç', 'ü', 'é', 'â', 'ä', 'à', 'å', 'ç', 'ê', 'ë', 'è', 'ï', 'î', 'ì', 'Ä', 'Å',
    'É', 'æ', 'Æ', 'ô', 'ö', 'ò', 'û', 'ù', 'ÿ', 'Ö', 'Ü', 'ø', '£', 'Ø', '×', 'ƒ',
    'á', 'í', 'ó', 'ú', 'ñ', 'Ñ', 'ª', 'º', '¿', '®', '¬', '½', '¼', '¡', '«', '»',
    '░', '▒', '▓', '│', '┤', 'Á', 'Â', 'À', '©', '╣', '║', '╗', '╝', '¢', '¥', '┐',
    '└', '┴', '┬', '├', '─', '┼', 'ã', 'Ã', '╚', '╔', '╩', '╦', '╠', '═', '╬', '¤',
    'ð', 'Ð', 'Ê', 'Ë', 'È', 'ı', 'Í', 'Î', 'Ï', '┘', '┌', '█', '▄', '¦', 'Ì', '▀',
    'Ó', 'ß', 'Ô', 'Ò', 'õ', 'Õ', 'µ', 'þ', 'Þ', 'Ú', 'Û', 'Ù', 'ý', 'Ý', '¯', '´',
    '\u{00AD}', '±', '‗', '¾', '¶', '§', '÷', '¸', '°', '¨', '·', '¹', '³', '²', '■', '\u{00A0}',
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_cp949_cp437_cp850_and_mac() {
        // "한글" in CP949 = C7 D1 B1 DB
        assert_eq!(
            RtfEncoding::from_codepage(949).decode_bytes(&[0xC7, 0xD1, 0xB1, 0xDB], None),
            "한글"
        );
        // CP437 0x82 = é, 0xE0 = α
        assert_eq!(
            RtfEncoding::from_codepage(437).decode_bytes(&[0x82, 0xE0], None),
            "éα"
        );
        // CP850 0xB8 = ©, 0xD5 = ı
        assert_eq!(
            RtfEncoding::from_codepage(850).decode_bytes(&[0xB8, 0xD5], None),
            "©ı"
        );
        // Mac Roman 0x8E = é
        assert_eq!(
            RtfEncoding::from_codepage(10000).decode_bytes(&[0x8E], None),
            "é"
        );
    }

    #[test]
    fn maps_fcharset_and_symbol_fonts() {
        assert_eq!(RtfEncoding::codepage_from_fcharset(129), Some(949));
        assert_eq!(RtfEncoding::codepage_from_fcharset(128), Some(932));
        assert_eq!(RtfEncoding::codepage_from_fcharset(134), Some(936));
        assert_eq!(RtfEncoding::codepage_from_fcharset(136), Some(950));
        assert_eq!(RtfEncoding::codepage_from_fcharset(238), Some(1250));
        assert_eq!(RtfEncoding::codepage_from_fcharset(186), Some(1257));
        assert_eq!(RtfEncoding::codepage_from_fcharset(2), None);
        assert_eq!(
            RtfEncoding::default().decode_bytes(&[b'a', 0xB7], Some(SymbolFont::Symbol)),
            "α•"
        );
        assert_eq!(
            RtfEncoding::default().decode_bytes(&[0xFC, 0xFE], Some(SymbolFont::Wingdings)),
            "✓☑"
        );
    }

    #[test]
    fn maps_highlight_colors_to_word_palette_names() {
        assert_eq!(color_to_highlight_name(Color::rgb(255, 255, 0)), "yellow");
        assert_eq!(color_to_highlight_name(Color::rgb(0, 255, 0)), "green");
        assert_eq!(color_to_highlight_name(Color::rgb(0, 255, 255)), "cyan");
        assert_eq!(color_to_highlight_name(Color::rgb(250, 250, 10)), "yellow");
    }
}
