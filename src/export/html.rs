//! `.doc` → semantic HTML exporter.
//!
//! Emits a fragment (no `<html>`/`<head>` wrapper) so it composes into previews:
//! `<h1>`–`<h6>`, `<strong>`/`<em>`/`<u>`/`<s>`, `<a href>`, nested `<ol>`/`<ul>`,
//! and `<table>` with `colspan`/`rowspan`. Hidden (`fVanish`) runs are omitted.

use super::{estimated_data_uri_len, BoundedString};
use crate::error::Result;
use crate::model::{Align, Block, Cell, DocModel, FieldRole, ParaProps, Paragraph, Run, Table};

pub(crate) fn render(doc: &DocModel) -> String {
    render_with_max_bytes(doc, usize::MAX).unwrap_or_default()
}

pub(crate) fn render_with_max_bytes(doc: &DocModel, max_bytes: usize) -> Result<String> {
    let mut out = BoundedString::new(max_bytes, "HTML");
    let mut stack: Vec<bool> = Vec::new(); // ordered flag per open list level
    for block in &doc.blocks {
        if matches!(block, Block::Paragraph(p) if p.props.page_break_before) && !out.is_empty() {
            close_lists(&mut out, &mut stack)?;
            out.push_str("<hr class=\"page-break\">")?;
        }
        match block {
            Block::Paragraph(Paragraph {
                runs,
                props: ParaProps {
                    list: Some(list), ..
                },
            }) => {
                adjust_lists(&mut out, &mut stack, list.level as usize, list.ordered)?;
                out.push_str("<li>")?;
                write_runs(runs, &mut out)?;
                out.push_str("</li>")?;
            }
            other => {
                close_lists(&mut out, &mut stack)?;
                write_block(other, &mut out)?;
            }
        }
    }
    close_lists(&mut out, &mut stack)?;
    Ok(out.into_inner())
}

fn adjust_lists(
    out: &mut BoundedString,
    stack: &mut Vec<bool>,
    level: usize,
    ordered: bool,
) -> Result<()> {
    while stack.len() > level + 1 {
        let o = stack.pop().unwrap_or(false);
        out.push_str(if o { "</ol>" } else { "</ul>" })?;
    }
    while stack.len() < level + 1 {
        stack.push(ordered);
        out.push_str(if ordered { "<ol>" } else { "<ul>" })?;
    }
    if stack.last().copied() != Some(ordered) {
        let o = stack.pop().unwrap_or(false);
        out.push_str(if o { "</ol>" } else { "</ul>" })?;
        stack.push(ordered);
        out.push_str(if ordered { "<ol>" } else { "<ul>" })?;
    }
    Ok(())
}

fn close_lists(out: &mut BoundedString, stack: &mut Vec<bool>) -> Result<()> {
    while let Some(o) = stack.pop() {
        out.push_str(if o { "</ol>" } else { "</ul>" })?;
    }
    Ok(())
}

fn write_block(block: &Block, out: &mut BoundedString) -> Result<()> {
    match block {
        Block::Paragraph(p) => write_paragraph(p, out),
        Block::Table(t) => write_table_fragment(t, out),
        Block::Image(img) => write_image(img, out),
        Block::Chart(chart) => {
            out.push_str("<figure class=\"chart\" aria-label=\"")?;
            out.push_str(&escape_attr(
                chart
                    .alt
                    .as_deref()
                    .or(chart.title.as_deref())
                    .unwrap_or("chart"),
            ))?;
            out.push_str("\"></figure>")
        }
        Block::PageBreak => out.push_str("<hr class=\"page-break\">"),
        Block::SectionBreak(_) => out.push_str("<hr class=\"section-break\">"),
    }
}

fn write_paragraph(p: &Paragraph, out: &mut BoundedString) -> Result<()> {
    let style = align_style(p.props.align);
    if let Some(level) = p.props.heading_level {
        let n = level.clamp(1, 6);
        out.push_str(&format!("<h{n}{style}>"))?;
        write_runs(&p.runs, out)?;
        return out.push_str(&format!("</h{n}>"));
    }
    out.push_str("<p")?;
    out.push_str(style)?;
    out.push('>')?;
    write_runs(&p.runs, out)?;
    out.push_str("</p>")
}

fn align_style(align: Align) -> &'static str {
    match align {
        Align::Left => "",
        Align::Center => " style=\"text-align:center\"",
        Align::Right => " style=\"text-align:right\"",
        Align::Justify => " style=\"text-align:justify\"",
    }
}

fn write_runs(runs: &[Run], out: &mut BoundedString) -> Result<()> {
    for run in runs {
        if let Some(img) = &run.image {
            write_image(img, out)?;
            continue;
        }
        if run.props.hidden {
            continue;
        }
        let mut t = escape(&run.text);
        if t.is_empty() {
            continue;
        }
        if run.props.strike {
            t = format!("<s>{t}</s>");
        }
        if run.props.underline {
            t = format!("<u>{t}</u>");
        }
        if run.props.italic {
            t = format!("<em>{t}</em>");
        }
        if run.props.bold {
            t = format!("<strong>{t}</strong>");
        }
        match &run.field {
            FieldRole::Hyperlink { url } => {
                out.push_str("<a href=\"")?;
                out.push_str(&escape_attr(url))?;
                out.push_str("\">")?;
                out.push_str(&t)?;
                out.push_str("</a>")?;
            }
            _ => out.push_str(&t)?,
        }
    }
    Ok(())
}

fn escaped_image_alt(image: &crate::model::Image) -> String {
    escape_attr(image.alt.as_deref().unwrap_or("image"))
}

