use super::{
    render_body, section_columns_xml, source_column_break_offsets, source_line_spacing,
    source_note_content_control_is_supported, source_note_field_is_supported,
    source_note_paragraph_is_supported, source_note_payload_is_supported,
    source_note_style_ref_fields_are_supported, source_note_table_formula_fields_are_supported,
    source_tab_stops_xml, styles_xml, SectionColumnWriteHint, SourceParagraphStyle,
    SourceWriteHints, REL_HYPERLINK, REL_IMAGE,
};
use crate::model::{
    Align, AuthoredComment, AuthoredContentControl, AuthoredNote, AuthoredRevision, Block, Cell,
    CharProps, Chart, ChartKind, ChartSeries, DocModel, DocSetup, FieldRole,
    FieldUnsupportedReason, Image, LineSpacingHint, ListInfo, NoteWritePayload, PaginationHint,
    ParaProps, Paragraph, Row, Run, RunningBlockPaginationHints, RunningSurfaceColumnBreakHints,
    RunningSurfaceDistanceHints, RunningSurfaceLineSpacingHints, RunningSurfacePaginationHints,
    RunningSurfaceTabStopHints, RunningSurfaceTableCellTabStopHints,
    RunningSurfaceTableLayoutHints, RunningTableLayoutHints, SectionColumnHint,
    SectionColumnLayoutHints, SectionSetup, TabAlignment, TabLeader, TabStop, Table,
    TableCellColumnBreakHints, TableCellLineSpacingHints, TableCellNestedPaginationHints,
    TableCellPaginationHints, TableCellTabStopHints, TablePaginationHints, TableRowPaginationHint,
    MAX_TAB_STOPS,
};
use crate::{Document, NoteKind};

fn para(text: &str) -> Paragraph {
    Paragraph {
        props: ParaProps::default(),
        runs: vec![Run {
            text: text.to_string(),
            ..Run::default()
        }],
    }
}

fn cell(text: &str) -> Cell {
    Cell {
        blocks: vec![Block::Paragraph(para(text))],
        ..Cell::default()
    }
}

