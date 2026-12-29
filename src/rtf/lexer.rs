//! Linear O(N) RTF tokenizer with bounded control words and O(1) `\binN` slicing.

/// Maximum length of an RTF control-word name per RTF 1.9.1 (32 ASCII letters).
pub(crate) const MAX_CONTROL_WORD_LEN: usize = 32;

/// One lexical token emitted by [`Lexer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Token<'a> {
    /// Opening brace `{`.
    GroupStart,
    /// Closing brace `}`.
    GroupEnd,
    /// Backslash control word with optional signed 32-bit integer parameter,
    /// e.g. `\par`, `\fs24`, `\u-10179`.
    ControlWord {
        /// Control word ASCII name (capped at [`MAX_CONTROL_WORD_LEN`] bytes).
        word: &'a [u8],
        /// Optional signed integer parameter (clamped to `i32::MIN..=i32::MAX`).
        param: Option<i32>,
    },
    /// Non-alphabetic control symbol (`\\`, `\{`, `\}`, `\*`, `\~`, `\_`, `\-`, `\<CR>`, `\<LF>`, ...).
    ControlSymbol(u8),
    /// Two-digit hex byte escape `\'xx`.
    HexEscape(u8),
    /// Raw binary payload following `\binN` (`N > 0`), sliced without allocating.
    Binary {
        /// Available binary bytes (clamped to remaining input).
        data: &'a [u8],
        /// Byte offset where input ended early when `pos + N > bytes.len()`.
        truncated_at: Option<usize>,
    },
    /// Contiguous plain text bytes (excluding `{`, `}`, `\`, `\r`, `\n`).
    Text(&'a [u8]),
}

