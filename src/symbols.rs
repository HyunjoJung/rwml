//! Unicode equivalents for text stored in the encodings of symbol fonts.
//!
//! These fonts assign their own pictures to the codes 0x20-0xFF. Word stores such a
//! character either as that code or in the private-use range U+F020-U+F0FF, so
//! no other font can draw it and it means nothing outside the authored font.

/// A font whose codes are pictures, not letters. Look it up once per run of text
/// with [`SymbolFont::named`], not once per character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SymbolFont {
    Symbol,
    Wingdings,
    /// `WP TypographicSymbols`, WordPerfect character set 4.
    WpTypographic,
    /// `WP IconicSymbolsA`, the first part of WordPerfect character set 5.
    WpIconicA,
    /// A related font with its own encoding that has no table here.
    Unknown,
}

#[cfg(test)]
thread_local! {
    /// Font names looked up on this thread, so tests can tell work per run from
    /// work per character without measuring time.
    pub(crate) static LOOKUPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl SymbolFont {
    /// The symbol font called `font`, ignoring case, spaces, `-` and `_`.
    pub(crate) fn named(font: &str) -> Option<Self> {
        #[cfg(test)]
        LOOKUPS.with(|lookups| lookups.set(lookups.get() + 1));
        let is = |name: &str| {
            font.chars()
                .filter(|ch| !ch.is_whitespace() && !matches!(ch, '-' | '_'))
                .flat_map(char::to_lowercase)
                .eq(name.chars())
        };
        if is("symbol") || is("symbolmt") {
            Some(Self::Symbol)
        } else if is("wingdings") {
            Some(Self::Wingdings)
        } else if is("wingdings2") || is("wingdings3") || is("webdings") {
            Some(Self::Unknown)
        } else if is("wptypographicsymbols") {
            Some(Self::WpTypographic)
        } else if is("wpiconicsymbolsa") {
            Some(Self::WpIconicA)
        } else if is("wpiconicsymbolsb")
            || is("wpphonetic")
            || is("wpmatha")
            || is("wpmathb")
            || is("wpmathextendeda")
            || is("wpmathextendedb")
        {
            Some(Self::Unknown)
        } else {
            None
        }
    }

    /// Whether the encoding of this font has a Unicode table.
    #[cfg(feature = "docx")]
    pub(crate) fn has_table(self) -> bool {
        self != Self::Unknown
    }

    /// The Unicode character for `ch` as shown by this font, when its encoding is
    /// known. `None` leaves the character as it is.
    pub(crate) fn to_unicode(self, ch: char) -> Option<char> {
        let code = code(ch)?;
        let table: &[char] = match self {
            Self::Symbol => &SYMBOL,
            Self::Wingdings => &WINGDINGS,
            Self::WpTypographic => &WP_TYPOGRAPHIC,
            Self::WpIconicA => return wp_iconic_a(code),
            Self::Unknown => return None,
        };
        let mapped = *table.get(usize::try_from(code).ok()?.checked_sub(0x20)?)?;
        (mapped != '\0').then_some(mapped)
    }
}

/// A code no table maps, so it is reported as unmapped in every font. It stands for a
/// stored value that is not a character at all.
const NO_CHARACTER: char = '\u{F0FF}';

/// The character of a `.doc` symbol inserted with `value` from `font`. One without a known
/// Unicode equivalent is private-use, so that it is reported instead of being lost.
/// `font` is `None` only for a font whose codes are ordinary Unicode.
pub(crate) fn inserted_char(font: Option<SymbolFont>, value: u16) -> char {
    let value = u32::from(value);
    if let Some(font) = font {
        if matches!(value, 0x20..=0xFF | 0xF020..=0xF0FF) {
            return match private_use(value) {
                Some('\u{F020}') => ' ',
                Some(ch) => font.to_unicode(ch).unwrap_or(ch),
                None => NO_CHARACTER,
            };
        }
    }
    char::from_u32(value)
        .filter(|ch| !ch.is_control() && !matches!(value, 0xF000..=0xF01F | 0xFFFE..=0xFFFF))
        .unwrap_or(NO_CHARACTER)
}

/// A bullet glyph as Unicode text. A list label carries no font, so a glyph in the
/// encoding of a symbol font is decoded here.
pub(crate) fn bullet_text(font: Option<SymbolFont>, glyph: &str) -> String {
    glyph
        .chars()
        .map(|ch| {
            if !is_unmapped(font, ch) {
                return font.and_then(|font| font.to_unicode(ch)).unwrap_or(ch);
            }
            private_use(u32::from(ch)).unwrap_or(ch)
        })
        .collect()
}

/// The private-use character for a symbol-font code given in either form.
pub(crate) fn private_use(code: u32) -> Option<char> {
    char::from_u32(0xF000 | (code & 0xFF)).filter(|ch| is_private_use(*ch))
}

pub(crate) fn is_private_use(ch: char) -> bool {
    ('\u{F020}'..='\u{F0FF}').contains(&ch)
}

/// [`is_private_use`] for a UTF-16 code unit, which is never half of a pair here.
pub(crate) fn is_private_use_unit(unit: u16) -> bool {
    char::from_u32(u32::from(unit)).is_some_and(is_private_use)
}

/// The font code behind `ch`. A plain no-break space is spacing, not a picture.
fn code(ch: char) -> Option<u32> {
    let value = u32::from(ch);
    if is_private_use(ch) {
        Some(value & 0xFF)
    } else {
        ((0x20..=0xFF).contains(&value) && value != 0xA0).then_some(value)
    }
}

/// Whether `ch` is a symbol-font code with no known Unicode equivalent, so its
/// meaning is lost and it draws as a substitute glyph without the authored font.
pub(crate) fn is_unmapped(font: Option<SymbolFont>, ch: char) -> bool {
    let Some(font) = font else {
        return is_private_use(ch);
    };
    code(ch).is_some_and(|code| code != 0x20) && font.to_unicode(ch).is_none()
}

// Unicode Consortium VENDORS/ADOBE/symbol.txt, with its corporate-use codes for
// extenders and bracket pieces replaced by the later U+23xx characters.
#[rustfmt::skip]
const SYMBOL: [char; 224] = [
    ' ', '!', '∀', '#', '∃', '%', '&', '∋', // 20
    '(', ')', '∗', '+', ',', '−', '.', '/', // 28
    '0', '1', '2', '3', '4', '5', '6', '7', // 30
    '8', '9', ':', ';', '<', '=', '>', '?', // 38
    '≅', 'Α', 'Β', 'Χ', 'Δ', 'Ε', 'Φ', 'Γ', // 40
    'Η', 'Ι', 'ϑ', 'Κ', 'Λ', 'Μ', 'Ν', 'Ο', // 48
    'Π', 'Θ', 'Ρ', 'Σ', 'Τ', 'Υ', 'ς', 'Ω', // 50
    'Ξ', 'Ψ', 'Ζ', '[', '∴', ']', '⊥', '_', // 58
    '‾', 'α', 'β', 'χ', 'δ', 'ε', 'φ', 'γ', // 60
    'η', 'ι', 'ϕ', 'κ', 'λ', 'μ', 'ν', 'ο', // 68
    'π', 'θ', 'ρ', 'σ', 'τ', 'υ', 'ϖ', 'ω', // 70
    'ξ', 'ψ', 'ζ', '{', '|', '}', '∼', '\0', // 78
    '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', // 80
    '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', // 88
    '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', // 90
    '\0', '\0', '\0', '\0', '\0', '\0', '\0', '\0', // 98
    '\0', 'ϒ', '′', '≤', '⁄', '∞', 'ƒ', '♣', // A0
    '♦', '♥', '♠', '↔', '←', '↑', '→', '↓', // A8
    '°', '±', '″', '≥', '×', '∝', '∂', '•', // B0
    '÷', '≠', '≡', '≈', '…', '⏐', '⎯', '↵', // B8
    'ℵ', 'ℑ', 'ℜ', '℘', '⊗', '⊕', '∅', '∩', // C0
    '∪', '⊃', '⊇', '⊄', '⊂', '⊆', '∈', '∉', // C8
    '∠', '∇', '®', '©', '™', '∏', '√', '⋅', // D0
    '¬', '∧', '∨', '⇔', '⇐', '⇑', '⇒', '⇓', // D8
    '◊', '⟨', '®', '©', '™', '∑', '⎛', '⎜', // E0
    '⎝', '⎡', '⎢', '⎣', '⎧', '⎨', '⎩', '⎪', // E8
    '\0', '⟩', '∫', '⌠', '⎮', '⌡', '⎞', '⎟', // F0
    '⎠', '⎤', '⎥', '⎦', '⎫', '⎬', '⎭', '\0', // F8
];

// The assignments Unicode 7.0 made for the Wingdings repertoire. Where a more
// widely supported character shows the same picture (✓ ☑ ☒ → ■), that is used.
#[rustfmt::skip]
const WINGDINGS: [char; 224] = [
    ' ', '🖉', '✂', '✁', '👓', '🕭', '🕮', '🕯', // 20
    '☎', '✆', '✉', '🖃', '📪', '📫', '📬', '📭', // 28
    '🗀', '🗁', '🗎', '🗏', '🗐', '🗄', '⌛', '🖮', // 30
    '🖰', '🖲', '🖳', '🖴', '🖫', '🖬', '✇', '✍', // 38
    '🖎', '✌', '👌', '👍', '👎', '☜', '☞', '☝', // 40
    '☟', '🖐', '☺', '😐', '☹', '💣', '☠', '🏳', // 48
    '🏱', '✈', '☼', '💧', '❄', '🕆', '✞', '🕈', // 50
    '✠', '✡', '☪', '☯', 'ॐ', '☸', '♈', '♉', // 58
    '♊', '♋', '♌', '♍', '♎', '♏', '♐', '♑', // 60
    '♒', '♓', '🙰', '🙵', '●', '❍', '■', '□', // 68
    '□', '❑', '❒', '⬧', '⧫', '◆', '❖', '⬥', // 70
    '⌧', '⮹', '⌘', '🏵', '🏶', '❝', '❞', '\0', // 78
    '⓪', '①', '②', '③', '④', '⑤', '⑥', '⑦', // 80
    '⑧', '⑨', '⑩', '⓿', '❶', '❷', '❸', '❹', // 88
    '❺', '❻', '❼', '❽', '❾', '❿', '🙢', '🙠', // 90
    '🙡', '🙣', '🙞', '🙜', '🙝', '🙟', '·', '•', // 98
    '⬝', '○', '○', '◉', '◉', '◎', '❍', '▪', // A0
    '◻', '🟂', '✦', '★', '✶', '✷', '✹', '✵', // A8
    '⯐', '⌖', '⟡', '⌑', '⯑', '✪', '✰', '🕐', // B0
    '🕑', '🕒', '🕓', '🕔', '🕕', '🕖', '🕗', '🕘', // B8
    '🕙', '🕚', '🕛', '⮰', '⮱', '⮲', '⮳', '⮴', // C0
    '⮵', '⮶', '⮷', '🙪', '🙫', '🙕', '🙔', '🙗', // C8
    '🙖', '🙐', '🙑', '🙒', '🙓', '⌫', '⌦', '⮘', // D0
    '➢', '⮙', '⮛', '⮈', '⮊', '⮉', '⮋', '←', // D8
    '→', '↑', '↓', '↖', '↗', '↙', '↘', '⬅', // E0
    '➔', '⬆', '⬇', '⬉', '⬈', '⬋', '⬊', '⇦', // E8
    '⇨', '⇧', '⇩', '⬄', '⇳', '⬁', '⬀', '⬃', // F0
    '⬂', '▫', '▫', '✗', '✓', '☒', '☑', '\0', // F8
];

// WordPerfect character set 4, from 0x21 in the font. Codes whose published mappings
// disagree or have no Unicode character are left out.
#[rustfmt::skip]
const WP_TYPOGRAPHIC: [char; 80] = [
    ' ', '●', '○', '■', '•', '*', '¶', '§', // 20
    '¡', '¿', '«', '»', '£', '¥', '₧', 'ƒ', // 28
    'ª', 'º', '½', '¼', '¢', '²', 'ⁿ', '®', // 30
    '©', '¤', '¾', '³', '‛', '’', '‘', '‟', // 38
    '”', '“', '–', '—', '‹', '›', '○', '□', // 40
    '†', '‡', '™', '℠', '℞', '●', '◦', '■', // 48
    '▪', '□', '▫', '‒', 'ﬀ', 'ﬃ', 'ﬄ', 'ﬁ', // 50
    'ﬂ', '…', '$', '₣', '₢', '₠', '₤', '‚', // 58
    '„', '⅓', '⅔', '⅛', '⅜', '⅝', '⅞', 'Ⓜ', // 60
    '\0', '€', '℅', '℆', '‰', '№', '\0', '¹', // 68
];

/// WordPerfect character set 5. The font holds it from 0x21 and skips 0x7F. Only codes
/// confirmed by a second source or by their use in real documents are listed.
fn wp_iconic_a(code: u32) -> Option<char> {
    Some(match code {
        0x20 => ' ',
        0x25 => '♂',
        0x26 => '♀',
        0x39 => '☐',
        0x3A => '☒',
        0x3C => '♯',
        0x3D => '♭',
        0x3E => '♮',
        // Drawn like ❏, which PDF output finds no font for.
        0x91 => '❑',
        0xBA => '➔',
        0xCA => '♣',
        0xCB => '♦',
        0xCC => '♥',
        0xCD => '♠',
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_unicode(font: &str, ch: char) -> Option<char> {
        SymbolFont::named(font)?.to_unicode(ch)
    }

    fn is_unmapped(font: Option<&str>, ch: char) -> bool {
        super::is_unmapped(font.and_then(SymbolFont::named), ch)
    }

    #[test]
    fn recognizes_font_names_in_any_spelling() {
        for (name, font) in [
            ("Symbol", Some(SymbolFont::Symbol)),
            ("SYMBOL MT", Some(SymbolFont::Symbol)),
            ("Symbol-MT", Some(SymbolFont::Symbol)),
            (" wing_dings ", Some(SymbolFont::Wingdings)),
            ("Wingdings 2", Some(SymbolFont::Unknown)),
            ("WINGDINGS3", Some(SymbolFont::Unknown)),
            ("Webdings", Some(SymbolFont::Unknown)),
            ("WP TypographicSymbols", Some(SymbolFont::WpTypographic)),
            ("WP IconicSymbolsA", Some(SymbolFont::WpIconicA)),
            ("WP IconicSymbolsB", Some(SymbolFont::Unknown)),
            ("WP Phonetic", Some(SymbolFont::Unknown)),
            ("Wingdings 4", None),
            ("Symbo", None),
            ("Segoe UI Symbol", None),
            ("", None),
        ] {
            assert_eq!(SymbolFont::named(name), font, "{name:?}");
        }
    }

    #[test]
    fn maps_plain_and_private_use_codes() {
        for (font, ch, expected) in [
            ("Symbol", '\u{F0B7}', '•'),
            ("Symbol", '\u{B7}', '•'),
            ("symbol", 'a', 'α'),
            ("Wingdings", '\u{F0A7}', '▪'),
            ("Wingdings", '\u{F0D8}', '➢'),
            ("Wingdings", '\u{F076}', '❖'),
            ("Wingdings", '\u{F0FC}', '✓'),
            ("Wingdings", '\u{F0FB}', '✗'),
            ("Wingdings", '\u{F0FD}', '☒'),
            ("Wingdings", '\u{F0FE}', '☑'),
            ("Wingdings", '\u{F0E0}', '→'),
            ("WP TypographicSymbols", '=', '’'),
            ("WP TypographicSymbols", 'A', '“'),
            ("WP TypographicSymbols", '@', '”'),
            ("WP TypographicSymbols", 'C', '—'),
            ("WP TypographicSymbols", '7', '®'),
            ("WP TypographicSymbols", 'Y', '…'),
            ("WP TypographicSymbols", 'o', '¹'),
            ("WP IconicSymbolsA", '\u{F091}', '❑'),
            ("WP IconicSymbolsA", '\u{F0BA}', '➔'),
        ] {
            assert_eq!(to_unicode(font, ch), Some(expected), "{font} {ch:?}");
            assert!(!is_unmapped(Some(font), ch));
        }
    }

    #[test]
    fn inserted_symbols_are_mapped_or_reported_but_never_lost() {
        for (font, value, expected) in [
            ("Wingdings", 0xF0FE, '☑'),
            ("Wingdings", 0xFE, '☑'),
            ("Wingdings", 0x2612, '☒'),
            ("Webdings", 0xF061, '\u{F061}'),
            ("Webdings", 0x61, '\u{F061}'),
            ("Webdings", 0xF020, ' '),
            ("Arial", 0x2612, '☒'),
            ("Arial", 0x41, 'A'),
            ("Arial", 0xF061, '\u{F061}'),
        ] {
            let ch = inserted_char(SymbolFont::named(font), value);
            assert_eq!(ch, expected, "{font} {value:#x}");
        }
        // Not characters: they must not end a paragraph or break XML.
        for font in [
            "Symbol",
            "Wingdings",
            "WP TypographicSymbols",
            "Webdings",
            "Arial",
        ] {
            for value in [
                0, 0x07, 0x0D, 0x13, 0xD800, 0xDFFF, 0xF000, 0xF01F, 0xFFFE, 0xFFFF,
            ] {
                let ch = inserted_char(SymbolFont::named(font), value);
                assert_eq!(ch, NO_CHARACTER, "{font} {value:#x}");
                assert!(
                    is_unmapped(Some(font), ch) && is_unmapped(None, ch),
                    "{font}"
                );
            }
        }
    }

    #[test]
    fn leaves_unicode_text_and_other_fonts_alone() {
        for (font, ch) in [
            ("Symbol", '•'),
            ("Symbol", '한'),
            ("Symbol", '\u{A0}'),
            ("Segoe UI Symbol", 'a'),
            ("Arial", 'a'),
        ] {
            assert_eq!(to_unicode(font, ch), None, "{font} {ch:?}");
            assert!(!is_unmapped(Some(font), ch), "{font} {ch:?}");
        }
    }

    #[test]
    fn reports_codes_without_an_equivalent() {
        assert!(is_unmapped(Some("Wingdings"), '\u{F0FF}'));
        assert!(is_unmapped(Some("Wingdings 2"), 'P'));
        assert!(is_unmapped(Some("Webdings"), '\u{F061}'));
        assert!(is_unmapped(Some("Arial"), '\u{F0B7}'));
        assert!(is_unmapped(None, '\u{F0B7}'));
        assert!(!is_unmapped(Some("Webdings"), ' '));
        assert!(!is_unmapped(None, 'a'));
    }
}