#[test]
fn source_style_names_fill_only_undefined_paragraph_styles() {
    let explicit = [
        crate::model::ParagraphStyle {
            id: "Custom".to_string(),
            name: "Authored Custom".to_string(),
            ..crate::model::ParagraphStyle::default()
        },
        crate::model::ParagraphStyle {
            id: "Recovered".to_string(),
            name: "   ".to_string(),
            ..crate::model::ParagraphStyle::default()
        },
    ];
    let xml = styles_xml(
        &explicit,
        true,
        false,
        false,
        &[
            SourceParagraphStyle {
                id: "Normal".to_string(),
                name: "Source Normal".to_string(),
            },
            SourceParagraphStyle {
                id: "Custom".to_string(),
                name: "Source Custom".to_string(),
            },
            SourceParagraphStyle {
                id: "Heading1".to_string(),
                name: "Source Heading".to_string(),
            },
            SourceParagraphStyle {
                id: "Recovered".to_string(),
                name: "Recovered Name".to_string(),
            },
            SourceParagraphStyle {
                id: "Callout&One".to_string(),
                name: "Callout <One>".to_string(),
            },
        ],
    );

    assert_eq!(xml.matches(r#"w:styleId="Normal""#).count(), 1);
    assert_eq!(xml.matches(r#"w:styleId="Custom""#).count(), 1);
    assert_eq!(xml.matches(r#"w:styleId="Heading1""#).count(), 1);
    assert!(!xml.contains("Source Normal"));
    assert!(!xml.contains("Source Custom"));
    assert!(xml.contains(
        r#"w:styleId="Heading1"><w:name w:val="Source Heading"/><w:basedOn w:val="Normal"/>"#
    ));
    assert!(xml.contains(r#"w:styleId="Recovered"><w:name w:val="Recovered Name"/>"#));
    assert!(xml.contains(r#"w:styleId="Callout&amp;One"><w:name w:val="Callout &lt;One&gt;"/>"#));
}

fn tab(position_pt: f32, alignment: TabAlignment, leader: TabLeader) -> TabStop {
    TabStop {
        position_pt,
        alignment,
        leader,
    }
}

#[test]
fn source_note_content_control_guard_requires_meaningful_complete_metadata() {
    assert!(source_note_content_control_is_supported(None));
    assert!(source_note_content_control_is_supported(Some(
        &AuthoredContentControl {
            alias: Some(" Alias ".to_string()),
            ..AuthoredContentControl::default()
        }
    )));
    assert!(source_note_content_control_is_supported(Some(
        &AuthoredContentControl {
            tag: Some(" Tag ".to_string()),
            ..AuthoredContentControl::default()
        }
    )));
    assert!(source_note_content_control_is_supported(Some(
        &AuthoredContentControl {
            data_binding_xpath: Some(" /root/value ".to_string()),
            data_binding_store_item_id: Some(" {STORE-ID} ".to_string()),
            ..AuthoredContentControl::default()
        }
    )));

    for rejected in [
        AuthoredContentControl::default(),
        AuthoredContentControl {
            alias: Some("   ".to_string()),
            tag: Some("\t".to_string()),
            ..AuthoredContentControl::default()
        },
        AuthoredContentControl {
            data_binding_xpath: Some("/root/value".to_string()),
            ..AuthoredContentControl::default()
        },
        AuthoredContentControl {
            data_binding_store_item_id: Some("{STORE-ID}".to_string()),
            ..AuthoredContentControl::default()
        },
        AuthoredContentControl {
            tag: Some("tag".to_string()),
            data_binding_xpath: Some("/root/value".to_string()),
            ..AuthoredContentControl::default()
        },
    ] {
        assert!(!source_note_content_control_is_supported(Some(&rejected)));
    }
}

#[test]
fn source_note_field_guard_accepts_only_owned_normalized_results() {
    let cached = |instruction: &str| Run {
        text: "cached".to_string(),
        field: FieldRole::Simple {
            instruction: instruction.to_string(),
        },
        field_unsupported_reason: Some(FieldUnsupportedReason::NoComputedResult),
        ..Run::default()
    };
    for instruction in [
        "PRIVATE legacy-data",
        r#"INCLUDETEXT "appendix.docx""#,
        "ADDRESSBLOCK",
        r#"DISPLAYBARCODE "12345" QR \q H"#,
    ] {
        assert!(source_note_field_is_supported(&cached(instruction)));
    }

    let merge = Run {
        text: "cached".to_string(),
        field: FieldRole::Simple {
            instruction: r#"MERGEFIELD "Client Name" \* Upper"#.to_string(),
        },
        ..Run::default()
    };
    assert!(source_note_field_is_supported(&merge));
    let filename = Run {
        text: "cached".to_string(),
        field: FieldRole::Simple {
            instruction: r#"FILENAME \p \* Upper"#.to_string(),
        },
        ..Run::default()
    };
    assert!(source_note_field_is_supported(&filename));
    let mut dirty_filename = filename.clone();
    dirty_filename.field_dirty = true;
    let marker = |instruction: &str| Run {
        field: FieldRole::Simple {
            instruction: instruction.to_string(),
        },
        ..Run::default()
    };
    for instruction in [
        r#"XE "Mercury" \t "See planets" \* FirstCap"#,
        r#"TA \l "Case v. Example" \c 1 \* CHARFORMAT"#,
        r#"rd "appendix.docx" \* MERGEFORMAT"#,
        r#"TC "Manual entry" \f m \l 2 \* Caps"#,
        r#"SYMBOL 183 \f Symbol \s 12"#,
        r#"QUOTE "literal note" \* Upper"#,
        r#"IF 2 >= 1 "ready note" "held note" \* Caps"#,
        r#"COMPARE "Alpha-42" = "Alpha-*""#,
        r#"= 10 / 4 \# "0.00""#,
        r#"= ROUND(AVERAGE(2; 4; 7); 1) \# "0.0""#,
        "= Amount + 1",
        "= SUM(LEFT)",
        "= DEFINED(Known)",
        "= 1e309 + 1",
        r#"FILLIN "Client?" \d "Acme" \o \* Caps"#,
        r#"FILLIN Project display prompt \d Client 42 \* Upper"#,
        r#"EQ \f( "Alpha, One" , "Beta Two" ) \* Upper"#,
        r#"ADVANCE \r"2" \d4 \* MERGEFORMAT"#,
        r#"DOCPROPERTY Subject \* Upper"#,
        r#"DOCPROPERTY "Client Name" \* Caps"#,
        r#"TITLE \* Upper"#,
        r#"REVNUM \* Caps"#,
        r#"REF LocalTarget \h \! \* Caps"#,
        r#"STYLEREF Heading1 \* Upper"#,
    ] {
        assert!(source_note_field_is_supported(&marker(instruction)));
    }
    let mut dirty_marker = marker(r#"XE "Dirty""#);
    dirty_marker.field_dirty = true;
    let mut dirty_symbol = marker(r#"SYMBOL 0x03BB \u"#);
    dirty_symbol.field_dirty = true;
    let mut dirty_quote = marker(r#"QUOTE "dirty note""#);
    dirty_quote.field_dirty = true;
    let mut dirty_if = marker(r#"IF 1 = 1 "dirty" "clean""#);
    dirty_if.field_dirty = true;
    let mut dirty_formula = marker("= 2 + 3");
    dirty_formula.field_dirty = true;
    let mut dirty_fill_in = marker(r#"FILLIN "Client?" \d "Acme""#);
    dirty_fill_in.field_dirty = true;
    let mut dirty_display = marker(r#"EQ \f(1,2)"#);
    dirty_display.field_dirty = true;
    let mut dirty_document_info = marker("DOCPROPERTY Subject");
    dirty_document_info.field_dirty = true;
    let mut dirty_revision_number = marker("REVNUM");
    dirty_revision_number.field_dirty = true;
    let mut dirty_local_ref = marker("REF LocalTarget");
    dirty_local_ref.field_dirty = true;
    let mut dirty_style_ref = marker("STYLEREF Heading1");
    dirty_style_ref.field_dirty = true;
    let sequence_reset = Run {
        text: "1F".to_string(),
        field: FieldRole::Simple {
            instruction: r#"SEQ Appendix \r31 \* Hex"#.to_string(),
        },
        ..Run::default()
    };
    assert!(source_note_field_is_supported(&sequence_reset));
    let mut dirty_sequence_reset = sequence_reset.clone();
    dirty_sequence_reset.field_dirty = true;
    let mut reasoned_sequence_reset = sequence_reset.clone();
    reasoned_sequence_reset.field_unsupported_reason =
        Some(FieldUnsupportedReason::NoComputedResult);
    let mut mismatched_sequence_reset = sequence_reset.clone();
    mismatched_sequence_reset.text = "1E".to_string();
    let listnum_start = Run {
        text: "1F".to_string(),
        field: FieldRole::Simple {
            instruction: r#"LISTNUM LegalDefault \l1 \s31 \* Hex"#.to_string(),
        },
        ..Run::default()
    };
    assert!(source_note_field_is_supported(&listnum_start));
    let mut dirty_listnum_start = listnum_start.clone();
    dirty_listnum_start.field_dirty = true;
    let mut reasoned_listnum_start = listnum_start.clone();
    reasoned_listnum_start.field_unsupported_reason =
        Some(FieldUnsupportedReason::NoComputedResult);
    let mut mismatched_listnum_start = listnum_start.clone();
    mismatched_listnum_start.text = "1E".to_string();

    let mut dirty = cached("PRIVATE legacy-data");
    dirty.field_dirty = true;
    let mut malformed = cached(r#"ADDIN "bad"#);
    malformed.field_unsupported_reason = Some(FieldUnsupportedReason::UnsupportedSwitch);
    let malformed_merge = Run {
        field: FieldRole::Simple {
            instruction: "MERGEFIELD \\* MERGEFORMAT".to_string(),
        },
        ..Run::default()
    };
    let malformed_filename = Run {
        field: FieldRole::Simple {
            instruction: "FILENAME \\x".to_string(),
        },
        ..Run::default()
    };
    for rejected in [
        dirty,
        dirty_filename,
        dirty_marker,
        dirty_symbol,
        dirty_quote,
        dirty_if,
        dirty_formula,
        dirty_fill_in,
        dirty_display,
        dirty_document_info,
        dirty_revision_number,
        dirty_local_ref,
        dirty_style_ref,
        dirty_sequence_reset,
        reasoned_sequence_reset,
        mismatched_sequence_reset,
        dirty_listnum_start,
        reasoned_listnum_start,
        mismatched_listnum_start,
        malformed,
        malformed_merge,
        malformed_filename,
        marker(r#"TA \l "Broken Case" \c"#),
        marker(r#"TC \f m \l 2"#),
        marker(r#"SYMBOL 65 \f "Wingdings"#),
        marker(r#"SYMBOL 255 \f Wingdings"#),
        marker(r#"QUOTE "broken note"#),
        marker(r#"IF Gate = "Ready" "yes" "no""#),
        marker(r#"IF 2 > 1 "yes" "no"#),
        marker(r#"COMPARE 1e309 > 0"#),
        marker("= 1 +"),
        marker(r#"FILLIN "Client?""#),
        marker(r#"FILLIN "Client?" \d \o"#),
        marker(r#"FILLIN "broken prompt \d Acme"#),
        marker(r#"ASK ClientCode "Client code?" \d "ac-42""#),
        marker(r#"EQ \f(1,"#),
        marker(r#"ADVANCE \z 2"#),
        marker(r#"NUMPAGES \* ROMAN"#),
        marker("DOCPROPERTY Pages"),
        marker(r#"DOCVARIABLE ClientCode \* Upper"#),
        marker("FILESIZE"),
        marker(r#"DATE \@ "yyyy-MM-dd""#),
        marker("USERNAME"),
        marker(r#"REVNUM \x"#),
        marker(r#"REF LocalTarget \p"#),
        marker(r#"REF LocalTarget \n"#),
        marker(r#"REF LocalTarget \f"#),
        marker(r#"REF LocalTarget \d ".""#),
        marker(r#"REF LocalTarget \x"#),
        marker(r#"STYLEREF Heading1 \n"#),
        marker(r#"STYLEREF "Broken Heading"#),
        marker("SEQ Figure"),
        marker(r#"SEQ Figure \c"#),
        marker(r#"SEQ Figure \s 1"#),
        marker(r#"SEQ Figure \r 7 \h"#),
        marker(r#"SEQ Figure \r -1"#),
        marker("LISTNUM NumberDefault"),
        marker(r#"LISTNUM NumberDefault \l 2 \s 4"#),
        marker(r#"LISTNUM NumberDefault \s -1"#),
        marker(r#"LISTNUM NumberDefault \s 4 \s 5"#),
        marker(r#"AUTONUM \* ROMAN"#),
        marker(r#"DOCPROPERTY "Broken Name"#),
        marker(r#"MACROBUTTON RunReport "Run""#),
        marker(r#"INDEX \e " - ""#),
        marker(r#"TOC \f m"#),
        cached("MERGEFIELD Client"),
        cached("FILENAME \\p"),
        cached(r#"XE "Wrong reason""#),
        cached(r#"TC "Wrong reason""#),
        cached(r#"SYMBOL 0x03BB \u"#),
        cached(r#"QUOTE "wrong reason""#),
        cached(r#"IF 2 > 1 "wrong reason" "no""#),
        cached("= 2 + 3"),
        cached(r#"FILLIN "Client?" \d "wrong reason""#),
        cached(r#"EQ \f(1,2)"#),
        cached(r#"ADVANCE \r2"#),
        cached("DOCPROPERTY Subject"),
        cached("REVNUM"),
        cached("REF LocalTarget"),
        Run {
            field: FieldRole::Simple {
                instruction: "CUSTOM literal payload".to_string(),
            },
            ..Run::default()
        },
        Run {
            field: FieldRole::Simple {
                instruction: String::new(),
            },
            field_unsupported_reason: Some(FieldUnsupportedReason::NoComputedResult),
            ..Run::default()
        },
        Run {
            field: FieldRole::Other,
            ..Run::default()
        },
    ] {
        assert!(!source_note_field_is_supported(&rejected));
    }

    let split_result = Paragraph {
        runs: vec![
            marker(r#"IF 1 = 1 "split" "no""#),
            Run {
                field: FieldRole::Other,
                ..Run::default()
            },
        ],
        ..Paragraph::default()
    };
    assert!(!source_note_paragraph_is_supported(&split_result));
}

#[test]
fn source_note_style_refs_require_the_selected_same_note_plain_paragraph() {
    fn styled_paragraph(style_id: &str, style_name: &str, runs: Vec<Run>) -> Paragraph {
        Paragraph {
            props: ParaProps {
                style_id: Some(style_id.to_string()),
                style_name: Some(style_name.to_string()),
                ..ParaProps::default()
            },
            runs,
        }
    }

    fn style_ref(instruction: &str, result: &str) -> Paragraph {
        Paragraph {
            runs: vec![Run {
                text: result.to_string(),
                field: FieldRole::Simple {
                    instruction: instruction.to_string(),
                },
                ..Run::default()
            }],
            ..Paragraph::default()
        }
    }

    let prior = vec![
        Block::Paragraph(styled_paragraph(
            "Heading1",
            "Heading 1",
            vec![Run {
                text: "  Alpha\t heading  ".to_string(),
                ..Run::default()
            }],
        )),
        Block::Paragraph(style_ref(
            r#"STYLEREF "Heading 1" \* Upper"#,
            "ALPHA HEADING",
        )),
    ];
    assert!(source_note_style_ref_fields_are_supported(&prior));

    let nested_later = vec![Block::Table(Table {
        rows: vec![Row {
            cells: vec![Cell {
                blocks: vec![
                    Block::Paragraph(style_ref(r#"STYLEREF \p "Callout Style" \* Caps"#, "Below")),
                    Block::Paragraph(styled_paragraph(
                        "Callout",
                        "Callout Style",
                        vec![Run {
                            text: "Later target".to_string(),
                            ..Run::default()
                        }],
                    )),
                ],
                ..Cell::default()
            }],
        }],
        ..Table::default()
    })];
    assert!(source_note_style_ref_fields_are_supported(&nested_later));

    let missing = vec![Block::Paragraph(style_ref("STYLEREF Heading1", "Missing"))];
    assert!(!source_note_style_ref_fields_are_supported(&missing));

    let multi_run = vec![
        Block::Paragraph(styled_paragraph(
            "Heading1",
            "Heading 1",
            vec![
                Run {
                    text: "Multi ".to_string(),
                    ..Run::default()
                },
                Run {
                    text: "source".to_string(),
                    ..Run::default()
                },
            ],
        )),
        Block::Paragraph(style_ref("STYLEREF Heading1", "Multi source")),
    ];
    assert!(!source_note_style_ref_fields_are_supported(&multi_run));

    let field_backed = vec![
        Block::Paragraph(styled_paragraph(
            "Heading1",
            "Heading 1",
            vec![Run {
                text: "Computed source".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"QUOTE "Computed source""#.to_string(),
                },
                ..Run::default()
            }],
        )),
        Block::Paragraph(style_ref("STYLEREF Heading1", "Computed source")),
    ];
    assert!(!source_note_style_ref_fields_are_supported(&field_backed));

    let shadowed = vec![
        prior[0].clone(),
        Block::Paragraph(styled_paragraph(
            "Heading1",
            "Heading 1",
            vec![
                Run {
                    text: "Shadowed ".to_string(),
                    ..Run::default()
                },
                Run {
                    text: "target".to_string(),
                    ..Run::default()
                },
            ],
        )),
        Block::Paragraph(style_ref("STYLEREF Heading1", "Shadowed target")),
    ];
    assert!(!source_note_style_ref_fields_are_supported(&shadowed));

    let numbered = vec![
        prior[0].clone(),
        Block::Paragraph(style_ref(r#"STYLEREF Heading1 \n"#, "1")),
    ];
    assert!(!source_note_style_ref_fields_are_supported(&numbered));

    let mismatch = vec![
        prior[0].clone(),
        Block::Paragraph(style_ref("STYLEREF Heading1", "Stale heading")),
    ];
    assert!(!source_note_style_ref_fields_are_supported(&mismatch));

    let mut dirty = prior.clone();
    let Block::Paragraph(field) = &mut dirty[1] else {
        unreachable!()
    };
    field.runs[0].field_dirty = true;
    assert!(!source_note_style_ref_fields_are_supported(&dirty));

    let mut reasoned = prior;
    let Block::Paragraph(field) = &mut reasoned[1] else {
        unreachable!()
    };
    field.runs[0].field_unsupported_reason = Some(FieldUnsupportedReason::NoComputedResult);
    assert!(!source_note_style_ref_fields_are_supported(&reasoned));
}

#[test]
fn source_note_table_formulas_require_one_exact_span_free_owned_matrix() {
    fn formula_run(instruction: &str, text: &str) -> Run {
        Run {
            text: text.to_string(),
            field: FieldRole::Simple {
                instruction: instruction.to_string(),
            },
            ..Run::default()
        }
    }

    fn formula_table() -> Table {
        Table {
            rows: vec![Row {
                cells: vec![
                    cell("2"),
                    cell("3"),
                    Cell {
                        blocks: vec![Block::Paragraph(Paragraph {
                            runs: vec![formula_run(r#"= SUM(LEFT) \# "0.00""#, "5.00")],
                            ..Paragraph::default()
                        })],
                        ..Cell::default()
                    },
                ],
            }],
            ..Table::default()
        }
    }

    fn run_mut(table: &mut Table, row: usize, col: usize) -> &mut Run {
        let Block::Paragraph(paragraph) = &mut table.rows[row].cells[col].blocks[0] else {
            panic!("formula test paragraph")
        };
        &mut paragraph.runs[0]
    }

    let valid = formula_table();
    let valid_blocks = vec![Block::Table(valid.clone())];
    assert!(source_note_table_formula_fields_are_supported(
        &valid_blocks
    ));
    let mut defined = valid.clone();
    *run_mut(&mut defined, 0, 2) = formula_run("= DEFINED(A1)", "1");
    assert!(source_note_table_formula_fields_are_supported(&[
        Block::Table(defined)
    ]));
    let text = crate::docx::blocks_text(&valid_blocks);
    let note = AuthoredNote {
        kind: NoteKind::Footnote,
        text: text.clone(),
    };
    let payload = NoteWritePayload {
        kind: NoteKind::Footnote,
        text,
        blocks: valid_blocks,
        pagination: Vec::new(),
        line_spacing: Vec::new(),
        tab_stops: Vec::new(),
        column_break_offsets: Vec::new(),
        table_pagination: Vec::new(),
        blank_paragraphs: Vec::new(),
    };
    assert!(source_note_payload_is_supported(&note, &payload));

    let nested = Table {
        rows: vec![Row {
            cells: vec![Cell {
                blocks: vec![Block::Table(valid.clone())],
                ..Cell::default()
            }],
        }],
        ..Table::default()
    };
    assert!(source_note_table_formula_fields_are_supported(&[
        Block::Table(nested)
    ]));

    let mut mismatch = valid.clone();
    run_mut(&mut mismatch, 0, 2).text = "5.01".to_string();
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(mismatch)
    ]));

    let mut multiple = valid.clone();
    *run_mut(&mut multiple, 0, 0) = formula_run("= B1 + 1", "4");
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(multiple)
    ]));

    let mut dirty = valid.clone();
    run_mut(&mut dirty, 0, 2).field_dirty = true;
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(dirty)
    ]));

    let mut unsupported = valid.clone();
    run_mut(&mut unsupported, 0, 2).field_unsupported_reason =
        Some(FieldUnsupportedReason::NoComputedResult);
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(unsupported)
    ]));

    let mut malformed = valid.clone();
    run_mut(&mut malformed, 0, 2).field = FieldRole::Simple {
        instruction: "= SUM(LEFT".to_string(),
    };
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(malformed)
    ]));

    let mut bidi = valid.clone();
    bidi.bidi_visual = true;
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(bidi)
    ]));

    let mut header = valid.clone();
    header.header_rows = 1;
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(header)
    ]));

    let mut span = valid.clone();
    span.rows[0].cells[0].col_span = 2;
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(span)
    ]));

    let mut multi_run = valid.clone();
    let Block::Paragraph(paragraph) = &mut multi_run.rows[0].cells[0].blocks[0] else {
        panic!("operand paragraph")
    };
    paragraph.runs.push(Run {
        text: " extra".to_string(),
        ..Run::default()
    });
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(multi_run)
    ]));

    let mut nested_operand = valid.clone();
    nested_operand.rows[0].cells[0].blocks = vec![Block::Table(Table {
        rows: vec![Row {
            cells: vec![cell("2")],
        }],
        ..Table::default()
    })];
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(nested_operand)
    ]));

    let mut field_backed = valid.clone();
    run_mut(&mut field_backed, 0, 0).field = FieldRole::Simple {
        instruction: "= 1 + 1".to_string(),
    };
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(field_backed)
    ]));

    let mut empty = valid.clone();
    run_mut(&mut empty, 0, 0).text.clear();
    assert!(!source_note_table_formula_fields_are_supported(&[
        Block::Table(empty)
    ]));

    let outside_table = Block::Paragraph(Paragraph {
        runs: vec![formula_run("= SUM(LEFT)", "5")],
        ..Paragraph::default()
    });
    assert!(!source_note_table_formula_fields_are_supported(&[
        outside_table
    ]));
}

#[test]
fn source_note_local_ref_fields_require_one_stable_same_payload_target() {
    let target = Run {
        text: "alpha launch".to_string(),
        bookmark: Some("LocalTarget".to_string()),
        ..Run::default()
    };
    let field = Run {
        text: "Alpha Launch".to_string(),
        field: FieldRole::Simple {
            instruction: r#"REF LocalTarget \* Caps"#.to_string(),
        },
        ..Run::default()
    };
    let supported = |runs: Vec<Run>| {
        let paragraph = Paragraph {
            runs,
            ..Paragraph::default()
        };
        let text = paragraph.text();
        let note = AuthoredNote {
            kind: NoteKind::Footnote,
            text: text.clone(),
        };
        let payload = NoteWritePayload {
            kind: NoteKind::Footnote,
            text,
            blocks: vec![Block::Paragraph(paragraph)],
            pagination: vec![PaginationHint::default()],
            line_spacing: vec![None],
            tab_stops: vec![Vec::new()],
            column_break_offsets: vec![Vec::new()],
            table_pagination: vec![None],
            blank_paragraphs: Vec::new(),
        };
        source_note_payload_is_supported(&note, &payload)
    };

    assert!(supported(vec![target.clone(), field.clone()]));
    assert!(!supported(vec![field.clone()]));
    assert!(!supported(vec![
        target.clone(),
        target.clone(),
        field.clone(),
    ]));

    let mut mismatched = field.clone();
    mismatched.text = "Wrong Result".to_string();
    assert!(!supported(vec![target.clone(), mismatched]));

    let mut field_backed_target = target.clone();
    field_backed_target.field = FieldRole::Simple {
        instruction: r#"QUOTE "alpha launch""#.to_string(),
    };
    assert!(!supported(vec![field_backed_target, field.clone()]));

    let mut empty_target = target;
    empty_target.text.clear();
    assert!(!supported(vec![empty_target, field]));
}

fn written_paragraph_with_text<'a>(xml: &'a str, text: &str) -> &'a str {
    let marker = format!(">{text}</w:t>");
    let text_offset = xml.find(&marker).expect("paragraph text");
    let start = xml[..text_offset].rfind("<w:p>").expect("paragraph start");
    let end =
        text_offset + xml[text_offset..].find("</w:p>").expect("paragraph end") + "</w:p>".len();
    &xml[start..end]
}

fn written_note_with_text<'a>(xml: &'a str, item: &str, text: &str) -> &'a str {
    let text_offset = xml.find(text).expect("note text");
    let start_marker = format!("<w:{item} w:id=");
    let start = xml[..text_offset].rfind(&start_marker).expect("note start");
    let end_marker = format!("</w:{item}>");
    let end =
        text_offset + xml[text_offset..].find(&end_marker).expect("note end") + end_marker.len();
    &xml[start..end]
}

fn generated_running_part<'a>(rendered: &'a super::BodyRender, text: &str) -> (&'a str, &'a str) {
    rendered
        .hf_parts
        .iter()
        .find_map(|(path, _, bytes)| {
            let xml = std::str::from_utf8(bytes).expect("running part is UTF-8");
            xml.contains(text).then_some((path.as_str(), xml))
        })
        .unwrap_or_else(|| panic!("missing running part containing {text:?}"))
}

#[test]
fn source_section_column_writer_falls_back_from_invalid_private_geometry() {
    let invalid = SectionColumnLayoutHints {
        columns: vec![
            SectionColumnHint {
                width_pt: f32::NAN,
                space_after_pt: 20.0,
            },
            SectionColumnHint {
                width_pt: 200.0,
                space_after_pt: 0.0,
            },
        ],
    };
    let mismatched = SectionColumnLayoutHints {
        columns: vec![SectionColumnHint {
            width_pt: 100.0,
            space_after_pt: 0.0,
        }],
    };
    let oversized = SectionColumnLayoutHints {
        columns: vec![
            SectionColumnHint {
                width_pt: 100.0,
                space_after_pt: 0.0,
            };
            65
        ],
    };

    for (count, layout) in [(2, &invalid), (2, &mismatched), (65, &oversized)] {
        assert_eq!(
            section_columns_xml(
                Some(count),
                SectionColumnWriteHint {
                    gap_pt: Some(18.0),
                    layout: Some(layout),
                    separator: true,
                    rtl: false,
                },
            ),
            format!(r#"<w:cols w:num="{count}" w:space="360" w:sep="1"/>"#)
        );
    }
}

#[test]
fn source_section_distance_writer_rejects_misaligned_vector() {
    let model = DocModel {
        blocks: vec![Block::SectionBreak(SectionSetup::default())],
        ..DocModel::default()
    };
    let gaps = [None];
    let layouts = [None];
    let separators = [false];
    let rtl = [false];
    let distances = [RunningSurfaceDistanceHints {
        header_pt: Some(0.0),
        footer_pt: Some(20.0),
    }];
    let rendered = render_body(
        &model,
        Some(SourceWriteHints {
            gaps: &gaps,
            layouts: &layouts,
            separators: &separators,
            rtl: &rtl,
            final_gap: None,
            final_layout: None,
            final_separator: false,
            final_rtl: false,
            running_surface_parts: &[],
            running_surface_distances: &distances,
            running_line_spacing: &[],
            running_pagination: &[],
            running_tab_stops: &[],
            running_table_cell_tab_stops: &[],
            running_table_layout: &[],
            running_column_break_offsets: &[],
            note_payloads: &[],
            paragraph_line_spacing: &[],
            paragraph_pagination: &[],
            paragraph_tab_stops: &[],
            column_break_offsets: &[],
            table_cell_column_break_offsets: &[],
            table_row_pagination: &[],
            table_cell_pagination: &[],
            table_cell_line_spacing: &[],
            table_nested_pagination: &[],
            table_cell_tab_stops: &[],
            table_cell_blank_paragraphs: &[],
            blank_paragraphs: &[],
            blank_paragraphs_source_blocks: 0,
        }),
    );
    let document_xml = String::from_utf8(rendered.document_xml).unwrap();

    assert_eq!(
        document_xml
            .matches(r#"w:header="708" w:footer="708""#)
            .count(),
        2,
        "{document_xml}"
    );
}

#[test]
fn source_paragraph_spacing_writer_rejects_misaligned_vector() {
    let model = DocModel {
        blocks: vec![Block::Paragraph(para("body"))],
        ..DocModel::default()
    };
    let gaps = [None];
    let layouts = [None];
    let separators = [false];
    let rtl = [false];
    let distances = [RunningSurfaceDistanceHints::default()];
    let line_spacing = [
        Some(LineSpacingHint::Exact(12.0)),
        Some(LineSpacingHint::AtLeast(24.0)),
    ];
    let rendered = render_body(
        &model,
        Some(SourceWriteHints {
            gaps: &gaps,
            layouts: &layouts,
            separators: &separators,
            rtl: &rtl,
            final_gap: None,
            final_layout: None,
            final_separator: false,
            final_rtl: false,
            running_surface_parts: &[],
            running_surface_distances: &distances,
            running_line_spacing: &[],
            running_pagination: &[],
            running_tab_stops: &[],
            running_table_cell_tab_stops: &[],
            running_table_layout: &[],
            running_column_break_offsets: &[],
            note_payloads: &[],
            paragraph_line_spacing: &line_spacing,
            paragraph_pagination: &[],
            paragraph_tab_stops: &[],
            column_break_offsets: &[],
            table_cell_column_break_offsets: &[],
            table_row_pagination: &[],
            table_cell_pagination: &[],
            table_cell_line_spacing: &[],
            table_nested_pagination: &[],
            table_cell_tab_stops: &[],
            table_cell_blank_paragraphs: &[],
            blank_paragraphs: &[],
            blank_paragraphs_source_blocks: 0,
        }),
    );
    let document_xml = String::from_utf8(rendered.document_xml).unwrap();

    assert!(!document_xml.contains("w:lineRule="), "{document_xml}");
}

#[test]
fn source_paragraph_spacing_writer_bounds_absolute_values() {
    assert_eq!(
        source_line_spacing(Some(LineSpacingHint::Exact(1_584.0))),
        Some((31_680, "exact"))
    );
    assert_eq!(
        source_line_spacing(Some(LineSpacingHint::AtLeast(12.0))),
        Some((240, "atLeast"))
    );
    for hint in [
        LineSpacingHint::Exact(f32::NAN),
        LineSpacingHint::Exact(-1.0),
        LineSpacingHint::AtLeast(0.0),
        LineSpacingHint::AtLeast(1_584.1),
    ] {
        assert_eq!(source_line_spacing(Some(hint)), None);
    }
}

#[test]
fn source_tab_stop_writer_maps_and_bounds_private_values() {
    let valid = [
        tab(1.0, TabAlignment::Left, TabLeader::Dot),
        tab(2.0, TabAlignment::Center, TabLeader::Hyphen),
        tab(3.0, TabAlignment::Right, TabLeader::Underscore),
        tab(4.0, TabAlignment::Decimal, TabLeader::Heavy),
        tab(5.0, TabAlignment::Bar, TabLeader::MiddleDot),
    ];
    assert_eq!(
        source_tab_stops_xml(Some(&valid)).as_deref(),
        Some(concat!(
            r#"<w:tabs><w:tab w:val="left" w:pos="20" w:leader="dot"/>"#,
            r#"<w:tab w:val="center" w:pos="40" w:leader="hyphen"/>"#,
            r#"<w:tab w:val="right" w:pos="60" w:leader="underscore"/>"#,
            r#"<w:tab w:val="decimal" w:pos="80" w:leader="heavy"/>"#,
            r#"<w:tab w:val="bar" w:pos="100" w:leader="middleDot"/></w:tabs>"#,
        ))
    );
    assert_eq!(source_tab_stops_xml(None), None);
    assert_eq!(source_tab_stops_xml(Some(&[])), None);

    for invalid in [
        vec![tab(f32::NAN, TabAlignment::Left, TabLeader::None)],
        vec![tab(-1.0, TabAlignment::Left, TabLeader::None)],
        vec![tab(1_584.1, TabAlignment::Left, TabLeader::None)],
        vec![tab(1.0, TabAlignment::Clear, TabLeader::None)],
        vec![
            tab(2.0, TabAlignment::Left, TabLeader::None),
            tab(1.0, TabAlignment::Right, TabLeader::None),
        ],
        vec![
            tab(1.0, TabAlignment::Left, TabLeader::None),
            tab(1.0, TabAlignment::Right, TabLeader::None),
        ],
    ] {
        assert_eq!(source_tab_stops_xml(Some(&invalid)), None, "{invalid:?}");
    }
    let too_many = vec![tab(1.0, TabAlignment::Left, TabLeader::None); MAX_TAB_STOPS + 1];
    assert_eq!(source_tab_stops_xml(Some(&too_many)), None);

    #[cfg(feature = "render")]
    assert_eq!(
        source_tab_stops_xml(Some(&[tab(1.0, TabAlignment::Left, TabLeader::Bar,)])),
        None
    );
}

#[test]
fn source_paragraph_tab_writer_rejects_misalignment_independently() {
    let model = DocModel {
        blocks: vec![Block::Paragraph(para("body"))],
        ..DocModel::default()
    };
    let line_spacing = [Some(LineSpacingHint::Exact(12.0))];
    let pagination = [PaginationHint {
        keep_next: true,
        widow_control: true,
        ..PaginationHint::default()
    }];
    let render = |paragraph_tab_stops: &[Vec<TabStop>]| {
        String::from_utf8(
            render_body(
                &model,
                Some(SourceWriteHints {
                    gaps: &[None],
                    layouts: &[None],
                    separators: &[false],
                    rtl: &[false],
                    final_gap: None,
                    final_layout: None,
                    final_separator: false,
                    final_rtl: false,
                    running_surface_parts: &[],
                    running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                    running_line_spacing: &[],
                    running_pagination: &[],
                    running_tab_stops: &[],
                    running_table_cell_tab_stops: &[],
                    running_table_layout: &[],
                    running_column_break_offsets: &[],
                    note_payloads: &[],
                    paragraph_line_spacing: &line_spacing,
                    paragraph_pagination: &pagination,
                    paragraph_tab_stops,
                    column_break_offsets: &[],
                    table_cell_column_break_offsets: &[],
                    table_row_pagination: &[],
                    table_cell_pagination: &[],
                    table_cell_line_spacing: &[],
                    table_nested_pagination: &[],
                    table_cell_tab_stops: &[],
                    table_cell_blank_paragraphs: &[],
                    blank_paragraphs: &[],
                    blank_paragraphs_source_blocks: 0,
                }),
            )
            .document_xml,
        )
        .unwrap()
    };
    let assert_only_tabs_rejected = |xml: &str| {
        assert!(xml.contains("<w:keepNext/>"), "{xml}");
        assert!(xml.contains(r#"w:line="240" w:lineRule="exact""#), "{xml}");
        assert!(!xml.contains("<w:tabs>"), "{xml}");
    };

    assert_only_tabs_rejected(&render(&[
        vec![tab(36.0, TabAlignment::Left, TabLeader::None)],
        Vec::new(),
    ]));
    assert_only_tabs_rejected(&render(&[vec![tab(
        -1.0,
        TabAlignment::Left,
        TabLeader::None,
    )]]));

    let aligned = render(&[vec![tab(36.0, TabAlignment::Left, TabLeader::None)]]);
    assert!(
        aligned.contains(r#"<w:tabs><w:tab w:val="left" w:pos="720"/></w:tabs>"#),
        "{aligned}"
    );
    assert!(aligned.contains("<w:keepNext/>"), "{aligned}");
    assert!(
        aligned.contains(r#"w:line="240" w:lineRule="exact""#),
        "{aligned}"
    );
}

#[test]
fn source_running_line_spacing_writer_aligns_sections_and_isolates_variants() {
    let running_blocks = |label: &str| vec![Block::PageBreak, Block::Paragraph(para(label))];
    let mut linked_header = para("DEFAULT HEADER");
    linked_header.runs[0].field = FieldRole::Hyperlink {
        url: "https://example.com/running-spacing".to_string(),
    };
    let header_table = Table {
        rows: vec![Row {
            cells: vec![cell("DEFAULT HEADER TABLE")],
        }],
        ..Table::default()
    };
    let mut first_section = SectionSetup {
        header: running_blocks("SECTION ZERO HEADER"),
        ..SectionSetup::default()
    };
    first_section.section_break = Some(crate::model::SectionBreakKind::NextPage);
    let model = DocModel {
        blocks: vec![
            Block::Paragraph(para("body one")),
            Block::SectionBreak(first_section),
            Block::Paragraph(para("body two")),
        ],
        setup: DocSetup {
            header: vec![
                Block::PageBreak,
                Block::Table(header_table),
                Block::Paragraph(linked_header),
            ],
            first_header: running_blocks("FIRST HEADER"),
            even_header: running_blocks("EVEN HEADER"),
            footer: running_blocks("DEFAULT FOOTER"),
            first_footer: running_blocks("FIRST FOOTER"),
            even_footer: running_blocks("EVEN FOOTER"),
            page_numbers: true,
            ..DocSetup::default()
        },
        ..DocModel::default()
    };
    let running_line_spacing = [
        RunningSurfaceLineSpacingHints {
            header: vec![None, Some(LineSpacingHint::Exact(7.0))],
            ..RunningSurfaceLineSpacingHints::default()
        },
        RunningSurfaceLineSpacingHints {
            header: vec![None, None, Some(LineSpacingHint::Exact(10.0))],
            first_header: vec![None, Some(LineSpacingHint::AtLeast(20.0))],
            even_header: vec![None, Some(LineSpacingHint::Exact(30.0))],
            footer: vec![None, Some(LineSpacingHint::AtLeast(40.0))],
            first_footer: vec![None, Some(LineSpacingHint::Exact(50.0))],
            even_footer: vec![None, Some(LineSpacingHint::AtLeast(60.0))],
            ..RunningSurfaceLineSpacingHints::default()
        },
    ];
    let running_tabs = [
        RunningSurfaceTabStopHints::default(),
        RunningSurfaceTabStopHints {
            header: vec![
                Vec::new(),
                Vec::new(),
                vec![tab(70.0, TabAlignment::Right, TabLeader::Dot)],
            ],
            ..RunningSurfaceTabStopHints::default()
        },
    ];
    let running_table_tabs = [
        RunningSurfaceTableCellTabStopHints::default(),
        RunningSurfaceTableCellTabStopHints {
            header: vec![
                Vec::new(),
                vec![vec![vec![vec![tab(
                    80.0,
                    TabAlignment::Decimal,
                    TabLeader::Hyphen,
                )]]]],
                Vec::new(),
            ],
            ..RunningSurfaceTableCellTabStopHints::default()
        },
    ];
    let distances = [
        RunningSurfaceDistanceHints {
            header_pt: Some(11.0),
            footer_pt: Some(12.0),
        },
        RunningSurfaceDistanceHints {
            header_pt: Some(21.0),
            footer_pt: Some(22.0),
        },
    ];
    let render = |running_spacing: &[RunningSurfaceLineSpacingHints]| {
        render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[],
                layouts: &[],
                separators: &[],
                rtl: &[],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &distances,
                running_line_spacing: running_spacing,
                running_pagination: &[],
                running_tab_stops: &running_tabs,
                running_table_cell_tab_stops: &running_table_tabs,
                running_table_layout: &[],
                running_column_break_offsets: &[],
                note_payloads: &[],
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        )
    };

    let rendered = render(&running_line_spacing);
    let document_xml = std::str::from_utf8(&rendered.document_xml).unwrap();
    assert!(document_xml.contains(r#"w:header="220" w:footer="240""#));
    assert!(document_xml.contains(r#"w:header="420" w:footer="440""#));
    for (label, expected) in [
        ("SECTION ZERO HEADER", r#"w:line="140" w:lineRule="exact""#),
        ("DEFAULT HEADER", r#"w:line="200" w:lineRule="exact""#),
        ("FIRST HEADER", r#"w:line="400" w:lineRule="atLeast""#),
        ("EVEN HEADER", r#"w:line="600" w:lineRule="exact""#),
        ("DEFAULT FOOTER", r#"w:line="800" w:lineRule="atLeast""#),
        ("FIRST FOOTER", r#"w:line="1000" w:lineRule="exact""#),
        ("EVEN FOOTER", r#"w:line="1200" w:lineRule="atLeast""#),
    ] {
        let (_, xml) = generated_running_part(&rendered, label);
        assert_eq!(xml.matches("w:lineRule=").count(), 1, "{label}: {xml}");
        assert!(xml.contains(expected), "{label}: {xml}");
    }
    let (default_header_path, default_header) = generated_running_part(&rendered, "DEFAULT HEADER");
    assert_eq!(default_header.matches("<w:tabs>").count(), 2);
    assert!(default_header.contains(r#"w:pos="1400" w:leader="dot""#));
    assert!(default_header.contains(r#"w:pos="1600" w:leader="hyphen""#));
    let default_header_rels = format!(
        "word/_rels/{}.rels",
        default_header_path.strip_prefix("word/").unwrap()
    );
    assert!(rendered.hf_rels.iter().any(|(path, rels)| {
        path == &default_header_rels
            && rels
                .iter()
                .any(|rel| rel.external && rel.target == "https://example.com/running-spacing")
    }));
    let (_, default_footer) = generated_running_part(&rendered, "DEFAULT FOOTER");
    assert!(default_footer.contains(r#"<w:fldSimple w:instr=" PAGE ">"#));

    let section_misaligned = render(&running_line_spacing[..1]);
    assert!(section_misaligned
        .hf_parts
        .iter()
        .all(|(_, _, bytes)| { !std::str::from_utf8(bytes).unwrap().contains("w:lineRule=") }));
    let (_, surviving_tabs) = generated_running_part(&section_misaligned, "DEFAULT HEADER");
    assert_eq!(surviving_tabs.matches("<w:tabs>").count(), 2);

    let mut variant_misaligned = running_line_spacing.clone();
    variant_misaligned[1].even_footer.pop();
    let isolated = render(&variant_misaligned);
    for label in [
        "SECTION ZERO HEADER",
        "DEFAULT HEADER",
        "FIRST HEADER",
        "EVEN HEADER",
        "DEFAULT FOOTER",
        "FIRST FOOTER",
    ] {
        let (_, xml) = generated_running_part(&isolated, label);
        assert!(xml.contains("w:lineRule="), "{label}: {xml}");
    }
    let (_, even_footer) = generated_running_part(&isolated, "EVEN FOOTER");
    assert!(!even_footer.contains("w:lineRule="), "{even_footer}");

    let mut invalid_value = running_line_spacing.clone();
    invalid_value[1].first_footer[1] = Some(LineSpacingHint::Exact(f32::NAN));
    let bounded = render(&invalid_value);
    let (_, first_footer) = generated_running_part(&bounded, "FIRST FOOTER");
    assert!(!first_footer.contains("w:lineRule="), "{first_footer}");
    let (_, bounded_default) = generated_running_part(&bounded, "DEFAULT HEADER");
    assert!(bounded_default.contains(r#"w:line="200" w:lineRule="exact""#));
}

#[test]
fn source_running_pagination_writer_rejects_misaligned_aggregate() {
    let model = DocModel {
        blocks: vec![Block::Paragraph(para("BODY"))],
        setup: DocSetup {
            header: vec![
                Block::Paragraph(para("RUNNING DIRECT")),
                Block::Table(Table {
                    rows: vec![Row {
                        cells: vec![cell("RUNNING CELL")],
                    }],
                    ..Table::default()
                }),
            ],
            ..DocSetup::default()
        },
        ..DocModel::default()
    };
    let enabled = PaginationHint {
        keep_next: true,
        keep_lines: true,
        widow_control: false,
        after_blank: false,
    };
    let neutral = PaginationHint {
        widow_control: true,
        ..PaginationHint::default()
    };
    let running_pagination = [RunningSurfacePaginationHints {
        header: RunningBlockPaginationHints {
            paragraphs: vec![enabled, neutral],
            table_rows: vec![Vec::new(), vec![TableRowPaginationHint::cant_split(true)]],
            table_cells: vec![
                Vec::new(),
                vec![vec![vec![Some(PaginationHint {
                    keep_lines: true,
                    widow_control: false,
                    ..PaginationHint::default()
                })]]],
            ],
            blank_paragraphs: Vec::new(),
        },
        ..RunningSurfacePaginationHints::default()
    }];
    let render = |hints: &[RunningSurfacePaginationHints]| {
        render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[],
                layouts: &[],
                separators: &[],
                rtl: &[],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                running_line_spacing: &[],
                running_pagination: hints,
                running_tab_stops: &[],
                running_table_cell_tab_stops: &[],
                running_table_layout: &[],
                running_column_break_offsets: &[],
                note_payloads: &[],
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        )
    };

    let aligned = render(&running_pagination);
    let (_, xml) = generated_running_part(&aligned, "RUNNING DIRECT");
    let direct = written_paragraph_with_text(xml, "RUNNING DIRECT");
    assert!(direct.contains("<w:keepNext/>"), "{direct}");
    assert!(direct.contains("<w:keepLines/>"), "{direct}");
    assert!(
        direct.contains(r#"<w:widowControl w:val="0"/>"#),
        "{direct}"
    );
    assert!(xml.contains("<w:cantSplit/>"), "{xml}");
    let cell = written_paragraph_with_text(xml, "RUNNING CELL");
    assert!(!cell.contains("<w:keepNext/>"), "{cell}");
    assert!(cell.contains("<w:keepLines/>"), "{cell}");
    assert!(cell.contains(r#"<w:widowControl w:val="0"/>"#), "{cell}");

    let mut block_misaligned = running_pagination.clone();
    block_misaligned[0].header.table_cells.pop();
    let mut table_misaligned = running_pagination.clone();
    table_misaligned[0].header.table_rows[1].clear();
    for rejected in [
        render(&block_misaligned),
        render(&table_misaligned),
        render(&[]),
    ] {
        let (_, xml) = generated_running_part(&rejected, "RUNNING DIRECT");
        assert!(!xml.contains("<w:keepNext"), "{xml}");
        assert!(!xml.contains("<w:keepLines"), "{xml}");
        assert!(!xml.contains("<w:widowControl"), "{xml}");
        assert!(!xml.contains("<w:cantSplit"), "{xml}");
    }
}

#[test]
fn source_running_tab_writer_aligns_sections_and_isolates_variants() {
    let running_blocks = |label: &str, hyperlink: bool| {
        let mut paragraph = para(label);
        if hyperlink {
            paragraph.runs[0].field = FieldRole::Hyperlink {
                url: "https://example.com/running-tabs".to_string(),
            };
        }
        vec![Block::PageBreak, Block::Paragraph(paragraph)]
    };
    let mut first_section = SectionSetup {
        header: vec![Block::Paragraph(para("FIRST SECTION HEADER"))],
        ..SectionSetup::default()
    };
    first_section.section_break = Some(crate::model::SectionBreakKind::NextPage);
    let model = DocModel {
        blocks: vec![
            Block::Paragraph(para("body one")),
            Block::SectionBreak(first_section),
            Block::Paragraph(para("body two")),
        ],
        setup: DocSetup {
            header: running_blocks("DEFAULT HEADER", true),
            first_header: running_blocks("FIRST HEADER", false),
            even_header: running_blocks("EVEN HEADER", false),
            footer: running_blocks("DEFAULT FOOTER", false),
            first_footer: running_blocks("FIRST FOOTER", false),
            even_footer: running_blocks("EVEN FOOTER", false),
            page_numbers: true,
            ..DocSetup::default()
        },
        ..DocModel::default()
    };
    let block_tabs = |position_pt, alignment, leader| {
        vec![
            vec![tab(1.0, TabAlignment::Right, TabLeader::Dot)],
            vec![tab(position_pt, alignment, leader)],
        ]
    };
    let running_tab_stops = [
        RunningSurfaceTabStopHints {
            header: vec![vec![tab(70.0, TabAlignment::Right, TabLeader::Underscore)]],
            ..RunningSurfaceTabStopHints::default()
        },
        RunningSurfaceTabStopHints {
            header: block_tabs(10.0, TabAlignment::Left, TabLeader::None),
            first_header: block_tabs(20.0, TabAlignment::Center, TabLeader::Dot),
            even_header: block_tabs(30.0, TabAlignment::Right, TabLeader::Hyphen),
            footer: block_tabs(40.0, TabAlignment::Decimal, TabLeader::Underscore),
            first_footer: block_tabs(50.0, TabAlignment::Bar, TabLeader::Heavy),
            even_footer: block_tabs(60.0, TabAlignment::Left, TabLeader::MiddleDot),
        },
    ];
    let distances = [
        RunningSurfaceDistanceHints {
            header_pt: Some(11.0),
            footer_pt: Some(12.0),
        },
        RunningSurfaceDistanceHints {
            header_pt: Some(21.0),
            footer_pt: Some(22.0),
        },
    ];
    let render = |running_tabs: &[RunningSurfaceTabStopHints]| {
        render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[],
                layouts: &[],
                separators: &[],
                rtl: &[],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &distances,
                running_line_spacing: &[],
                running_pagination: &[],
                running_tab_stops: running_tabs,
                running_table_cell_tab_stops: &[],
                running_table_layout: &[],
                running_column_break_offsets: &[],
                note_payloads: &[],
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        )
    };

    let rendered = render(&running_tab_stops);
    let document_xml = std::str::from_utf8(&rendered.document_xml).unwrap();
    assert!(
        document_xml.contains(r#"w:header="220" w:footer="240""#),
        "{document_xml}"
    );
    assert!(
        document_xml.contains(r#"w:header="420" w:footer="440""#),
        "{document_xml}"
    );
    for (label, expected) in [
        (
            "FIRST SECTION HEADER",
            r#"<w:tab w:val="right" w:pos="1400" w:leader="underscore"/>"#,
        ),
        ("DEFAULT HEADER", r#"<w:tab w:val="left" w:pos="200"/>"#),
        (
            "FIRST HEADER",
            r#"<w:tab w:val="center" w:pos="400" w:leader="dot"/>"#,
        ),
        (
            "EVEN HEADER",
            r#"<w:tab w:val="right" w:pos="600" w:leader="hyphen"/>"#,
        ),
        (
            "DEFAULT FOOTER",
            r#"<w:tab w:val="decimal" w:pos="800" w:leader="underscore"/>"#,
        ),
        (
            "FIRST FOOTER",
            r#"<w:tab w:val="bar" w:pos="1000" w:leader="heavy"/>"#,
        ),
        (
            "EVEN FOOTER",
            r#"<w:tab w:val="left" w:pos="1200" w:leader="middleDot"/>"#,
        ),
    ] {
        let (_, xml) = generated_running_part(&rendered, label);
        assert_eq!(xml.matches("<w:tabs>").count(), 1, "{label}: {xml}");
        assert!(xml.contains(expected), "{label}: {xml}");
    }
    let (default_header_path, _) = generated_running_part(&rendered, "DEFAULT HEADER");
    let default_header_rels = format!(
        "word/_rels/{}.rels",
        default_header_path.strip_prefix("word/").unwrap()
    );
    assert!(rendered.hf_rels.iter().any(|(path, rels)| {
        path == &default_header_rels
            && rels
                .iter()
                .any(|rel| rel.external && rel.target == "https://example.com/running-tabs")
    }));
    let (_, default_footer) = generated_running_part(&rendered, "DEFAULT FOOTER");
    assert_eq!(default_footer.matches("<w:tabs>").count(), 1);
    assert!(default_footer.contains(r#"<w:fldSimple w:instr=" PAGE ">"#));

    let section_misaligned = render(&running_tab_stops[..1]);
    assert!(section_misaligned
        .hf_parts
        .iter()
        .all(|(_, _, bytes)| { !std::str::from_utf8(bytes).unwrap().contains("<w:tabs>") }));
    let misaligned_document = std::str::from_utf8(&section_misaligned.document_xml).unwrap();
    assert!(misaligned_document.contains(r#"w:header="420" w:footer="440""#));
    let (_, misaligned_footer) = generated_running_part(&section_misaligned, "DEFAULT FOOTER");
    assert!(misaligned_footer.contains(r#"<w:fldSimple w:instr=" PAGE ">"#));

    let mut variant_misaligned = running_tab_stops.clone();
    variant_misaligned[1].even_footer.pop();
    let isolated = render(&variant_misaligned);
    for label in [
        "FIRST SECTION HEADER",
        "DEFAULT HEADER",
        "FIRST HEADER",
        "EVEN HEADER",
        "DEFAULT FOOTER",
        "FIRST FOOTER",
    ] {
        let (_, xml) = generated_running_part(&isolated, label);
        assert!(xml.contains("<w:tabs>"), "{label}: {xml}");
    }
    let (_, even_footer) = generated_running_part(&isolated, "EVEN FOOTER");
    assert!(!even_footer.contains("<w:tabs>"), "{even_footer}");
    let (isolated_header_path, _) = generated_running_part(&isolated, "DEFAULT HEADER");
    let isolated_header_rels = format!(
        "word/_rels/{}.rels",
        isolated_header_path.strip_prefix("word/").unwrap()
    );
    assert!(isolated.hf_rels.iter().any(|(path, rels)| {
        path == &isolated_header_rels && rels.iter().any(|rel| rel.external)
    }));
}

#[test]
fn source_running_table_cell_writer_aligns_sections_and_isolates_tables() {
    let simple_table = |label: &str, hyperlink: bool| {
        let mut paragraph = para(label);
        if hyperlink {
            paragraph.runs[0].field = FieldRole::Hyperlink {
                url: "https://example.com/running-table-tabs".to_string(),
            };
        }
        Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(paragraph)],
                    ..Cell::default()
                }],
            }],
            ..Table::default()
        }
    };
    let vertical_table = Table {
        rows: vec![
            Row {
                cells: vec![
                    Cell {
                        blocks: vec![Block::Paragraph(para("DEFAULT HEADER OWNER"))],
                        row_span: 2,
                        ..Cell::default()
                    },
                    cell("DEFAULT HEADER PEER"),
                ],
            },
            Row {
                cells: vec![cell("DEFAULT HEADER BOTTOM")],
            },
        ],
        ..Table::default()
    };
    let running_blocks = |prefix: &str, cell_label: &str| {
        vec![
            Block::Paragraph(para(prefix)),
            Block::Table(simple_table(cell_label, false)),
        ]
    };
    let mut first_section = SectionSetup {
        header: running_blocks("SECTION ZERO PREFIX", "SECTION ZERO CELL"),
        ..SectionSetup::default()
    };
    first_section.section_break = Some(crate::model::SectionBreakKind::NextPage);
    let model = DocModel {
        blocks: vec![
            Block::Paragraph(para("body one")),
            Block::SectionBreak(first_section),
            Block::Paragraph(para("body two")),
        ],
        setup: DocSetup {
            header: vec![
                Block::Paragraph(para("DEFAULT HEADER PREFIX")),
                Block::Table(vertical_table),
                Block::Table(simple_table("DEFAULT HEADER SECOND", true)),
            ],
            first_header: running_blocks("FIRST HEADER PREFIX", "FIRST HEADER CELL"),
            even_header: running_blocks("EVEN HEADER PREFIX", "EVEN HEADER CELL"),
            footer: running_blocks("DEFAULT FOOTER PREFIX", "DEFAULT FOOTER CELL"),
            first_footer: running_blocks("FIRST FOOTER PREFIX", "FIRST FOOTER CELL"),
            even_footer: running_blocks("EVEN FOOTER PREFIX", "EVEN FOOTER CELL"),
            page_numbers: true,
            ..DocSetup::default()
        },
        ..DocModel::default()
    };
    let one_cell_tabs = |stop| vec![vec![vec![vec![stop]]]];
    let section_zero_tabs = RunningSurfaceTableCellTabStopHints {
        header: vec![
            Vec::new(),
            one_cell_tabs(tab(10.0, TabAlignment::Left, TabLeader::None)),
        ],
        ..RunningSurfaceTableCellTabStopHints::default()
    };
    let final_tabs = RunningSurfaceTableCellTabStopHints {
        header: vec![
            Vec::new(),
            vec![
                vec![
                    vec![vec![tab(11.0, TabAlignment::Left, TabLeader::None)]],
                    vec![vec![tab(12.0, TabAlignment::Center, TabLeader::Dot)]],
                ],
                vec![vec![vec![tab(
                    13.0,
                    TabAlignment::Right,
                    TabLeader::Hyphen,
                )]]],
            ],
            one_cell_tabs(tab(14.0, TabAlignment::Decimal, TabLeader::Underscore)),
        ],
        first_header: vec![
            Vec::new(),
            one_cell_tabs(tab(20.0, TabAlignment::Bar, TabLeader::Heavy)),
        ],
        even_header: vec![
            Vec::new(),
            one_cell_tabs(tab(30.0, TabAlignment::Left, TabLeader::MiddleDot)),
        ],
        footer: vec![
            Vec::new(),
            one_cell_tabs(tab(40.0, TabAlignment::Center, TabLeader::Dot)),
        ],
        first_footer: vec![
            Vec::new(),
            one_cell_tabs(tab(50.0, TabAlignment::Right, TabLeader::Hyphen)),
        ],
        even_footer: vec![
            Vec::new(),
            one_cell_tabs(tab(60.0, TabAlignment::Decimal, TabLeader::Underscore)),
        ],
    };
    let running_table_tabs = [section_zero_tabs, final_tabs];
    let one_cell_spacing = |spacing| vec![vec![vec![Some(spacing)]]];
    let prefix_spacing = |block_count: usize| {
        let mut blocks = vec![None; block_count];
        blocks[0] = Some(LineSpacingHint::Exact(7.0));
        blocks
    };
    let running_line_spacing = [
        RunningSurfaceLineSpacingHints {
            header: prefix_spacing(2),
            header_table_cells: vec![Vec::new(), one_cell_spacing(LineSpacingHint::Exact(10.0))],
            ..RunningSurfaceLineSpacingHints::default()
        },
        RunningSurfaceLineSpacingHints {
            header: prefix_spacing(3),
            header_table_cells: vec![
                Vec::new(),
                vec![
                    vec![
                        vec![Some(LineSpacingHint::Exact(11.0))],
                        vec![Some(LineSpacingHint::AtLeast(12.0))],
                    ],
                    vec![vec![Some(LineSpacingHint::Exact(13.0))]],
                ],
                one_cell_spacing(LineSpacingHint::AtLeast(14.0)),
            ],
            first_header: prefix_spacing(2),
            first_header_table_cells: vec![
                Vec::new(),
                one_cell_spacing(LineSpacingHint::Exact(20.0)),
            ],
            even_header: prefix_spacing(2),
            even_header_table_cells: vec![
                Vec::new(),
                one_cell_spacing(LineSpacingHint::AtLeast(30.0)),
            ],
            footer: prefix_spacing(2),
            footer_table_cells: vec![Vec::new(), one_cell_spacing(LineSpacingHint::Exact(40.0))],
            first_footer: prefix_spacing(2),
            first_footer_table_cells: vec![
                Vec::new(),
                one_cell_spacing(LineSpacingHint::AtLeast(50.0)),
            ],
            even_footer: prefix_spacing(2),
            even_footer_table_cells: vec![
                Vec::new(),
                one_cell_spacing(LineSpacingHint::Exact(60.0)),
            ],
        },
    ];
    let prefix_tabs = |block_count: usize| {
        let mut blocks = vec![Vec::new(); block_count];
        blocks[0] = vec![tab(72.0, TabAlignment::Right, TabLeader::Dot)];
        blocks
    };
    let running_tabs = [
        RunningSurfaceTabStopHints {
            header: prefix_tabs(2),
            ..RunningSurfaceTabStopHints::default()
        },
        RunningSurfaceTabStopHints {
            header: prefix_tabs(3),
            first_header: prefix_tabs(2),
            even_header: prefix_tabs(2),
            footer: prefix_tabs(2),
            first_footer: prefix_tabs(2),
            even_footer: prefix_tabs(2),
        },
    ];
    let distances = [
        RunningSurfaceDistanceHints {
            header_pt: Some(11.0),
            footer_pt: Some(12.0),
        },
        RunningSurfaceDistanceHints {
            header_pt: Some(21.0),
            footer_pt: Some(22.0),
        },
    ];
    let render = |table_tabs: &[RunningSurfaceTableCellTabStopHints],
                  running_spacing: &[RunningSurfaceLineSpacingHints]| {
        render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[],
                layouts: &[],
                separators: &[],
                rtl: &[],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &distances,
                running_line_spacing: running_spacing,
                running_pagination: &[],
                running_tab_stops: &running_tabs,
                running_table_cell_tab_stops: table_tabs,
                running_table_layout: &[],
                running_column_break_offsets: &[],
                note_payloads: &[],
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        )
    };

    let rendered = render(&running_table_tabs, &running_line_spacing);
    let document_xml = std::str::from_utf8(&rendered.document_xml).unwrap();
    assert!(document_xml.contains(r#"w:header="220" w:footer="240""#));
    assert!(document_xml.contains(r#"w:header="420" w:footer="440""#));
    for (label, expected) in [
        ("SECTION ZERO CELL", r#"w:val="left" w:pos="200""#),
        ("DEFAULT HEADER OWNER", r#"w:val="left" w:pos="220""#),
        (
            "DEFAULT HEADER PEER",
            r#"w:val="center" w:pos="240" w:leader="dot""#,
        ),
        (
            "DEFAULT HEADER BOTTOM",
            r#"w:val="right" w:pos="260" w:leader="hyphen""#,
        ),
        (
            "DEFAULT HEADER SECOND",
            r#"w:val="decimal" w:pos="280" w:leader="underscore""#,
        ),
        (
            "FIRST HEADER CELL",
            r#"w:val="bar" w:pos="400" w:leader="heavy""#,
        ),
        (
            "EVEN HEADER CELL",
            r#"w:val="left" w:pos="600" w:leader="middleDot""#,
        ),
        (
            "DEFAULT FOOTER CELL",
            r#"w:val="center" w:pos="800" w:leader="dot""#,
        ),
        (
            "FIRST FOOTER CELL",
            r#"w:val="right" w:pos="1000" w:leader="hyphen""#,
        ),
        (
            "EVEN FOOTER CELL",
            r#"w:val="decimal" w:pos="1200" w:leader="underscore""#,
        ),
    ] {
        let (_, xml) = generated_running_part(&rendered, label);
        let paragraph = written_paragraph_with_text(xml, label);
        assert!(paragraph.contains(expected), "{label}: {paragraph}");
    }
    for (label, expected) in [
        ("SECTION ZERO CELL", r#"w:line="200" w:lineRule="exact""#),
        ("DEFAULT HEADER OWNER", r#"w:line="220" w:lineRule="exact""#),
        (
            "DEFAULT HEADER PEER",
            r#"w:line="240" w:lineRule="atLeast""#,
        ),
        (
            "DEFAULT HEADER BOTTOM",
            r#"w:line="260" w:lineRule="exact""#,
        ),
        (
            "DEFAULT HEADER SECOND",
            r#"w:line="280" w:lineRule="atLeast""#,
        ),
        ("FIRST HEADER CELL", r#"w:line="400" w:lineRule="exact""#),
        ("EVEN HEADER CELL", r#"w:line="600" w:lineRule="atLeast""#),
        ("DEFAULT FOOTER CELL", r#"w:line="800" w:lineRule="exact""#),
        ("FIRST FOOTER CELL", r#"w:line="1000" w:lineRule="atLeast""#),
        ("EVEN FOOTER CELL", r#"w:line="1200" w:lineRule="exact""#),
    ] {
        let (_, xml) = generated_running_part(&rendered, label);
        let paragraph = written_paragraph_with_text(xml, label);
        assert!(paragraph.contains(expected), "{label}: {paragraph}");
    }
    for prefix in [
        "SECTION ZERO PREFIX",
        "DEFAULT HEADER PREFIX",
        "FIRST HEADER PREFIX",
        "EVEN HEADER PREFIX",
        "DEFAULT FOOTER PREFIX",
        "FIRST FOOTER PREFIX",
        "EVEN FOOTER PREFIX",
    ] {
        let (_, xml) = generated_running_part(&rendered, prefix);
        let paragraph = written_paragraph_with_text(xml, prefix);
        assert!(
            paragraph.contains(r#"w:val="right" w:pos="1440" w:leader="dot""#),
            "{prefix}: {paragraph}"
        );
        assert!(
            paragraph.contains(r#"w:line="140" w:lineRule="exact""#),
            "{prefix}: {paragraph}"
        );
    }
    let (default_header_path, default_header) =
        generated_running_part(&rendered, "DEFAULT HEADER SECOND");
    assert_eq!(default_header.matches("<w:vMerge/>").count(), 1);
    let default_header_rels = format!(
        "word/_rels/{}.rels",
        default_header_path.strip_prefix("word/").unwrap()
    );
    assert!(rendered.hf_rels.iter().any(|(path, rels)| {
        path == &default_header_rels
            && rels
                .iter()
                .any(|rel| rel.external && rel.target == "https://example.com/running-table-tabs")
    }));
    let (_, default_footer) = generated_running_part(&rendered, "DEFAULT FOOTER CELL");
    assert!(default_footer.contains(r#"<w:fldSimple w:instr=" PAGE ">"#));

    let section_misaligned = render(&running_table_tabs[..1], &running_line_spacing);
    for label in [
        "SECTION ZERO CELL",
        "DEFAULT HEADER OWNER",
        "DEFAULT HEADER SECOND",
        "FIRST HEADER CELL",
        "EVEN HEADER CELL",
        "DEFAULT FOOTER CELL",
        "FIRST FOOTER CELL",
        "EVEN FOOTER CELL",
    ] {
        let (_, xml) = generated_running_part(&section_misaligned, label);
        assert!(
            !written_paragraph_with_text(xml, label).contains("<w:tabs>"),
            "{label}: {xml}"
        );
    }
    let (_, misaligned_header) =
        generated_running_part(&section_misaligned, "DEFAULT HEADER PREFIX");
    assert!(
        written_paragraph_with_text(misaligned_header, "DEFAULT HEADER PREFIX")
            .contains(r#"w:pos="1440""#)
    );
    let misaligned_document = std::str::from_utf8(&section_misaligned.document_xml).unwrap();
    assert!(misaligned_document.contains(r#"w:header="420" w:footer="440""#));
    let (_, misaligned_footer) = generated_running_part(&section_misaligned, "DEFAULT FOOTER CELL");
    assert!(misaligned_footer.contains(r#"<w:fldSimple w:instr=" PAGE ">"#));
    assert!(
        written_paragraph_with_text(misaligned_footer, "DEFAULT FOOTER CELL")
            .contains(r#"w:line="800" w:lineRule="exact""#)
    );

    let spacing_section_misaligned = render(&running_table_tabs, &running_line_spacing[..1]);
    for label in [
        "SECTION ZERO CELL",
        "DEFAULT HEADER OWNER",
        "DEFAULT HEADER SECOND",
        "FIRST HEADER CELL",
        "EVEN HEADER CELL",
        "DEFAULT FOOTER CELL",
        "FIRST FOOTER CELL",
        "EVEN FOOTER CELL",
    ] {
        let (_, xml) = generated_running_part(&spacing_section_misaligned, label);
        let paragraph = written_paragraph_with_text(xml, label);
        assert!(!paragraph.contains("w:lineRule="), "{label}: {paragraph}");
        assert!(paragraph.contains("<w:tabs>"), "{label}: {paragraph}");
    }
    let (_, spacing_misaligned_prefix) =
        generated_running_part(&spacing_section_misaligned, "DEFAULT HEADER PREFIX");
    assert!(
        !written_paragraph_with_text(spacing_misaligned_prefix, "DEFAULT HEADER PREFIX")
            .contains("w:lineRule=")
    );

    let mut variant_misaligned = running_table_tabs.clone();
    variant_misaligned[1].even_footer.pop();
    let isolated_variant = render(&variant_misaligned, &running_line_spacing);
    let (_, even_footer) = generated_running_part(&isolated_variant, "EVEN FOOTER CELL");
    assert!(!written_paragraph_with_text(even_footer, "EVEN FOOTER CELL").contains("<w:tabs>"));
    let (_, first_footer) = generated_running_part(&isolated_variant, "FIRST FOOTER CELL");
    assert!(
        written_paragraph_with_text(first_footer, "FIRST FOOTER CELL").contains(r#"w:pos="1000""#)
    );
    assert!(written_paragraph_with_text(even_footer, "EVEN FOOTER CELL")
        .contains(r#"w:line="1200" w:lineRule="exact""#));
    let (_, even_prefix) = generated_running_part(&isolated_variant, "EVEN FOOTER PREFIX");
    assert!(
        written_paragraph_with_text(even_prefix, "EVEN FOOTER PREFIX").contains(r#"w:pos="1440""#)
    );

    let mut malformed_table = running_table_tabs.clone();
    malformed_table[1].header[1].pop();
    let isolated_table = render(&malformed_table, &running_line_spacing);
    let (_, header) = generated_running_part(&isolated_table, "DEFAULT HEADER SECOND");
    for label in [
        "DEFAULT HEADER OWNER",
        "DEFAULT HEADER PEER",
        "DEFAULT HEADER BOTTOM",
    ] {
        assert!(
            !written_paragraph_with_text(header, label).contains("<w:tabs>"),
            "{label}: {header}"
        );
    }
    assert!(written_paragraph_with_text(header, "DEFAULT HEADER SECOND").contains(r#"w:pos="280""#));
    assert!(
        written_paragraph_with_text(header, "DEFAULT HEADER PREFIX").contains(r#"w:pos="1440""#)
    );

    let mut spacing_variant_misaligned = running_line_spacing.clone();
    spacing_variant_misaligned[1].even_footer_table_cells.pop();
    let isolated_spacing_variant = render(&running_table_tabs, &spacing_variant_misaligned);
    let (_, even_footer) = generated_running_part(&isolated_spacing_variant, "EVEN FOOTER CELL");
    let even_footer_cell = written_paragraph_with_text(even_footer, "EVEN FOOTER CELL");
    assert!(
        !even_footer_cell.contains("w:lineRule="),
        "{even_footer_cell}"
    );
    assert!(even_footer_cell.contains(r#"w:pos="1200""#));
    assert!(
        written_paragraph_with_text(even_footer, "EVEN FOOTER PREFIX")
            .contains(r#"w:line="140" w:lineRule="exact""#)
    );
    let (_, first_footer) = generated_running_part(&isolated_spacing_variant, "FIRST FOOTER CELL");
    assert!(
        written_paragraph_with_text(first_footer, "FIRST FOOTER CELL")
            .contains(r#"w:line="1000" w:lineRule="atLeast""#)
    );

    let mut malformed_spacing_table = running_line_spacing.clone();
    malformed_spacing_table[1].header_table_cells[1].pop();
    let isolated_spacing_table = render(&running_table_tabs, &malformed_spacing_table);
    let (_, header) = generated_running_part(&isolated_spacing_table, "DEFAULT HEADER SECOND");
    for label in [
        "DEFAULT HEADER OWNER",
        "DEFAULT HEADER PEER",
        "DEFAULT HEADER BOTTOM",
    ] {
        let paragraph = written_paragraph_with_text(header, label);
        assert!(!paragraph.contains("w:lineRule="), "{label}: {paragraph}");
        assert!(paragraph.contains("<w:tabs>"), "{label}: {paragraph}");
    }
    assert!(written_paragraph_with_text(header, "DEFAULT HEADER SECOND")
        .contains(r#"w:line="280" w:lineRule="atLeast""#));
    assert!(written_paragraph_with_text(header, "DEFAULT HEADER PREFIX")
        .contains(r#"w:line="140" w:lineRule="exact""#));

    let mut invalid_spacing = running_line_spacing.clone();
    invalid_spacing[1].first_header_table_cells[1][0][0][0] =
        Some(LineSpacingHint::Exact(f32::NAN));
    let bounded = render(&running_table_tabs, &invalid_spacing);
    let (_, first_header) = generated_running_part(&bounded, "FIRST HEADER CELL");
    let first_header_cell = written_paragraph_with_text(first_header, "FIRST HEADER CELL");
    assert!(
        !first_header_cell.contains("w:lineRule="),
        "{first_header_cell}"
    );
    assert!(first_header_cell.contains(r#"w:pos="400""#));
    let (_, even_header) = generated_running_part(&bounded, "EVEN HEADER CELL");
    assert!(written_paragraph_with_text(even_header, "EVEN HEADER CELL")
        .contains(r#"w:line="600" w:lineRule="atLeast""#));
}

#[test]
fn source_note_payloads_validate_alignment_components_and_siblings() {
    let footnote_text = "FOOT\nBREAK\nSECOND";
    let endnote_text = "END";
    let model = DocModel {
        blocks: vec![Block::Paragraph(Paragraph {
            runs: vec![
                Run {
                    text: "A".to_string(),
                    note: Some(AuthoredNote {
                        kind: NoteKind::Footnote,
                        text: footnote_text.to_string(),
                    }),
                    ..Run::default()
                },
                Run {
                    text: "B".to_string(),
                    note: Some(AuthoredNote {
                        kind: NoteKind::Endnote,
                        text: endnote_text.to_string(),
                    }),
                    ..Run::default()
                },
            ],
            ..Paragraph::default()
        })],
        ..DocModel::default()
    };
    let mut footnote_first = para("FOOT\nBREAK");
    footnote_first.props.align = Align::Center;
    let valid = vec![vec![
        Some(NoteWritePayload {
            kind: NoteKind::Footnote,
            text: footnote_text.to_string(),
            blocks: vec![
                Block::Paragraph(footnote_first),
                Block::Paragraph(para("SECOND")),
            ],
            pagination: vec![
                PaginationHint {
                    keep_next: true,
                    widow_control: false,
                    ..PaginationHint::default()
                },
                PaginationHint {
                    widow_control: true,
                    ..PaginationHint::default()
                },
            ],
            line_spacing: vec![
                Some(LineSpacingHint::Exact(12.0)),
                Some(LineSpacingHint::AtLeast(15.0)),
            ],
            tab_stops: vec![
                vec![tab(36.0, TabAlignment::Center, TabLeader::Dot)],
                Vec::new(),
            ],
            column_break_offsets: vec![vec![4], Vec::new()],
            table_pagination: vec![None, None],
            blank_paragraphs: Vec::new(),
        }),
        Some(NoteWritePayload {
            kind: NoteKind::Endnote,
            text: endnote_text.to_string(),
            blocks: vec![Block::Paragraph(para(endnote_text))],
            pagination: vec![PaginationHint {
                widow_control: true,
                ..PaginationHint::default()
            }],
            line_spacing: vec![Some(LineSpacingHint::Exact(20.0))],
            tab_stops: vec![Vec::new()],
            column_break_offsets: vec![Vec::new()],
            table_pagination: vec![None],
            blank_paragraphs: Vec::new(),
        }),
    ]];
    let render = |note_payloads: &[Vec<Option<NoteWritePayload>>]| {
        let rendered = render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[None],
                layouts: &[None],
                separators: &[false],
                rtl: &[false],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                running_line_spacing: &[],
                running_pagination: &[],
                running_tab_stops: &[],
                running_table_cell_tab_stops: &[],
                running_table_layout: &[],
                running_column_break_offsets: &[],
                note_payloads,
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        );
        (
            String::from_utf8(rendered.footnotes_xml.expect("footnotes part")).unwrap(),
            String::from_utf8(rendered.endnotes_xml.expect("endnotes part")).unwrap(),
            rendered.footnote_rels,
            rendered.endnote_rels,
            rendered.media,
        )
    };
    let counts = |xml: &str, item: &str, text: &str| {
        let note = written_note_with_text(xml, item, text);
        (
            note.matches("<w:p>").count(),
            note.matches(r#"<w:br w:type="column"/>"#).count(),
            note.matches("<w:br/>").count(),
            note.matches("<w:keepNext/>").count(),
            note.matches("w:lineRule=").count(),
            note.matches("<w:tabs>").count(),
        )
    };
    let render_counts = |payloads: &[Vec<Option<NoteWritePayload>>]| {
        let (footnotes, endnotes, _, _, _) = render(payloads);
        (
            counts(&footnotes, "footnote", "FOOT"),
            counts(&endnotes, "endnote", "END"),
        )
    };

    assert_eq!(
        render_counts(&valid),
        ((2, 1, 0, 1, 2, 1), (1, 0, 0, 0, 1, 0))
    );
    assert_eq!(render_counts(&[]), ((1, 0, 2, 0, 0, 0), (1, 0, 0, 0, 0, 0)));

    let bad_outer = [valid[0].clone(), Vec::new()];
    assert_eq!(
        render_counts(&bad_outer),
        ((1, 0, 2, 0, 0, 0), (1, 0, 0, 0, 0, 0))
    );

    let mut bad_run_shape = valid.clone();
    bad_run_shape[0].pop();
    assert_eq!(
        render_counts(&bad_run_shape),
        ((1, 0, 2, 0, 0, 0), (1, 0, 0, 0, 0, 0))
    );

    let mut bad_identity = valid.clone();
    bad_identity[0][0].as_mut().unwrap().text = "WRONG".to_string();
    assert_eq!(
        render_counts(&bad_identity),
        ((1, 0, 2, 0, 0, 0), (1, 0, 0, 0, 1, 0))
    );

    let mut bad_line_component = valid.clone();
    bad_line_component[0][0]
        .as_mut()
        .unwrap()
        .line_spacing
        .pop();
    assert_eq!(
        render_counts(&bad_line_component),
        ((2, 1, 0, 1, 0, 1), (1, 0, 0, 0, 1, 0))
    );

    let mut bad_break_leaf = valid.clone();
    bad_break_leaf[0][0].as_mut().unwrap().column_break_offsets[0] = vec![4, 4];
    assert_eq!(
        render_counts(&bad_break_leaf),
        ((2, 0, 1, 1, 2, 1), (1, 0, 0, 0, 1, 0))
    );

    let mut relationship_bearing = valid.clone();
    let Block::Paragraph(paragraph) = &mut relationship_bearing[0][0].as_mut().unwrap().blocks[0]
    else {
        panic!("paragraph payload")
    };
    paragraph.runs[0].field = FieldRole::Hyperlink {
        url: "https://example.com/note".to_string(),
    };
    let (footnotes, endnotes, footnote_rels, endnote_rels, _) = render(&relationship_bearing);
    assert_eq!(
        (
            counts(&footnotes, "footnote", "FOOT"),
            counts(&endnotes, "endnote", "END")
        ),
        ((2, 1, 0, 1, 2, 1), (1, 0, 0, 0, 1, 0))
    );
    assert!(footnotes.contains(r#"<w:hyperlink r:id="rId1">"#));
    assert_eq!(footnote_rels.len(), 1);
    assert_eq!(footnote_rels[0].rel_type, REL_HYPERLINK);
    assert_eq!(footnote_rels[0].target, "https://example.com/note");
    assert!(footnote_rels[0].external);
    assert!(endnote_rels.is_empty());

    let mut internal_anchor = relationship_bearing.clone();
    let Block::Paragraph(paragraph) = &mut internal_anchor[0][0].as_mut().unwrap().blocks[0] else {
        panic!("paragraph payload")
    };
    paragraph.runs[0].field = FieldRole::Hyperlink {
        url: "#note-anchor".to_string(),
    };
    let (footnotes, _, footnote_rels, _, _) = render(&internal_anchor);
    assert_eq!(counts(&footnotes, "footnote", "FOOT"), (2, 1, 0, 1, 2, 1));
    assert!(footnotes.contains(r#"<w:hyperlink w:anchor="note-anchor">"#));
    assert!(footnote_rels.is_empty());

    let mut malformed_anchor = relationship_bearing.clone();
    let Block::Paragraph(paragraph) = &mut malformed_anchor[0][0].as_mut().unwrap().blocks[0]
    else {
        panic!("paragraph payload")
    };
    paragraph.runs[0].field = FieldRole::Hyperlink {
        url: "#bad anchor".to_string(),
    };
    let (footnotes, _, footnote_rels, _, _) = render(&malformed_anchor);
    assert_eq!(counts(&footnotes, "footnote", "FOOT"), (2, 1, 0, 1, 2, 1));
    assert!(!footnotes.contains("<w:hyperlink"));
    assert!(footnote_rels.is_empty());

    let mut bookmark = valid.clone();
    let Block::Paragraph(paragraph) = &mut bookmark[0][0].as_mut().unwrap().blocks[0] else {
        panic!("paragraph payload")
    };
    paragraph.runs[0].bookmark = Some("NoteTarget".to_string());
    let (footnotes, _, footnote_rels, _, _) = render(&bookmark);
    assert!(footnotes.contains(r#"<w:bookmarkStart w:id="0" w:name="NoteTarget"/>"#));
    assert!(footnotes.contains(r#"<w:bookmarkEnd w:id="0"/>"#));
    assert!(footnote_rels.is_empty());

    let mut malformed_bookmark = bookmark.clone();
    let Block::Paragraph(paragraph) = &mut malformed_bookmark[0][0].as_mut().unwrap().blocks[0]
    else {
        panic!("paragraph payload")
    };
    paragraph.runs[0].bookmark = Some("Bad Target".to_string());
    let (footnotes, _, footnote_rels, _, _) = render(&malformed_bookmark);
    assert_eq!(counts(&footnotes, "footnote", "FOOT"), (2, 1, 0, 1, 2, 1));
    assert!(!footnotes.contains("<w:bookmark"));
    assert!(footnote_rels.is_empty());

    let mut mixed_semantics = relationship_bearing.clone();
    let Block::Paragraph(paragraph) = &mut mixed_semantics[0][0].as_mut().unwrap().blocks[1] else {
        panic!("paragraph payload")
    };
    paragraph.runs[0].field = FieldRole::Simple {
        instruction: "CUSTOM unsupported-note".to_string(),
    };
    let (footnotes, _, footnote_rels, _, _) = render(&mixed_semantics);
    assert_eq!(counts(&footnotes, "footnote", "FOOT"), (2, 1, 0, 1, 2, 1));
    assert!(!footnotes.contains("<w:fldSimple"));
    assert!(footnotes.contains(r#"<w:hyperlink r:id="rId1">"#));
    assert_eq!(footnote_rels.len(), 1);

    let image_run = |mime: &str| Run {
        image: Some(Image {
            alt: Some("Note raster".to_string()),
            bytes: Some(vec![1, 2, 3]),
            mime: Some(mime.to_string()),
            width_px: Some(2),
            height_px: Some(3),
            ..Image::default()
        }),
        ..Run::default()
    };
    for (mime, ext, content_type) in [
        ("image/png", "png", "image/png"),
        ("image/jpeg", "jpg", "image/jpeg"),
        ("image/gif", "gif", "image/gif"),
        ("image/bmp", "bmp", "image/bmp"),
        ("image/tiff", "tif", "image/tiff"),
        ("image/webp", "webp", "image/webp"),
    ] {
        let mut encoded = valid.clone();
        let Block::Paragraph(paragraph) = &mut encoded[0][0].as_mut().unwrap().blocks[1] else {
            panic!("paragraph payload")
        };
        paragraph.runs.push(image_run(mime));
        let (footnotes, _, footnote_rels, _, media) = render(&encoded);
        assert!(footnotes.contains("<w:drawing>"), "{mime}: {footnotes}");
        assert!(footnotes.contains("xmlns:wp="), "{mime}: {footnotes}");
        assert_eq!(footnote_rels.len(), 1, "{mime}");
        assert_eq!(footnote_rels[0].rel_type, REL_IMAGE, "{mime}");
        assert_eq!(footnote_rels[0].target, format!("media/image1.{ext}"));
        assert!(!footnote_rels[0].external);
        assert_eq!(media.len(), 1, "{mime}");
        assert_eq!(media[0].1, [1, 2, 3]);
        assert_eq!(media[0].2, ext);
        assert_eq!(media[0].3, content_type);
    }

    let mut linked_raster = valid.clone();
    let Block::Paragraph(paragraph) = &mut linked_raster[0][0].as_mut().unwrap().blocks[1] else {
        panic!("paragraph payload")
    };
    let mut run = image_run("image/png");
    run.field = FieldRole::Hyperlink {
        url: "https://example.com/note-raster".to_string(),
    };
    paragraph.runs.push(run);
    let (footnotes, _, footnote_rels, _, media) = render(&linked_raster);
    assert!(footnotes.contains(r#"<w:hyperlink r:id="rId1">"#));
    assert!(footnotes.contains(r#"r:embed="rId2""#));
    assert_eq!(footnote_rels.len(), 2);
    assert_eq!(footnote_rels[0].rel_type, REL_HYPERLINK);
    assert_eq!(footnote_rels[1].rel_type, REL_IMAGE);
    assert_eq!(media.len(), 1);

    let placeholder_image = |image: Image| {
        let mut payloads = valid.clone();
        let Block::Paragraph(paragraph) = &mut payloads[0][0].as_mut().unwrap().blocks[1] else {
            panic!("paragraph payload")
        };
        paragraph.runs.push(Run {
            image: Some(image),
            ..Run::default()
        });
        let (footnotes, _, footnote_rels, _, media) = render(&payloads);
        assert_eq!(counts(&footnotes, "footnote", "FOOT"), (2, 1, 0, 1, 2, 1));
        assert!(!footnotes.contains("<w:drawing>"));
        assert!(footnotes.contains("[rwml image placeholder:"));
        assert!(footnote_rels.is_empty());
        assert!(media.is_empty());
    };
    placeholder_image(Image {
        mime: Some("image/png".to_string()),
        ..Image::default()
    });
    placeholder_image(Image {
        bytes: Some(Vec::new()),
        mime: Some("image/png".to_string()),
        ..Image::default()
    });
    placeholder_image(Image {
        bytes: Some(vec![1, 2, 3]),
        mime: Some(crate::image::MIME_RAW_RGBA.to_string()),
        ..Image::default()
    });
    placeholder_image(Image {
        bytes: Some(vec![1, 2, 3]),
        mime: Some("image/unknown".to_string()),
        ..Image::default()
    });
    let mut floating_raster = valid.clone();
    let Block::Paragraph(paragraph) = &mut floating_raster[0][0].as_mut().unwrap().blocks[1] else {
        panic!("paragraph payload")
    };
    paragraph.runs.push(Run {
        image: Some(Image {
            bytes: Some(vec![1, 2, 3]),
            mime: Some("image/png".to_string()),
            floating_offset_emu: Some((1, 2)),
            ..Image::default()
        }),
        ..Run::default()
    });
    let (footnotes, _, footnote_rels, _, media) = render(&floating_raster);
    assert!(footnotes.contains("<wp:anchor "));
    assert_eq!(footnote_rels.len(), 1);
    assert_eq!(media.len(), 1);

    let Block::Paragraph(model_paragraph) = &model.blocks[0] else {
        panic!("body paragraph")
    };
    let note = model_paragraph.runs[0].note.as_ref().unwrap();
    let mut chart_payload = valid[0][0].clone().unwrap();
    chart_payload.blocks.push(Block::Chart(Chart {
        kind: ChartKind::Bar,
        categories: vec!["A".to_string()],
        series: vec![ChartSeries {
            name: "Values".to_string(),
            values: vec![1.0],
            bubble_sizes: Vec::new(),
        }],
        ..Chart::default()
    }));
    assert!(source_note_payload_is_supported(note, &chart_payload));

    if let Block::Chart(chart) = chart_payload.blocks.last_mut().unwrap() {
        chart.series[0].values.clear();
    }
    assert!(!source_note_payload_is_supported(note, &chart_payload));
    if let Block::Chart(chart) = chart_payload.blocks.last_mut().unwrap() {
        chart.series[0].values.push(f64::NAN);
    }
    assert!(!source_note_payload_is_supported(note, &chart_payload));
    if let Block::Chart(chart) = chart_payload.blocks.last_mut().unwrap() {
        chart.series.clear();
    }
    assert!(!source_note_payload_is_supported(note, &chart_payload));
}

#[test]
fn source_note_table_payloads_validate_components_leaves_and_siblings() {
    let outer_text = "TABLE\nBREAK";
    let nested_text = "NESTED\nBREAK";
    let footnote_text = "TABLE\nBREAK NESTED\nBREAK";
    let endnote_text = "END";
    let model = DocModel {
        blocks: vec![Block::Paragraph(Paragraph {
            runs: vec![
                Run {
                    text: "A".to_string(),
                    note: Some(AuthoredNote {
                        kind: NoteKind::Footnote,
                        text: footnote_text.to_string(),
                    }),
                    ..Run::default()
                },
                Run {
                    text: "B".to_string(),
                    note: Some(AuthoredNote {
                        kind: NoteKind::Endnote,
                        text: endnote_text.to_string(),
                    }),
                    ..Run::default()
                },
            ],
            ..Paragraph::default()
        })],
        ..DocModel::default()
    };
    let mut table_paragraph = para(outer_text);
    table_paragraph.props.align = Align::Center;
    let nested_table = Table {
        rows: vec![Row {
            cells: vec![Cell {
                blocks: vec![Block::Paragraph(para(nested_text)), Block::PageBreak],
                ..Cell::default()
            }],
        }],
        width_pct: Some(0.6),
        ..Table::default()
    };
    let table = Table {
        rows: vec![Row {
            cells: vec![Cell {
                blocks: vec![
                    Block::Paragraph(table_paragraph),
                    Block::PageBreak,
                    Block::Table(nested_table),
                ],
                ..Cell::default()
            }],
        }],
        width_pct: Some(0.8),
        fixed_layout: true,
        ..Table::default()
    };
    let nested_hints = TablePaginationHints {
        after_blank: false,
        rows: vec![TableRowPaginationHint::cant_split(true)],
        cells: vec![vec![vec![
            Some(PaginationHint {
                keep_lines: true,
                widow_control: false,
                ..PaginationHint::default()
            }),
            None,
        ]]],
        cell_line_spacing: vec![vec![vec![Some(LineSpacingHint::Exact(15.0)), None]]],
        cell_column_breaks: vec![vec![vec![vec![6], Vec::new()]]],
        cell_blank_paragraphs: Vec::new(),
        nested: vec![vec![vec![None, None]]],
        cell_tabs: vec![vec![vec![
            vec![tab(48.0, TabAlignment::Right, TabLeader::Hyphen)],
            Vec::new(),
        ]]],
    };
    let valid = vec![vec![
        Some(NoteWritePayload {
            kind: NoteKind::Footnote,
            text: footnote_text.to_string(),
            blocks: vec![Block::Table(table)],
            pagination: vec![PaginationHint::default()],
            line_spacing: vec![None],
            tab_stops: vec![Vec::new()],
            column_break_offsets: vec![Vec::new()],
            table_pagination: vec![Some(TablePaginationHints {
                after_blank: false,
                rows: vec![TableRowPaginationHint::cant_split(true)],
                cells: vec![vec![vec![
                    Some(PaginationHint {
                        keep_lines: true,
                        widow_control: false,
                        ..PaginationHint::default()
                    }),
                    None,
                    None,
                ]]],
                cell_line_spacing: vec![vec![vec![Some(LineSpacingHint::Exact(12.0)), None, None]]],
                cell_column_breaks: vec![vec![vec![vec![5], Vec::new(), Vec::new()]]],
                cell_blank_paragraphs: Vec::new(),
                nested: vec![vec![vec![None, None, Some(nested_hints)]]],
                cell_tabs: vec![vec![vec![
                    vec![tab(36.0, TabAlignment::Center, TabLeader::Dot)],
                    Vec::new(),
                    Vec::new(),
                ]]],
            })],
            blank_paragraphs: Vec::new(),
        }),
        Some(NoteWritePayload {
            kind: NoteKind::Endnote,
            text: endnote_text.to_string(),
            blocks: vec![Block::Paragraph(para(endnote_text))],
            pagination: vec![PaginationHint::default()],
            line_spacing: vec![Some(LineSpacingHint::Exact(20.0))],
            tab_stops: vec![Vec::new()],
            column_break_offsets: vec![Vec::new()],
            table_pagination: vec![None],
            blank_paragraphs: Vec::new(),
        }),
    ]];
    let render = |note_payloads: &[Vec<Option<NoteWritePayload>>]| {
        let rendered = render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[None],
                layouts: &[None],
                separators: &[false],
                rtl: &[false],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                running_line_spacing: &[],
                running_pagination: &[],
                running_tab_stops: &[],
                running_table_cell_tab_stops: &[],
                running_table_layout: &[],
                running_column_break_offsets: &[],
                note_payloads,
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        );
        (
            String::from_utf8(rendered.footnotes_xml.expect("footnotes part")).unwrap(),
            String::from_utf8(rendered.endnotes_xml.expect("endnotes part")).unwrap(),
            rendered.footnote_rels,
            rendered.endnote_rels,
        )
    };
    let counts = |xml: &str, item: &str, text: &str| {
        let note = written_note_with_text(xml, item, text);
        (
            note.matches("<w:tbl>").count(),
            note.matches("<w:p>").count(),
            note.matches(r#"<w:br w:type="column"/>"#).count(),
            note.matches("<w:br/>").count(),
            note.matches("<w:cantSplit/>").count(),
            note.matches("<w:keepLines/>").count(),
            note.matches("w:lineRule=").count(),
            note.matches("<w:tabs>").count(),
            note.matches(r#"<w:br w:type="page"/>"#).count(),
        )
    };
    let render_counts = |payloads: &[Vec<Option<NoteWritePayload>>]| {
        let (footnotes, endnotes, _, _) = render(payloads);
        (
            counts(&footnotes, "footnote", "TABLE"),
            counts(&endnotes, "endnote", "END"),
        )
    };

    assert_eq!(
        render_counts(&valid),
        ((2, 5, 2, 0, 2, 2, 2, 2, 2), (0, 1, 0, 0, 0, 0, 1, 0, 0))
    );

    let mut bad_table_outer = valid.clone();
    bad_table_outer[0][0]
        .as_mut()
        .unwrap()
        .table_pagination
        .clear();
    assert_eq!(
        render_counts(&bad_table_outer),
        ((2, 5, 0, 2, 0, 0, 0, 0, 2), (0, 1, 0, 0, 0, 0, 1, 0, 0))
    );

    let mut bad_row_component = valid.clone();
    bad_row_component[0][0].as_mut().unwrap().table_pagination[0]
        .as_mut()
        .unwrap()
        .rows
        .clear();
    assert_eq!(
        render_counts(&bad_row_component),
        ((2, 5, 2, 0, 1, 2, 2, 2, 2), (0, 1, 0, 0, 0, 0, 1, 0, 0))
    );

    let mut bad_line_component = valid.clone();
    bad_line_component[0][0].as_mut().unwrap().table_pagination[0]
        .as_mut()
        .unwrap()
        .cell_line_spacing[0][0]
        .clear();
    assert_eq!(
        render_counts(&bad_line_component),
        ((2, 5, 2, 0, 2, 2, 1, 2, 2), (0, 1, 0, 0, 0, 0, 1, 0, 0))
    );

    let mut bad_break_leaf = valid.clone();
    bad_break_leaf[0][0].as_mut().unwrap().table_pagination[0]
        .as_mut()
        .unwrap()
        .cell_column_breaks[0][0][0] = vec![5, 5];
    assert_eq!(
        render_counts(&bad_break_leaf),
        ((2, 5, 1, 1, 2, 2, 2, 2, 2), (0, 1, 0, 0, 0, 0, 1, 0, 0))
    );

    let mut missing_nested_slot = valid.clone();
    missing_nested_slot[0][0].as_mut().unwrap().table_pagination[0]
        .as_mut()
        .unwrap()
        .nested[0][0][2] = None;
    assert_eq!(
        render_counts(&missing_nested_slot),
        ((2, 5, 1, 1, 1, 1, 1, 1, 2), (0, 1, 0, 0, 0, 0, 1, 0, 0))
    );

    let mut bad_nested_rows = valid.clone();
    bad_nested_rows[0][0].as_mut().unwrap().table_pagination[0]
        .as_mut()
        .unwrap()
        .nested[0][0][2]
        .as_mut()
        .unwrap()
        .rows
        .clear();
    assert_eq!(
        render_counts(&bad_nested_rows),
        ((2, 5, 2, 0, 1, 2, 2, 2, 2), (0, 1, 0, 0, 0, 0, 1, 0, 0))
    );

    let mut bad_nested_break = valid.clone();
    bad_nested_break[0][0].as_mut().unwrap().table_pagination[0]
        .as_mut()
        .unwrap()
        .nested[0][0][2]
        .as_mut()
        .unwrap()
        .cell_column_breaks[0][0][0] = vec![6, 6];
    assert_eq!(
        render_counts(&bad_nested_break),
        ((2, 5, 1, 1, 2, 2, 2, 2, 2), (0, 1, 0, 0, 0, 0, 1, 0, 0))
    );

    let mut relationship_bearing = valid.clone();
    let Block::Table(table) = &mut relationship_bearing[0][0].as_mut().unwrap().blocks[0] else {
        panic!("table payload")
    };
    let Block::Table(nested) = &mut table.rows[0].cells[0].blocks[2] else {
        panic!("nested table payload")
    };
    let Block::Paragraph(paragraph) = &mut nested.rows[0].cells[0].blocks[0] else {
        panic!("nested table paragraph payload")
    };
    paragraph.runs[0].field = FieldRole::Hyperlink {
        url: "https://example.com/note-table".to_string(),
    };
    let (footnotes, endnotes, footnote_rels, endnote_rels) = render(&relationship_bearing);
    assert_eq!(
        (
            counts(&footnotes, "footnote", "TABLE"),
            counts(&endnotes, "endnote", "END")
        ),
        ((2, 5, 2, 0, 2, 2, 2, 2, 2), (0, 1, 0, 0, 0, 0, 1, 0, 0))
    );
    assert!(footnotes.contains(r#"<w:hyperlink r:id="rId1">"#));
    assert_eq!(footnote_rels.len(), 1);
    assert_eq!(footnote_rels[0].rel_type, REL_HYPERLINK);
    assert_eq!(footnote_rels[0].target, "https://example.com/note-table");
    assert!(footnote_rels[0].external);
    assert!(endnote_rels.is_empty());
}

#[test]
fn source_column_break_writer_validates_offsets_and_preserves_wrappers() {
    let paragraph = Paragraph {
        props: ParaProps::default(),
        runs: vec![
            Run {
                text: "A\nB".to_string(),
                props: CharProps {
                    bold: true,
                    ..CharProps::default()
                },
                field: FieldRole::Hyperlink {
                    url: "https://example.com/column-break".to_string(),
                },
                bookmark: Some("ColumnBreakBookmark".to_string()),
                comment: Some(AuthoredComment {
                    text: "Column break comment".to_string(),
                    ..AuthoredComment::default()
                }),
                ..Run::default()
            },
            Run {
                text: "\nC\nD".to_string(),
                field: FieldRole::Simple {
                    instruction: "UNKNOWN ColumnBreak".to_string(),
                },
                field_dirty: true,
                content_control: Some(AuthoredContentControl {
                    tag: Some("column-break-control".to_string()),
                    ..AuthoredContentControl::default()
                }),
                revision: Some(AuthoredRevision::default()),
                ..Run::default()
            },
        ],
    };
    let model = DocModel {
        blocks: vec![Block::Paragraph(paragraph)],
        ..DocModel::default()
    };
    let line_spacing = [Some(LineSpacingHint::Exact(12.0))];
    let pagination = [PaginationHint {
        keep_next: true,
        widow_control: true,
        ..PaginationHint::default()
    }];
    let tabs = [vec![tab(36.0, TabAlignment::Left, TabLeader::Dot)]];
    let render = |column_break_offsets: &[Vec<usize>]| {
        String::from_utf8(
            render_body(
                &model,
                Some(SourceWriteHints {
                    gaps: &[None],
                    layouts: &[None],
                    separators: &[false],
                    rtl: &[false],
                    final_gap: None,
                    final_layout: None,
                    final_separator: false,
                    final_rtl: false,
                    running_surface_parts: &[],
                    running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                    running_line_spacing: &[],
                    running_pagination: &[],
                    running_tab_stops: &[],
                    running_table_cell_tab_stops: &[],
                    running_table_layout: &[],
                    running_column_break_offsets: &[],
                    note_payloads: &[],
                    paragraph_line_spacing: &line_spacing,
                    paragraph_pagination: &pagination,
                    paragraph_tab_stops: &tabs,
                    column_break_offsets,
                    table_cell_column_break_offsets: &[],
                    table_row_pagination: &[],
                    table_cell_pagination: &[],
                    table_cell_line_spacing: &[],
                    table_nested_pagination: &[],
                    table_cell_tab_stops: &[],
                    table_cell_blank_paragraphs: &[],
                    blank_paragraphs: &[],
                    blank_paragraphs_source_blocks: 0,
                }),
            )
            .document_xml,
        )
        .unwrap()
    };

    let valid = render(&[vec![1, 3]]);
    assert_eq!(
        valid.matches(r#"<w:br w:type="column"/>"#).count(),
        2,
        "{valid}"
    );
    assert_eq!(valid.matches("<w:br/>").count(), 1, "{valid}");
    for marker in [
        "<w:commentRangeStart",
        "<w:bookmarkStart",
        "<w:hyperlink",
        "<w:b/>",
        "<w:fldSimple",
        "<w:sdt>",
        "<w:ins",
    ] {
        assert!(valid.contains(marker), "missing {marker}: {valid}");
    }
    let hyperlink = &valid[valid.find("<w:hyperlink").unwrap()
        ..valid.find("</w:hyperlink>").unwrap() + "</w:hyperlink>".len()];
    assert!(
        hyperlink.contains(r#"<w:br w:type="column"/>"#),
        "{hyperlink}"
    );
    let field = &valid[valid.find("<w:fldSimple").unwrap()
        ..valid.find("</w:fldSimple>").unwrap() + "</w:fldSimple>".len()];
    assert!(
        field.contains(r#"<w:br w:type="column"/>"#) && field.contains("<w:br/>"),
        "{field}"
    );

    for malformed in [
        vec![vec![1, 3], Vec::new()],
        vec![vec![1, 1]],
        vec![vec![3, 1]],
        vec![vec![0]],
        vec![vec![99]],
    ] {
        let rejected = render(&malformed);
        assert!(
            !rejected.contains(r#"<w:br w:type="column"/>"#),
            "{malformed:?}: {rejected}"
        );
        assert_eq!(rejected.matches("<w:br/>").count(), 3);
        assert!(rejected.contains("<w:keepNext/>"), "{rejected}");
        assert!(
            rejected.contains(r#"w:line="240" w:lineRule="exact""#),
            "{rejected}"
        );
        assert!(rejected.contains("<w:tabs>"), "{rejected}");
    }

    let image_backed = Paragraph {
        runs: vec![Run {
            text: "\n".to_string(),
            image: Some(Image {
                bytes: Some(vec![0]),
                ..Image::default()
            }),
            ..Run::default()
        }],
        ..Paragraph::default()
    };
    assert_eq!(source_column_break_offsets(&image_backed, Some(&[0])), None);
}

#[test]
fn source_table_cell_column_break_writer_validates_tree_and_leaves_independently() {
    let wrapped = Paragraph {
        runs: vec![
            Run {
                text: "A\nB".to_string(),
                props: CharProps {
                    bold: true,
                    ..CharProps::default()
                },
                field: FieldRole::Hyperlink {
                    url: "https://example.com/table-column-break".to_string(),
                },
                bookmark: Some("TableColumnBreak".to_string()),
                ..Run::default()
            },
            Run {
                text: "\nC".to_string(),
                content_control: Some(AuthoredContentControl {
                    tag: Some("table-column-break".to_string()),
                    ..AuthoredContentControl::default()
                }),
                revision: Some(AuthoredRevision::default()),
                ..Run::default()
            },
        ],
        ..Paragraph::default()
    };
    let trailing = Paragraph {
        runs: vec![Run {
            text: "D\nE\nF".to_string(),
            ..Run::default()
        }],
        ..Paragraph::default()
    };
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![
                        Block::Paragraph(wrapped),
                        Block::PageBreak,
                        Block::Paragraph(trailing),
                    ],
                    ..Cell::default()
                }],
            }],
            ..Table::default()
        })],
        ..DocModel::default()
    };
    let row_pagination = [vec![TableRowPaginationHint::cant_split(true)]];
    let line_spacing = [vec![vec![vec![
        Some(LineSpacingHint::Exact(12.0)),
        None,
        Some(LineSpacingHint::AtLeast(14.0)),
    ]]]];
    let render = |table_cell_column_break_offsets: &[TableCellColumnBreakHints]| {
        String::from_utf8(
            render_body(
                &model,
                Some(SourceWriteHints {
                    gaps: &[None],
                    layouts: &[None],
                    separators: &[false],
                    rtl: &[false],
                    final_gap: None,
                    final_layout: None,
                    final_separator: false,
                    final_rtl: false,
                    running_surface_parts: &[],
                    running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                    running_line_spacing: &[],
                    running_pagination: &[],
                    running_tab_stops: &[],
                    running_table_cell_tab_stops: &[],
                    running_table_layout: &[],
                    running_column_break_offsets: &[],
                    note_payloads: &[],
                    paragraph_line_spacing: &[],
                    paragraph_pagination: &[],
                    paragraph_tab_stops: &[],
                    column_break_offsets: &[],
                    table_cell_column_break_offsets,
                    table_row_pagination: &row_pagination,
                    table_cell_pagination: &[],
                    table_cell_line_spacing: &line_spacing,
                    table_nested_pagination: &[],
                    table_cell_tab_stops: &[],
                    table_cell_blank_paragraphs: &[],
                    blank_paragraphs: &[],
                    blank_paragraphs_source_blocks: 0,
                }),
            )
            .document_xml,
        )
        .unwrap()
    };
    let valid: TableCellColumnBreakHints = vec![vec![vec![vec![1, 3], Vec::new(), vec![1]]]];

    let written = render(std::slice::from_ref(&valid));
    assert_eq!(written.matches(r#"<w:br w:type="column"/>"#).count(), 3);
    assert_eq!(written.matches(r#"<w:br w:type="page"/>"#).count(), 1);
    assert_eq!(written.matches("<w:br/>").count(), 1);
    for marker in ["<w:bookmarkStart", "<w:hyperlink", "<w:sdt>", "<w:ins"] {
        assert!(written.contains(marker), "missing {marker}: {written}");
    }
    assert!(written.contains("<w:cantSplit/>"), "{written}");
    assert!(written.contains(r#"w:line="240" w:lineRule="exact""#));
    assert!(written.contains(r#"w:line="280" w:lineRule="atLeast""#));

    let mut malformed_trees = vec![
        vec![valid.clone(), valid.clone()],
        vec![vec![valid[0].clone(), valid[0].clone()]],
        vec![vec![vec![valid[0][0].clone(), valid[0][0].clone()]]],
        vec![vec![vec![vec![vec![1, 3]]]]],
    ];
    let mut nonparagraph = valid.clone();
    nonparagraph[0][0][1] = vec![0];
    malformed_trees.push(vec![nonparagraph]);
    for malformed in malformed_trees {
        let rejected = render(&malformed);
        assert!(!rejected.contains(r#"<w:br w:type="column"/>"#));
        assert_eq!(rejected.matches(r#"<w:br w:type="page"/>"#).count(), 1);
        assert_eq!(rejected.matches("<w:br/>").count(), 4);
        assert!(rejected.contains("<w:cantSplit/>"), "{rejected}");
        assert!(rejected.contains(r#"w:line="240" w:lineRule="exact""#));
    }

    for malformed_leaf in [vec![1, 1], vec![3, 1], vec![0], vec![99]] {
        let mut malformed = valid.clone();
        malformed[0][0][0] = malformed_leaf;
        let isolated = render(&[malformed]);
        assert_eq!(isolated.matches(r#"<w:br w:type="column"/>"#).count(), 1);
        assert_eq!(isolated.matches(r#"<w:br w:type="page"/>"#).count(), 1);
        assert_eq!(isolated.matches("<w:br/>").count(), 3);
        assert!(isolated.contains("<w:cantSplit/>"), "{isolated}");
    }
}

#[test]
fn source_paragraph_pagination_writer_rejects_misalignment_and_orders_controls() {
    let mut paragraph = para("body");
    paragraph.props.page_break_before = true;
    paragraph.props.list = Some(ListInfo {
        level: 2,
        ordered: true,
        label: "1.".to_string(),
    });
    let model = DocModel {
        blocks: vec![Block::Paragraph(paragraph)],
        ..DocModel::default()
    };
    let gaps = [None];
    let layouts = [None];
    let separators = [false];
    let rtl = [false];
    let distances = [RunningSurfaceDistanceHints::default()];
    let pagination = PaginationHint {
        keep_next: true,
        keep_lines: true,
        widow_control: false,
        after_blank: false,
    };
    let misaligned = [pagination, pagination];
    let render = |paragraph_pagination: &[PaginationHint]| {
        String::from_utf8(
            render_body(
                &model,
                Some(SourceWriteHints {
                    gaps: &gaps,
                    layouts: &layouts,
                    separators: &separators,
                    rtl: &rtl,
                    final_gap: None,
                    final_layout: None,
                    final_separator: false,
                    final_rtl: false,
                    running_surface_parts: &[],
                    running_surface_distances: &distances,
                    running_line_spacing: &[],
                    running_pagination: &[],
                    running_tab_stops: &[],
                    running_table_cell_tab_stops: &[],
                    running_table_layout: &[],
                    running_column_break_offsets: &[],
                    note_payloads: &[],
                    paragraph_line_spacing: &[],
                    paragraph_pagination,
                    paragraph_tab_stops: &[],
                    column_break_offsets: &[],
                    table_cell_column_break_offsets: &[],
                    table_row_pagination: &[],
                    table_cell_pagination: &[],
                    table_cell_line_spacing: &[],
                    table_nested_pagination: &[],
                    table_cell_tab_stops: &[],
                    table_cell_blank_paragraphs: &[],
                    blank_paragraphs: &[],
                    blank_paragraphs_source_blocks: 0,
                }),
            )
            .document_xml,
        )
        .unwrap()
    };

    let rejected = render(&misaligned);
    assert!(!rejected.contains("<w:keepNext"), "{rejected}");
    assert!(!rejected.contains("<w:keepLines"), "{rejected}");
    assert!(!rejected.contains("<w:widowControl"), "{rejected}");

    let aligned = render(&[pagination]);
    assert!(
        aligned.contains(concat!(
            "<w:keepNext/><w:keepLines/><w:pageBreakBefore/>",
            r#"<w:widowControl w:val="0"/><w:numPr>"#,
        )),
        "{aligned}"
    );
}

#[test]
fn source_body_paragraph_hints_exclude_running_surfaces() {
    let mut header = para("header");
    header.props.spacing.line_pct = Some(1.5);
    let model = DocModel {
        blocks: vec![Block::Paragraph(para("body"))],
        setup: DocSetup {
            header: vec![Block::Paragraph(header)],
            ..DocSetup::default()
        },
        ..DocModel::default()
    };
    let body_tab_stops = [vec![tab(36.0, TabAlignment::Right, TabLeader::Dot)]];
    let rendered = render_body(
        &model,
        Some(SourceWriteHints {
            gaps: &[None],
            layouts: &[None],
            separators: &[false],
            rtl: &[false],
            final_gap: None,
            final_layout: None,
            final_separator: false,
            final_rtl: false,
            running_surface_parts: &[],
            running_surface_distances: &[RunningSurfaceDistanceHints::default()],
            running_line_spacing: &[],
            running_pagination: &[],
            running_tab_stops: &[],
            running_table_cell_tab_stops: &[],
            running_table_layout: &[],
            running_column_break_offsets: &[],
            note_payloads: &[],
            paragraph_line_spacing: &[Some(LineSpacingHint::Exact(12.0))],
            paragraph_pagination: &[PaginationHint {
                keep_next: true,
                widow_control: true,
                ..PaginationHint::default()
            }],
            paragraph_tab_stops: &body_tab_stops,
            column_break_offsets: &[],
            table_cell_column_break_offsets: &[],
            table_row_pagination: &[],
            table_cell_pagination: &[],
            table_cell_line_spacing: &[],
            table_nested_pagination: &[],
            table_cell_tab_stops: &[],
            table_cell_blank_paragraphs: &[],
            blank_paragraphs: &[],
            blank_paragraphs_source_blocks: 0,
        }),
    );
    let document_xml = String::from_utf8(rendered.document_xml).unwrap();
    assert!(document_xml.contains("<w:keepNext/>"), "{document_xml}");
    assert!(
        document_xml
            .contains(r#"<w:tabs><w:tab w:val="right" w:pos="720" w:leader="dot"/></w:tabs>"#),
        "{document_xml}"
    );
    assert!(
        document_xml.contains(r#"w:line="240" w:lineRule="exact""#),
        "{document_xml}"
    );

    let header_xml = rendered
        .hf_parts
        .iter()
        .find(|(path, _, _)| path.starts_with("word/header"))
        .map(|(_, _, bytes)| String::from_utf8_lossy(bytes))
        .expect("generated running header");
    assert!(!header_xml.contains("<w:keepNext"));
    assert!(!header_xml.contains("<w:tabs>"));
    assert!(!header_xml.contains(r#"w:lineRule="exact""#));
    assert!(
        header_xml.contains(r#"w:line="360" w:lineRule="auto""#),
        "{header_xml}"
    );
}

#[test]
fn source_table_row_pagination_writer_rejects_misalignment_and_orders_controls() {
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![Row {
                cells: vec![cell("header")],
            }],
            header_rows: 1,
            ..Table::default()
        })],
        ..DocModel::default()
    };
    let gaps = [None];
    let layouts = [None];
    let separators = [false];
    let rtl = [false];
    let distances = [RunningSurfaceDistanceHints::default()];
    let hint = TableRowPaginationHint::cant_split(true);
    let render = |table_row_pagination: &[Vec<TableRowPaginationHint>]| {
        String::from_utf8(
            render_body(
                &model,
                Some(SourceWriteHints {
                    gaps: &gaps,
                    layouts: &layouts,
                    separators: &separators,
                    rtl: &rtl,
                    final_gap: None,
                    final_layout: None,
                    final_separator: false,
                    final_rtl: false,
                    running_surface_parts: &[],
                    running_surface_distances: &distances,
                    running_line_spacing: &[],
                    running_pagination: &[],
                    running_tab_stops: &[],
                    running_table_cell_tab_stops: &[],
                    running_table_layout: &[],
                    running_column_break_offsets: &[],
                    note_payloads: &[],
                    paragraph_line_spacing: &[],
                    paragraph_pagination: &[],
                    paragraph_tab_stops: &[],
                    column_break_offsets: &[],
                    table_cell_column_break_offsets: &[],
                    table_row_pagination,
                    table_cell_pagination: &[],
                    table_cell_line_spacing: &[],
                    table_nested_pagination: &[],
                    table_cell_tab_stops: &[],
                    table_cell_blank_paragraphs: &[],
                    blank_paragraphs: &[],
                    blank_paragraphs_source_blocks: 0,
                }),
            )
            .document_xml,
        )
        .unwrap()
    };

    let outer_misaligned = render(&[vec![hint], vec![hint]]);
    assert!(
        !outer_misaligned.contains("<w:cantSplit"),
        "{outer_misaligned}"
    );
    let inner_misaligned = render(&[vec![hint, hint]]);
    assert!(
        !inner_misaligned.contains("<w:cantSplit"),
        "{inner_misaligned}"
    );

    let aligned = render(&[vec![hint]]);
    assert!(
        aligned.contains("<w:tr><w:trPr><w:cantSplit/><w:tblHeader/></w:trPr>"),
        "{aligned}"
    );
}

#[test]
fn source_table_cell_line_writer_rejects_misalignment_and_non_paragraph_hints() {
    let mut paragraph = para("cell");
    paragraph.props.spacing.before_pt = Some(6.0);
    paragraph.props.spacing.after_pt = Some(3.0);
    paragraph.props.spacing.line_pct = Some(1.5);
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(paragraph), Block::PageBreak],
                    ..Cell::default()
                }],
            }],
            ..Table::default()
        })],
        ..DocModel::default()
    };
    let gaps = [None];
    let layouts = [None];
    let separators = [false];
    let rtl = [false];
    let distances = [RunningSurfaceDistanceHints::default()];
    let exact = Some(LineSpacingHint::Exact(12.0));
    let render = |table_cell_line_spacing: &[TableCellLineSpacingHints]| {
        String::from_utf8(
            render_body(
                &model,
                Some(SourceWriteHints {
                    gaps: &gaps,
                    layouts: &layouts,
                    separators: &separators,
                    rtl: &rtl,
                    final_gap: None,
                    final_layout: None,
                    final_separator: false,
                    final_rtl: false,
                    running_surface_parts: &[],
                    running_surface_distances: &distances,
                    running_line_spacing: &[],
                    running_pagination: &[],
                    running_tab_stops: &[],
                    running_table_cell_tab_stops: &[],
                    running_table_layout: &[],
                    running_column_break_offsets: &[],
                    note_payloads: &[],
                    paragraph_line_spacing: &[],
                    paragraph_pagination: &[],
                    paragraph_tab_stops: &[],
                    column_break_offsets: &[],
                    table_cell_column_break_offsets: &[],
                    table_row_pagination: &[],
                    table_cell_pagination: &[],
                    table_cell_line_spacing,
                    table_nested_pagination: &[],
                    table_cell_tab_stops: &[],
                    table_cell_blank_paragraphs: &[],
                    blank_paragraphs: &[],
                    blank_paragraphs_source_blocks: 0,
                }),
            )
            .document_xml,
        )
        .unwrap()
    };
    let assert_rejected = |xml: &str| {
        assert!(!xml.contains(r#"w:lineRule="exact""#), "{xml}");
        assert!(xml.contains(r#"w:line="360" w:lineRule="auto""#), "{xml}");
    };

    assert_rejected(&render(&[
        vec![vec![vec![exact, None]]],
        vec![vec![vec![exact, None]]],
    ]));
    assert_rejected(&render(&[vec![
        vec![vec![exact, None]],
        vec![vec![exact, None]],
    ]]));
    assert_rejected(&render(&[vec![vec![vec![exact, None], vec![exact, None]]]]));
    assert_rejected(&render(&[vec![vec![vec![exact]]]]));
    assert_rejected(&render(&[vec![vec![vec![exact, exact]]]]));

    let aligned = render(&[vec![vec![vec![exact, None]]]]);
    assert!(
        aligned.contains(
            r#"<w:spacing w:before="120" w:after="60" w:line="240" w:lineRule="exact"/>"#
        ),
        "{aligned}"
    );
}

#[test]
fn source_table_cell_pagination_writer_rejects_misalignment_independently() {
    let mut paragraph = para("cell");
    paragraph.props.spacing.before_pt = Some(6.0);
    paragraph.props.spacing.after_pt = Some(3.0);
    paragraph.props.spacing.line_pct = Some(1.5);
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(paragraph), Block::PageBreak],
                    ..Cell::default()
                }],
            }],
            ..Table::default()
        })],
        ..DocModel::default()
    };
    let row_pagination = [vec![TableRowPaginationHint::cant_split(true)]];
    let pagination = Some(PaginationHint {
        keep_next: true,
        keep_lines: true,
        widow_control: false,
        after_blank: false,
    });
    let valid_pagination = [vec![vec![vec![pagination, None]]]];
    let exact = Some(LineSpacingHint::Exact(12.0));
    let valid_line_spacing = [vec![vec![vec![exact, None]]]];
    let render = |table_cell_pagination: &[TableCellPaginationHints],
                  table_cell_line_spacing: &[TableCellLineSpacingHints]| {
        String::from_utf8(
            render_body(
                &model,
                Some(SourceWriteHints {
                    gaps: &[None],
                    layouts: &[None],
                    separators: &[false],
                    rtl: &[false],
                    final_gap: None,
                    final_layout: None,
                    final_separator: false,
                    final_rtl: false,
                    running_surface_parts: &[],
                    running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                    running_line_spacing: &[],
                    running_pagination: &[],
                    running_tab_stops: &[],
                    running_table_cell_tab_stops: &[],
                    running_table_layout: &[],
                    running_column_break_offsets: &[],
                    note_payloads: &[],
                    paragraph_line_spacing: &[],
                    paragraph_pagination: &[],
                    paragraph_tab_stops: &[],
                    column_break_offsets: &[],
                    table_cell_column_break_offsets: &[],
                    table_row_pagination: &row_pagination,
                    table_cell_pagination,
                    table_cell_line_spacing,
                    table_nested_pagination: &[],
                    table_cell_tab_stops: &[],
                    table_cell_blank_paragraphs: &[],
                    blank_paragraphs: &[],
                    blank_paragraphs_source_blocks: 0,
                }),
            )
            .document_xml,
        )
        .unwrap()
    };
    let assert_pagination_rejected = |xml: &str| {
        assert!(xml.contains("<w:cantSplit/>"), "{xml}");
        assert!(xml.contains(r#"w:line="240" w:lineRule="exact""#), "{xml}");
        assert!(!xml.contains("<w:keepNext"), "{xml}");
        assert!(!xml.contains("<w:keepLines"), "{xml}");
        assert!(!xml.contains("<w:widowControl"), "{xml}");
    };

    assert_pagination_rejected(&render(
        &[
            vec![vec![vec![pagination, None]]],
            vec![vec![vec![pagination, None]]],
        ],
        &valid_line_spacing,
    ));
    assert_pagination_rejected(&render(
        &[vec![
            vec![vec![pagination, None]],
            vec![vec![pagination, None]],
        ]],
        &valid_line_spacing,
    ));
    assert_pagination_rejected(&render(
        &[vec![vec![vec![pagination, None], vec![pagination, None]]]],
        &valid_line_spacing,
    ));
    assert_pagination_rejected(&render(
        &[vec![vec![vec![pagination]]]],
        &valid_line_spacing,
    ));
    assert_pagination_rejected(&render(
        &[vec![vec![vec![pagination, pagination]]]],
        &valid_line_spacing,
    ));

    let aligned = render(&valid_pagination, &valid_line_spacing);
    assert!(aligned.contains("<w:cantSplit/>"), "{aligned}");
    assert!(
        aligned.contains(concat!(
            "<w:pPr><w:keepNext/><w:keepLines/>",
            r#"<w:widowControl w:val="0"/>"#,
            r#"<w:spacing w:before="120" w:after="60" w:line="240" w:lineRule="exact"/>"#,
        )),
        "{aligned}"
    );

    let line_rejected = render(&valid_pagination, &[vec![vec![vec![exact]]]]);
    assert!(line_rejected.contains("<w:cantSplit/>"), "{line_rejected}");
    assert!(line_rejected.contains("<w:keepNext/>"), "{line_rejected}");
    assert!(line_rejected.contains("<w:keepLines/>"), "{line_rejected}");
    assert!(
        line_rejected.contains(r#"<w:widowControl w:val="0"/>"#),
        "{line_rejected}"
    );
    assert!(!line_rejected.contains(r#"w:lineRule="exact""#));
    assert!(
        line_rejected.contains(r#"w:line="360" w:lineRule="auto""#),
        "{line_rejected}"
    );
}

#[test]
fn source_table_cell_tab_writer_rejects_misalignment_independently() {
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(para("cell")), Block::PageBreak],
                    ..Cell::default()
                }],
            }],
            ..Table::default()
        })],
        ..DocModel::default()
    };
    let row_pagination = [vec![TableRowPaginationHint::cant_split(true)]];
    let cell_pagination = [vec![vec![vec![
        Some(PaginationHint {
            keep_next: true,
            widow_control: true,
            ..PaginationHint::default()
        }),
        None,
    ]]]];
    let cell_line_spacing = [vec![vec![vec![Some(LineSpacingHint::Exact(12.0)), None]]]];
    let valid_table_tabs: TableCellTabStopHints = vec![vec![vec![
        vec![tab(36.0, TabAlignment::Right, TabLeader::Dot)],
        Vec::new(),
    ]]];
    let render = |table_cell_tab_stops: &[TableCellTabStopHints]| {
        String::from_utf8(
            render_body(
                &model,
                Some(SourceWriteHints {
                    gaps: &[None],
                    layouts: &[None],
                    separators: &[false],
                    rtl: &[false],
                    final_gap: None,
                    final_layout: None,
                    final_separator: false,
                    final_rtl: false,
                    running_surface_parts: &[],
                    running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                    running_line_spacing: &[],
                    running_pagination: &[],
                    running_tab_stops: &[],
                    running_table_cell_tab_stops: &[],
                    running_table_layout: &[],
                    running_column_break_offsets: &[],
                    note_payloads: &[],
                    paragraph_line_spacing: &[],
                    paragraph_pagination: &[],
                    paragraph_tab_stops: &[],
                    column_break_offsets: &[],
                    table_cell_column_break_offsets: &[],
                    table_row_pagination: &row_pagination,
                    table_cell_pagination: &cell_pagination,
                    table_cell_line_spacing: &cell_line_spacing,
                    table_nested_pagination: &[],
                    table_cell_tab_stops,
                    table_cell_blank_paragraphs: &[],
                    blank_paragraphs: &[],
                    blank_paragraphs_source_blocks: 0,
                }),
            )
            .document_xml,
        )
        .unwrap()
    };
    let assert_only_tabs_rejected = |xml: &str| {
        assert!(xml.contains("<w:cantSplit/>"), "{xml}");
        assert!(xml.contains("<w:keepNext/>"), "{xml}");
        assert!(xml.contains(r#"w:line="240" w:lineRule="exact""#), "{xml}");
        assert!(!xml.contains("<w:tabs>"), "{xml}");
    };

    assert_only_tabs_rejected(&render(&[
        valid_table_tabs.clone(),
        valid_table_tabs.clone(),
    ]));
    assert_only_tabs_rejected(&render(&[vec![
        valid_table_tabs[0].clone(),
        valid_table_tabs[0].clone(),
    ]]));
    assert_only_tabs_rejected(&render(&[vec![vec![
        valid_table_tabs[0][0].clone(),
        valid_table_tabs[0][0].clone(),
    ]]]));
    assert_only_tabs_rejected(&render(&[vec![vec![vec![vec![tab(
        36.0,
        TabAlignment::Right,
        TabLeader::Dot,
    )]]]]]));
    assert_only_tabs_rejected(&render(&[vec![vec![vec![
        vec![tab(36.0, TabAlignment::Right, TabLeader::Dot)],
        vec![tab(72.0, TabAlignment::Left, TabLeader::None)],
    ]]]]));
    assert_only_tabs_rejected(&render(&[vec![vec![vec![
        vec![tab(-1.0, TabAlignment::Right, TabLeader::Dot)],
        Vec::new(),
    ]]]]));

    let aligned = render(&[valid_table_tabs]);
    assert!(aligned.contains("<w:cantSplit/>"), "{aligned}");
    assert!(aligned.contains("<w:keepNext/>"), "{aligned}");
    assert!(
        aligned.contains(r#"w:line="240" w:lineRule="exact""#),
        "{aligned}"
    );
    assert!(
        aligned.contains(concat!(
            r#"<w:tabs><w:tab w:val="right" w:pos="720" "#,
            r#"w:leader="dot"/></w:tabs>"#,
        )),
        "{aligned}"
    );
}

#[test]
fn source_table_cell_line_writer_tracks_surviving_vertical_merge_cells() {
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![
                Row {
                    cells: vec![
                        Cell {
                            blocks: vec![Block::Paragraph(para("owner"))],
                            row_span: 2,
                            ..Cell::default()
                        },
                        cell("top"),
                    ],
                },
                Row {
                    cells: vec![cell("bottom")],
                },
            ],
            ..Table::default()
        })],
        ..DocModel::default()
    };
    let table_cell_line_spacing = [vec![
        vec![
            vec![Some(LineSpacingHint::Exact(5.0))],
            vec![Some(LineSpacingHint::AtLeast(10.0))],
        ],
        vec![vec![Some(LineSpacingHint::Exact(15.0))]],
    ]];
    let document_xml = String::from_utf8(
        render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[None],
                layouts: &[None],
                separators: &[false],
                rtl: &[false],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                running_line_spacing: &[],
                running_pagination: &[],
                running_tab_stops: &[],
                running_table_cell_tab_stops: &[],
                running_table_layout: &[],
                running_column_break_offsets: &[],
                note_payloads: &[],
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &table_cell_line_spacing,
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        )
        .document_xml,
    )
    .unwrap();

    for expected in [
        r#"w:line="100" w:lineRule="exact""#,
        r#"w:line="200" w:lineRule="atLeast""#,
        r#"w:line="300" w:lineRule="exact""#,
    ] {
        assert_eq!(document_xml.matches(expected).count(), 1, "{document_xml}");
    }
    assert_eq!(document_xml.matches("w:lineRule=").count(), 3);
}

#[test]
fn source_table_cell_pagination_writer_tracks_surviving_vertical_merge_cells() {
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![
                Row {
                    cells: vec![
                        Cell {
                            blocks: vec![Block::Paragraph(para("owner"))],
                            row_span: 2,
                            ..Cell::default()
                        },
                        cell("top"),
                    ],
                },
                Row {
                    cells: vec![cell("bottom")],
                },
            ],
            ..Table::default()
        })],
        ..DocModel::default()
    };
    let table_cell_pagination = [vec![
        vec![
            vec![Some(PaginationHint {
                keep_next: true,
                widow_control: true,
                ..PaginationHint::default()
            })],
            vec![Some(PaginationHint {
                keep_lines: true,
                widow_control: true,
                ..PaginationHint::default()
            })],
        ],
        vec![vec![Some(PaginationHint::default())]],
    ]];
    let document_xml = String::from_utf8(
        render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[None],
                layouts: &[None],
                separators: &[false],
                rtl: &[false],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                running_line_spacing: &[],
                running_pagination: &[],
                running_tab_stops: &[],
                running_table_cell_tab_stops: &[],
                running_table_layout: &[],
                running_column_break_offsets: &[],
                note_payloads: &[],
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &table_cell_pagination,
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        )
        .document_xml,
    )
    .unwrap();

    let owner = written_paragraph_with_text(&document_xml, "owner");
    assert!(owner.contains("<w:keepNext/>"), "{owner}");
    assert!(!owner.contains("<w:keepLines"), "{owner}");
    let top = written_paragraph_with_text(&document_xml, "top");
    assert!(top.contains("<w:keepLines/>"), "{top}");
    assert!(!top.contains("<w:keepNext"), "{top}");
    let bottom = written_paragraph_with_text(&document_xml, "bottom");
    assert!(
        bottom.contains(r#"<w:widowControl w:val="0"/>"#),
        "{bottom}"
    );
    assert_eq!(document_xml.matches("<w:keepNext").count(), 1);
    assert_eq!(document_xml.matches("<w:keepLines").count(), 1);
    assert_eq!(document_xml.matches("<w:widowControl").count(), 1);
}

#[test]
fn source_table_cell_tab_writer_tracks_surviving_vertical_merge_cells() {
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![
                Row {
                    cells: vec![
                        Cell {
                            blocks: vec![Block::Paragraph(para("owner"))],
                            row_span: 2,
                            ..Cell::default()
                        },
                        cell("top"),
                    ],
                },
                Row {
                    cells: vec![cell("bottom")],
                },
            ],
            ..Table::default()
        })],
        ..DocModel::default()
    };
    let table_cell_tab_stops = [vec![
        vec![
            vec![vec![tab(5.0, TabAlignment::Left, TabLeader::Dot)]],
            vec![vec![tab(10.0, TabAlignment::Center, TabLeader::Hyphen)]],
        ],
        vec![vec![vec![tab(
            15.0,
            TabAlignment::Right,
            TabLeader::Underscore,
        )]]],
    ]];
    let document_xml = String::from_utf8(
        render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[None],
                layouts: &[None],
                separators: &[false],
                rtl: &[false],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                running_line_spacing: &[],
                running_pagination: &[],
                running_tab_stops: &[],
                running_table_cell_tab_stops: &[],
                running_table_layout: &[],
                running_column_break_offsets: &[],
                note_payloads: &[],
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &table_cell_tab_stops,
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        )
        .document_xml,
    )
    .unwrap();

    for (text, expected) in [
        (
            "owner",
            r#"<w:tab w:val="left" w:pos="100" w:leader="dot"/>"#,
        ),
        (
            "top",
            r#"<w:tab w:val="center" w:pos="200" w:leader="hyphen"/>"#,
        ),
        (
            "bottom",
            r#"<w:tab w:val="right" w:pos="300" w:leader="underscore"/>"#,
        ),
    ] {
        let paragraph = written_paragraph_with_text(&document_xml, text);
        assert!(paragraph.contains(expected), "{paragraph}");
    }
    assert_eq!(document_xml.matches("<w:tabs>").count(), 3);
}

#[test]
fn source_table_cell_hints_include_nested_but_exclude_running_surface_tables() {
    let mut nested_paragraph = para("nested\tA\nB");
    nested_paragraph.props.spacing.line_pct = Some(1.5);
    let nested_table = Table {
        rows: vec![Row {
            cells: vec![Cell {
                blocks: vec![Block::Paragraph(nested_paragraph)],
                ..Cell::default()
            }],
        }],
        ..Table::default()
    };
    let mut header_paragraph = para("header");
    header_paragraph.props.spacing.line_pct = Some(1.5);
    let header_table = Table {
        rows: vec![Row {
            cells: vec![Cell {
                blocks: vec![Block::Paragraph(header_paragraph)],
                ..Cell::default()
            }],
        }],
        ..Table::default()
    };
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(para("direct")), Block::Table(nested_table)],
                    ..Cell::default()
                }],
            }],
            ..Table::default()
        })],
        setup: DocSetup {
            header: vec![Block::Table(header_table)],
            ..DocSetup::default()
        },
        ..DocModel::default()
    };
    let table_cell_pagination = [vec![vec![vec![
        Some(PaginationHint {
            keep_next: true,
            widow_control: true,
            ..PaginationHint::default()
        }),
        None,
    ]]]];
    let table_cell_line_spacing = [vec![vec![vec![Some(LineSpacingHint::Exact(5.0)), None]]]];
    let table_cell_tab_stops = [vec![vec![vec![
        vec![tab(36.0, TabAlignment::Decimal, TabLeader::Heavy)],
        Vec::new(),
    ]]]];
    let table_nested_pagination = [vec![vec![vec![
        None,
        Some(TablePaginationHints {
            after_blank: false,
            rows: vec![TableRowPaginationHint::cant_split(true)],
            cells: vec![vec![vec![Some(PaginationHint {
                keep_lines: true,
                ..PaginationHint::default()
            })]]],
            cell_line_spacing: vec![vec![vec![Some(LineSpacingHint::Exact(7.0))]]],
            cell_column_breaks: vec![vec![vec![vec![8]]]],
            cell_blank_paragraphs: Vec::new(),
            nested: vec![vec![vec![None]]],
            cell_tabs: vec![vec![vec![vec![tab(
                18.0,
                TabAlignment::Center,
                TabLeader::Hyphen,
            )]]]],
        }),
    ]]]];
    let rendered = render_body(
        &model,
        Some(SourceWriteHints {
            gaps: &[None],
            layouts: &[None],
            separators: &[false],
            rtl: &[false],
            final_gap: None,
            final_layout: None,
            final_separator: false,
            final_rtl: false,
            running_surface_parts: &[],
            running_surface_distances: &[RunningSurfaceDistanceHints::default()],
            running_line_spacing: &[],
            running_pagination: &[],
            running_tab_stops: &[],
            running_table_cell_tab_stops: &[],
            running_table_layout: &[],
            running_column_break_offsets: &[],
            note_payloads: &[],
            paragraph_line_spacing: &[],
            paragraph_pagination: &[],
            paragraph_tab_stops: &[],
            column_break_offsets: &[],
            table_cell_column_break_offsets: &[],
            table_row_pagination: &[],
            table_cell_pagination: &table_cell_pagination,
            table_cell_line_spacing: &table_cell_line_spacing,
            table_nested_pagination: &table_nested_pagination,
            table_cell_tab_stops: &table_cell_tab_stops,
            table_cell_blank_paragraphs: &[],
            blank_paragraphs: &[],
            blank_paragraphs_source_blocks: 0,
        }),
    );
    let document_xml = String::from_utf8(rendered.document_xml).unwrap();
    assert_eq!(document_xml.matches(r#"w:lineRule="exact""#).count(), 2);
    assert_eq!(document_xml.matches("<w:keepNext").count(), 1);
    assert_eq!(document_xml.matches("<w:keepLines").count(), 1);
    assert_eq!(document_xml.matches("<w:cantSplit/>").count(), 1);
    assert_eq!(document_xml.matches("<w:tabs>").count(), 2);
    assert_eq!(
        document_xml.matches(r#"<w:br w:type="column"/>"#).count(),
        1
    );
    let direct = written_paragraph_with_text(&document_xml, "direct");
    assert!(
        direct.contains(r#"<w:tab w:val="decimal" w:pos="720" w:leader="heavy"/>"#),
        "{direct}"
    );
    let nested = written_paragraph_with_text(&document_xml, "nested");
    assert!(nested.contains("<w:keepLines/>"), "{nested}");
    assert!(
        nested.contains(r#"w:line="140" w:lineRule="exact""#),
        "{nested}"
    );
    assert!(
        nested.contains(r#"<w:tab w:val="center" w:pos="360" w:leader="hyphen"/>"#),
        "{nested}"
    );
    assert_eq!(
        document_xml
            .matches(r#"w:line="360" w:lineRule="auto""#)
            .count(),
        0
    );

    let header_xml = rendered
        .hf_parts
        .iter()
        .find(|(path, _, _)| path.starts_with("word/header"))
        .map(|(_, _, bytes)| String::from_utf8_lossy(bytes))
        .expect("generated header table");
    assert!(!header_xml.contains(r#"w:lineRule="exact""#));
    assert!(!header_xml.contains("<w:keepNext"));
    assert!(!header_xml.contains("<w:tabs>"));
    assert!(
        header_xml.contains(r#"w:line="360" w:lineRule="auto""#),
        "{header_xml}"
    );
}

#[test]
fn source_running_column_break_hints_validate_sections_variants_and_leaves() {
    let model = DocModel {
        blocks: vec![Block::Paragraph(para("BODY"))],
        setup: DocSetup {
            header: vec![
                Block::Paragraph(para("ALPHA\nBETA")),
                Block::Paragraph(para("CHARLIE\nDELTA")),
                Block::Table(Table {
                    rows: vec![Row {
                        cells: vec![cell("TABLE\nTAIL")],
                    }],
                    ..Table::default()
                }),
            ],
            first_header: vec![Block::Paragraph(para("FIRST ONLY\nSECOND"))],
            ..DocSetup::default()
        },
        ..DocModel::default()
    };
    let table_layout = [RunningSurfaceTableLayoutHints {
        header: RunningTableLayoutHints {
            cell_column_breaks: vec![Vec::new(), Vec::new(), vec![vec![vec![vec![5]]]]],
            cell_blank_paragraphs: Vec::new(),
            nested_tables: vec![Vec::new(), Vec::new(), vec![vec![vec![None]]]],
        },
        ..RunningSurfaceTableLayoutHints::default()
    }];
    let render = |column_breaks: &[RunningSurfaceColumnBreakHints]| {
        render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[None],
                layouts: &[None],
                separators: &[false],
                rtl: &[false],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                running_line_spacing: &[],
                running_pagination: &[],
                running_tab_stops: &[],
                running_table_cell_tab_stops: &[],
                running_table_layout: &table_layout,
                running_column_break_offsets: column_breaks,
                note_payloads: &[],
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        )
    };
    let running_counts = |rendered: &super::BodyRender| {
        let header = generated_running_part(rendered, "ALPHA").1;
        let first_header = generated_running_part(rendered, "FIRST ONLY").1;
        (
            header.matches(r#"<w:br w:type="column"/>"#).count(),
            header.matches("<w:br/>").count(),
            first_header.matches(r#"<w:br w:type="column"/>"#).count(),
            first_header.matches("<w:br/>").count(),
        )
    };
    let valid = [RunningSurfaceColumnBreakHints {
        header: vec![vec![5], vec![7], Vec::new()],
        first_header: vec![vec![10]],
        ..RunningSurfaceColumnBreakHints::default()
    }];
    assert_eq!(running_counts(&render(&valid)), (3, 0, 1, 0));

    let bad_sections = [valid[0].clone(), RunningSurfaceColumnBreakHints::default()];
    assert_eq!(running_counts(&render(&bad_sections)), (1, 2, 0, 1));

    let mut bad_header_shape = valid.clone();
    bad_header_shape[0].header.pop();
    assert_eq!(running_counts(&render(&bad_header_shape)), (1, 2, 1, 0));

    let mut bad_header_leaf = valid.clone();
    bad_header_leaf[0].header[0] = vec![5, 5];
    assert_eq!(running_counts(&render(&bad_header_leaf)), (2, 1, 1, 0));

    let mut bad_first_leaf = valid.clone();
    bad_first_leaf[0].first_header[0] = vec![99];
    assert_eq!(running_counts(&render(&bad_first_leaf)), (3, 0, 0, 1));
}

#[test]
fn source_running_nested_table_hints_validate_slots_and_components_independently() {
    let nested_table = |label: &str| Table {
        rows: vec![Row {
            cells: vec![Cell {
                blocks: vec![Block::Paragraph(para(&format!("{label}\nX")))],
                ..Cell::default()
            }],
        }],
        ..Table::default()
    };
    let running_table = |label: &str| Table {
        rows: vec![Row {
            cells: vec![Cell {
                blocks: vec![
                    Block::Paragraph(para(&format!("D{label}\nX"))),
                    Block::Table(nested_table(&format!("N{label}"))),
                ],
                ..Cell::default()
            }],
        }],
        ..Table::default()
    };
    let model = DocModel {
        blocks: vec![Block::Paragraph(para("BODY"))],
        setup: DocSetup {
            header: vec![
                Block::Paragraph(para("PREFIX")),
                Block::Table(running_table("1")),
                Block::Table(running_table("2")),
            ],
            ..DocSetup::default()
        },
        ..DocModel::default()
    };
    let nested_hint = || TablePaginationHints {
        after_blank: false,
        rows: vec![TableRowPaginationHint::cant_split(true)],
        cells: vec![vec![vec![Some(PaginationHint {
            keep_lines: true,
            ..PaginationHint::default()
        })]]],
        cell_line_spacing: vec![vec![vec![Some(LineSpacingHint::Exact(7.0))]]],
        cell_column_breaks: vec![vec![vec![vec![2]]]],
        cell_blank_paragraphs: Vec::new(),
        nested: vec![vec![vec![None]]],
        cell_tabs: vec![vec![vec![vec![tab(
            18.0,
            TabAlignment::Right,
            TabLeader::Hyphen,
        )]]]],
    };
    let nested_tree = |hint| vec![vec![vec![None, Some(hint)]]];
    let direct_breaks = || vec![vec![vec![vec![2], Vec::new()]]];
    let valid_header = RunningTableLayoutHints {
        cell_column_breaks: vec![Vec::new(), direct_breaks(), direct_breaks()],
        cell_blank_paragraphs: Vec::new(),
        nested_tables: vec![
            Vec::new(),
            nested_tree(nested_hint()),
            nested_tree(nested_hint()),
        ],
    };
    let render = |table_layout: &[RunningSurfaceTableLayoutHints]| {
        let rendered = render_body(
            &model,
            Some(SourceWriteHints {
                gaps: &[None],
                layouts: &[None],
                separators: &[false],
                rtl: &[false],
                final_gap: None,
                final_layout: None,
                final_separator: false,
                final_rtl: false,
                running_surface_parts: &[],
                running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                running_line_spacing: &[],
                running_pagination: &[],
                running_tab_stops: &[],
                running_table_cell_tab_stops: &[],
                running_table_layout: table_layout,
                running_column_break_offsets: &[],
                note_payloads: &[],
                paragraph_line_spacing: &[],
                paragraph_pagination: &[],
                paragraph_tab_stops: &[],
                column_break_offsets: &[],
                table_cell_column_break_offsets: &[],
                table_row_pagination: &[],
                table_cell_pagination: &[],
                table_cell_line_spacing: &[],
                table_nested_pagination: &[],
                table_cell_tab_stops: &[],
                table_cell_blank_paragraphs: &[],
                blank_paragraphs: &[],
                blank_paragraphs_source_blocks: 0,
            }),
        );
        generated_running_part(&rendered, "D1").1.to_string()
    };
    let counts = |xml: &str| {
        (
            xml.matches(r#"<w:br w:type="column"/>"#).count(),
            xml.matches("<w:br/>").count(),
            xml.matches("<w:cantSplit/>").count(),
            xml.matches("<w:keepLines/>").count(),
            xml.matches(r#"w:lineRule="exact""#).count(),
            xml.matches("<w:tabs>").count(),
        )
    };
    let valid = [RunningSurfaceTableLayoutHints {
        header: valid_header.clone(),
        ..RunningSurfaceTableLayoutHints::default()
    }];
    assert_eq!(counts(&render(&valid)), (4, 0, 2, 2, 2, 2));
    assert_eq!(counts(&render(&[])), (0, 4, 0, 0, 0, 0));

    let mut bad_break_outer = valid.clone();
    bad_break_outer[0].header.cell_column_breaks.pop();
    assert_eq!(counts(&render(&bad_break_outer)), (2, 2, 2, 2, 2, 2));

    let mut bad_nested_outer = valid.clone();
    bad_nested_outer[0].header.nested_tables.pop();
    assert_eq!(counts(&render(&bad_nested_outer)), (2, 2, 0, 0, 0, 0));

    let mut bad_first_break_slot = valid.clone();
    bad_first_break_slot[0].header.cell_column_breaks[1].clear();
    assert_eq!(counts(&render(&bad_first_break_slot)), (3, 1, 2, 2, 2, 2));

    let mut bad_first_tree_slot = valid.clone();
    bad_first_tree_slot[0].header.nested_tables[1][0][0][0] = Some(nested_hint());
    assert_eq!(counts(&render(&bad_first_tree_slot)), (3, 1, 1, 1, 1, 1));

    let mut bad_child_rows = valid.clone();
    bad_child_rows[0].header.nested_tables[1][0][0][1]
        .as_mut()
        .unwrap()
        .rows
        .clear();
    assert_eq!(counts(&render(&bad_child_rows)), (4, 0, 1, 2, 2, 2));

    let mut bad_child_break = valid.clone();
    bad_child_break[0].header.nested_tables[1][0][0][1]
        .as_mut()
        .unwrap()
        .cell_column_breaks[0][0][0] = vec![2, 2];
    assert_eq!(counts(&render(&bad_child_break)), (3, 1, 2, 2, 2, 2));
}

#[test]
fn source_nested_table_hints_validate_trees_and_components_independently() {
    let nested_table = Table {
        rows: vec![Row {
            cells: vec![Cell {
                blocks: vec![Block::Paragraph(para("N\nX"))],
                ..Cell::default()
            }],
        }],
        ..Table::default()
    };
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(para("P\nQ")), Block::Table(nested_table)],
                    ..Cell::default()
                }],
            }],
            ..Table::default()
        })],
        ..DocModel::default()
    };
    let outer_rows = [vec![TableRowPaginationHint::cant_split(true)]];
    let outer_cells = [vec![vec![vec![
        Some(PaginationHint {
            keep_next: true,
            ..PaginationHint::default()
        }),
        None,
    ]]]];
    let outer_lines = [vec![vec![vec![Some(LineSpacingHint::Exact(5.0)), None]]]];
    let outer_breaks = [vec![vec![vec![vec![1], Vec::new()]]]];
    let outer_tabs = [vec![vec![vec![
        vec![tab(12.0, TabAlignment::Left, TabLeader::Dot)],
        Vec::new(),
    ]]]];
    let valid_nested = TablePaginationHints {
        after_blank: false,
        rows: vec![TableRowPaginationHint::cant_split(true)],
        cells: vec![vec![vec![Some(PaginationHint {
            keep_lines: true,
            ..PaginationHint::default()
        })]]],
        cell_line_spacing: vec![vec![vec![Some(LineSpacingHint::Exact(7.0))]]],
        cell_column_breaks: vec![vec![vec![vec![1]]]],
        cell_blank_paragraphs: Vec::new(),
        nested: vec![vec![vec![None]]],
        cell_tabs: vec![vec![vec![vec![tab(
            18.0,
            TabAlignment::Right,
            TabLeader::Hyphen,
        )]]]],
    };
    let tree_for = |nested| vec![vec![vec![None, Some(nested)]]];
    let render = |nested: &[TableCellNestedPaginationHints]| {
        String::from_utf8(
            render_body(
                &model,
                Some(SourceWriteHints {
                    gaps: &[None],
                    layouts: &[None],
                    separators: &[false],
                    rtl: &[false],
                    final_gap: None,
                    final_layout: None,
                    final_separator: false,
                    final_rtl: false,
                    running_surface_parts: &[],
                    running_surface_distances: &[RunningSurfaceDistanceHints::default()],
                    running_line_spacing: &[],
                    running_pagination: &[],
                    running_tab_stops: &[],
                    running_table_cell_tab_stops: &[],
                    running_table_layout: &[],
                    running_column_break_offsets: &[],
                    note_payloads: &[],
                    paragraph_line_spacing: &[],
                    paragraph_pagination: &[],
                    paragraph_tab_stops: &[],
                    column_break_offsets: &[],
                    table_cell_column_break_offsets: &outer_breaks,
                    table_row_pagination: &outer_rows,
                    table_cell_pagination: &outer_cells,
                    table_cell_line_spacing: &outer_lines,
                    table_nested_pagination: nested,
                    table_cell_tab_stops: &outer_tabs,
                    table_cell_blank_paragraphs: &[],
                    blank_paragraphs: &[],
                    blank_paragraphs_source_blocks: 0,
                }),
            )
            .document_xml,
        )
        .unwrap()
    };
    let counts = |xml: &str| {
        (
            xml.matches("<w:cantSplit/>").count(),
            xml.matches("<w:keepNext/>").count(),
            xml.matches("<w:keepLines/>").count(),
            xml.matches(r#"w:lineRule="exact""#).count(),
            xml.matches("<w:tabs>").count(),
            xml.matches(r#"<w:br w:type="column"/>"#).count(),
            xml.matches("<w:br/>").count(),
        )
    };

    let valid_tree = tree_for(valid_nested.clone());
    assert_eq!(
        counts(&render(std::slice::from_ref(&valid_tree))),
        (2, 1, 1, 2, 2, 2, 0)
    );
    assert_eq!(counts(&render(&[])), (1, 1, 0, 1, 1, 1, 1));
    assert_eq!(counts(&render(&[Vec::new()])), (1, 1, 0, 1, 1, 1, 1));

    let mut wrong_kind = valid_tree.clone();
    wrong_kind[0][0][0] = Some(valid_nested.clone());
    assert_eq!(counts(&render(&[wrong_kind])), (1, 1, 0, 1, 1, 1, 1));

    let mut bad_rows = valid_nested.clone();
    bad_rows.rows.clear();
    assert_eq!(
        counts(&render(&[tree_for(bad_rows)])),
        (1, 1, 1, 2, 2, 2, 0)
    );

    let mut bad_cells = valid_nested.clone();
    bad_cells.cells.clear();
    assert_eq!(
        counts(&render(&[tree_for(bad_cells)])),
        (2, 1, 0, 2, 2, 2, 0)
    );

    let mut bad_lines = valid_nested.clone();
    bad_lines.cell_line_spacing.clear();
    assert_eq!(
        counts(&render(&[tree_for(bad_lines)])),
        (2, 1, 1, 1, 2, 2, 0)
    );

    let mut bad_tabs = valid_nested.clone();
    bad_tabs.cell_tabs.clear();
    assert_eq!(
        counts(&render(&[tree_for(bad_tabs)])),
        (2, 1, 1, 2, 1, 2, 0)
    );

    let mut bad_break_leaf = valid_nested;
    bad_break_leaf.cell_column_breaks[0][0][0] = vec![1, 1];
    assert_eq!(
        counts(&render(&[tree_for(bad_break_leaf)])),
        (2, 1, 1, 2, 2, 1, 1)
    );
}

/// Build a representative model, write it to `.docx`, read it back, and assert
/// the structure survives the round-trip.
#[test]
fn round_trips_structure_through_docx() {
    let heading = Paragraph {
        props: ParaProps {
            heading_level: Some(2),
            outline_level: Some(1),
            align: Align::Center,
            ..ParaProps::default()
        },
        runs: vec![Run {
            text: "제목 둘".to_string(),
            ..Run::default()
        }],
    };
    let emphasized = Paragraph {
        props: ParaProps::default(),
        runs: vec![
            Run {
                text: "굵게".to_string(),
                props: CharProps {
                    bold: true,
                    ..CharProps::default()
                },
                ..Run::default()
            },
            Run {
                text: " 보통 ".to_string(),
                ..Run::default()
            },
            Run {
                text: "기울임".to_string(),
                props: CharProps {
                    italic: true,
                    ..CharProps::default()
                },
                ..Run::default()
            },
        ],
    };
    let ordered = Paragraph {
        props: ParaProps {
            list: Some(ListInfo {
                level: 0,
                ordered: true,
                label: String::new(),
            }),
            ..ParaProps::default()
        },
        runs: vec![Run {
            text: "첫째 항목".to_string(),
            ..Run::default()
        }],
    };
    let bullet = Paragraph {
        props: ParaProps {
            list: Some(ListInfo {
                level: 0,
                ordered: false,
                label: String::new(),
            }),
            ..ParaProps::default()
        },
        runs: vec![Run {
            text: "글머리 항목".to_string(),
            ..Run::default()
        }],
    };
    let link = Paragraph {
        props: ParaProps::default(),
        runs: vec![Run {
            text: "프로젝트 홈".to_string(),
            field: FieldRole::Hyperlink {
                url: "https://example.com/".to_string(),
            },
            ..Run::default()
        }],
    };
    // 2x2 table: header row, a colspan-2 owner that vertically merges down.
    let table = Table {
        rows: vec![
            Row {
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(para("머리글"))],
                    col_span: 2,
                    row_span: 2,
                    is_header: true,
                    ..Default::default()
                }],
            },
            Row {
                cells: vec![cell("a"), cell("b")],
            },
        ],
        header_rows: 1,
        ..Default::default()
    };
    // A genuinely valid 2×3 PNG (sig + IHDR + IDAT + IEND, correct CRCs) so the
    // round-trip proves a real, Office-openable image part — not just self-readable.
    let png = vec![
        0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44,
        0x52, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x08, 0x02, 0x00, 0x00, 0x00, 0x36,
        0x88, 0x49, 0xD6, 0x00, 0x00, 0x00, 0x0B, 0x49, 0x44, 0x41, 0x54, 0x78, 0xDA, 0x63, 0x60,
        0xC0, 0x02, 0x00, 0x00, 0x15, 0x00, 0x01, 0x39, 0xC1, 0xE0, 0x23, 0x00, 0x00, 0x00, 0x00,
        0x49, 0x45, 0x4E, 0x44, 0xAE, 0x42, 0x60, 0x82,
    ];
    let image = Block::Image(Image {
        alt: None,
        bytes: Some(png.clone()),
        mime: Some("image/png".to_string()),
        ..Default::default()
    });

    let model = DocModel {
        blocks: vec![
            Block::Paragraph(heading),
            Block::Paragraph(emphasized),
            Block::Paragraph(ordered),
            Block::Paragraph(bullet),
            Block::Paragraph(link),
            Block::Table(table),
            image,
        ],
        ..DocModel::default()
    };

    let bytes = super::to_docx(&model);
    let doc = Document::open(&bytes).expect("written .docx must reopen");
    let m2 = doc.model();

    // Heading.
    let Block::Paragraph(h) = &m2.blocks[0] else {
        panic!("expected heading paragraph, got {:?}", m2.blocks[0]);
    };
    assert_eq!(h.props.heading_level, Some(2));
    assert_eq!(h.props.align, Align::Center);
    assert_eq!(h.text(), "제목 둘");

    // Emphasis runs.
    let Block::Paragraph(e) = &m2.blocks[1] else {
        panic!("para");
    };
    assert_eq!(e.text(), "굵게 보통 기울임");
    assert!(e.runs.iter().any(|r| r.props.bold && r.text == "굵게"));
    assert!(e.runs.iter().any(|r| r.props.italic && r.text == "기울임"));

    // Lists.
    let Block::Paragraph(o) = &m2.blocks[2] else {
        panic!("para");
    };
    assert_eq!(o.props.list.as_ref().map(|l| l.ordered), Some(true));
    let Block::Paragraph(b) = &m2.blocks[3] else {
        panic!("para");
    };
    assert_eq!(b.props.list.as_ref().map(|l| l.ordered), Some(false));

    // Hyperlink.
    let Block::Paragraph(l) = &m2.blocks[4] else {
        panic!("para");
    };
    assert!(matches!(
        l.runs.iter().find(|r| r.text == "프로젝트 홈").map(|r| &r.field),
        Some(FieldRole::Hyperlink { url }) if url == "https://example.com/"
    ));

    // Table with merges.
    let Block::Table(t) = &m2.blocks[5] else {
        panic!("expected table, got {:?}", m2.blocks[5]);
    };
    assert_eq!(t.header_rows, 1);
    assert_eq!(t.rows[0].cells[0].col_span, 2);
    assert_eq!(t.rows[0].cells[0].row_span, 2);
    assert_eq!(t.rows[0].cells[0].text(), "머리글");
    assert!(t.rows[0].cells[0].is_header);
    // Row 1's continuation cell was dropped, leaving the two body cells.
    assert_eq!(t.rows[1].cells.len(), 2);
    assert_eq!(t.rows[1].cells[1].text(), "b");

    // Image survives.
    let imgs = doc.images();
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].bytes.as_deref(), Some(&png[..]));
}

#[test]
fn round_trips_rich_char_and_para_formatting() {
    use crate::model::{Color, Indent, Spacing};
    let run = Run {
        text: "빨강굵게".to_string(),
        props: CharProps {
            bold: true,
            color: Some(Color {
                r: 0xFF,
                g: 0,
                b: 0,
            }),
            size_half_pt: Some(28),
            font: Some("맑은 고딕".to_string()),
            ..CharProps::default()
        },
        ..Run::default()
    };
    let para = Paragraph {
        props: ParaProps {
            spacing: Spacing {
                before_pt: Some(12.0),
                after_pt: Some(6.0),
                line_pct: Some(1.5),
            },
            indent: Indent {
                left_pt: Some(24.0),
                ..Indent::default()
            },
            shading: Some(Color {
                r: 0xEE,
                g: 0xEE,
                b: 0xEE,
            }),
            ..ParaProps::default()
        },
        runs: vec![run],
    };
    let model = DocModel {
        blocks: vec![Block::Paragraph(para)],
        ..DocModel::default()
    };
    let m2 = Document::open(&super::to_docx(&model)).unwrap().model();
    let Block::Paragraph(p) = &m2.blocks[0] else {
        panic!("para")
    };
    let rp = &p.runs[0].props;
    assert!(rp.bold);
    assert_eq!(
        rp.color,
        Some(Color {
            r: 0xFF,
            g: 0,
            b: 0
        })
    );
    assert_eq!(rp.size_half_pt, Some(28));
    assert_eq!(rp.font.as_deref(), Some("맑은 고딕"));
    assert_eq!(p.props.spacing.before_pt, Some(12.0));
    assert_eq!(p.props.spacing.after_pt, Some(6.0));
    assert_eq!(p.props.spacing.line_pct, Some(1.5));
    assert_eq!(p.props.indent.left_pt, Some(24.0));
    assert_eq!(
        p.props.shading,
        Some(Color {
            r: 0xEE,
            g: 0xEE,
            b: 0xEE
        })
    );
}

#[test]
fn empty_model_writes_openable_docx() {
    let bytes = super::to_docx(&DocModel::default());
    let doc = Document::open(&bytes).expect("empty .docx must still open");
    assert!(doc.model().blocks.is_empty());
}

#[test]
fn giant_span_table_stays_bounded() {
    // A hostile col_span/row_span must be clamped, not amplified into millions
    // of <w:gridCol>/cells.
    let model = DocModel {
        blocks: vec![Block::Table(Table {
            rows: vec![Row {
                cells: vec![Cell {
                    blocks: vec![Block::Paragraph(para("x"))],
                    col_span: u16::MAX,
                    row_span: u16::MAX,
                    is_header: false,
                    ..Default::default()
                }],
            }],
            header_rows: 0,
            ..Default::default()
        })],
        ..DocModel::default()
    };
    let bytes = super::to_docx(&model);
    assert!(
        bytes.len() < 1_000_000,
        "giant span amplified output to {} bytes",
        bytes.len()
    );
    assert!(Document::open(&bytes).is_ok());
}

/// A header/footer + page numbers emit the `header1.xml`/`footer1.xml` parts
/// (with a `PAGE` field) and section references, and crucially do **not**
/// corrupt the body: it still re-opens and reads back. (LibreOffice's headless
/// converter cannot load *any* docx with a header — even canonical ones — so
/// the body round-trip + the part bytes are the verifiable oracle.)
#[test]
fn emits_header_footer_and_page_numbers() {
    use crate::model::DocSetup;
    let model = DocModel {
        blocks: vec![Block::Paragraph(para("본문"))],
        setup: DocSetup {
            header: vec![Block::Paragraph(para("러닝 헤더"))],
            footer: vec![Block::Paragraph(para("푸터"))],
            page_numbers: true,
            ..DocSetup::default()
        },
        ..DocModel::default()
    };
    let bytes = super::to_docx(&model);
    let blob = String::from_utf8_lossy(&bytes);
    // The OPC zip stores part names uncompressed in the local headers.
    assert!(blob.contains("word/header1.xml"), "missing header part");
    assert!(blob.contains("word/footer1.xml"), "missing footer part");
    // Full round-trip: the reader now extracts the header/footer back, so the
    // body stays in main_text() and the running header/footer reach text().
    let doc = Document::open(&bytes).expect("doc with header/footer must open");
    assert_eq!(doc.main_text().trim(), "본문");
    let full = doc.text();
    assert!(full.contains("본문"), "body lost: {full:?}");
    assert!(full.contains("러닝 헤더"), "header not read back: {full:?}");
    assert!(full.contains("푸터"), "footer not read back: {full:?}");
}

#[test]
fn source_blank_paragraph_hints_require_block_count_and_bounds_alignment() {
    use crate::model::BlankParagraphWriteHint;

    let valid_hint = BlankParagraphWriteHint {
        before_block: 1,
        props: ParaProps::default(),
        line_spacing: None,
        pagination: PaginationHint::default(),
        tab_stops: Vec::new(),
    };
    let out_of_range = BlankParagraphWriteHint {
        before_block: 3,
        ..valid_hint.clone()
    };
    let base = SourceWriteHints {
        gaps: &[],
        layouts: &[],
        separators: &[],
        rtl: &[],
        final_gap: None,
        final_layout: None,
        final_separator: false,
        final_rtl: false,
        running_surface_parts: &[],
        running_surface_distances: &[],
        running_line_spacing: &[],
        running_pagination: &[],
        running_tab_stops: &[],
        running_table_cell_tab_stops: &[],
        running_table_layout: &[],
        running_column_break_offsets: &[],
        note_payloads: &[],
        paragraph_line_spacing: &[],
        paragraph_pagination: &[],
        paragraph_tab_stops: &[],
        column_break_offsets: &[],
        table_cell_column_break_offsets: &[],
        table_row_pagination: &[],
        table_cell_pagination: &[],
        table_cell_line_spacing: &[],
        table_nested_pagination: &[],
        table_cell_tab_stops: &[],
        table_cell_blank_paragraphs: &[],
        blank_paragraphs: std::slice::from_ref(&valid_hint),
        blank_paragraphs_source_blocks: 2,
    };
    assert_eq!(base.aligned_blank_paragraphs(2).map(<[_]>::len), Some(1));
    assert!(
        base.aligned_blank_paragraphs(1).is_none(),
        "mismatched block count must suppress blank paragraph hints"
    );
    let misaligned_bounds = SourceWriteHints {
        blank_paragraphs: std::slice::from_ref(&out_of_range),
        blank_paragraphs_source_blocks: 2,
        ..base
    };
    assert!(
        misaligned_bounds.aligned_blank_paragraphs(2).is_none(),
        "out-of-range before_block must suppress blank paragraph hints"
    );
}
