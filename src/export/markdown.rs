//! `.doc` → Markdown (GitHub-Flavored) exporter.
//!
//! Headings use `#`; bold/italic/strike use `**`/`*`/`~~`; hyperlinks use
//! `[text](url)`; lists use native `1.`/`-` with indentation by nesting level.
//! Rectangular, single-paragraph-cell tables become GFM pipe tables; tables with
//! merged cells or block content fall back to embedded HTML `<table>` (which GFM
//! permits), so nothing is silently lost.

use super::{estimated_data_uri_len, BoundedString};
use crate::error::Result;
use crate::model::{Block, DocModel, FieldRole, Paragraph, Run, Table};

pub(crate) fn render(doc: &DocModel) -> String {
    render_with_max_bytes(doc, usize::MAX).unwrap_or_default()
}

pub(crate) fn render_with_max_bytes(doc: &DocModel, max_bytes: usize) -> Result<String> {
    let mut out = BoundedString::new(max_bytes, "Markdown");
    let mut first = true;
    for block in &doc.blocks {
        let mut chunk = BoundedString::with_reported_limit(out.remaining(), max_bytes, "Markdown");
        write_block(block, &mut chunk)?;
        let chunk = chunk.into_inner();
        if chunk.is_empty() {
            continue;
        }
        if matches!(block, Block::Paragraph(p) if p.props.page_break_before) && !first {
            out.push_str("\n\n\\pagebreak")?;
        }
        if !first {
            out.push_str("\n\n")?;
        }
        out.push_str(&chunk)?;
        first = false;
    }
    Ok(out.into_inner())
}

fn write_block(block: &Block, out: &mut BoundedString) -> Result<()> {
    match block {
        Block::Paragraph(p) => write_paragraph(p, out),
        Block::Table(t) => write_table(t, out),
        Block::Image(img) => write_image(img, out),
        Block::Chart(chart) => {
            out.push_str("![")?;
            out.push_str(
                chart
                    .alt
                    .as_deref()
                    .or(chart.title.as_deref())
                    .unwrap_or("chart"),
            )?;
            out.push_str("]()")
        }
        Block::PageBreak | Block::SectionBreak(_) => out.push_str("\\pagebreak"),
    }
}

fn write_paragraph(p: &Paragraph, out: &mut BoundedString) -> Result<()> {
    if let Some(level) = p.props.heading_level {
        for _ in 0..level.clamp(1, 6) {
            out.push('#')?;
        }
        out.push(' ')?;
    } else if let Some(list) = &p.props.list {
        for _ in 0..list.level {
            out.push_str("  ")?;
        }
        out.push_str(if list.ordered { "1. " } else { "- " })?;
    }
    write_runs(&p.runs, out)
}

fn write_runs(runs: &[Run], out: &mut BoundedString) -> Result<()> {
    for run in runs {
        if let Some(image) = &run.image {
            write_image(image, out)?;
            continue;
        }
        if run.text.is_empty() {
            continue;
        }
        let escaped = escape(&run.text);
        // Don't wrap whitespace-only runs in emphasis (would emit `** **`).
        let styled = if run.text.trim().is_empty() {
            escaped
        } else {
            emphasis(escaped, run)
        };
        match &run.field {
            FieldRole::Hyperlink { url } => {
                out.push('[')?;
                out.push_str(&styled)?;
                out.push_str("](")?;
                out.push_str(&escape_url(url))?;
                out.push(')')?;
            }
            _ => out.push_str(&styled)?,
        }
    }
    Ok(())
}

fn escaped_image_alt(image: &crate::model::Image) -> String {
    escape(
        &image
            .alt
            .as_deref()
            .unwrap_or("image")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" "),
    )
}

fn write_image(image: &crate::model::Image, out: &mut BoundedString) -> Result<()> {
    let alt = escaped_image_alt(image);
    if let Some(est) = estimated_data_uri_len(image) {
        // Avoid base64-encoding a large image when the result would exceed the cap.
        out.check_additional(alt.len().saturating_add(est).saturating_add(5))?;
    }
    match crate::image::data_uri(image) {
        Some(src) => {
            out.push_str("![")?;
            out.push_str(&alt)?;
            out.push_str("](")?;
            out.push_str(&src)?;
            out.push(')')
        }
        None => {
            out.push_str("\\[image unavailable: ")?;
            out.push_str(&alt)?;
            out.push_str("\\]")
        }
    }
}

#[cfg(test)]
fn render_image(image: &crate::model::Image) -> String {
    let mut out = BoundedString::new(usize::MAX, "Markdown");
    let _ = write_image(image, &mut out);
    out.into_inner()
}

fn emphasis(text: String, run: &Run) -> String {
    let mut t = text;
    if run.props.strike {
        t = format!("~~{t}~~");
    }
    if run.props.bold && run.props.italic {
        t = format!("***{t}***");
    } else if run.props.bold {
        t = format!("**{t}**");
    } else if run.props.italic {
        t = format!("*{t}*");
    }
    t
}

