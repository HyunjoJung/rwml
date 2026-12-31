use super::{
    cardinal_page_number_text, computed_action_result, computed_ask_result,
    computed_display_result, computed_dynamic_result, computed_listnum_result,
    computed_numbering_result, computed_preserved_document_info_result,
    computed_preserved_listnum_start_result, computed_preserved_note_local_ref_result,
    computed_preserved_note_local_style_ref_result, computed_preserved_revision_number_result,
    computed_preserved_sequence_reset_result, computed_reference_index_result,
    computed_sequence_result, computed_set_result, computed_toc_entry_result,
    direct_bookmark_ref_instruction, document_info_instruction, format_page_number,
    note_ref_context, note_ref_instruction, ordinal_page_number_text, page_ref_context,
    page_ref_instruction, preserved_note_local_ref_target, preserved_note_local_style_ref_target,
    ref_instruction, ref_position_context, ref_targets, seq_identifier_from_instruction,
    style_ref_instruction, supports_action_field_syntax, supports_compare_field_syntax,
    supports_computed_symbol_field_syntax, supports_context_free_display_field_syntax,
    supports_context_free_fill_in_field_syntax, supports_context_free_formula_field_syntax,
    supports_context_free_if_compare_field_syntax, supports_formula_field_syntax,
    supports_if_field_syntax, supports_merge_control_field_syntax,
    supports_preserved_document_info_field_syntax, supports_prompt_field_syntax,
    supports_reference_index_marker_syntax, supports_revision_number_field_syntax,
    supports_sequence_field_syntax, supports_toc_entry_field_syntax, table_formula_context,
    table_formula_context_within, toc_entries, toc_spec, FormulaCellBudget, PageNumberFormat,
    TocEntrySource,
};
use crate::docx::numbering::Numbering;
use crate::docx::styles::Styles;
use crate::CoreProperties;
use std::collections::HashMap;

#[test]
fn page_number_text_formats_cover_compound_values() {
    assert_eq!(
        cardinal_page_number_text(342).as_deref(),
        Some("three hundred forty-two")
    );
    assert_eq!(
        ordinal_page_number_text(321).as_deref(),
        Some("three hundred twenty-first")
    );
    assert_eq!(
        format_page_number(21, Some(PageNumberFormat::OrdText)).as_deref(),
        Some("twenty-first")
    );
    assert_eq!(
        format_page_number(21, Some(PageNumberFormat::ArabicDash)).as_deref(),
        Some("- 21 -")
    );
    assert_eq!(
        format_page_number(4, Some(PageNumberFormat::DecimalZero)).as_deref(),
        Some("04")
    );
    assert_eq!(
        format_page_number(1_005, Some(PageNumberFormat::CardText)).as_deref(),
        Some("one thousand five")
    );
}

