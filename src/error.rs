//! Error type for Word document (`.doc`, `.docx`, `.rtf`) parsing.

/// Errors produced while opening, decoding, editing, or rendering a Word document.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The input is neither an OLE2/CFB compound file (`.doc`), a ZIP package
    /// (`.docx`), nor a Rich Text Format (`.rtf`) document: an empty file, plain
    /// text, or another format, whatever its file extension says.
    #[error("not a Word document: the input is empty or is neither a .doc (OLE2/CFB), .docx (ZIP), nor .rtf file")]
    NotOle2,

    /// The OLE2 container could not be opened.
    #[error("failed to open compound file: {0}")]
    Cfb(#[from] std::io::Error),

    /// A required stream (`WordDocument` / `0Table` / `1Table`) is missing.
    #[error("missing required stream: {0}")]
    MissingStream(&'static str),

    /// The File Information Block (FIB) is malformed (bad magic, truncated).
    #[error("malformed FIB: {0}")]
    Fib(&'static str),

    /// The piece table (CLX / PlcPcd) is malformed.
    #[error("malformed piece table: {0}")]
    PieceTable(String),

    /// The document is encrypted or XOR-obfuscated (`fEncrypted`). Extraction is
    /// refused rather than emitting scrambled bytes. `obfuscated` is `true` for
    /// the [MS-DOC] 2.2.6.1 XOR scheme, `false` for RC4/CryptoAPI encryption.
    #[error("encrypted document (obfuscated={obfuscated}) — extraction refused")]
    Encrypted {
        /// Whether the protection is XOR obfuscation (vs. real encryption).
        obfuscated: bool,
    },

    /// The document is an unsupported pre-Word-97 version (`nFib` outside the
    /// supported Word 6.0/95 range `101..=104`, or a Word 97 `0xA5EC` header
    /// declaring `nFib < 0x00C1`).
    #[error("unsupported Word 6/95 format (nFib=0x{0:04X})")]
    UnsupportedVersion(u16),

    /// The document parsed but contained no indexable text.
    #[error("no indexable text")]
    NoText,

    /// A modern `.docx` (OOXML / ZIP container) could not be read — a malformed
    /// ZIP, a missing `word/document.xml`, or `.docx` support not compiled in
    /// (the `docx` cargo feature is disabled).
    #[error("malformed or unsupported .docx: {0}")]
    Docx(String),

    /// A Rich Text Format (`.rtf`) document could not be read or exceeded a
    /// configured or built-in resource limit.
    #[error("malformed or unsupported .rtf: {0}")]
    Rtf(String),

    /// Native PDF rendering or bounded export failed.
    #[error("{}", format_render_error(.0))]
    Render(String),
}

fn format_render_error(message: &str) -> std::borrow::Cow<'_, str> {
    if message.starts_with("Markdown export ")
        || message.starts_with("HTML export ")
        || message.starts_with("DOCX export ")
    {
        std::borrow::Cow::Borrowed(message)
    } else {
        std::borrow::Cow::Owned(format!("render failed: {message}"))
    }
}

impl Error {
    /// Return `true` when this error was caused by a configured or built-in
    /// resource limit (such as decompressed package size, extracted text size,
    /// XML reference/nesting/node caps, archive entry counts, export byte caps,
    /// or PDF page/size/depth limits) rather than structural corruption.
    pub fn is_limit_exceeded(&self) -> bool {
        match self {
            Error::Docx(message) => {
                message.starts_with("decompressed package bytes exceed limit")
                    || message.starts_with("extracted text exceeds limit")
                    || message.starts_with("field pre-expansion exceeds limit")
                    || message.starts_with("bookmark pre-expansion exceeds limit")
                    || message.starts_with("package has too many entries")
                    || message.starts_with("package declares too many entries")
                    || message.starts_with("package exceeds the total size budget")
                    || message.starts_with("part name too long")
                    || message.starts_with("document model: table nesting exceeds ")
                    || (message.starts_with("part ")
                        && (message.ends_with(" exceeds the size budget")
                            || message.ends_with(" exceeds the per-part size budget on save")))
                    || (message.starts_with("cannot read ")
                        && (message.ends_with(": decompressed package bytes exceed limit")
                            || message.contains(": too large: ")))
                    || message.ends_with(": image part name too long")
                    || message == "edit would exceed the node budget"
                    || message.ends_with(": edit would exceed the node budget")
                    || message.ends_with(": edit would exceed an element's attribute budget")
                    || message == "[Content_Types].xml has too many entries"
                    || message == "[Content_Types].xml has too many entries on save"
                    || message == "a .rels part has too many relationships"
                    || message.ends_with(" has too many relationships on save")
                    || message == "opc element has too many attributes"
                    || message == "element has too many attributes"
                    || message == "element has too many attributes to add another"
                    || message == "xml has too many nodes"
                    || message == "xml nesting too deep"
                    || message == "body range identity is too large"
                    || message.starts_with("edit operations JSON exceeds ")
                    || message.starts_with("invalid edit operations: operation count exceeds ")
                    || message.rsplit_once(": ").is_some_and(|(_, tail)| {
                        (tail.starts_with("XML entity/character references exceed limit (")
                            && tail.ends_with(')'))
                            || (tail.starts_with("XML nesting exceeds ")
                                && tail.ends_with(" elements"))
                    })
            }
            Error::PieceTable(message) => {
                message.starts_with("extracted text exceeds limit (")
                    || (message.starts_with("Prc grpprl length ")
                        && message.contains(" exceeds limit "))
                    || message.starts_with("Prc count exceeds limit ")
            }
            Error::Rtf(message) => {
                message.starts_with("extracted text exceeds limit (")
                    || message.starts_with("RTF group nesting exceeds ")
                    || message.starts_with("RTF table exceeds ")
                    || message.starts_with("RTF document exceeds ")
            }
            Error::Render(message) => {
                self.is_export_output_limit_exceeded()
                    || message.starts_with("rendered page count exceeds limit (")
                    || (message.starts_with("PDF output (")
                        && message.contains(") exceeds limit ("))
                    || message.starts_with("document model: table nesting exceeds ")
                    || message.starts_with("page scene exceeds the ")
                    || message.starts_with("page scene state depth exceeds the ")
            }
            Error::NotOle2
            | Error::Cfb(_)
            | Error::MissingStream(_)
            | Error::Fib(_)
            | Error::Encrypted { .. }
            | Error::UnsupportedVersion(_)
            | Error::NoText => false,
        }
    }

    /// Return `true` when this error was returned by a bounded Markdown, HTML,
    /// or DOCX export exceeding its configured output byte limit.
    pub fn is_export_output_limit_exceeded(&self) -> bool {
        matches!(
            self,
            Error::Render(message)
                if (message.starts_with("Markdown export ")
                    || message.starts_with("HTML export ")
                    || message.starts_with("DOCX export "))
                    && message.contains("exceeds the configured")
        )
    }
}

/// Convenience alias.
pub type Result<T> = std::result::Result<T, Error>;

#[cfg(test)]
mod tests {
    use super::Error;

    #[test]
    fn is_limit_exceeded_uses_anchored_patterns_and_covers_write_and_edit_limits() {
        // Misleading attacker-controlled part names inside non-limit errors must not match.
        assert!(!Error::Docx(
            "part too many entries.xml uses unsupported ZIP compression method (12)".into()
        )
        .is_limit_exceeded());
        assert!(!Error::Docx(
            "part word/foo: XML nesting exceeds 512.xml uses unsupported ZIP compression method (9)"
                .into()
        )
        .is_limit_exceeded());
        assert!(!Error::Render("no font found for glyph".into()).is_limit_exceeded());
        assert!(!Error::Rtf("unbalanced brace".into()).is_limit_exceeded());
        assert!(
            !Error::Rtf("unexpected token: extracted text exceeds limit (10)".into())
                .is_limit_exceeded()
        );

        // True resource-limit errors across open, write, edit, export, and render must match.
        for err in [
            Error::Docx("decompressed package bytes exceed limit (1024 bytes)".into()),
            Error::Docx("extracted text exceeds limit (1000 bytes)".into()),
            Error::Docx("field pre-expansion exceeds limit (16777216 bytes)".into()),
            Error::Docx("bookmark pre-expansion exceeds limit (33554432 bytes)".into()),
            Error::Docx("package has too many entries (70000 > 65536)".into()),
            Error::Docx(
                "word/_rels/document.xml.rels: XML entity/character references exceed limit (10)"
                    .into(),
            ),
            Error::Docx("word/document.xml: XML nesting exceeds 512 elements".into()),
            Error::Docx("document model: table nesting exceeds 64 levels".into()),
            Error::Docx("edit would exceed the node budget".into()),
            Error::Docx("replace_body_text: edit would exceed the node budget".into()),
            Error::Docx("part word/document.xml exceeds the size budget".into()),
            Error::Docx("edit operations JSON exceeds the configured 1048576-byte limit".into()),
            Error::Docx(
                "invalid edit operations: operation count exceeds the configured limit (1000)"
                    .into(),
            ),
            Error::Docx("part word/media/big.bin exceeds the size budget".into()),
            Error::PieceTable("extracted text exceeds limit (1000 bytes)".into()),
            Error::Rtf("extracted text exceeds limit (1000 bytes)".into()),
            Error::Rtf("RTF group nesting exceeds 512 levels".into()),
            Error::Rtf("RTF table exceeds 1024 cells per row".into()),
            Error::Rtf("RTF table exceeds 1000000 total cells".into()),
            Error::Rtf("RTF document exceeds 16384 pictures".into()),
            Error::Render("rendered page count exceeds limit (10)".into()),
            Error::Render("PDF output (1024 bytes) exceeds limit (16 bytes)".into()),
            Error::Render("document model: table nesting exceeds 64 levels".into()),
            Error::Render("Markdown export output exceeds the configured 16-byte limit".into()),
            Error::Render(
                "DOCX export output (32 bytes) exceeds the configured 16-byte limit".into(),
            ),
        ] {
            assert!(err.is_limit_exceeded(), "expected limit error: {err}");
        }
        let docx_limit = Error::Render(
            "DOCX export output (32 bytes) exceeds the configured 16-byte limit".into(),
        );
        assert!(docx_limit.is_export_output_limit_exceeded());
        assert_eq!(
            docx_limit.to_string(),
            "DOCX export output (32 bytes) exceeds the configured 16-byte limit"
        );
    }
}
