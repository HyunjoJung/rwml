//! `SttbfFfn` — the font table ([MS-DOC] 2.9.286), resolving a font index (`ftc`) of a
//! CHPX or list level to a font.
//!
//! `SttbfFfn` is a non-extended STTB: 2-byte `cData`, 2-byte `cbExtra`, then for each font a
//! 1-byte size and an `FFN` ([MS-DOC] 2.9.82) of that many bytes. An `FFN` holds 39 bytes
//! of fixed fields, `xszFfn` (the name) and, if `ixchSzAlt` is not zero, `xszAlt` (the name
//! of a substitute). Both names are null-terminated UTF-16 at odd offsets.

use crate::symbols::SymbolFont;
use crate::util::u16le;

/// Offset of `chs`, the character set.
const CHS: usize = 3;
/// Offset of `ixchSzAlt`, the index in `xszFfn` where `xszAlt` begins.
const IXCH_SZ_ALT: usize = 4;
/// Offset of `xszFfn`, after `ffid`, `wWeight`, `chs`, `ixchSzAlt`, `panose` and `fs`.
const XSZ_FFN: usize = 39;
const SYMBOL_CHARSET: u8 = 2;
/// The largest `cData` that [MS-DOC] allows.
const MAX_FONTS: usize = 0x7FF0;

/// One font of the document.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Font {
    /// Empty when the record is damaged.
    name: String,
    /// The encoding known for the name.
    named: Option<SymbolFont>,
    symbol_charset: bool,
}

impl Font {
    fn parse(ffn: &[u8]) -> Self {
        let units: Vec<u16> = ffn
            .get(XSZ_FFN..)
            .unwrap_or_default()
            .chunks_exact(2)
            .map(|unit| u16::from_le_bytes([unit[0], unit[1]]))
            .collect();
        // The name ends at its null. Should that be missing, it still ends before `xszAlt`.
        let alt = ffn.get(IXCH_SZ_ALT).map_or(0, |index| usize::from(*index));
        let end = if alt == 0 { units.len() } else { alt };
        let name: Vec<u16> = units
            .into_iter()
            .take(end)
            .take_while(|unit| *unit != 0)
            .collect();
        let name: String = String::from_utf16_lossy(&name)
            .chars()
            .filter(|ch| !ch.is_control())
            .collect();
        let name = name.trim().to_string();
        Self {
            named: SymbolFont::named(&name),
            symbol_charset: ffn.get(CHS) == Some(&SYMBOL_CHARSET),
            name,
        }
    }

    /// Whether the model treats text in this font as symbols, which it tells by the name.
    pub(crate) fn is_symbol(&self) -> bool {
        self.named.is_some()
    }

    /// The encoding of this font if its codes are pictures. A symbol font that rwml does
    /// not know by name is [`SymbolFont::Unknown`].
    pub(crate) fn encoding(&self) -> Option<SymbolFont> {
        self.named
            .or(self.symbol_charset.then_some(SymbolFont::Unknown))
    }
}

/// Parse `SttbfFfn` into fonts by font index (`ftc`). Returns an empty list on absence or
/// malformation — fonts then fall back to defaults.
pub(crate) fn parse(table: &[u8], fc: usize, lcb: usize) -> Vec<Font> {
    let mut out = Vec::new();
    let Some(data) = table.get(fc..fc.saturating_add(lcb)) else {
        return out;
    };
    let (Some(count), Some(extra)) = (u16le(data, 0), u16le(data, 2)) else {
        return out;
    };
    if usize::from(count) > MAX_FONTS {
        return out;
    }
    let mut pos = 4usize;
    for _ in 0..count {
        let Some(&len) = data.get(pos) else { break };
        let start = pos + 1;
        let end = start + usize::from(len);
        let Some(ffn) = data.get(start..end) else {
            break;
        };
        out.push(Font::parse(ffn));
        pos = end + usize::from(extra);
    }
    out
}

pub(crate) fn get(fonts: &[Font], ftc: u16) -> Option<&Font> {
    fonts.get(usize::from(ftc))
}

