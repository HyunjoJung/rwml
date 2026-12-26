//! Convert a Word `.doc` or `.docx` to Markdown, HTML, or plain text (the input
//! format is auto-detected).
//!
//! ```text
//! cargo run -p rwml --example convert -- file.docx md
//! cargo run -p rwml --example convert -- file.doc html
//! cargo run -p rwml --example convert -- file.docx txt
//! ```

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("usage: convert <file.doc|.docx> [md|html|txt]");
        return ExitCode::from(64);
    };
    let fmt = args.next().unwrap_or_else(|| "md".to_string());
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(err) => {
            eprintln!("read {path}: {err}");
            return ExitCode::from(1);
        }
    };
    let doc = match rwml::Document::open(&bytes) {
        Ok(doc) => doc,
        Err(err) => {
            eprintln!("parse {path}: {err}");
            return ExitCode::from(1);
        }
    };
    let out = match fmt.as_str() {
        "html" => doc.to_html(),
        "txt" => doc.text(),
        _ => doc.to_markdown(),
    };
    println!("{out}");
    ExitCode::SUCCESS
}
