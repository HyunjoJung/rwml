//! Command-line interface for extracting, converting, diagnosing, and rendering Word documents.

use std::io::Read;
use std::process::ExitCode;

/// Maximum input file size the CLI will read into memory (512 MiB).
const MAX_INPUT_BYTES: u64 = 512 << 20;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(command) = args.next() else {
        eprintln!("{}", usage());
        return ExitCode::from(64);
    };

    match command.as_str() {
        "extract" => {
            let Some(path) = args.next() else {
                eprintln!("usage: rwml extract <file.doc|.docx>");
                return ExitCode::from(64);
            };
            if let Some(extra) = args.next() {
                eprintln!(
                    "unexpected extra argument {extra:?}\nusage: rwml extract <file.doc|.docx>"
                );
                return ExitCode::from(64);
            }
            let text = open_document(&path).and_then(|doc| {
                print_content_warnings(&path, &doc);
                indexable_text(&doc)
            });
            match text {
                Ok(text) => {
                    print!("{text}");
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{path}: {e}");
                    ExitCode::from(1)
                }
            }
        }
        "diagnose" => {
            let Some(path) = args.next() else {
                eprintln!("usage: rwml diagnose <file.doc|.docx>");
                return ExitCode::from(64);
            };
            if let Some(extra) = args.next() {
                eprintln!(
                    "unexpected extra argument {extra:?}\nusage: rwml diagnose <file.doc|.docx>"
                );
                return ExitCode::from(64);
            }
            match read_file(&path).and_then(|bytes| rwml::Document::open(&bytes)) {
                Ok(doc) => {
                    let report = doc.report();
                    println!(
                        "{}",
                        report.to_json_with_content_warnings(&doc.content_warnings())
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{path}: {e}");
                    ExitCode::from(1)
                }
            }
        }
        "convert" => {
            let Some(path) = args.next() else {
                eprintln!("usage: rwml convert <file.doc|.docx> [txt|md|html]");
                return ExitCode::from(64);
            };
            let format = args.next().unwrap_or_else(|| "md".to_string());
            if let Some(extra) = args.next() {
                eprintln!("unexpected extra argument {extra:?}\nusage: rwml convert <file.doc|.docx> [txt|md|html]");
                return ExitCode::from(64);
            }
            match open_document(&path) {
                Ok(doc) => {
                    let converted = match format.as_str() {
                        "txt" => {
                            // Text needs no model, so find the warnings before holding it.
                            doc.content_warnings();
                            Some(doc.text())
                        }
                        "md" => Some(doc.to_markdown()),
                        "html" => Some(doc.to_html()),
                        _ => None,
                    };
                    print_content_warnings(&path, &doc);
                    if let Some(converted) = converted {
                        println!("{converted}");
                        ExitCode::SUCCESS
                    } else {
                        eprintln!("unknown convert format {format:?}; expected txt, md, or html");
                        ExitCode::from(64)
                    }
                }
                Err(e) => {
                    eprintln!("{path}: {e}");
                    ExitCode::from(1)
                }
            }
        }
        "to-docx" => {
            let Some(input) = args.next() else {
                eprintln!("usage: rwml to-docx <input.doc|.docx> <output.docx>");
                return ExitCode::from(64);
            };
            let Some(output) = args.next() else {
                eprintln!("usage: rwml to-docx <input.doc|.docx> <output.docx>");
                return ExitCode::from(64);
            };
            if let Some(extra) = args.next() {
                eprintln!("unexpected extra argument {extra:?}\nusage: rwml to-docx <input.doc|.docx> <output.docx>");
                return ExitCode::from(64);
            }
            match open_document(&input)
                .map(|doc| {
                    let bytes = doc.to_docx_with_notes_in_body();
                    print_content_warnings(&input, &doc);
                    bytes
                })
                .and_then(|bytes| write_file(&output, &bytes))
            {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{input}: {e}");
                    ExitCode::from(1)
                }
            }
        }
        #[cfg(feature = "render")]
        "to-pdf" => {
            let Some(input) = args.next() else {
                eprintln!(
                    "usage: rwml to-pdf <input.doc|.docx> <output.pdf> [--report-json report.json]"
                );
                return ExitCode::from(64);
            };
            let Some(output) = args.next() else {
                eprintln!(
                    "usage: rwml to-pdf <input.doc|.docx> <output.pdf> [--report-json report.json]"
                );
                return ExitCode::from(64);
            };
            let mut report_json = None;
            while let Some(arg) = args.next() {
                if arg == "--report-json" {
                    let Some(path) = args.next() else {
                        eprintln!("usage: rwml to-pdf <input.doc|.docx> <output.pdf> [--report-json report.json]");
                        return ExitCode::from(64);
                    };
                    report_json = Some(path);
                } else {
                    eprintln!("unknown to-pdf option {arg:?}");
                    return ExitCode::from(64);
                }
            }

            match render_pdf(&input, &output, report_json.as_deref()) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{input}: {e}");
                    ExitCode::from(1)
                }
            }
        }
        #[cfg(not(feature = "render"))]
        "to-pdf" => {
            eprintln!("rwml to-pdf requires the render feature");
            ExitCode::from(64)
        }
        "-V" | "--version" => {
            if let Some(extra) = args.next() {
                eprintln!("unexpected extra argument {extra:?}\nusage: rwml --version");
                return ExitCode::from(64);
            }
            println!("rwml {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        "-h" | "--help" | "help" => {
            println!("{}", usage());
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("unknown command {command:?}\n{}", usage());
            ExitCode::from(64)
        }
    }
}