#[test]
fn formula_numeric_pictures_use_common_format_tail() {
    assert_eq!(
        computed_dynamic_result(r#"= 10 / 4 \# "0.00" \* MERGEFORMAT"#).as_deref(),
        Some("2.50")
    );
    assert_eq!(
        computed_dynamic_result(r#"= 10 / 4 \#"0.0" \*CHARFORMAT"#).as_deref(),
        Some("2.5")
    );
    assert_eq!(
        computed_dynamic_result(r#"= 10 / 4 \# "0.00" \* MERGEFORMATINET"#).as_deref(),
        Some("2.50")
    );
    assert_eq!(
        computed_dynamic_result(r#"= 10 / 4 \# "0.00" \* Upper"#).as_deref(),
        Some("2.50")
    );
    assert_eq!(
        computed_dynamic_result(r#"= 5 \# "0 units" \* Upper"#).as_deref(),
        Some("5 UNITS")
    );
}

#[test]
fn formula_general_number_switches_format_literal_results() {
    assert_eq!(
        computed_dynamic_result(r#"= 10.25 \* DollarText"#).as_deref(),
        Some("ten and 25/100")
    );
    assert_eq!(
        computed_dynamic_result(r#"= 31 \* Hex"#).as_deref(),
        Some("1F")
    );
    assert_eq!(
        computed_dynamic_result(r#"= 21 \* OrdText"#).as_deref(),
        Some("twenty-first")
    );
    assert_eq!(computed_dynamic_result(r#"= 10.25 \* Hex"#), None);
}

#[test]
fn formula_syntax_accepts_data_identifiers_and_rejects_malformed_bodies() {
    assert!(supports_formula_field_syntax(
        r#"= CustomerTotal \# "0.00""#
    ));
    assert!(supports_formula_field_syntax("= CustomerTotal + TaxTotal"));
    assert!(!supports_formula_field_syntax("= 1 +"));
    assert!(!supports_formula_field_syntax("= (1 + 2"));
    assert!(!supports_formula_field_syntax("= 1e+"));
}

#[test]
fn context_free_formula_ownership_requires_context_independent_finite_results() {
    for instruction in [
        r#"= 10 / 4 \# "0.00""#,
        r#"= ROUND(AVERAGE(2; 4; 7); 1) \# "0.0""#,
        "= IF(1, 7, Missing + 1)",
    ] {
        assert!(supports_context_free_formula_field_syntax(instruction));
    }
    for instruction in [
        "= Amount + 1",
        "= SUM(LEFT)",
        "= A1 + 1",
        "= DEFINED(Known)",
        "= defined (Known)",
        "= IF(1, 7, DEFINED(Known))",
        "= 1 / 0",
        "= 1e309 + 1",
        "= 1 +",
        r#"QUOTE "not a formula""#,
    ] {
        assert!(!supports_context_free_formula_field_syntax(instruction));
    }
}

#[test]
fn ask_default_result_populates_field_bookmark() {
    let mut field_bookmarks = HashMap::new();

    assert_eq!(
        computed_ask_result(
            r#"ASK ClientCode "Client code?" \d "ac-42" \o"#,
            &mut field_bookmarks,
        )
        .as_deref(),
        Some("")
    );
    assert_eq!(
        field_bookmarks.get("ClientCode").map(String::as_str),
        Some("ac-42")
    );
    assert_eq!(
        computed_dynamic_result(r#"ASK ClientCode "Client code?" \d "ac-42" \o"#),
        None
    );
}

#[test]
fn ask_accepts_field_text_format_switches_without_formatting_bookmark() {
    let mut field_bookmarks = HashMap::new();

    assert_eq!(
        computed_ask_result(
            r#"ASK ClientCode "Client code?" \d "ac-42" \* Upper"#,
            &mut field_bookmarks,
        )
        .as_deref(),
        Some("")
    );
    assert_eq!(
        field_bookmarks.get("ClientCode").map(String::as_str),
        Some("ac-42")
    );
}

#[test]
fn prompt_defaults_accept_unquoted_literal_tokens() {
    assert_eq!(
        computed_dynamic_result(r#"FILLIN "Client?" \d Acme"#).as_deref(),
        Some("Acme")
    );
    assert_eq!(
        computed_dynamic_result(r#"FILLIN "Department?" \d ops \* Upper"#).as_deref(),
        Some("OPS")
    );

    let mut field_bookmarks = HashMap::new();
    assert_eq!(
        computed_ask_result(
            r#"ASK ClientCode "Client code?" \d ac-42"#,
            &mut field_bookmarks,
        )
        .as_deref(),
        Some("")
    );
    assert_eq!(
        field_bookmarks.get("ClientCode").map(String::as_str),
        Some("ac-42")
    );

    assert_eq!(
        computed_dynamic_result(r#"FILLIN "Project?" \d Client 42 \* Upper"#).as_deref(),
        Some("CLIENT 42")
    );
    assert_eq!(
        computed_ask_result(
            r#"ASK ClientName "Client name?" \d Client 42"#,
            &mut field_bookmarks,
        )
        .as_deref(),
        Some("")
    );
    assert_eq!(
        field_bookmarks.get("ClientName").map(String::as_str),
        Some("Client 42")
    );
}

#[test]
fn context_free_fill_in_ownership_requires_an_explicit_literal_default() {
    for instruction in [
        r#"FILLIN "Client?" \d "Acme""#,
        r#"FILLIN "Department?" \dops \* Upper"#,
        r#"FILLIN Project display prompt \d Client 42 \o \* Caps"#,
    ] {
        assert!(supports_context_free_fill_in_field_syntax(instruction));
    }
    for instruction in [
        r#"FILLIN "Client?""#,
        r#"FILLIN "Client?" \d \o"#,
        r#"FILLIN "broken prompt \d Acme"#,
        r#"ASK ClientCode "Client code?" \d "ac-42""#,
        r#"QUOTE "not a prompt""#,
    ] {
        assert!(!supports_context_free_fill_in_field_syntax(instruction));
    }
}

#[test]
fn context_free_display_ownership_requires_computed_eq_or_advance_syntax() {
    for instruction in [
        r#"EQ \f(1,2)"#,
        r#"EQ \d \fo10 \li()"#,
        r#"ADVANCE \r"2" \d4 \* MERGEFORMAT"#,
    ] {
        assert!(supports_context_free_display_field_syntax(instruction));
    }
    for instruction in [
        r#"EQ \f(1,"#,
        "EQ plain text",
        r#"ADVANCE \z 2"#,
        r#"SYMBOL 183 \f Symbol"#,
        r#"MACROBUTTON RunReport "Run""#,
    ] {
        assert!(!supports_context_free_display_field_syntax(instruction));
    }
}

#[test]
fn prompt_defaults_reject_switch_like_unquoted_tokens() {
    assert_eq!(computed_dynamic_result(r#"FILLIN "Client?" \d \o"#), None);
    assert!(!supports_prompt_field_syntax(r#"FILLIN "Client?" \d \o"#));

    let mut field_bookmarks = HashMap::new();
    assert_eq!(
        computed_ask_result(
            r#"ASK ClientCode "Client code?" \d \o"#,
            &mut field_bookmarks,
        ),
        None
    );
    assert!(field_bookmarks.is_empty());
}

#[test]
fn prompt_text_accepts_unquoted_single_tokens() {
    assert_eq!(
        computed_dynamic_result(r#"FILLIN Client? \d Acme"#).as_deref(),
        Some("Acme")
    );

    let mut field_bookmarks = HashMap::new();
    assert_eq!(
        computed_ask_result(r#"ASK ClientCode Client? \d ac-42"#, &mut field_bookmarks).as_deref(),
        Some("")
    );
    assert_eq!(
        field_bookmarks.get("ClientCode").map(String::as_str),
        Some("ac-42")
    );
}

#[test]
fn prompt_text_accepts_unquoted_multi_token_prompts_without_defaults() {
    assert!(supports_prompt_field_syntax("FILLIN Client display prompt"));
    assert_eq!(
        computed_dynamic_result("FILLIN Client display prompt"),
        None
    );

    let mut field_bookmarks = HashMap::new();
    assert!(supports_prompt_field_syntax(
        "ASK ClientName Client name prompt"
    ));
    assert_eq!(
        computed_ask_result("ASK ClientName Client name prompt", &mut field_bookmarks),
        None
    );
    assert!(field_bookmarks.is_empty());
}

#[test]
fn prompt_text_rejects_switch_like_unquoted_tokens() {
    assert_eq!(computed_dynamic_result(r#"FILLIN \z \d Acme"#), None);
    assert!(!supports_prompt_field_syntax(r#"FILLIN \z \d Acme"#));

    let mut field_bookmarks = HashMap::new();
    assert_eq!(
        computed_ask_result(r#"ASK ClientCode \o \d ac-42"#, &mut field_bookmarks),
        None
    );
    assert!(field_bookmarks.is_empty());
}

#[test]
fn ask_bookmarks_reject_unbalanced_and_embedded_quotes() {
    let mut field_bookmarks = HashMap::new();

    assert_eq!(
        computed_ask_result(
            r#"ASK Client"Code" "Client code?" \d "ac-42""#,
            &mut field_bookmarks,
        ),
        None
    );
    assert_eq!(
        computed_ask_result(
            r#"ASK "ClientCode"x "Client code?" \d "ac-42""#,
            &mut field_bookmarks,
        ),
        None
    );
    assert!(field_bookmarks.is_empty());
}

#[test]
fn quoted_field_literals_reject_embedded_quotes() {
    assert_eq!(
        computed_dynamic_result(r#"FILLIN "Client?" \d "Acme""#).as_deref(),
        Some("Acme")
    );
    assert_eq!(
        computed_action_result(r#"PRINT "page \p""#).as_deref(),
        Some("")
    );
    assert_eq!(
        computed_dynamic_result(r#"FILLIN "Cli"ent?" \d "Acme""#),
        None
    );
    assert_eq!(
        computed_dynamic_result(r#"FILLIN "Client?" \d "Ac"me""#),
        None
    );
    assert_eq!(computed_action_result(r#"PRINT "page "p""#), None);
}

#[test]
fn print_accepts_field_text_format_switches() {
    assert_eq!(
        computed_action_result(r#"PRINT "page \p" \* Upper"#).as_deref(),
        Some("")
    );
    assert_eq!(
        computed_action_result(r#"PRINT \p ReportBox "0 0 moveto" \*Lower"#).as_deref(),
        Some("")
    );
    assert_eq!(
        computed_action_result(r#"PRINT \p ReportBox "\p literal code""#).as_deref(),
        Some("")
    );
}

#[test]
fn merge_controls_accept_field_text_format_switches() {
    assert_eq!(
        computed_dynamic_result(r#"NEXT \* Upper"#).as_deref(),
        Some("")
    );
    assert_eq!(
        computed_dynamic_result(r#"NEXTIF 1 = 1 \* FirstCap"#).as_deref(),
        Some("")
    );
    assert_eq!(
        computed_dynamic_result(r#"SKIPIF 1 = 0 \*Lower"#).as_deref(),
        Some("")
    );
}

#[test]
fn set_accepts_field_text_format_switches_without_formatting_bookmark() {
    let mut field_bookmarks = HashMap::new();

    assert_eq!(
        computed_set_result(
            r#"SET ClientName "Acme Launch" \* Upper"#,
            &mut field_bookmarks,
        )
        .as_deref(),
        Some("")
    );
    assert_eq!(
        field_bookmarks.get("ClientName").map(String::as_str),
        Some("Acme Launch")
    );
}

#[test]
fn set_bookmarks_reject_quoted_switch_names() {
    let mut field_bookmarks = HashMap::new();

    assert_eq!(
        computed_set_result(r#"SET " \r" "Acme""#, &mut field_bookmarks),
        None
    );
    assert!(field_bookmarks.is_empty());
}

#[test]
fn set_values_reject_unbalanced_quotes() {
    let mut field_bookmarks = HashMap::new();

    assert_eq!(
        computed_set_result(r#"SET ClientName "Acme"#, &mut field_bookmarks),
        None
    );
    assert!(field_bookmarks.is_empty());
}

#[test]
fn document_info_names_reject_malformed_quotes() {
    assert!(document_info_instruction(r#"DOCPROPERTY "Client Name""#).is_some());
    assert!(document_info_instruction(r#"DOCPROPERTY Client Name \* Caps"#).is_some());
    assert!(document_info_instruction(r#"DOCVARIABLE Client Code \* Upper"#).is_some());
    assert!(document_info_instruction(r#"DOCPROPERTY "Client Name"#).is_none());
    assert!(document_info_instruction(r#"INFO "Title"#).is_none());
    assert!(document_info_instruction(r#"DOCVARIABLE Client"Code""#).is_none());
}

#[test]
fn document_info_date_formats_reject_malformed_quotes() {
    assert!(document_info_instruction(r#"CREATEDATE \@ "yyyy-MM-dd""#).is_some());
    assert!(document_info_instruction(r#"CREATEDATE \@"yyyy-MM-dd""#).is_some());
    assert!(document_info_instruction(r#"CREATEDATE \@ yyyy-MM-dd"#).is_some());
    assert!(document_info_instruction(r#"CREATEDATE \@ "yyyy-MM-dd"#).is_none());
    assert!(document_info_instruction(r#"CREATEDATE \@ yyyy-MM-dd""#).is_none());
    assert!(document_info_instruction(r#"CREATEDATE \@"yyyy-MM-dd"#).is_none());
}

#[test]
fn preserved_document_info_fields_require_fresh_writer_stable_sources() {
    let core = CoreProperties {
        title: Some("Quarter Plan".to_string()),
        subject: Some("release train".to_string()),
        created: Some("2026-08-24T13:45:00Z".to_string()),
        revision: Some("12".to_string()),
        ..CoreProperties::default()
    };
    let custom = HashMap::from([
        ("CLIENTNAME".to_string(), "acme launch".to_string()),
        ("EMPTYVALUE".to_string(), String::new()),
    ]);

    for (instruction, expected) in [
        (r#"TITLE \* Upper"#, "QUARTER PLAN"),
        (r#"DOCPROPERTY Subject \* Caps"#, "Release Train"),
        (r#"INFO Title"#, "Quarter Plan"),
        (r#"CREATEDATE \@ "yyyy-MM-dd""#, "2026-08-24"),
        (r#"DOCPROPERTY RevisionNumber"#, "12"),
        (r#"DOCPROPERTY "Client Name" \* Caps"#, "Acme Launch"),
        (r#"DOCPROPERTY "Empty Value""#, ""),
    ] {
        assert!(
            supports_preserved_document_info_field_syntax(instruction),
            "{instruction}"
        );
        assert_eq!(
            computed_preserved_document_info_result(instruction, &core, &custom).as_deref(),
            Some(expected),
            "{instruction}"
        );
    }

    for instruction in [
        r#"NUMPAGES \* ROMAN"#,
        "DOCPROPERTY Pages",
        r#"DOCVARIABLE ClientCode \* Upper"#,
        "FILESIZE",
        r#"DATE \@ "yyyy-MM-dd""#,
        "USERNAME",
        "REVNUM",
        r#"DOCPROPERTY "Broken Name"#,
    ] {
        assert!(
            !supports_preserved_document_info_field_syntax(instruction),
            "{instruction}"
        );
        assert_eq!(
            computed_preserved_document_info_result(instruction, &core, &custom),
            None,
            "{instruction}"
        );
    }

    let normalized_by_writer = CoreProperties {
        title: Some(" Quarter Plan ".to_string()),
        ..CoreProperties::default()
    };
    assert!(supports_preserved_document_info_field_syntax("TITLE"));
    assert_eq!(
        computed_preserved_document_info_result("TITLE", &normalized_by_writer, &custom),
        None
    );
    assert_eq!(
        computed_preserved_document_info_result(
            "DOCPROPERTY Subject",
            &CoreProperties::default(),
            &custom,
        ),
        None
    );
}

#[test]
fn preserved_revision_number_fields_require_fresh_writer_stable_sources() {
    let core = CoreProperties {
        revision: Some("draft revision".to_string()),
        ..CoreProperties::default()
    };

    for (instruction, expected) in [
        ("REVNUM", "draft revision"),
        (r#"REVNUM \* Upper"#, "DRAFT REVISION"),
        (r#"REVNUM \* Caps"#, "Draft Revision"),
    ] {
        assert!(
            supports_revision_number_field_syntax(instruction),
            "{instruction}"
        );
        assert_eq!(
            computed_preserved_revision_number_result(instruction, &core).as_deref(),
            Some(expected),
            "{instruction}"
        );
    }
    assert!(!supports_revision_number_field_syntax(r#"REVNUM \x"#));
    assert_eq!(
        computed_preserved_revision_number_result(r#"REVNUM \x"#, &core),
        None
    );
    for revision in [
        None,
        Some(String::new()),
        Some(" draft revision ".to_string()),
    ] {
        assert_eq!(
            computed_preserved_revision_number_result(
                "REVNUM",
                &CoreProperties {
                    revision,
                    ..CoreProperties::default()
                },
            ),
            None
        );
    }
}

#[test]
fn preserved_note_local_ref_fields_use_only_bookmark_text() {
    let bookmarks = HashMap::from([
        ("FootLocal".to_string(), "alpha launch".to_string()),
        ("Count".to_string(), "12".to_string()),
        ("Amount".to_string(), "1250.5".to_string()),
    ]);
    for (instruction, target, expected) in [
        ("REF FootLocal", "FootLocal", "alpha launch"),
        (
            r#"REF FootLocal \h \! \* Caps"#,
            "FootLocal",
            "Alpha Launch",
        ),
        (r#"REF Count \* ROMAN"#, "Count", "XII"),
        (r##"REF Amount \# "$#,##0.00""##, "Amount", "$1,250.50"),
    ] {
        assert_eq!(
            preserved_note_local_ref_target(instruction).as_deref(),
            Some(target),
            "{instruction}"
        );
        assert_eq!(
            computed_preserved_note_local_ref_result(instruction, &bookmarks).as_deref(),
            Some(expected),
            "{instruction}"
        );
    }

    for instruction in [
        r#"REF FootLocal \f"#,
        r#"REF FootLocal \p"#,
        r#"REF FootLocal \n"#,
        r#"REF FootLocal \w"#,
        r#"REF FootLocal \r"#,
        r#"REF FootLocal \d ".""#,
        r#"REF FootLocal \x"#,
        "FootLocal",
    ] {
        assert_eq!(preserved_note_local_ref_target(instruction), None);
        assert_eq!(
            computed_preserved_note_local_ref_result(instruction, &bookmarks),
            None
        );
    }
    assert_eq!(
        computed_preserved_note_local_ref_result("REF Missing", &bookmarks),
        None
    );
    assert_eq!(
        computed_preserved_note_local_ref_result(r#"REF FootLocal \# "0.00""#, &bookmarks,),
        None
    );
}

#[test]
fn style_ref_names_reject_malformed_quotes() {
    assert!(style_ref_instruction(r#"STYLEREF "Heading 1""#).is_some());
    assert!(style_ref_instruction(r#"STYLEREF "Heading 1"#).is_none());
    assert!(style_ref_instruction(r#"STYLEREF Heading"1""#).is_none());
    assert!(style_ref_instruction(r#"STYLEREF "\Heading 1""#).is_none());
}

#[test]
fn preserved_note_local_style_refs_use_plain_paragraph_text_or_position() {
    for (instruction, target, before, expected) in [
        ("STYLEREF Heading1", "Heading1", true, "Alpha heading"),
        (
            r#"STYLEREF "Heading 1" \* Upper"#,
            "Heading 1",
            true,
            "ALPHA HEADING",
        ),
        (r#"STYLEREF \p Callout \* Caps"#, "Callout", false, "Below"),
        (r#"STYLEREF Callout \p"#, "Callout", true, "above"),
    ] {
        assert_eq!(
            preserved_note_local_style_ref_target(instruction).as_deref(),
            Some(target),
            "{instruction}"
        );
        assert_eq!(
            computed_preserved_note_local_style_ref_result(
                instruction,
                "  Alpha\t heading  ",
                before,
            )
            .as_deref(),
            Some(expected),
            "{instruction}"
        );
    }

    for instruction in [
        r#"STYLEREF NumberedBody \n"#,
        r#"STYLEREF NumberedBody \r"#,
        r#"STYLEREF NumberedBody \w"#,
        r#"STYLEREF NumberedBody \n\t"#,
        r#"STYLEREF "Broken Style"#,
        r#"STYLEREF Heading1 \x"#,
        "Heading1",
    ] {
        assert_eq!(
            preserved_note_local_style_ref_target(instruction),
            None,
            "{instruction}"
        );
        assert_eq!(
            computed_preserved_note_local_style_ref_result(instruction, "Alpha heading", true,),
            None,
            "{instruction}"
        );
    }
    assert_eq!(
        computed_preserved_note_local_style_ref_result("STYLEREF Heading1", " \t\n ", true,),
        None
    );
}

#[test]
fn compact_autonum_separator_switches_are_case_insensitive() {
    let mut counter = 0;

    assert_eq!(
        computed_numbering_result(r#"AUTONUM \S":" "#, &mut counter).as_deref(),
        Some("1:")
    );
    assert_eq!(counter, 1);
}

#[test]
fn autonum_separator_switches_reject_malformed_quotes() {
    let mut counter = 0;
    assert_eq!(
        computed_numbering_result(r#"AUTONUM \s ")""#, &mut counter).as_deref(),
        Some("1)")
    );

    let mut counter = 0;
    assert_eq!(
        computed_numbering_result(r#"AUTONUM \s ""#, &mut counter),
        None
    );
    assert_eq!(counter, 0);

    let mut counter = 0;
    assert_eq!(
        computed_numbering_result(r#"AUTONUM \s"""#, &mut counter),
        None
    );
    assert_eq!(counter, 0);
}

#[test]
fn listnum_numeric_switches_reject_malformed_quotes() {
    let mut counter = 0;
    assert_eq!(
        computed_listnum_result(r#"LISTNUM NumberDefault \l "1""#, &mut counter).as_deref(),
        Some("1")
    );

    let mut counter = 0;
    assert_eq!(
        computed_listnum_result(r#"LISTNUM NumberDefault \l1"#, &mut counter).as_deref(),
        Some("1")
    );

    let mut counter = 0;
    assert_eq!(
        computed_listnum_result(r#"LISTNUM NumberDefault \s "4""#, &mut counter).as_deref(),
        Some("4")
    );

    let mut counter = 0;
    assert_eq!(
        computed_listnum_result(r#"LISTNUM NumberDefault \s4"#, &mut counter).as_deref(),
        Some("4")
    );

    let mut counter = 0;
    assert_eq!(
        computed_listnum_result(r#"LISTNUM NumberDefault \l "1"#, &mut counter),
        None
    );
    assert_eq!(counter, 0);

    let mut counter = 0;
    assert_eq!(
        computed_listnum_result(r#"LISTNUM NumberDefault \s 4""#, &mut counter),
        None
    );
    assert_eq!(counter, 0);

    let mut counter = i64::MAX;
    assert_eq!(
        computed_listnum_result("LISTNUM NumberDefault", &mut counter),
        None
    );
    assert_eq!(counter, i64::MAX);
}

#[test]
fn table_formula_scan_keeps_outer_field_across_nested_result_field() {
    let xml = r#"<w:document>
        <w:body>
            <w:tbl>
                <w:tr>
                    <w:tc><w:p><w:r><w:t>5</w:t></w:r></w:p></w:tc>
                </w:tr>
                <w:tr>
                    <w:tc><w:p>
                        <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                        <w:r><w:instrText>= SUM(ABOVE)</w:instrText></w:r>
                        <w:r><w:fldChar w:fldCharType="separate"/></w:r>
                        <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                        <w:r><w:instrText>PAGE</w:instrText></w:r>
                        <w:r><w:fldChar w:fldCharType="separate"/></w:r>
                        <w:r><w:t>1</w:t></w:r>
                        <w:r><w:fldChar w:fldCharType="end"/></w:r>
                        <w:r><w:fldChar w:fldCharType="end"/></w:r>
                    </w:p></w:tc>
                </w:tr>
            </w:tbl>
        </w:body>
    </w:document>"#;

    assert_eq!(
        table_formula_context(xml, &HashMap::new())
            .field_result(0)
            .as_deref(),
        Some("5")
    );
}

/// A document of one-paragraph cells; a cell text starting with `=` is a formula
/// with the stored result `stale`.
fn table_document(rows: &[Vec<String>]) -> String {
    let row = |cells: &Vec<String>| {
        let cell = |text: &String| {
            let run = |text: &str| format!("<w:r><w:t>{text}</w:t></w:r>");
            let content = if text.starts_with('=') {
                format!(
                    r#"<w:fldSimple w:instr="{text}">{}</w:fldSimple>"#,
                    run("stale")
                )
            } else {
                run(text)
            };
            format!("<w:tc><w:p>{content}</w:p></w:tc>")
        };
        format!(
            "<w:tr>{}</w:tr>",
            cells.iter().map(cell).collect::<String>()
        )
    };
    let rows = rows.iter().map(row).collect::<String>();
    format!("<w:document><w:body><w:tbl>{rows}</w:tbl></w:body></w:document>")
}

fn cells(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| text.to_string()).collect()
}

#[test]
fn a_range_reads_only_the_cells_its_rows_have() {
    use crate::util::work::{during, Work};

    for (range, expected) in [
        ("A1:B2", Some("7")),
        ("B1:C2", Some("5")),
        ("A1:ZZ2", Some("10")),
        ("A1:R2C40000000000", Some("10")),
        ("R1C1:R2C40000000000", Some("10")),
        ("C1:ZZZZZZ2", Some("3")),
        ("D1:ZZZZZZ2", None),
        ("A1:ZZZZZZ3", None),
        ("A1:B9", None),
    ] {
        let xml = table_document(&[
            cells(&["1", "2", "3"]),
            cells(&["4"]),
            cells(&["text", &format!("= SUM({range})")]),
        ]);
        let (read, context) = during(Work::FormulaCells, || {
            table_formula_context(&xml, &HashMap::new())
        });
        assert_eq!(context.field_result(0).as_deref(), expected, "{range}");
        assert!(read <= 10, "{range}: {read} cells");
    }
}

#[test]
fn a_formula_over_the_cell_limit_has_no_result() {
    // Overlapping ranges read the same 1000 cells again: 8 fit, 1100 do not.
    let numbers = vec![vec!["1".to_string(); 1_000]];
    for (ranges, expected) in [(8, Some("8000")), (1_100, None)] {
        let sums = vec!["SUM(A1:ALL1)"; ranges].join("+");
        let mut rows = numbers.clone();
        rows.push(cells(&[&format!("= {sums}"), "= SUM(A1:B1)"]));
        let context = table_formula_context(&table_document(&rows), &HashMap::new());
        assert_eq!(context.field_result(0).as_deref(), expected, "{ranges}");
        // The formula after it is not affected.
        assert_eq!(context.field_result(1).as_deref(), Some("2"), "{ranges}");
    }
    // Another reading of the same text must not turn the refusal into a value.
    let mut rows = numbers;
    let sums = vec!["SUM(A1:ALL1)"; 1_100].join("+");
    rows.push(cells(&[&format!("= DEFINED({sums})")]));
    let context = table_formula_context(&table_document(&rows), &HashMap::new());
    assert_eq!(context.result(0), super::TableFormulaResult::Refused);
}

#[test]
fn each_word_of_a_formula_is_read_once() {
    use crate::util::work::{during, Work};

    const LENGTH: usize = 30_000;
    for word in ["0", "a1", "a_", "_", "R1C1", "1 ", "a ", "A1:"] {
        let formula = word.repeat(LENGTH / word.len());
        for table in [
            vec![cells(&["1", &format!("= {formula}")])],
            vec![cells(&["1", &format!("= SUM(A1:A1)+{formula}")])],
        ] {
            let xml = table_document(&table).replacen(
                "<w:tc>",
                "<w:tc><w:tcPr><w:gridSpan w:val=\"1\"/></w:tcPr>",
                1,
            );
            let (read, _) = during(Work::FormulaCharacters, || {
                table_formula_context(&xml, &HashMap::new())
            });
            assert!(read <= 4 * LENGTH, "{word}: {read} characters");
        }
    }
}

#[test]
fn a_word_with_digits_first_is_not_a_cell_reference() {
    for (formula, expected) in [
        ("A1+1", Some("8")),
        ("A1 + B1", Some("12")),
        ("1E2+A1", Some("107")),
        ("2A1", None),
        ("1_A1", None),
        ("A1B1", None),
        ("A1A1+A1", None),
    ] {
        let xml = table_document(&[cells(&["7", "5", &format!("= {formula}")])]);
        let context = table_formula_context(&xml, &HashMap::new());
        assert_eq!(context.field_result(0).as_deref(), expected, "{formula}");
    }
}

#[test]
fn a_formula_over_the_length_limit_has_no_result() {
    for (length, computed) in [(1_000, true), ((1 << 20) + 1, false)] {
        let zeros = "0".repeat(length);
        let result = computed_dynamic_result(&format!("= {zeros}"));
        assert_eq!(result.as_deref(), computed.then_some("0"), "{length}");
        assert_eq!(
            supports_formula_field_syntax(&format!("= {zeros}")),
            computed
        );
    }
}

#[test]
fn formulas_of_a_document_share_one_cell_limit() {
    // Each `SUM(A1:J1)` reads 11: the row and its ten cells.
    let xml = table_document(&[
        vec!["1".to_string(); 10],
        cells(&[
            "= SUM(A1:J1)",
            "= SUM(A1:J1)",
            "= SUM(A1:J1)",
            "= SUM(A1:B1)",
        ]),
    ]);
    let budget = FormulaCellBudget::with_cells(30);
    let context = table_formula_context_within(&xml, &HashMap::new(), &budget);
    let results = [0, 1, 2, 3].map(|index| context.field_result(index));
    assert_eq!(
        results.each_ref().map(Option::as_deref),
        [Some("10"), Some("10"), None, None],
        "a refused formula has used up what it read"
    );
    let context = table_formula_context_within(&xml, &HashMap::new(), &budget);
    assert_eq!(context.field_result(0), None);
}

#[test]
fn table_formula_scan_trims_unit_gridspan() {
    let xml = r#"<w:document>
        <w:body>
            <w:tbl>
                <w:tr>
                    <w:tc>
                        <w:tcPr><w:gridSpan w:val=" 1 "/></w:tcPr>
                        <w:p><w:r><w:t>5</w:t></w:r></w:p>
                    </w:tc>
                    <w:tc><w:p><w:fldSimple w:instr=" = SUM(LEFT) ">
                        <w:r><w:t>stale sum</w:t></w:r>
                    </w:fldSimple></w:p></w:tc>
                </w:tr>
            </w:tbl>
        </w:body>
    </w:document>"#;

    assert_eq!(
        table_formula_context(xml, &HashMap::new())
            .field_result(0)
            .as_deref(),
        Some("5")
    );
}

#[test]
fn toc_sequence_scan_keeps_outer_field_across_nested_result_field() {
    let xml = r#"<w:document>
        <w:body>
            <w:p>
                <w:r><w:t>Figure </w:t></w:r>
                <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                <w:r><w:instrText>SEQ Figure</w:instrText></w:r>
                <w:r><w:fldChar w:fldCharType="separate"/></w:r>
                <w:r><w:fldChar w:fldCharType="begin"/></w:r>
                <w:r><w:instrText>PAGE</w:instrText></w:r>
                <w:r><w:fldChar w:fldCharType="separate"/></w:r>
                <w:r><w:t>1</w:t></w:r>
                <w:r><w:fldChar w:fldCharType="end"/></w:r>
                <w:r><w:fldChar w:fldCharType="end"/></w:r>
                <w:r><w:t>: Nested</w:t></w:r>
            </w:p>
        </w:body>
    </w:document>"#;

    let entries = toc_entries(xml, &Styles::default(), &HashMap::new());
    let sequence = entries
        .iter()
        .find(|entry| entry.source == TocEntrySource::SequenceField)
        .expect("sequence entry");

    assert_eq!(sequence.sequence_identifier.as_deref(), Some("Figure"));
    assert_eq!(sequence.text, "Figure 1: Nested");
    assert_eq!(sequence.sequence_caption_text.as_deref(), Some("Nested"));
}

#[test]
fn bookmark_scanners_trim_ids_and_names() {
    let xml = r#"<w:document>
        <w:body>
            <w:p><w:r><w:br w:type="page"/></w:r></w:p>
            <w:p>
                <w:bookmarkStart w:id=" 7 " w:name=" Figure1 "/>
                <w:r><w:t>Figure 1</w:t></w:r>
                <w:bookmarkEnd w:id="7"/>
            </w:p>
            <w:p><w:r><w:t>Outside</w:t></w:r></w:p>
            <w:p>
                <w:bookmarkStart w:id=" 8 " w:name=" ScopedToc "/>
                <w:pPr><w:pStyle w:val="Heading1"/></w:pPr>
                <w:r><w:t>Scoped Heading</w:t></w:r>
                <w:bookmarkEnd w:id="8"/>
            </w:p>
            <w:p>
                <w:bookmarkStart w:id=" 9 " w:name=" FootOne "/>
                <w:r><w:footnoteReference w:id="1"/></w:r>
                <w:bookmarkEnd w:id="9"/>
            </w:p>
        </w:body>
    </w:document>"#;

    assert_eq!(
        ref_targets(xml).get("Figure1").map(String::as_str),
        Some("Figure 1")
    );
    assert!(ref_position_context(xml, &Numbering::default())
        .target_position("Figure1")
        .is_some());
    assert!(page_ref_context(xml, &ref_targets(xml))
        .target_position("Figure1")
        .is_some());
    assert!(note_ref_context(xml, &ref_targets(xml))
        .targets
        .contains_key("FootOne"));
    assert!(toc_entries(xml, &Styles::default(), &HashMap::new())
        .iter()
        .any(|entry| {
            entry.text == "Scoped Heading"
                && entry.bookmarks.len() == 1
                && entry.bookmarks[0] == "ScopedToc"
        }));
}

#[test]
fn sequence_identifiers_reject_quoted_switch_names() {
    let mut counters = HashMap::new();

    assert_eq!(
        computed_sequence_result(r#"SEQ " \r""#, &mut counters),
        None
    );
    assert!(counters.is_empty());
    assert_eq!(seq_identifier_from_instruction(Some(r#"SEQ " \r""#)), None);
}

#[test]
fn sequence_identifiers_reject_whitespace_names() {
    let mut counters = HashMap::new();

    assert_eq!(
        computed_sequence_result(r#"SEQ "Figure List""#, &mut counters),
        None
    );
    assert!(counters.is_empty());
    assert_eq!(
        seq_identifier_from_instruction(Some(r#"SEQ "Figure List""#)),
        None
    );
}

#[test]
fn sequence_identifiers_reject_unbalanced_quotes() {
    let mut counters = HashMap::new();

    assert_eq!(
        computed_sequence_result(r##"SEQ "Figure"##, &mut counters),
        None
    );
    assert!(counters.is_empty());
    assert_eq!(
        seq_identifier_from_instruction(Some(r##"SEQ "Figure"##)),
        None
    );
}

#[test]
fn sequence_identifiers_reject_unsupported_tail_switches() {
    assert_eq!(
        seq_identifier_from_instruction(Some(r#"SEQ Figure \x"#)),
        None
    );
    assert_eq!(
        seq_identifier_from_instruction(Some(r#"SEQ Figure \* roman"#)).as_deref(),
        Some("Figure")
    );
}

#[test]
fn sequence_identifiers_reject_unsupported_negative_resets() {
    assert!(!supports_sequence_field_syntax(r#"SEQ Figure \r -1"#));
    assert_eq!(
        seq_identifier_from_instruction(Some(r#"SEQ Figure \r -1"#)),
        None
    );
}

#[test]
fn sequence_resets_reject_malformed_quotes() {
    let mut counters = HashMap::new();
    assert_eq!(
        computed_sequence_result(r#"SEQ Figure \r "7""#, &mut counters).as_deref(),
        Some("7")
    );

    let mut counters = HashMap::new();
    assert_eq!(
        computed_sequence_result(r#"SEQ Figure \r 7"#, &mut counters).as_deref(),
        Some("7")
    );

    let mut counters = HashMap::new();
    assert_eq!(
        computed_sequence_result(r#"SEQ Figure \r "7"#, &mut counters),
        None
    );
    assert!(counters.is_empty());

    let mut counters = HashMap::new();
    assert_eq!(
        computed_sequence_result(r#"SEQ Figure \r 7""#, &mut counters),
        None
    );
    assert!(counters.is_empty());
}

#[test]
fn preserved_sequence_resets_are_visible_and_context_free() {
    for (instruction, result) in [
        (r#"SEQ Figure \r 7"#, "7"),
        (r#"SEQ Appendix \r31 \* Hex"#, "1F"),
        (
            r#"SEQ Invoice \r "21" \* DollarText \* Upper"#,
            "TWENTY-ONE AND 00/100",
        ),
    ] {
        assert_eq!(
            computed_preserved_sequence_reset_result(instruction).as_deref(),
            Some(result),
            "{instruction}"
        );
    }

    for instruction in [
        "SEQ Figure",
        r#"SEQ Figure \n"#,
        r#"SEQ Figure \c"#,
        r#"SEQ Figure \s 1"#,
        r#"SEQ Figure \r 7 \s 1"#,
        r#"SEQ Figure \r 7 \h"#,
        r#"SEQ Figure \r -1"#,
        r#"SEQ Figure \r"#,
        r#"SEQ Figure \r 7 \x"#,
    ] {
        assert_eq!(
            computed_preserved_sequence_reset_result(instruction),
            None,
            "{instruction}"
        );
    }
}

#[test]
fn preserved_listnum_starts_are_explicit_and_context_free() {
    for (instruction, result) in [
        (r#"LISTNUM \s 7"#, "7"),
        (r#"LISTNUM NumberDefault \s "4""#, "4"),
        (r#"LISTNUM NumberDefault \s4 \* ROMAN"#, "IV"),
        (
            r#"LISTNUM NumberDefault \l "1" \s 21 \* DollarText \* Upper"#,
            "TWENTY-ONE AND 00/100",
        ),
        (r#"LISTNUM LegalDefault \l1 \s31 \* Hex"#, "1F"),
    ] {
        assert_eq!(
            computed_preserved_listnum_start_result(instruction).as_deref(),
            Some(result),
            "{instruction}"
        );
    }

    for instruction in [
        "LISTNUM",
        "LISTNUM NumberDefault",
        "AUTONUM",
        r#"LISTNUM CustomList \s 4"#,
        r#"LISTNUM NumberDefault \l 2 \s 4"#,
        r#"LISTNUM NumberDefault \s 4 \s 5"#,
        r#"LISTNUM NumberDefault \s -1"#,
        r#"LISTNUM NumberDefault \s"#,
        r#"LISTNUM NumberDefault \s 4 \x"#,
    ] {
        assert_eq!(
            computed_preserved_listnum_start_result(instruction),
            None,
            "{instruction}"
        );
    }
}

#[test]
fn reference_targets_reject_quoted_switch_names() {
    assert!(ref_instruction(r#"REF " \p""#).is_none());
    assert!(direct_bookmark_ref_instruction(r#"" \p""#).is_none());
    assert!(page_ref_instruction(r#"PAGEREF " \p""#).is_none());
    assert!(note_ref_instruction(r#"NOTEREF " \p""#).is_none());
}

#[test]
fn reference_targets_reject_switch_first_names() {
    assert!(ref_instruction(r#"REF \h Figure1"#).is_none());
    assert!(direct_bookmark_ref_instruction(r#"\h Figure1"#).is_none());
    assert!(page_ref_instruction(r#"PAGEREF \p Figure1"#).is_none());
    assert!(note_ref_instruction(r#"NOTEREF \p FootOne"#).is_none());
}

#[test]
fn reference_targets_reject_whitespace_names() {
    assert!(ref_instruction(r#"REF "Figure List""#).is_none());
    assert!(direct_bookmark_ref_instruction(r#""Figure List""#).is_none());
    assert!(page_ref_instruction(r#"PAGEREF "Figure List""#).is_none());
    assert!(note_ref_instruction(r#"NOTEREF "Figure List""#).is_none());
}

#[test]
fn reference_targets_reject_unbalanced_quotes() {
    assert!(ref_instruction(r#"REF "Figure1"#).is_none());
    assert!(direct_bookmark_ref_instruction(r#""Figure1"#).is_none());
    assert!(page_ref_instruction(r#"PAGEREF "Figure1"#).is_none());
    assert!(note_ref_instruction(r#"NOTEREF "Figure1"#).is_none());
}

#[test]
fn ref_sequence_separators_accept_compact_values() {
    assert_eq!(
        ref_instruction(r#"REF Figure1 \d-"#)
            .expect("compact separator")
            .sequence_separator_value
            .as_deref(),
        Some("-")
    );
    assert_eq!(
        direct_bookmark_ref_instruction(r#"Figure1 \d-"#)
            .expect("compact direct separator")
            .sequence_separator_value
            .as_deref(),
        Some("-")
    );
    assert!(ref_instruction(r#"REF Figure1 \d\p"#).is_none());
}

#[test]
fn ref_sequence_separators_reject_malformed_quotes() {
    assert_eq!(
        ref_instruction(r#"REF Figure1 \d "-""#)
            .expect("quoted separator")
            .sequence_separator_value
            .as_deref(),
        Some("-")
    );
    assert_eq!(
        direct_bookmark_ref_instruction(r#"Figure1 \d-"#)
            .expect("compact direct separator")
            .sequence_separator_value
            .as_deref(),
        Some("-")
    );
    assert!(ref_instruction(r#"REF Figure1 \d "-"#).is_none());
    assert!(ref_instruction(r#"REF Figure1 \d -""#).is_none());
    assert!(direct_bookmark_ref_instruction(r#"Figure1 \d"-"#).is_none());
}

#[test]
fn reference_index_categories_reject_malformed_quotes() {
    assert!(computed_reference_index_result(r#"TA \l "Case" \c "1""#).is_some());
    assert!(computed_reference_index_result(r#"TA \l "Case" \c "1"#).is_none());
    assert!(computed_reference_index_result(r#"TA \l "Case" \c"1"#).is_none());
}

#[test]
fn reference_index_markers_accept_field_text_format_switches() {
    assert_eq!(
        computed_reference_index_result(r#"RD "chapter2.docx" \* Upper"#).as_deref(),
        Some("")
    );
    assert_eq!(
        computed_reference_index_result(r#"TA \l "Case" \*Lower"#).as_deref(),
        Some("")
    );
    assert_eq!(
        computed_reference_index_result(r#"XE "Mercury" \t "See planets" \* FirstCap"#).as_deref(),
        Some("")
    );
}

#[test]
fn reference_index_syntax_support_matches_marker_forms() {
    assert!(supports_reference_index_marker_syntax(
        r#"RD "chapter2.docx" \* Upper"#
    ));
    assert!(supports_reference_index_marker_syntax(
        r#"TA \l "Case" \*Lower"#
    ));
    assert!(supports_reference_index_marker_syntax(
        r#"XE "Mercury" \t "See planets" \* FirstCap"#
    ));
    assert!(!supports_reference_index_marker_syntax(
        r#"TA \l "Case" \c"1"#
    ));
}

#[test]
fn toc_bookmark_targets_reject_empty_and_quoted_switch_names() {
    assert!(toc_spec(r#"TOC \b """#).is_none());
    assert!(toc_spec(r#"TOC \b " \o""#).is_none());
    assert!(toc_spec(r#"TOC \b" \o""#).is_none());
}

#[test]
fn toc_bookmark_targets_reject_unbalanced_quotes() {
    assert!(toc_spec(r#"TOC \b "ChapterList"#).is_none());
    assert!(toc_spec(r#"TOC \b"ChapterList"#).is_none());
}

#[test]
fn toc_type_identifiers_reject_quoted_switch_names() {
    assert_eq!(computed_toc_entry_result(r#"TC "Entry" \f " \l""#), None);
    assert!(toc_spec(r#"TOC \f " \l""#).is_none());
    assert!(toc_spec(r#"TOC \f" \l""#).is_none());
}

#[test]
fn toc_entry_text_rejects_malformed_quotes() {
    assert!(computed_toc_entry_result(r#"TC "Entry""#).is_some());
    assert!(computed_toc_entry_result(r#"TC Entry"#).is_some());
    assert!(computed_toc_entry_result(r#"TC "Entry"#).is_none());
    assert!(computed_toc_entry_result(r#"TC Entry""#).is_none());
    assert!(computed_toc_entry_result(r#"TC En"try""#).is_none());
}

#[test]
fn toc_entry_syntax_support_matches_tc_forms() {
    assert!(supports_toc_entry_field_syntax(r#"TC "Entry" \f A \l 2"#));
    assert!(supports_toc_entry_field_syntax(
        r#"TC "Entry" \f A \l 2 \* Upper"#
    ));
    assert!(supports_toc_entry_field_syntax(r#"TC Entry \n"#));
    assert!(!supports_toc_entry_field_syntax(r#"TC "Entry" \l "2"#));
}

#[test]
fn toc_sequence_filters_reject_invalid_identifiers() {
    assert!(toc_spec(r#"TOC \c "Figure List""#).is_none());
    assert!(toc_spec(r#"TOC \a " \o""#).is_none());
    assert!(toc_spec(r#"TOC \c" \o""#).is_none());
}

#[test]
fn toc_page_number_sequence_prefixes_reject_invalid_identifiers() {
    assert!(toc_spec(r#"TOC \o "1-2" \s "\o""#).is_none());
    assert!(toc_spec(r#"TOC \o "1-2" \s"\o""#).is_none());
}

#[test]
fn toc_numeric_levels_reject_malformed_quotes() {
    assert!(computed_toc_entry_result(r#"TC "Entry" \l "2"#).is_none());
    assert!(toc_spec(r#"TOC \o "1-2"#).is_none());
    assert!(toc_spec(r#"TOC \o "1-2" \l "2-3"#).is_none());
}

#[test]
fn toc_separator_switches_reject_malformed_quotes() {
    assert!(toc_spec(r#"TOC \o "1-2" \p """#).is_some());
    assert!(toc_spec(r#"TOC \o "1-2" \p ""#).is_none());
    assert!(toc_spec(r#"TOC \o "1-2" \d"-"#).is_none());
}

#[test]
fn toc_style_specs_reject_malformed_style_names() {
    assert!(toc_spec(r#"TOC \o "1-2" \t "Custom Heading,2""#).is_some());
    assert!(toc_spec(r#"TOC \o "1-2" \t "Custom Heading,2"#).is_none());
    assert!(toc_spec(r#"TOC \o "1-2" \t "Custom"Heading,2""#).is_none());
    assert!(toc_spec(r#"TOC \o "1-2" \t "\Bad,2""#).is_none());
}

#[test]
fn compact_if_comparisons_ignore_operators_inside_quotes() {
    assert_eq!(
        computed_dynamic_result(r#"IF "A=B"="A=B" "yes" "no""#).as_deref(),
        Some("yes")
    );
    assert_eq!(
        computed_dynamic_result(r#"COMPARE "A>B"<>"A?B""#).as_deref(),
        Some("0")
    );
}

#[test]
fn text_comparisons_accept_wildcards_on_either_operand() {
    assert_eq!(
        computed_dynamic_result(r#"COMPARE "A*" = "AB""#).as_deref(),
        Some("1")
    );
}

#[test]
fn if_and_compare_use_common_general_format_switches() {
    assert_eq!(
        computed_dynamic_result(r#"IF 1 = 1 "ship" "hold" \* Upper"#).as_deref(),
        Some("SHIP")
    );
    assert_eq!(
        computed_dynamic_result(r#"IF 1 = 1 "ship" \*Lower"#).as_deref(),
        Some("ship")
    );
    assert_eq!(
        computed_dynamic_result(r#"COMPARE "A*" = "AB" \* MERGEFORMAT"#).as_deref(),
        Some("1")
    );
}

#[test]
fn context_free_if_compare_ownership_requires_literal_operands() {
    for instruction in [
        r#"IF 1 = 1 "ship" "hold" \* Upper"#,
        r#"IF "A=B"="A=B" yes no"#,
        r#"COMPARE "A*" = "AB" \* MERGEFORMAT"#,
        "COMPARE 5 > 3",
    ] {
        assert!(supports_context_free_if_compare_field_syntax(instruction));
    }
    for instruction in [
        r#"IF Gate = "Ready" "ship" "hold""#,
        r#"COMPARE CustomerTier = "Gold""#,
        "COMPARE 1e309 > 0",
        r#"IF 1 = 1 "broken"#,
        r#"QUOTE "not a comparison""#,
    ] {
        assert!(!supports_context_free_if_compare_field_syntax(instruction));
    }
}

#[test]
fn compare_syntax_accepts_data_operands_without_computing_them() {
    assert!(supports_compare_field_syntax(
        r#"COMPARE CustomerTier = "Gold""#
    ));
    assert!(supports_compare_field_syntax(
        r#"COMPARE CustomerTier="Gold""#
    ));
    assert_eq!(
        computed_dynamic_result(r#"COMPARE CustomerTier = "Gold""#),
        None
    );
    assert!(!supports_compare_field_syntax(r#"COMPARE 1e309 > 0"#));
}

#[test]
fn comparison_syntax_rejects_switch_like_unquoted_operands() {
    assert!(!supports_compare_field_syntax(r#"COMPARE \o = "Gold""#));
    assert!(!supports_if_field_syntax(r#"IF \o = "Gold" "ship" "hold""#));
    assert!(!supports_merge_control_field_syntax(
        r#"NEXTIF \o = "Gold""#
    ));
    assert!(supports_compare_field_syntax(r#"COMPARE "\o" = "Gold""#));
}

#[test]
fn if_result_text_rejects_malformed_quotes() {
    assert_eq!(
        computed_dynamic_result(r#"IF 1 = 1 "yes" "no""#).as_deref(),
        Some("yes")
    );
    assert_eq!(
        computed_dynamic_result(r#"IF 1 = 1 yes no"#).as_deref(),
        Some("yes")
    );
    assert_eq!(computed_dynamic_result(r#"IF 1 = 1 "yes no"#), None);
    assert_eq!(computed_dynamic_result(r#"IF 1 = 0 yes "no"#), None);
}

#[test]
fn quote_text_rejects_malformed_quotes() {
    assert_eq!(
        computed_dynamic_result(r#"QUOTE "literal text""#).as_deref(),
        Some("literal text")
    );
    assert_eq!(
        computed_dynamic_result(r#"QUOTE plain words"#).as_deref(),
        Some("plain words")
    );
    assert_eq!(computed_dynamic_result(r#"QUOTE "literal text"#), None);
    assert_eq!(computed_dynamic_result(r#"QUOTE literal text""#), None);
}

#[test]
fn eq_script_segments_accept_multiple_visible_and_empty_options() {
    assert_eq!(
        computed_display_result(r#"EQ \s\up8(UB)\ai4()\do8(2)\di3()"#).as_deref(),
        Some("^{UB}_2")
    );
}

#[test]
fn eq_enclosed_operands_reject_malformed_quotes() {
    assert_eq!(
        computed_display_result(r#"EQ \b("Chapter One")"#).as_deref(),
        Some("(Chapter One)")
    );
    assert!(computed_display_result(r#"EQ \b("A"B")"#).is_none());
    assert!(computed_display_result(r#"EQ \b("Chapter One)"#).is_none());
    assert!(computed_display_result(r#"EQ \x \to("Chapter One)"#).is_none());
}

#[test]
fn eq_literal_operands_accept_escaped_closing_parentheses() {
    assert_eq!(
        computed_display_result(r#"EQ \f(A\),B)"#).as_deref(),
        Some("A)/B")
    );
}

#[test]
fn eq_literal_operands_accept_escaped_semicolons() {
    assert_eq!(
        computed_display_result(r#"EQ \f(A\;B;C)"#).as_deref(),
        Some("A;B/C")
    );
}

#[test]
fn eq_displacement_controls_preserve_literal_operand_text() {
    assert_eq!(
        computed_display_result(r#"EQ \d \fo10(A)"#).as_deref(),
        Some("A")
    );
    assert_eq!(
        computed_display_result(r#"EQ \d \ba2(\f(1,2))"#).as_deref(),
        Some("(1/2)")
    );
    assert_eq!(computed_display_result(r#"EQ \d(A)"#), None);
}

#[test]
fn advance_points_reject_malformed_quotes() {
    assert_eq!(
        computed_display_result(r#"ADVANCE \r "2""#).as_deref(),
        Some("")
    );
    assert_eq!(
        computed_display_result(r#"ADVANCE \r2"#).as_deref(),
        Some("")
    );
    assert!(computed_display_result(r#"ADVANCE \r "2"#).is_none());
    assert!(computed_display_result(r#"ADVANCE \r2""#).is_none());
}

#[test]
fn advance_accepts_field_text_format_switches() {
    assert_eq!(
        computed_display_result(r#"ADVANCE \r 2 \* Upper"#).as_deref(),
        Some("")
    );
}

#[test]
fn symbol_values_reject_malformed_quotes() {
    assert!(supports_computed_symbol_field_syntax(
        r#"SYMBOL 183 \f Symbol"#
    ));
    assert!(!supports_computed_symbol_field_syntax(
        r#"SYMBOL 255 \f Wingdings"#
    ));
    assert!(!supports_computed_symbol_field_syntax(r#"EQ \f(1,2)"#));
    assert_eq!(
        computed_display_result(r#"SYMBOL "65""#).as_deref(),
        Some("A")
    );
    assert!(computed_display_result(r#"SYMBOL "65"#).is_none());
    assert_eq!(
        computed_display_result(r#"SYMBOL 65 \s "12""#).as_deref(),
        Some("A")
    );
    assert!(computed_display_result(r#"SYMBOL 65 \s "12"#).is_none());
    assert!(computed_display_result(r#"SYMBOL 183 \f "Symbol""#).is_some());
    assert!(computed_display_result(r#"SYMBOL 183 \f "Symbol"#).is_none());
}

#[test]
fn symbol_values_accept_field_text_format_switches() {
    assert_eq!(
        computed_display_result(r#"SYMBOL 0x0063 \u \* Upper"#).as_deref(),
        Some("C")
    );
    assert_eq!(
        computed_display_result(r#"SYMBOL 0x0064 \u \*Lower"#).as_deref(),
        Some("d")
    );
}

#[test]
fn action_targets_reject_quoted_backslash_names() {
    assert_eq!(
        computed_action_result(r#"GOTOBUTTON "\BadTarget" "Jump""#),
        None
    );
    assert_eq!(
        computed_action_result(r#"GOTOBUTTON " \BadTarget" "Jump""#),
        None
    );
}

#[test]
fn action_targets_reject_whitespace_names() {
    assert_eq!(
        computed_action_result(r#"GOTOBUTTON "Bad Target" "Jump""#),
        None
    );
    assert_eq!(
        computed_action_result(r#"MACROBUTTON "Run Report" "Run""#),
        None
    );
}

#[test]
fn action_targets_reject_embedded_quotes() {
    assert_eq!(
        computed_action_result(r#"GOTOBUTTON ""BadTarget"" "Jump""#),
        None
    );
    assert_eq!(
        computed_action_result(r#"MACROBUTTON ""RunReport"" "Run""#),
        None
    );
}

#[test]
fn action_display_text_rejects_malformed_quotes() {
    assert_eq!(
        computed_action_result(r#"GOTOBUTTON TargetBookmark "Jump Now""#).as_deref(),
        Some("Jump Now")
    );
    assert_eq!(
        computed_action_result(r#"MACROBUTTON RunReport Run Now"#).as_deref(),
        Some("Run Now")
    );
    assert_eq!(
        computed_action_result(r#"GOTOBUTTON TargetBookmark "Jump Now"#),
        None
    );
    assert_eq!(
        computed_action_result(r#"MACROBUTTON RunReport Run Now""#),
        None
    );
}

#[test]
fn action_syntax_support_matches_computed_action_forms() {
    assert!(supports_action_field_syntax(
        r#"GOTOBUTTON TargetBookmark "Jump Now""#
    ));
    assert!(supports_action_field_syntax(
        r#"PRINT \p ReportBox "0 0 moveto""#
    ));
    assert!(supports_action_field_syntax(
        r#"MACROBUTTON RunReport \* MERGEFORMAT"#
    ));
    assert_eq!(
        computed_action_result(r#"MACROBUTTON RunReport \* MERGEFORMAT"#),
        None
    );
    assert!(!supports_action_field_syntax(
        r#"MACROBUTTON RunReport Run \* Upper Again"#
    ));
}

#[test]
fn print_groups_reject_quoted_backslash_names() {
    assert_eq!(
        computed_action_result(r#"PRINT \p " \BadGroup" "0 0 moveto""#),
        None
    );
    assert_eq!(
        computed_action_result(r#"PRINT \p" \BadGroup" "0 0 moveto""#),
        None
    );
}

#[test]
fn print_groups_reject_embedded_quotes() {
    assert_eq!(
        computed_action_result(r#"PRINT \p ""BadGroup"" "0 0 moveto""#),
        None
    );
    assert_eq!(
        computed_action_result(r#"PRINT \p""BadGroup"" "0 0 moveto""#),
        None
    );
}

#[test]
fn print_groups_reject_whitespace_names() {
    assert_eq!(
        computed_action_result(r#"PRINT \p "Bad Group" "0 0 moveto""#),
        None
    );
    assert_eq!(
        computed_action_result(r#"PRINT \p"Bad Group" "0 0 moveto""#),
        None
    );
}

#[test]
fn bookmark_context_evaluators_short_circuit_unrelated_fields_and_preserve_precedence() {
    let mut doc_bookmarks = HashMap::new();
    for i in 0..128 {
        doc_bookmarks.insert(format!("Bm{i}"), format!("{}", i + 1));
    }
    let empty = HashMap::new();
    let mut field_bookmarks = HashMap::new();
    field_bookmarks.insert("Bm1".to_string(), "100".to_string());
    field_bookmarks.insert("OnlyField".to_string(), "7".to_string());

    // Unrelated field families must return None immediately without evaluating bookmark maps.
    for unrelated in [
        r#"TOC \o "1-3" \h \z \u"#,
        r#"PAGEREF _Toc12345 \h"#,
        r#"HYPERLINK "https://example.com""#,
        "TITLE",
        "REF Bm1",
    ] {
        assert_eq!(
            super::computed_formula_result_with_bookmark_context(unrelated, &doc_bookmarks, &empty,),
            None
        );
        assert_eq!(
            super::computed_if_compare_result_with_bookmark_context(
                unrelated,
                &doc_bookmarks,
                &empty,
            ),
            None
        );
        assert_eq!(
            super::computed_merge_control_result_with_bookmark_context(
                unrelated,
                &doc_bookmarks,
                &empty,
            ),
            None
        );
    }

    // Document-bookmarks-only path (field_bookmarks empty — zero-clone fast path).
    assert_eq!(
        super::computed_formula_result_with_bookmark_context("= Bm0 + Bm1", &doc_bookmarks, &empty,),
        Some("3".to_string())
    );
    assert_eq!(
        super::computed_if_compare_result_with_bookmark_context(
            r#"IF Bm1 = 2 "hit" "miss""#,
            &doc_bookmarks,
            &empty,
        ),
        Some("hit".to_string())
    );
    assert_eq!(
        super::computed_if_compare_result_with_bookmark_context(
            "COMPARE Bm1 = 2",
            &doc_bookmarks,
            &empty,
        ),
        Some("1".to_string())
    );
    assert_eq!(
        super::computed_merge_control_result_with_bookmark_context(
            "NEXTIF Bm1 = 2",
            &doc_bookmarks,
            &empty,
        ),
        Some(String::new())
    );

    // Field-bookmarks-only path (document_bookmarks empty).
    assert_eq!(
        super::computed_formula_result_with_bookmark_context(
            "= OnlyField * 2",
            &empty,
            &field_bookmarks,
        ),
        Some("14".to_string())
    );

    // Merged path: field_bookmarks override document_bookmarks while retaining other doc keys.
    assert_eq!(
        super::computed_formula_result_with_bookmark_context(
            "= Bm0 + Bm1 + OnlyField",
            &doc_bookmarks,
            &field_bookmarks,
        ),
        Some("108".to_string())
    );
    assert_eq!(
        super::computed_if_compare_result_with_bookmark_context(
            r#"IF Bm1 = 100 "override" "stale""#,
            &doc_bookmarks,
            &field_bookmarks,
        ),
        Some("override".to_string())
    );
    assert_eq!(
        super::computed_merge_control_result_with_bookmark_context(
            "SKIPIF Bm1 = 100",
            &doc_bookmarks,
            &field_bookmarks,
        ),
        Some(String::new())
    );
}
