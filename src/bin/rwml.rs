//! Command-line interface for extracting, converting, diagnosing, and rendering Word documents.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};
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
                eprintln!("usage: rwml extract <file.doc|.docx|.rtf>");
                return ExitCode::from(64);
            };
            if let Some(extra) = args.next() {
                eprintln!(
                    "unexpected extra argument {extra:?}\nusage: rwml extract <file.doc|.docx|.rtf>"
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
                eprintln!("usage: rwml diagnose <file.doc|.docx|.rtf>");
                return ExitCode::from(64);
            };
            if let Some(extra) = args.next() {
                eprintln!(
                    "unexpected extra argument {extra:?}\nusage: rwml diagnose <file.doc|.docx|.rtf>"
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
                eprintln!("usage: rwml convert <file.doc|.docx|.rtf> [txt|md|html]");
                return ExitCode::from(64);
            };
            let format = args.next().unwrap_or_else(|| "md".to_string());
            if let Some(extra) = args.next() {
                eprintln!("unexpected extra argument {extra:?}\nusage: rwml convert <file.doc|.docx|.rtf> [txt|md|html]");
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
                eprintln!("usage: rwml to-docx <input.doc|.docx|.rtf> <output.docx>");
                return ExitCode::from(64);
            };
            let Some(output) = args.next() else {
                eprintln!("usage: rwml to-docx <input.doc|.docx|.rtf> <output.docx>");
                return ExitCode::from(64);
            };
            if let Some(extra) = args.next() {
                eprintln!("unexpected extra argument {extra:?}\nusage: rwml to-docx <input.doc|.docx|.rtf> <output.docx>");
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
                    "usage: rwml to-pdf <input.doc|.docx|.rtf> <output.pdf> [--report-json report.json]"
                );
                return ExitCode::from(64);
            };
            let Some(output) = args.next() else {
                eprintln!(
                    "usage: rwml to-pdf <input.doc|.docx|.rtf> <output.pdf> [--report-json report.json]"
                );
                return ExitCode::from(64);
            };
            let mut report_json = None;
            while let Some(arg) = args.next() {
                if arg == "--report-json" {
                    let Some(path) = args.next() else {
                        eprintln!("usage: rwml to-pdf <input.doc|.docx|.rtf> <output.pdf> [--report-json report.json]");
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
        "corpus-report" => {
            let Some(dir) = args.next() else {
                eprintln!("usage: rwml corpus-report <dir>");
                return ExitCode::from(64);
            };
            if let Some(extra) = args.next() {
                eprintln!("unexpected extra argument {extra:?}\nusage: rwml corpus-report <dir>");
                return ExitCode::from(64);
            }
            corpus_report(Path::new(&dir))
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
    "usage: rwml <command> [args]\n\ncommands:\n  extract <file.doc|.docx|.rtf>\n  diagnose <file.doc|.docx|.rtf>\n  convert <file.doc|.docx|.rtf> [txt|md|html]\n  to-docx <input.doc|.docx|.rtf> <output.docx>\n  to-pdf <input.doc|.docx|.rtf> <output.pdf> [--report-json report.json] (requires render)\n  corpus-report <dir>\n  -V, --version"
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

#[derive(Default)]
struct CorpusExtStats {
    total: usize,
    opened: usize,
    failed: usize,
}

struct CorpusFileEntry {
    rel_path: String,
    ext: String,
    status: &'static str,
    format: Option<&'static str>,
    error_kind: Option<&'static str>,
    error: Option<String>,
    warnings: usize,
    content_warnings: usize,
}

fn corpus_report(root: &Path) -> ExitCode {
    if !root.is_dir() {
        eprintln!(
            "corpus-report {}: path does not exist or is not a directory",
            root.display()
        );
        return ExitCode::from(66);
    }

    let mut discovered = Vec::<(String, String, PathBuf)>::new();
    if let Err(err) = collect_word_files(root, root, &mut discovered) {
        eprintln!("corpus-report {}: {err}", root.display());
        return ExitCode::from(66);
    }
    discovered.sort_by(|a, b| a.0.cmp(&b.0));

    let mut by_ext = BTreeMap::<String, CorpusExtStats>::new();
    let mut by_error_kind = BTreeMap::<String, usize>::new();
    let mut files = Vec::<CorpusFileEntry>::with_capacity(discovered.len());
    let mut opened = 0usize;
    let mut failed = 0usize;
    let mut files_with_warnings = 0usize;
    let mut total_warnings = 0usize;
    let mut files_with_content_warnings = 0usize;
    let mut total_content_warnings = 0usize;

    for (rel_path, ext, full_path) in discovered {
        let ext_stats = by_ext.entry(ext.clone()).or_default();
        ext_stats.total += 1;

        let path_str = full_path.to_string_lossy();
        match read_file(&path_str).and_then(|bytes| rwml::Document::open(&bytes)) {
            Ok(doc) => {
                opened += 1;
                ext_stats.opened += 1;
                let report = doc.report();
                let format = match report.format {
                    rwml::DocumentFormat::Doc => "doc",
                    rwml::DocumentFormat::Docx => "docx",
                    rwml::DocumentFormat::Rtf => "rtf",
                    _ => "unknown",
                };
                let warnings = report.warnings.len();
                let content_warnings = doc.content_warnings().len();
                if warnings > 0 {
                    files_with_warnings += 1;
                    total_warnings += warnings;
                }
                if content_warnings > 0 {
                    files_with_content_warnings += 1;
                    total_content_warnings += content_warnings;
                }
                files.push(CorpusFileEntry {
                    rel_path,
                    ext,
                    status: "opened",
                    format: Some(format),
                    error_kind: None,
                    error: None,
                    warnings,
                    content_warnings,
                });
            }
            Err(err) => {
                failed += 1;
                ext_stats.failed += 1;
                let kind = classify_corpus_error(&err);
                *by_error_kind.entry(kind.to_string()).or_default() += 1;
                files.push(CorpusFileEntry {
                    rel_path,
                    ext,
                    status: "failed",
                    format: None,
                    error_kind: Some(kind),
                    error: Some(err.to_string()),
                    warnings: 0,
                    content_warnings: 0,
                });
            }
        }
    }

    let summary = CorpusReportSummary {
        total: files.len(),
        opened,
        failed,
        by_ext,
        by_error_kind,
        files_with_warnings,
        total_warnings,
        files_with_content_warnings,
        total_content_warnings,
        files,
    };
    let json = format_corpus_report_json(&summary);
    println!("{json}");
    ExitCode::SUCCESS
}

struct CorpusReportSummary {
    total: usize,
    opened: usize,
    failed: usize,
    by_ext: BTreeMap<String, CorpusExtStats>,
    by_error_kind: BTreeMap<String, usize>,
    files_with_warnings: usize,
    total_warnings: usize,
    files_with_content_warnings: usize,
    total_content_warnings: usize,
    files: Vec<CorpusFileEntry>,
}

fn collect_word_files(
    root: &Path,
    dir: &Path,
    out: &mut Vec<(String, String, PathBuf)>,
) -> std::io::Result<()> {
    let mut entries = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        entries.push(entry?);
    }
    entries.sort_by_key(|entry| entry.file_name());

    for entry in entries {
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_word_files(root, &path, out)?;
        } else if file_type.is_file() {
            let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else {
                continue;
            };
            let lower = format!(".{}", ext.to_ascii_lowercase());
            if lower != ".doc" && lower != ".docx" && lower != ".rtf" {
                continue;
            }
            let rel = path.strip_prefix(root).unwrap_or(&path);
            let rel_posix = rel
                .components()
                .map(|part| part.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            out.push((rel_posix, lower, path));
        }
    }
    Ok(())
}

fn classify_corpus_error(err: &rwml::Error) -> &'static str {
    if err.is_limit_exceeded() {
        return "limit_exceeded";
    }
    match err {
        rwml::Error::NotOle2 => "not_word_document",
        rwml::Error::Cfb(_) => "invalid_cfb",
        rwml::Error::MissingStream(_) => "missing_stream",
        rwml::Error::Fib(_) => "malformed_fib",
        rwml::Error::PieceTable(_) => "malformed_piece_table",
        rwml::Error::Encrypted { obfuscated: true } => "encrypted_obfuscated",
        rwml::Error::Encrypted { obfuscated: false } => "encrypted",
        rwml::Error::UnsupportedVersion(_) => "unsupported_word_version",
        rwml::Error::NoText => "no_text",
        rwml::Error::Docx(message) => {
            if message.starts_with("read ") {
                "read_error"
            } else if message.contains("encrypted") {
                "encrypted_ooxml"
            } else {
                "invalid_docx"
            }
        }
        rwml::Error::Rtf(_) => "invalid_rtf",
        rwml::Error::Render(_) => "render_error",
        _ => "unknown_error",
    }
}

fn format_corpus_report_json(summary: &CorpusReportSummary) -> String {
    let mut out = String::new();
    out.push_str("{\"schema\":\"rwml.corpus-report.v1\"");
    let _ = write!(
        out,
        ",\"total\":{},\"opened\":{},\"failed\":{}",
        summary.total, summary.opened, summary.failed
    );
    out.push_str(",\"by_ext\":{");
    for (idx, (ext, stats)) in summary.by_ext.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_string(&mut out, ext);
        let _ = write!(
            out,
            ":{{\"total\":{},\"opened\":{},\"failed\":{}}}",
            stats.total, stats.opened, stats.failed
        );
    }
    out.push_str("},\"by_error_kind\":{");
    for (idx, (kind, count)) in summary.by_error_kind.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        push_json_string(&mut out, kind);
        let _ = write!(out, ":{count}");
    }
    let _ = write!(
        out,
        "}},\"warnings_summary\":{{\"files_with_warnings\":{},\"total_warnings\":{},\"files_with_content_warnings\":{},\"total_content_warnings\":{}}},\"files\":[",
        summary.files_with_warnings,
        summary.total_warnings,
        summary.files_with_content_warnings,
        summary.total_content_warnings
    );
    for (idx, entry) in summary.files.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push_str("{\"path\":");
        push_json_string(&mut out, &entry.rel_path);
        out.push_str(",\"ext\":");
        push_json_string(&mut out, &entry.ext);
        out.push_str(",\"status\":");
        push_json_string(&mut out, entry.status);
        out.push_str(",\"format\":");
        match entry.format {
            Some(fmt) => push_json_string(&mut out, fmt),
            None => out.push_str("null"),
        }
        out.push_str(",\"error_kind\":");
        match entry.error_kind {
            Some(kind) => push_json_string(&mut out, kind),
            None => out.push_str("null"),
        }
        out.push_str(",\"error\":");
        match &entry.error {
            Some(msg) => push_json_string(&mut out, msg),
            None => out.push_str("null"),
        }
        let _ = write!(
            out,
            ",\"warnings\":{},\"content_warnings\":{}}}",
            entry.warnings, entry.content_warnings
        );
    }
    out.push_str("]}");
    out
}

fn push_json_string(out: &mut String, value: &str) {
    out.push('"');
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