fn write_image(image: &crate::model::Image, out: &mut BoundedString) -> Result<()> {
    let alt = escaped_image_alt(image);
    if let Some(est) = estimated_data_uri_len(image) {
        out.check_additional(alt.len().saturating_add(est).saturating_add(19))?;
    }
    match crate::image::data_uri(image) {
        Some(src) => {
            out.push_str("<img src=\"")?;
            out.push_str(&src)?;
            out.push_str("\" alt=\"")?;
            out.push_str(&alt)?;
            out.push_str("\">")
        }
        None => {
            out.push_str("<span class=\"image-placeholder\">[image unavailable: ")?;
            out.push_str(&alt)?;
            out.push_str("]</span>")
        }
    }
}

/// Write a table as an HTML `<table>` fragment into `out`. Used both by the HTML
/// exporter and as the Markdown fallback for tables GFM cannot express.
pub(crate) fn write_table_fragment(t: &Table, out: &mut BoundedString) -> Result<()> {
    out.push_str("<table>")?;
    for (i, row) in t.rows.iter().enumerate() {
        let header = i < t.header_rows;
        if i == 0 && t.header_rows > 0 {
            out.push_str("<thead>")?;
        }
        if i == t.header_rows {
            out.push_str(if t.header_rows > 0 {
                "</thead><tbody>"
            } else {
                "<tbody>"
            })?;
        }
        out.push_str("<tr>")?;
        for cell in &row.cells {
            write_cell(cell, header || cell.is_header, out)?;
        }
        out.push_str("</tr>")?;
    }
    if t.rows.len() <= t.header_rows && t.header_rows > 0 {
        out.push_str("</thead>")?;
    } else if !t.rows.is_empty() {
        out.push_str("</tbody>")?;
    }
    out.push_str("</table>")
}

#[cfg(test)]
fn render_table_fragment(t: &Table) -> String {
    let mut out = BoundedString::new(usize::MAX, "HTML");
    let _ = write_table_fragment(t, &mut out);
    out.into_inner()
}

fn write_cell(cell: &Cell, header: bool, out: &mut BoundedString) -> Result<()> {
    let tag = if header { "th" } else { "td" };
    out.push('<')?;
    out.push_str(tag)?;
    if cell.col_span > 1 {
        out.push_str(&format!(" colspan=\"{}\"", cell.col_span))?;
    }
    if cell.row_span > 1 {
        out.push_str(&format!(" rowspan=\"{}\"", cell.row_span))?;
    }
    out.push('>')?;
    for block in &cell.blocks {
        write_block(block, out)?;
    }
    out.push_str("</")?;
    out.push_str(tag)?;
    out.push('>')
}

fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn escape_attr(s: &str) -> String {
    escape(s).replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::*;

    fn run(text: &str) -> Run {
        Run {
            text: text.to_string(),
            ..Default::default()
        }
    }

    #[test]
    fn nested_lists() {
        let item = |text: &str, level: u8, ordered: bool| {
            Block::Paragraph(Paragraph {
                props: ParaProps {
                    list: Some(ListInfo {
                        level,
                        ordered,
                        label: String::new(),
                    }),
                    ..Default::default()
                },
                runs: vec![run(text)],
            })
        };
        let doc = DocModel {
            blocks: vec![item("a", 0, false), item("b", 1, true), item("c", 0, false)],
            meta: DocMeta::default(),
            ..Default::default()
        };
        assert_eq!(
            render(&doc),
            "<ul><li>a</li><ol><li>b</li></ol><li>c</li></ul>"
        );
    }

    #[test]
    fn table_with_colspan_and_escaping() {
        let mut wide = Cell {
            blocks: vec![Block::Paragraph(Paragraph {
                props: ParaProps::default(),
                runs: vec![run("a<b>")],
            })],
            ..Default::default()
        };
        wide.col_span = 2;
        let t = Table {
            rows: vec![Row { cells: vec![wide] }],
            header_rows: 0,
            ..Default::default()
        };
        assert_eq!(
            render_table_fragment(&t),
            "<table><tbody><tr><td colspan=\"2\"><p>a&lt;b&gt;</p></td></tr></tbody></table>"
        );
    }

    #[test]
    fn paragraph_page_break_before_emits_page_break_marker() {
        let doc = DocModel {
            blocks: vec![
                Block::Paragraph(Paragraph {
                    props: ParaProps::default(),
                    runs: vec![run("Cover")],
                }),
                Block::Paragraph(Paragraph {
                    props: ParaProps {
                        page_break_before: true,
                        ..Default::default()
                    },
                    runs: vec![run("Detail")],
                }),
            ],
            meta: DocMeta::default(),
            ..Default::default()
        };
        assert_eq!(
            render(&doc),
            "<p>Cover</p><hr class=\"page-break\"><p>Detail</p>"
        );
    }

    #[test]
    fn block_and_inline_images_use_escaped_alt_text() {
        let doc = DocModel {
            blocks: vec![
                Block::Image(Image {
                    alt: Some("Block \"chart\"".to_string()),
                    ..Image::default()
                }),
                Block::Paragraph(Paragraph {
                    runs: vec![Run {
                        image: Some(Image {
                            alt: Some("Inline <icon>".to_string()),
                            ..Image::default()
                        }),
                        ..Run::default()
                    }],
                    ..Paragraph::default()
                }),
            ],
            ..DocModel::default()
        };

        assert_eq!(
            render(&doc),
            "<span class=\"image-placeholder\">[image unavailable: Block &quot;chart&quot;]</span><p><span class=\"image-placeholder\">[image unavailable: Inline &lt;icon&gt;]</span></p>"
        );
    }
}