fn write_table(t: &Table, out: &mut BoundedString) -> Result<()> {
    let has_inline_image = t.rows.iter().any(|row| {
        row.cells.iter().any(|cell| {
            cell.blocks.iter().any(|block| {
                matches!(block, Block::Paragraph(p) if p.runs.iter().any(|run| run.image.is_some()))
            })
        })
    });
    if !t.is_simple_grid() || t.rows.is_empty() || has_inline_image {
        // Merges, block content, or images: preserve rich cell content and
        // text/image order rather than reducing the cell to its plain text.
        return super::html::write_table_fragment(t, out);
    }
    // Cap the column count: every row is padded to `ncols`, so an unbounded `ncols` makes a
    // crafted table O(rows × cols) (both attacker-sized). Word allows at most 63 columns, so
    // 64 never truncates a real table while bounding the padding to O(rows).
    const MAX_MD_COLS: usize = 64;
    let ncols = t
        .rows
        .iter()
        .map(|r| r.cells.len())
        .max()
        .unwrap_or(0)
        .min(MAX_MD_COLS);
    if ncols == 0 {
        return super::html::write_table_fragment(t, out);
    }
    let write_row = |row: &crate::model::Row, out: &mut BoundedString| -> Result<()> {
        out.push_str("| ")?;
        for c in 0..ncols {
            if c > 0 {
                out.push_str(" | ")?;
            }
            if let Some(cell) = row.cells.get(c) {
                let text = cell.text().replace('|', "\\|").replace('\n', "<br>");
                out.push_str(&text)?;
            }
        }
        out.push_str(" |")
    };
    // GFM requires a header row + separator; use the first row as the header.
    write_row(&t.rows[0], out)?;
    out.push('\n')?;
    out.push_str("| ")?;
    for c in 0..ncols {
        if c > 0 {
            out.push_str(" | ")?;
        }
        out.push_str("---")?;
    }
    out.push_str(" |")?;
    for row in &t.rows[1..] {
        out.push('\n')?;
        write_row(row, out)?;
    }
    Ok(())
}

#[cfg(test)]
fn render_table(t: &Table) -> String {
    let mut out = BoundedString::new(usize::MAX, "Markdown");
    let _ = write_table(t, &mut out);
    out.into_inner()
}

/// Escape Markdown inline metacharacters in run text.
fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '|' => {
                out.push('\\');
                out.push(ch);
            }
            _ => out.push(ch),
        }
    }
    out
}