/// The font name for index `ftc`, if present and non-empty.
pub(crate) fn name_of(fonts: &[Font], ftc: u16) -> Option<String> {
    get(fonts, ftc)
        .filter(|font| !font.name.is_empty())
        .map(|font| font.name.clone())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// `SttbfFfn` as Word writes it, from names, alternative names and character sets.
    pub(crate) fn sttbf_ffn(fonts: &[(&str, Option<&str>, u8)]) -> Vec<u8> {
        let mut bytes = (fonts.len() as u16).to_le_bytes().to_vec();
        bytes.extend([0, 0]); // cbExtra
        for (name, alt, chs) in fonts {
            let mut ffn = vec![0x16, 0x90, 0x01, *chs, 0]; // ffid, wWeight = 400, chs, ixchSzAlt
            ffn.extend([0x02, 0x02, 0x06, 0x03, 0x05, 0x04, 0x05, 0x02, 0x03, 0x04]); // panose
                                                                                      // FontSignature. Its bytes also read as letters, unlike the name's offset.
            ffn.extend([0x41, 0x00].repeat(12));
            assert_eq!(ffn.len(), XSZ_FFN);
            let mut units: Vec<u16> = name.encode_utf16().chain([0]).collect();
            if let Some(alt) = alt {
                ffn[IXCH_SZ_ALT] = units.len() as u8;
                units.extend(alt.encode_utf16().chain([0]));
            }
            ffn.extend(units.iter().flat_map(|unit| unit.to_le_bytes()));
            bytes.push(ffn.len() as u8); // cchData
            bytes.extend(ffn);
        }
        bytes
    }

    fn names(bytes: &[u8]) -> Vec<String> {
        let fonts = parse(bytes, 0, bytes.len());
        fonts.into_iter().map(|font| font.name).collect()
    }

    #[test]
    fn reads_names_at_their_offset_and_not_the_alternative() {
        let bytes = sttbf_ffn(&[
            ("Times New Roman", None, 0),
            ("Symbol", None, 2),
            ("바탕", Some("Batang Alternative"), 129),
            ("Ünï-Çode_1", None, 0),
        ]);
        let expected = ["Times New Roman", "Symbol", "바탕", "Ünï-Çode_1"];
        assert_eq!(names(&bytes), expected);
        let fonts = parse(&bytes, 0, bytes.len());
        assert_eq!(name_of(&fonts, 2).as_deref(), Some("바탕"));
        assert_eq!(name_of(&fonts, 4), None);
    }

    #[test]
    fn a_name_without_its_null_ends_before_the_alternative() {
        let mut bytes = sttbf_ffn(&[("AB", Some("CD"), 0)]);
        let null = 4 + 1 + XSZ_FFN + 4;
        assert_eq!(bytes[null..null + 2], [0, 0]);
        bytes[null] = b'x';
        assert_eq!(names(&bytes), ["ABx"]);
    }

    #[test]
    fn tells_symbol_fonts_by_name_or_character_set() {
        let bytes = sttbf_ffn(&[
            ("Wingdings", None, 0),
            ("Monotype Sorts", None, 2),
            ("Arial", None, 0),
        ]);
        let fonts = parse(&bytes, 0, bytes.len());
        let encodings: Vec<_> = fonts.iter().map(Font::encoding).collect();
        let expected = [Some(SymbolFont::Wingdings), Some(SymbolFont::Unknown), None];
        assert_eq!(encodings, expected);
    }

    #[test]
    fn damaged_tables_keep_indexes_and_never_panic() {
        assert!(parse(&[], 0, 0).is_empty());
        assert!(parse(&[1, 0, 0, 0], 2, 9).is_empty());
        assert!(names(&[0xFF, 0xFF, 1, 0, 0, 0]).is_empty());
        // A record too short for a name still takes its index.
        let mut bytes = vec![2, 0, 0, 0, 3, 1, 2, 3];
        bytes.extend(&sttbf_ffn(&[("Arial", None, 0)])[4..]);
        assert_eq!(names(&bytes), ["", "Arial"]);
        for len in 0..bytes.len() {
            assert!(names(&bytes[..len]).len() <= 1);
        }
    }
}
