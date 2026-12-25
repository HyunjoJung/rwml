//! Unicode equivalents for text stored in the Symbol and Wingdings encodings.
//!
//! These fonts assign their own pictures to the codes 0x20-0xFF. Word stores such a
//! character either as that code or in the private-use range U+F020-U+F0FF, so
//! no other font can draw it and it means nothing outside the authored font.

/// Symbol fonts whose encoding is recognized by name.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Symbol,
    Wingdings,
    /// A related font with its own encoding that has no table here.
    Unknown,
}

fn encoding(font: &str) -> Option<Encoding> {
    let name: String = font
        .chars()
        .filter(|ch| !ch.is_whitespace() && !matches!(ch, '-' | '_'))
        .flat_map(char::to_lowercase)
        .collect();
    Some(match name.as_str() {
        "symbol" | "symbolmt" => Encoding::Symbol,
        "wingdings" => Encoding::Wingdings,
        "wingdings2" | "wingdings3" | "webdings" => Encoding::Unknown,
        _ => return None,
    })
}

/// Whether `font` is one of the fonts whose codes are pictures, not letters.
#[cfg(any(feature = "docx", feature = "render"))]
pub(crate) fn is_symbol_font(font: &str) -> bool {
    encoding(font).is_some()
}

/// Whether the encoding of `font` has a Unicode table.
#[cfg(feature = "docx")]
pub(crate) fn has_table(font: &str) -> bool {
    matches!(encoding(font), Some(Encoding::Symbol | Encoding::Wingdings))
}

/// The private-use character for a symbol-font code given in either form.
#[cfg(feature = "docx")]
pub(crate) fn private_use(code: u32) -> Option<char> {
    char::from_u32(0xF000 | (code & 0xFF)).filter(|ch| is_private_use(*ch))
}

pub(crate) fn is_private_use(ch: char) -> bool {
    ('\u{F020}'..='\u{F0FF}').contains(&ch)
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

/// The Unicode character for `ch` as shown by `font`, when the font's encoding
/// is known. `None` leaves the character as it is.
pub(crate) fn to_unicode(font: &str, ch: char) -> Option<char> {
    let table = match encoding(font)? {
        Encoding::Symbol => &SYMBOL,
        Encoding::Wingdings => &WINGDINGS,
        Encoding::Unknown => return None,
    };
    let mapped = *table.get(usize::try_from(code(ch)?).ok()?.checked_sub(0x20)?)?;
    (mapped != '\0').then_some(mapped)
}

/// Whether `ch` is a symbol-font code with no known Unicode equivalent, so its
/// meaning is lost and it draws as a substitute glyph without the authored font.
pub(crate) fn is_unmapped(font: Option<&str>, ch: char) -> bool {
    let Some(font) = font.filter(|font| encoding(font).is_some()) else {
        return is_private_use(ch);
    };
    code(ch).is_some_and(|code| code != 0x20) && to_unicode(font, ch).is_none()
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

#[cfg(test)]
mod tests {
    use super::*;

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
        ] {
            assert_eq!(to_unicode(font, ch), Some(expected), "{font} {ch:?}");
            assert!(!is_unmapped(Some(font), ch));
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