fn escape_url(s: &str) -> String {
    s.replace(' ', "%20").replace(')', "%29")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn para(runs: Vec<Run>) -> Block {
        Block::Paragraph(Paragraph {
            props: ParaProps::default(),
            runs,
        })
    }
    fn run(text: &str, bold: bool, italic: bool) -> Run {
        Run {
            text: text.to_string(),
            props: CharProps {
                bold,
                italic,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn bold_italic_and_heading() {
        let doc = DocModel {
            blocks: vec![
                Block::Paragraph(Paragraph {
                    props: ParaProps {
                        heading_level: Some(2),
                        ..Default::default()
                    },
                    runs: vec![run("제목", false, false)],
                }),
                para(vec![
                    run("bold", true, false),
                    run(" and ", false, false),
                    run("it", false, true),
                ]),
            ],
            meta: DocMeta::default(),
            ..Default::default()
        };
        let md = render(&doc);
        assert_eq!(md, "## 제목\n\n**bold** and *it*");
    }

    #[test]
    fn gfm_table() {
        let cell = |s: &str| Cell {
            blocks: vec![para(vec![run(s, false, false)])],
            ..Default::default()
        };
        let t = Table {
            rows: vec![
                Row {
                    cells: vec![cell("A"), cell("B")],
                },
                Row {
                    cells: vec![cell("1"), cell("2")],
                },
            ],
            header_rows: 0,
            ..Default::default()
        };
        let md = render(&DocModel {
            blocks: vec![Block::Table(t)],
            meta: DocMeta::default(),
            ..Default::default()
        });
        assert_eq!(md, "| A | B |\n| --- | --- |\n| 1 | 2 |");
    }

    #[test]
    fn table_column_count_is_capped() {
        // A table far wider than any real one (Word maxes at 63 columns). The GFM renderer
        // pads every row to the column count, so an uncapped width makes a crafted wide×tall
        // table O(rows × cols); the cap keeps it linear.
        let cell = |s: &str| Cell {
            blocks: vec![para(vec![run(s, false, false)])],
            ..Default::default()
        };
        let wide: Vec<Cell> = (0..1000).map(|i| cell(&i.to_string())).collect();
        let t = Table {
            rows: vec![
                Row { cells: wide },
                Row {
                    cells: vec![cell("x")],
                },
            ],
            header_rows: 0,
            ..Default::default()
        };
        let header_line = render_table(&t).lines().next().unwrap().to_string();
        // 64 capped columns ⇒ 65 pipe characters, not 1001.
        assert_eq!(header_line.matches('|').count(), 65);
    }

    #[test]
    fn zero_column_table_falls_back_to_html() {
        let t = Table {
            rows: vec![Row { cells: Vec::new() }],
            header_rows: 0,
            ..Default::default()
        };
        let md = render(&DocModel {
            blocks: vec![Block::Table(t)],
            meta: DocMeta::default(),
            ..Default::default()
        });
        assert_eq!(md, "<table><tbody><tr></tr></tbody></table>");
    }

    #[test]
    fn hyperlink() {
        let r = Run {
            text: "site".to_string(),
            field: FieldRole::Hyperlink {
                url: "https://x.io".to_string(),
            },
            ..Default::default()
        };
        assert_eq!(
            render(&DocModel {
                blocks: vec![para(vec![r])],
                meta: DocMeta::default(),
                ..Default::default()
            }),
            "[site](https://x.io)"
        );
    }

    #[test]
    fn paragraph_page_break_before_emits_page_break_marker() {
        let doc = DocModel {
            blocks: vec![
                para(vec![run("Cover", false, false)]),
                Block::Paragraph(Paragraph {
                    props: ParaProps {
                        page_break_before: true,
                        ..Default::default()
                    },
                    runs: vec![run("Detail", false, false)],
                }),
            ],
            meta: DocMeta::default(),
            ..Default::default()
        };
        assert_eq!(render(&doc), "Cover\n\n\\pagebreak\n\nDetail");
    }

    #[test]
    fn block_and_inline_images_use_escaped_alt_text() {
        let doc = DocModel {
            blocks: vec![
                Block::Image(Image {
                    alt: Some("Block [chart]".to_string()),
                    ..Image::default()
                }),
                para(vec![Run {
                    image: Some(Image {
                        alt: Some("Inline <icon>".to_string()),
                        ..Image::default()
                    }),
                    ..Run::default()
                }]),
            ],
            ..DocModel::default()
        };

        assert_eq!(
            render(&doc),
            "\\[image unavailable: Block \\[chart\\]\\]\n\n\\[image unavailable: Inline \\<icon\\>\\]"
        );
    }

    #[test]
    fn image_data_uri_preserves_block_and_inline_order_and_escaped_alt() {
        let image = Image {
            alt: Some("a]\\b\n<icon>|".into()),
            bytes: Some(vec![1, 2, 3]),
            mime: Some("image/png".into()),
            ..Image::default()
        };
        let doc = DocModel {
            blocks: vec![
                Block::Image(image.clone()),
                para(vec![
                    run("before", false, false),
                    Run {
                        image: Some(image),
                        ..Run::default()
                    },
                    run("after", false, false),
                ]),
            ],
            ..DocModel::default()
        };
        let target = "![a\\]\\\\b \\<icon\\>\\|](data:image/png;base64,AQID)";
        assert_eq!(render(&doc), format!("{target}\n\nbefore{target}after"));
        assert_eq!(
            super::super::html::render(&doc)
                .matches("data:image/png;base64,AQID")
                .count(),
            2
        );
    }

    #[test]
    fn table_images_preserve_mixed_content_in_html_fallback() {
        for span in [1, 2] {
            let table = Table {
                rows: vec![Row {
                    cells: vec![Cell {
                        col_span: span,
                        blocks: vec![para(vec![
                            run("before<&>", false, false),
                            Run {
                                image: Some(Image {
                                    alt: Some("\"icon\"".into()),
                                    bytes: Some(vec![1, 2, 3]),
                                    mime: Some("image/png".into()),
                                    ..Image::default()
                                }),
                                ..Run::default()
                            },
                            run("after", false, false),
                        ])],
                        ..Cell::default()
                    }],
                }],
                ..Table::default()
            };
            let output = render_table(&table);
            assert!(output.starts_with("<table>"));
            assert!(output.contains("before&lt;&amp;&gt;<img src=\"data:image/png;base64,AQID\" alt=\"&quot;icon&quot;\">after"));
        }
    }

    #[test]
    fn unsupported_image_is_explicit_in_markdown_and_table_fallback() {
        let image = Image {
            alt: Some("</span><script>bad</script>".into()),
            bytes: Some(vec![1, 2, 3]),
            mime: Some("image/svg+xml".into()),
            ..Image::default()
        };
        let markdown = render_image(&image);
        assert!(markdown.starts_with("\\[image unavailable:"));
        assert!(!markdown.contains("data:"));
        assert!(!markdown.contains("<script>"));
        let table = Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![para(vec![Run {
                        image: Some(image),
                        ..Run::default()
                    }])],
                    ..Cell::default()
                }],
            }],
            ..Table::default()
        };
        let output = render_table(&table);
        assert!(output.contains("image unavailable: &lt;/span&gt;&lt;script&gt;bad&lt;/script&gt;"));
        assert!(!output.contains("<script>"));
        assert!(!output.contains("data:"));
    }
}
