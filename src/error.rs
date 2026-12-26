//! Error type for `.doc` parsing.

/// Errors produced while opening or decoding a `.doc` file.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The input is neither an OLE2/CFB compound file (`.doc`) nor a ZIP package
    /// (`.docx`): an empty file, plain text, or another format, whatever its
    /// file extension says.
    #[error("not a Word document: the input is empty or is neither a .doc (OLE2/CFB) nor a .docx (ZIP) file")]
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

    /// The document is an unsupported pre-Word-97 version (`nFib < 0x00C1`,
    /// i.e. Word 6/95): all-8-bit text with a different FIB/piece-table layout.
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

    /// Native PDF rendering or bounded export failed.
    #[error("{}", format_render_error(.0))]
    Render(String),
}

fn format_render_error(message: &str) -> std::borrow::Cow<'_, str> {
    if message.starts_with("Markdown export ") || message.starts_with("HTML export ") {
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
                message.contains("decompressed package bytes exceed limit")
                    || message.contains("exceeds the size budget")
                    || message.contains("exceeds the per-part size budget")
                    || message.contains("exceeds the total size budget")
                    || message.contains("too large:")
                    || message.contains("too many entries")
                    || message.contains("part name too long")
                    || message.contains("XML entity/character references exceed limit")
                    || message.contains("XML nesting exceeds")
                    || message.contains("xml nesting too deep")
                    || message.contains("xml has too many nodes")
                    || message.contains("too many attributes")
                    || message.contains("too many relationships")
                    || message.contains("extracted text exceeds limit")
            }
            Error::PieceTable(message) => {
                message.contains("extracted text exceeds limit")
                    || message.contains("exceeds limit")
            }
            Error::Render(message) => {
                self.is_export_output_limit_exceeded()
                    || message.contains("rendered page count")
                    || message.contains("PDF output")
                    || message.contains("table nesting exceeds")
                    || message.contains("page scene exceeds")
                    || message.contains("page scene state depth exceeds")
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

    /// Return `true` when this error was returned by a bounded Markdown or HTML
    /// export exceeding its configured UTF-8 output byte limit.
    pub fn is_export_output_limit_exceeded(&self) -> bool {
        matches!(
            self,
            Error::Render(message)
                if (message.starts_with("Markdown export ")
                    || message.starts_with("HTML export "))
                    && message.contains("exceeds the configured")
        )
    }
}

/// Convenience alias.
pub type Result<T> = std::result::Result<T, Error>;