/// Zero-allocation RTF byte lexer.
///
/// Guarantees a strict progress invariant: every `Some(_)` returned by
/// [`Lexer::next_token`] advances `pos` by at least one byte, making infinite
/// loops structurally impossible.
#[derive(Debug)]
pub(crate) struct Lexer<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    /// Create a lexer starting at byte offset `start`.
    pub(crate) fn new(bytes: &'a [u8], start: usize) -> Self {
        Self {
            bytes,
            pos: start.min(bytes.len()),
        }
    }

    /// Return the next token, strictly advancing `self.pos` on every `Some`.
    pub(crate) fn next_token(&mut self) -> Option<Token<'a>> {
        // Bare CR and LF outside `\binN` are formatting whitespace in RTF.
        while let Some(&b) = self.bytes.get(self.pos) {
            if b == b'\r' || b == b'\n' {
                self.pos += 1;
            } else {
                break;
            }
        }

        let &byte = self.bytes.get(self.pos)?;
        match byte {
            b'{' => {
                self.pos += 1;
                Some(Token::GroupStart)
            }
            b'}' => {
                self.pos += 1;
                Some(Token::GroupEnd)
            }
            b'\\' => self.lex_backslash(),
            _ => {
                let start = self.pos;
                self.pos += 1;
                while let Some(&next) = self.bytes.get(self.pos) {
                    if matches!(next, b'{' | b'}' | b'\\' | b'\r' | b'\n') {
                        break;
                    }
                    self.pos += 1;
                }
                Some(Token::Text(&self.bytes[start..self.pos]))
            }
        }
    }

    fn lex_backslash(&mut self) -> Option<Token<'a>> {
        // Advance past `\\`.
        self.pos += 1;
        let &next = self.bytes.get(self.pos)?;

        if next.is_ascii_alphabetic() {
            let word_start = self.pos;
            while self
                .bytes
                .get(self.pos)
                .is_some_and(u8::is_ascii_alphabetic)
            {
                self.pos += 1;
            }
            let word_end = word_start
                .saturating_add(MAX_CONTROL_WORD_LEN)
                .min(self.pos);
            let word = &self.bytes[word_start..word_end];

            let param = self.lex_optional_param();

            // A single ASCII space terminates a control word and is not text.
            if self.bytes.get(self.pos) == Some(&b' ') {
                self.pos += 1;
            }

            if word == b"bin" {
                if let Some(n) = param {
                    if n > 0 {
                        let count = n as usize;
                        let start = self.pos;
                        let remaining = self.bytes.len().saturating_sub(start);
                        let (end, truncated_at) = if count > remaining {
                            (self.bytes.len(), Some(self.bytes.len()))
                        } else {
                            (start.saturating_add(count), None)
                        };
                        self.pos = end;
                        return Some(Token::Binary {
                            data: &self.bytes[start..end],
                            truncated_at,
                        });
                    }
                }
            }

            return Some(Token::ControlWord { word, param });
        }

        if next == b'\'' {
            self.pos += 1;
            if let (Some(&hi), Some(&lo)) = (self.bytes.get(self.pos), self.bytes.get(self.pos + 1))
            {
                if let (Some(h), Some(l)) = (hex_nibble(hi), hex_nibble(lo)) {
                    self.pos += 2;
                    return Some(Token::HexEscape((h << 4) | l));
                }
            }
            return Some(Token::ControlSymbol(b'\''));
        }

        self.pos += 1;
        Some(Token::ControlSymbol(next))
    }

    fn lex_optional_param(&mut self) -> Option<i32> {
        let negative = match self.bytes.get(self.pos) {
            Some(&b'-') => {
                // Only consume '-' when followed by at least one ASCII digit.
                if self.bytes.get(self.pos + 1).is_some_and(u8::is_ascii_digit) {
                    self.pos += 1;
                    true
                } else {
                    return None;
                }
            }
            Some(b) if b.is_ascii_digit() => false,
            _ => return None,
        };

        let mut acc: i64 = 0;
        let limit = if negative {
            i64::from(i32::MAX) + 1
        } else {
            i64::from(i32::MAX)
        };
        while let Some(&d) = self.bytes.get(self.pos) {
            if !d.is_ascii_digit() {
                break;
            }
            let digit = i64::from(d - b'0');
            acc = acc.saturating_mul(10).saturating_add(digit).min(limit);
            self.pos += 1;
        }
        let signed = if negative { -acc } else { acc };
        Some(signed.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
    }
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_tokens(input: &[u8]) -> Vec<Token<'_>> {
        let mut lexer = Lexer::new(input, 0);
        let mut out = Vec::new();
        while let Some(tok) = lexer.next_token() {
            out.push(tok);
        }
        out
    }

    #[test]
    fn tokenizes_groups_words_hex_and_text() {
        let tokens = collect_tokens(b"{\\rtf1\\ansi\\fs24 \\'c7\\'d1Hello\\par}");
        assert_eq!(
            tokens,
            vec![
                Token::GroupStart,
                Token::ControlWord {
                    word: b"rtf",
                    param: Some(1)
                },
                Token::ControlWord {
                    word: b"ansi",
                    param: None
                },
                Token::ControlWord {
                    word: b"fs",
                    param: Some(24)
                },
                Token::HexEscape(0xC7),
                Token::HexEscape(0xD1),
                Token::Text(b"Hello"),
                Token::ControlWord {
                    word: b"par",
                    param: None
                },
                Token::GroupEnd,
            ]
        );
    }

    #[test]
    fn clamps_huge_bin_without_allocating() {
        let input = b"{\\bin2147483647 abc}";
        let tokens = collect_tokens(input);
        assert_eq!(
            tokens,
            vec![
                Token::GroupStart,
                Token::Binary {
                    data: b"abc}",
                    truncated_at: Some(input.len()),
                },
            ]
        );
    }

    #[test]
    fn caps_overlong_control_words_and_handles_negative_params() {
        let input = b"\\aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa123 \\u-10179?\\bin-5x";
        let tokens = collect_tokens(input);
        assert_eq!(
            tokens,
            vec![
                Token::ControlWord {
                    word: &[b'a'; MAX_CONTROL_WORD_LEN],
                    param: Some(123),
                },
                Token::ControlWord {
                    word: b"u",
                    param: Some(-10179),
                },
                Token::Text(b"?"),
                Token::ControlWord {
                    word: b"bin",
                    param: Some(-5),
                },
                Token::Text(b"x"),
            ]
        );
    }

    #[test]
    fn handles_malformed_hex_and_trailing_backslash_without_looping() {
        let tokens = collect_tokens(b"\\'zz\\'a\\");
        assert_eq!(
            tokens,
            vec![
                Token::ControlSymbol(b'\''),
                Token::Text(b"zz"),
                Token::ControlSymbol(b'\''),
                Token::Text(b"a"),
            ]
        );
    }
}