fn usage() -> &'static str {
    "usage: rwml <command> [args]\n\ncommands:\n  extract <file.doc|.docx>\n  diagnose <file.doc|.docx>\n  convert <file.doc|.docx> [txt|md|html]\n  to-docx <input.doc|.docx> <output.docx>\n  to-pdf <input.doc|.docx> <output.pdf> [--report-json report.json] (requires render)\n  -V, --version"
}

fn read_file(path: &str) -> rwml::Result<Vec<u8>> {
    read_file_with_limit(path, MAX_INPUT_BYTES)
}

fn read_file_with_limit(path: &str, max_bytes: u64) -> rwml::Result<Vec<u8>> {
    let file =
        std::fs::File::open(path).map_err(|e| rwml::Error::Docx(format!("read {path}: {e}")))?;
    let meta = file
        .metadata()
        .map_err(|e| rwml::Error::Docx(format!("read {path}: {e}")))?;
    if meta.len() > max_bytes {
        return Err(rwml::Error::Docx(format!(
            "read {path}: input size {} bytes exceeds the {max_bytes}-byte CLI limit",
            meta.len()
        )));
    }
    let mut bytes = Vec::new();
    file.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| rwml::Error::Docx(format!("read {path}: {e}")))?;
    if bytes.len() as u64 > max_bytes {
        return Err(rwml::Error::Docx(format!(
            "read {path}: input size exceeds the {max_bytes}-byte CLI limit"
        )));
    }
    Ok(bytes)
}

fn open_document(path: &str) -> rwml::Result<rwml::Document> {
    read_file(path).and_then(|bytes| rwml::Document::open(&bytes))
}

/// Name any content the output will lack. A conversion that builds the document model
/// of a legacy `.doc` finds the warnings on the way, so call this after it: asking first
/// can build the model twice. Plain text needs no model, so `extract` and `convert ...
/// txt` ask first and do not hold the text while a model is built for the warnings.
fn print_content_warnings(path: &str, doc: &rwml::Document) {
    for warning in doc.content_warnings() {
        eprintln!("{path}: warning: {warning}");
    }
}

/// The text of [`rwml::extract_text`] for an already opened document.
fn indexable_text(doc: &rwml::Document) -> rwml::Result<String> {
    let text = doc.text();
    if text.chars().any(char::is_alphanumeric) {
        Ok(text)
    } else {
        Err(rwml::Error::NoText)
    }
}

fn write_file(path: &str, bytes: &[u8]) -> rwml::Result<()> {
    std::fs::write(path, bytes).map_err(|e| rwml::Error::Docx(format!("write {path}: {e}")))
}

#[cfg(feature = "render")]
fn render_pdf(input: &str, output: &str, report_json: Option<&str>) -> rwml::Result<()> {
    let doc = open_document(input)?;
    #[cfg(feature = "bundled-fonts")]
    let fonts = vec![
        rwml_fonts::noto_sans_kr_subset_with_hanja().to_vec(),
        rwml_fonts::noto_sans_arabic_subset().to_vec(),
        rwml_fonts::noto_sans_hebrew_subset().to_vec(),
    ];
    #[cfg(not(feature = "bundled-fonts"))]
    let fonts: Vec<Vec<u8>> = Vec::new();

    if let Some(report_path) = report_json {
        let rendered = doc.try_to_pdf_with_fonts_and_report(&fonts);
        print_content_warnings(input, &doc);
        let rendered = rendered?;
        write_file(output, &rendered.pdf)?;
        let json = rendered
            .report
            .to_json_with_content_warnings(&doc.content_warnings());
        write_file(report_path, json.as_bytes())?;
    } else {
        let pdf = doc.try_to_pdf_with_fonts(&fonts);
        print_content_warnings(input, &doc);
        write_file(output, &pdf?)?;
    }
    Ok(())
}
