#![no_main]
//! Fuzz field and formula parsing/evaluation on both opened `.doc`/`.docx`
//! containers and authored documents carrying arbitrary/projected field
//! instructions and table formulas.
//!
//! ```text
//! cargo +nightly fuzz run field
//! ```

use libfuzzer_sys::fuzz_target;
use rwml::{
    Cell, DocBuilder, Document, FieldContext, FieldRole, ParaProps, Paragraph, Row, Run, Table,
};

const MAX_INPUT_FIELD_BYTES: usize = 2_048;

fn projected_instruction(data: &[u8]) -> String {
    const TOKENS: &[&str] = &[
        "= ",
        "SUM(",
        "AVERAGE(",
        "COUNT(",
        "MIN(",
        "MAX(",
        "PRODUCT(",
        "IF(",
        "ROUND(",
        "ABS(",
        "ABOVE",
        "BELOW",
        "LEFT",
        "RIGHT",
        "A1",
        "B2",
        "A1:B2",
        ")",
        " + ",
        " - ",
        " * ",
        " / ",
        " = ",
        " <> ",
        " > ",
        " < ",
        " , ",
        "0",
        "1",
        "42.5",
        "DOCPROPERTY ",
        "TITLE ",
        "AUTHOR ",
        "REVNUM ",
        "NUMPAGES ",
        "PAGE ",
        "SECTION ",
        "SEQ fig ",
        "REF bm1 ",
        "PAGEREF bm1 ",
        "STYLEREF \"Heading 1\" ",
        "MERGEFIELD client ",
        "DATE ",
        "TIME ",
        "EQ \\f(1,2) ",
        "COMPARE 1 = 1 ",
        "\\# \"#,##0.00\" ",
        "\\@ \"yyyy-MM-dd\" ",
        "\\* Upper ",
        "\\* Roman ",
        "\\* MERGEFORMAT ",
        "\\r 1 ",
        "\\s 1 ",
        "\\h ",
        "\\p ",
        "\"text\" ",
    ];

    let mut out = String::new();
    for &byte in data.iter().take(128) {
        out.push_str(TOKENS[usize::from(byte) % TOKENS.len()]);
    }
    out
}

fn default_context() -> FieldContext {
    FieldContext::new()
        .now("2026-12-26T12:34:56Z")
        .user_name("Fuzz User")
        .user_initials("FU")
        .user_address("123 Fuzz St")
        .merge_value("client", "Acme")
        .include_text("snippet.docx", "included")
}

fn exercise_document_fields(doc: &Document, ctx: &FieldContext) {
    let _ = doc.fields();
    let _ = doc.fields_with_context(ctx);
    let _ = doc.fields_in_part("word/document.xml");
    let _ = doc.report().to_json();
}

fn cell_with_field(instruction: String, cached: &str) -> Cell {
    Cell {
        blocks: vec![rwml::Block::Paragraph(Paragraph {
            props: ParaProps::default(),
            runs: vec![Run {
                text: cached.to_string(),
                field: FieldRole::Simple { instruction },
                ..Run::default()
            }],
        })],
        ..Cell::default()
    }
}

fn plain_cell(text: &str) -> Cell {
    Cell {
        blocks: vec![rwml::Block::Paragraph(Paragraph {
            props: ParaProps::default(),
            runs: vec![Run {
                text: text.to_string(),
                ..Run::default()
            }],
        })],
        ..Cell::default()
    }
}

fuzz_target!(|data: &[u8]| {
    let ctx = default_context();

    // 1. Direct container path: evaluate fields recovered from arbitrary .doc/.docx bytes.
    if let Ok(doc) = Document::open(data) {
        exercise_document_fields(&doc, &ctx);
    }

    // 2. Authored path: feed raw and token-projected instructions into body fields
    // and table-formula cells, write a valid .docx, reopen, and evaluate.
    let bounded = &data[..data.len().min(MAX_INPUT_FIELD_BYTES)];
    let raw_instruction = String::from_utf8_lossy(bounded).into_owned();
    let projected = projected_instruction(bounded);
    let formula_raw = if raw_instruction.trim_start().starts_with('=') {
        raw_instruction.clone()
    } else {
        format!("= {raw_instruction}")
    };

    let table = Table {
        rows: vec![
            Row {
                cells: vec![plain_cell("10"), plain_cell("20")],
            },
            Row {
                cells: vec![plain_cell("30"), plain_cell("40")],
            },
            Row {
                cells: vec![
                    cell_with_field(formula_raw, "0"),
                    cell_with_field(projected.clone(), "0"),
                ],
            },
        ],
        ..Table::default()
    };

    let model = DocBuilder::new()
        .title("Fuzz Title")
        .creator("Fuzz Author")
        .revision("3")
        .custom_property("client", "Acme")
        .heading(1, "Section One")
        .field(raw_instruction, "cached")
        .field(projected, "cached")
        .rich_table(table)
        .build();

    if let Ok(docx) = rwml::try_write_docx(&model) {
        if let Ok(doc) = Document::open(&docx) {
            exercise_document_fields(&doc, &ctx);
        }
    }
});
