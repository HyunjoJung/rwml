use super::fields_for_model;
use crate::annotation::{Field, FieldKind};
use crate::model::{Block, FieldRole, FieldUnsupportedReason, Paragraph, Run};

#[test]
fn supported_page_ref_syntax_accepts_mixed_case_arabic() {
    assert!(super::supported_page_ref_syntax(r"PAGEREF Figure1 \* ArAbIc").is_some());
}

#[test]
fn reference_diagnostics_reject_switch_first_names() {
    assert!(super::supported_ref_syntax(r"REF \h Figure1").is_none());
    assert!(super::supported_direct_ref_syntax(r"\h Figure1").is_none());
    assert!(super::supported_page_ref_syntax(r"PAGEREF \p Figure1").is_none());
    assert!(super::supported_note_ref_target(r"NOTEREF \p FootOne").is_none());
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_revision_number_diagnostics_reject_malformed_tails() {
    assert_eq!(
        super::revision_number_uncomputed_reason(r"REVNUM \* MERGEFORMAT"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::revision_number_uncomputed_reason(r"REVNUM \x"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_style_ref_diagnostics_reject_malformed_tails() {
    assert_eq!(
        super::style_ref_uncomputed_reason(r"STYLEREF Heading1 \n \t"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::style_ref_uncomputed_reason(r"STYLEREF Heading1 \t"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn supported_doc_structure_accepts_unquoted_multi_token_style_ref_name() {
    assert_eq!(
        super::style_ref_uncomputed_reason(r"STYLEREF Heading 1 \* Upper"),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_page_section_diagnostics_reject_malformed_tails() {
    assert_eq!(
        super::page_uncomputed_reason(r"PAGE \* ROMAN \* Upper"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::page_uncomputed_reason(r"PAGE \x"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::section_document_structure_uncomputed_reason(r"SECTIONPAGES \* CardText"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::section_document_structure_uncomputed_reason(r"SECTION \* ROMAN \* Arabic"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_document_info_diagnostics_reject_malformed_syntax() {
    assert_eq!(
        super::document_info_uncomputed_reason(r#"DOCPROPERTY "Client Name""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"CREATEDATE \@"yyyy-MM-dd""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"CREATEDATE \@ MMMM d, yyyy \* Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"USERNAME "Casey Reviewer" \*Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"USERNAME Casey Reviewer \*Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"DOCPROPERTY "Client Name" \*Caps"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"DOCPROPERTY Client Name \*Caps"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"DOCVARIABLE ClientCode \*Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"DOCVARIABLE Client Code \*Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"DOCPROPERTY "Client Name"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::document_info_uncomputed_reason(r#"CREATEDATE \@ "yyyy-MM-dd"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );

    let valid = Field {
        kind: FieldKind::DocumentInfo("DOCPROPERTY".to_string()),
        instruction: r#"DOCPROPERTY "Client Name""#.to_string(),
        ..Field::default()
    };
    assert_eq!(
        super::unsupported_field_reason(&valid),
        Some(super::FieldEvaluationReason::NoComputedResult)
    );
    let malformed = Field {
        instruction: r#"DOCPROPERTY "Client Name"#.to_string(),
        ..valid
    };
    assert_eq!(
        super::unsupported_field_reason(&malformed),
        Some(super::FieldEvaluationReason::UnsupportedSwitch)
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_hyperlink_diagnostics_reject_malformed_syntax() {
    let valid = Field {
        kind: FieldKind::Hyperlink,
        instruction: r#"HYPERLINK "https://example.com" \o "tip""#.to_string(),
        ..Field::default()
    };
    assert_eq!(super::unsupported_field_reason(&valid), None);
    let unquoted_tip = Field {
        instruction: r#"HYPERLINK "https://example.com" \o Client portal tooltip \t NewWindow"#
            .to_string(),
        ..valid.clone()
    };
    assert_eq!(super::unsupported_field_reason(&unquoted_tip), None);
    let malformed = Field {
        instruction: r#"HYPERLINK "https://example.com" extra"#.to_string(),
        ..valid
    };
    assert_eq!(
        super::unsupported_field_reason(&malformed),
        Some(super::FieldEvaluationReason::UnsupportedSwitch)
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_merge_field_diagnostics_reject_malformed_names() {
    let valid = Field {
        kind: FieldKind::MergeField,
        instruction: r#"MERGEFIELD "Client Name" \* MERGEFORMAT"#.to_string(),
        ..Field::default()
    };
    assert_eq!(super::unsupported_field_reason(&valid), None);
    let valid_prefix_suffix = Field {
        instruction: r#"MERGEFIELD "Client Name" \b "Before " \f suffix text"#.to_string(),
        ..valid.clone()
    };
    assert_eq!(super::unsupported_field_reason(&valid_prefix_suffix), None);
    let malformed = Field {
        instruction: r#"MERGEFIELD \* MERGEFORMAT"#.to_string(),
        ..valid.clone()
    };
    assert_eq!(
        super::unsupported_field_reason(&malformed),
        Some(super::FieldEvaluationReason::UnsupportedSwitch)
    );
    let malformed_tail = Field {
        instruction: r#"MERGEFIELD "Client Name" \b"#.to_string(),
        ..valid
    };
    assert_eq!(
        super::unsupported_field_reason(&malformed_tail),
        Some(super::FieldEvaluationReason::UnsupportedSwitch)
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_toc_entry_diagnostics_reject_malformed_tails() {
    assert_eq!(
        super::toc_entry_uncomputed_reason(r#"TC "Entry" \f A \l 2"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::toc_entry_uncomputed_reason(r#"TC "Entry" \l "2"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_toc_entry_diagnostics_accept_unquoted_multi_token_marker_text() {
    assert_eq!(
        super::toc_entry_uncomputed_reason(r#"TC Manual Appendix Entry \f m \l 2"#),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_reference_index_marker_diagnostics_reject_malformed_syntax() {
    assert_eq!(
        super::reference_index_marker_uncomputed_reason(r#"RD "chapter2.docx" \* Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::reference_index_marker_uncomputed_reason(r#"TA \l "Case" \c "1""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::reference_index_marker_uncomputed_reason(
            r#"XE "Mercury" \t "See planets" \* FirstCap"#
        ),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::reference_index_marker_uncomputed_reason(r#"TA \l "Case" \c"1"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_reference_index_marker_diagnostics_accept_multi_token_switch_operands() {
    assert_eq!(
        super::reference_index_marker_uncomputed_reason(r#"TA \l Case v. Example \c 1"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::reference_index_marker_uncomputed_reason(
            r#"XE "Mercury" \t See planets \* FirstCap"#
        ),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_numbering_diagnostics_accept_text_format_switches() {
    assert_eq!(
        super::numbering_uncomputed_reason(r"AUTONUM \* CardText \* Upper"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::numbering_uncomputed_reason(r"AUTONUMLGL \* OrdText"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::numbering_uncomputed_reason(r"AUTONUMOUT \* roman \* Upper"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::numbering_uncomputed_reason(r"LISTNUM NumberDefault \* CardText \* Upper"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::numbering_uncomputed_reason(r"LISTNUM LegalDefault \* OrdText"),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_numbering_diagnostics_reject_malformed_bidi_outline() {
    assert_eq!(
        super::numbering_uncomputed_reason("BIDIOUTLINE"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::numbering_uncomputed_reason(r"BIDIOUTLINE \* MERGEFORMAT"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::numbering_uncomputed_reason(r"BIDIOUTLINE \* roman \* Upper"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::numbering_uncomputed_reason(r"BIDIOUTLINE \x"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_action_diagnostics_reject_malformed_format_tails() {
    assert_eq!(
        super::action_uncomputed_reason(r#"PRINT \p ReportBox "0 0 moveto""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::action_uncomputed_reason(r#"PRINT \p ReportBox "\p literal code""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::action_uncomputed_reason(r#"MACROBUTTON RunReport \* MERGEFORMAT"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::action_uncomputed_reason(r#"GOTOBUTTON TargetBookmark Jump Now \*Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::action_uncomputed_reason(r#"MACROBUTTON RunReport \*MERGEFORMAT"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::action_uncomputed_reason(r#"MACROBUTTON RunReport Run \* Upper Again"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_action_diagnostics_accept_unquoted_multi_token_print_group_code() {
    assert_eq!(
        super::action_uncomputed_reason(r#"PRINT \p ReportBox 0 0 moveto \* MERGEFORMAT"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::action_uncomputed_reason(r#"PRINT \pReportBox compact moveto"#),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_advance() {
    assert_eq!(
        super::display_uncomputed_reason(r"ADVANCE \r 2 \d4 \* MERGEFORMAT"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"ADVANCE \z 2"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_reject_malformed_symbol() {
    assert_eq!(
        super::display_uncomputed_reason(r"SYMBOL 65 \f Wingdings"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"SYMBOL 0x03BB \u \f Times New Roman \* Upper"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r#"SYMBOL 65 \f "Wingdings"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_displacement() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \d \fo10 \li(Title)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \d \fo10 \li(Title"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \d \fo10(\q)"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \d \ba2(\f(1,2))"),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_script() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \s\ai4(Above)\di3(Below)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \s\ai4(Above"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \s\up8(\q)"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \s\up8(\f(1,2))"),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_fraction() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \f(1,2)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \f(1)"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \f(1,\f(2,3))"),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_radical() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \r(3,27)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \r()"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_list() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \l(A,B)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \l()"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_overstrike() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \o \ac(A,/)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \o()"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_box() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \x \to(A)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \x()"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \x \to(\f(5,8))"),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_bracket() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \b(Chapter)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \b()"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_bracket_options() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \b \bc\{ (Range)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \b \bc (Range)"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_array() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \a \al \co2 \vs3 \hs3(A,B,C,D)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \a \co0(A,B)"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_display_diagnostics_accept_valid_eq_integral() {
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \i \su \fcS(0,1,x)"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::display_uncomputed_reason(r"EQ \i(0,1)"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_compare_diagnostics_reject_malformed_operands() {
    assert_eq!(
        super::compare_uncomputed_reason(r#"COMPARE "98512" = "985*""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::compare_uncomputed_reason(r#"COMPARE "" = """#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::compare_uncomputed_reason(r#"COMPARE 1e309 > 0"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::compare_uncomputed_reason(r#"COMPARE \o = "Gold""#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_formula_diagnostics_reject_malformed_switches() {
    assert_eq!(
        super::formula_uncomputed_reason(r#"= CustomerTotal \# "0.00""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::formula_uncomputed_reason(r#"= 10.25 \* DollarText"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::formula_uncomputed_reason(r#"= 5 \# 0 units \* MERGEFORMAT"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::formula_uncomputed_reason(r#"= 1 \# "0.00"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_formula_diagnostics_reject_malformed_bodies() {
    assert_eq!(
        super::formula_uncomputed_reason(r#"= CustomerTotal \# "0.00""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::formula_uncomputed_reason("= CustomerTotal + TaxTotal"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::formula_uncomputed_reason("= 1 +"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::formula_uncomputed_reason("= (1 + 2"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::formula_uncomputed_reason("= 1e+"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_if_diagnostics_reject_malformed_operands() {
    assert_eq!(
        super::if_uncomputed_reason(r#"IF 1 = 1 "yes" "no""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::if_uncomputed_reason(r#"IF "" = "" "yes" "no""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::if_uncomputed_reason(r#"IF 1e309 = 1 "yes" "no""#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::if_uncomputed_reason(r#"IF \o = "Gold" "ship" "hold""#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_merge_control_diagnostics_reject_malformed_comparisons() {
    assert_eq!(
        super::merge_control_uncomputed_reason(r"NEXT \* MERGEFORMAT"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::merge_control_uncomputed_reason(r#"NEXTIF City = "Tokyo""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::merge_control_uncomputed_reason(r#"NEXTIF "" = """#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::merge_control_uncomputed_reason(r#"NEXTIF 1e309 = 1"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::merge_control_uncomputed_reason(r#"NEXTIF \o = "Tokyo""#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_quote_diagnostics_reject_malformed_tails() {
    assert_eq!(
        super::quote_uncomputed_reason(r#"QUOTE "Ready" \* Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::quote_uncomputed_reason(r#"QUOTE "Ready" \z"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_set_diagnostics_reject_malformed_names() {
    assert_eq!(
        super::set_uncomputed_reason(r#"SET ClientName "Acme" \* Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::set_uncomputed_reason(r#"SET ClientName Client 42"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::set_uncomputed_reason(r#"SET \r "Acme""#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::set_uncomputed_reason(r#"SET ClientName "Acme"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_sequence_diagnostics_reject_malformed_tails() {
    assert_eq!(
        super::sequence_uncomputed_reason(r"SEQ Figure \r -1"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::sequence_uncomputed_reason(r"SEQ Figure \s 1"),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::sequence_uncomputed_reason(r"SEQ Figure \x"),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_prompt_diagnostics_reject_malformed_syntax() {
    assert_eq!(
        super::prompt_uncomputed_reason(r#"FILLIN "Client?" \d Acme"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::prompt_uncomputed_reason(r#"ASK ClientCode "Client code?" \d "ac-42""#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::prompt_uncomputed_reason(r#"FILLIN \z \d Acme"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
    assert_eq!(
        super::prompt_uncomputed_reason(r#"ASK ClientCode \o \d ac-42"#),
        super::FieldEvaluationReason::UnsupportedSwitch
    );
}

#[cfg(not(feature = "docx"))]
#[test]
fn no_default_prompt_diagnostics_accept_unquoted_multi_token_prompt_text() {
    assert_eq!(
        super::prompt_uncomputed_reason(r#"FILLIN Client display prompt \d Acme Corp \* Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );
    assert_eq!(
        super::prompt_uncomputed_reason(r#"ASK ClientName Client name prompt \d Acme Corp"#),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[test]
fn opaque_field_diagnostics_reject_malformed_quoted_syntax() {
    for (kind, valid, valid_format, malformed, malformed_format, bad_format) in [
        (
            FieldKind::InsertedContent("INCLUDETEXT".to_string()),
            r#"INCLUDETEXT "chapter.docx""#,
            r#"INCLUDETEXT "chapter.docx" \* Upper"#,
            r#"INCLUDETEXT "chapter.docx"#,
            r#"INCLUDETEXT "chapter.docx" \*"#,
            r#"INCLUDETEXT "chapter.docx" \* BadFormat"#,
        ),
        (
            FieldKind::MailMerge("ADDRESSBLOCK".to_string()),
            r#"ADDRESSBLOCK \f "Dear""#,
            r#"ADDRESSBLOCK \* MERGEFORMAT"#,
            r#"ADDRESSBLOCK \f "Dear"#,
            r#"ADDRESSBLOCK \* \x"#,
            r#"ADDRESSBLOCK \* BadFormat"#,
        ),
        (
            FieldKind::ReferenceIndex("INDEX".to_string()),
            r#"INDEX \c "2""#,
            r#"INDEX \c "2" \* Lower"#,
            r#"INDEX \c "2"#,
            r#"INDEX \c "2" \*"#,
            r#"INDEX \c "2" \* BadFormat"#,
        ),
        (
            FieldKind::Compatibility("PRIVATE".to_string()),
            r#"PRIVATE "payload""#,
            r#"PRIVATE payload \* CHARFORMAT"#,
            r#"PRIVATE "payload"#,
            r#"PRIVATE payload \* "Upper""#,
            r#"PRIVATE payload \* BadFormat"#,
        ),
    ] {
        let valid_field = Field {
            kind: kind.clone(),
            instruction: valid.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&valid_field),
            Some(super::FieldEvaluationReason::NoComputedResult)
        );
        let valid_format_field = Field {
            kind: kind.clone(),
            instruction: valid_format.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&valid_format_field),
            Some(super::FieldEvaluationReason::NoComputedResult)
        );
        let malformed_field = Field {
            kind: kind.clone(),
            instruction: malformed.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&malformed_field),
            Some(super::FieldEvaluationReason::UnsupportedSwitch)
        );
        let malformed_format_field = Field {
            kind: kind.clone(),
            instruction: malformed_format.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&malformed_format_field),
            Some(super::FieldEvaluationReason::UnsupportedSwitch)
        );
        let bad_format_field = Field {
            kind,
            instruction: bad_format.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&bad_format_field),
            Some(super::FieldEvaluationReason::UnsupportedSwitch)
        );
    }
}

#[test]
fn barcode_and_form_field_diagnostics_reject_malformed_syntax() {
    for (kind, valid, valid_format, malformed, malformed_format, bad_format) in [
        (
            FieldKind::Barcode("DISPLAYBARCODE".to_string()),
            r#"DISPLAYBARCODE "12345" QR \q 3"#,
            r#"DISPLAYBARCODE "12345" QR \* Upper"#,
            r#"DISPLAYBARCODE "12345 QR"#,
            r#"DISPLAYBARCODE "12345" QR \*"#,
            r#"DISPLAYBARCODE "12345" QR \* BadFormat"#,
        ),
        (
            FieldKind::FormField("FORMTEXT".to_string()),
            "FORMTEXT",
            r#"FORMTEXT \* MERGEFORMAT"#,
            r#"FORMTEXT \x"#,
            r#"FORMTEXT \*"#,
            r#"FORMTEXT \* BadFormat"#,
        ),
    ] {
        let valid_field = Field {
            kind: kind.clone(),
            instruction: valid.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&valid_field),
            Some(super::FieldEvaluationReason::NoComputedResult)
        );
        let valid_format_field = Field {
            kind: kind.clone(),
            instruction: valid_format.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&valid_format_field),
            Some(super::FieldEvaluationReason::NoComputedResult)
        );
        let malformed_field = Field {
            kind: kind.clone(),
            instruction: malformed.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&malformed_field),
            Some(super::FieldEvaluationReason::UnsupportedSwitch)
        );
        let malformed_format_field = Field {
            kind: kind.clone(),
            instruction: malformed_format.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&malformed_format_field),
            Some(super::FieldEvaluationReason::UnsupportedSwitch)
        );
        let bad_format_field = Field {
            kind,
            instruction: bad_format.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&bad_format_field),
            Some(super::FieldEvaluationReason::UnsupportedSwitch)
        );
    }
    assert_eq!(
        super::form_field_uncomputed_reason(r#"FORMTEXT \*Upper"#),
        super::FieldEvaluationReason::NoComputedResult
    );

    let missing_quality_operand = Field {
        kind: FieldKind::Barcode("DISPLAYBARCODE".to_string()),
        instruction: r#"DISPLAYBARCODE "12345" QR \q"#.to_string(),
        ..Field::default()
    };
    assert_eq!(
        super::unsupported_field_reason(&missing_quality_operand),
        Some(super::FieldEvaluationReason::UnsupportedSwitch)
    );

    for instruction in [
        r#"DISPLAYBARCODE "12345" QR \h"#,
        r#"DISPLAYBARCODE "12345" QR \z"#,
        r#"DISPLAYBARCODE "12345" BADTYPE"#,
    ] {
        let field = Field {
            kind: FieldKind::Barcode("DISPLAYBARCODE".to_string()),
            instruction: instruction.to_string(),
            ..Field::default()
        };
        assert_eq!(
            super::unsupported_field_reason(&field),
            Some(super::FieldEvaluationReason::UnsupportedSwitch),
            "{instruction}"
        );
    }

    let valid_switches = Field {
        kind: FieldKind::Barcode("MERGEBARCODE".to_string()),
        instruction: r#"MERGEBARCODE Zip JPPOST \h 1440 \s 100 \r 1 \f 0x000000 \b FFFFFF \t \a"#
            .to_string(),
        ..Field::default()
    };
    assert_eq!(
        super::unsupported_field_reason(&valid_switches),
        Some(super::FieldEvaluationReason::NoComputedResult)
    );
    assert_eq!(
        super::barcode_uncomputed_reason(
            r#"MERGEBARCODE Zip JPPOST \h1440 \s100 \r1 \f0x000000 \bFFFFFF \t \a"#
        ),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[test]
fn supported_toc_bookmark_scope_rejects_duplicate_tc_filter() {
    assert!(super::supported_toc_bookmark_scope(r"TOC \f m \f x").is_none());
}

#[test]
fn supported_toc_bookmark_scope_rejects_unbalanced_outline_range_quotes() {
    assert!(super::supported_toc_bookmark_scope(r#"TOC \o "1-2"#).is_none());
    assert!(super::supported_toc_bookmark_scope(r#"TOC \o "1-2" \l "2-3"#).is_none());
}

#[cfg(not(feature = "docx"))]
#[test]
fn supported_toc_bookmark_scope_accepts_unquoted_multi_token_custom_style_switch() {
    assert_eq!(
        super::toc_uncomputed_reason(r#"TOC \o "1-1" \t Custom Heading,2 \* Upper"#, None),
        super::FieldEvaluationReason::NoComputedResult
    );
}

#[test]
fn model_fields_coalesce_contiguous_result_runs() {
    let blocks = vec![Block::Paragraph(Paragraph {
        runs: vec![
            Run {
                text: "7".to_string(),
                field: FieldRole::Simple {
                    instruction: " PAGE ".to_string(),
                },
                ..Run::default()
            },
            Run {
                text: " of ".to_string(),
                field: FieldRole::Simple {
                    instruction: "PAGE".to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "tail".to_string(),
                ..Run::default()
            },
            Run {
                text: "site".to_string(),
                field: FieldRole::Hyperlink {
                    url: "https://example.com".to_string(),
                },
                ..Run::default()
            },
        ],
        ..Paragraph::default()
    })];

    let fields = fields_for_model(&blocks);

    assert_eq!(fields.len(), 2);
    assert_eq!(fields[0].kind, FieldKind::Page);
    assert_eq!(fields[0].instruction, "PAGE");
    assert_eq!(fields[0].result, "7 of ");
    assert_eq!(fields[1].kind, FieldKind::Hyperlink);
    assert_eq!(fields[1].instruction, r#"HYPERLINK "https://example.com""#);
    assert_eq!(fields[1].result, "site");

    let inventory = super::feature_inventory_for_model(&blocks);
    assert_eq!(inventory.fields, 2);
    assert_eq!(inventory.hyperlinks, 1);
    assert_eq!(
        inventory.field_kinds,
        vec![
            super::FieldKindCount {
                kind: FieldKind::Page,
                count: 1,
            },
            super::FieldKindCount {
                kind: FieldKind::Hyperlink,
                count: 1,
            },
        ]
    );
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![super::FieldKindCount {
            kind: FieldKind::Page,
            count: 1,
        }]
    );
    assert_eq!(
        inventory.unsupported_field_reasons,
        vec![super::FieldEvaluationReasonCount {
            reason: super::FieldEvaluationReason::NoComputedResult,
            count: 1,
        }]
    );
}

#[test]
fn model_inventory_preserves_explicit_unsupported_reason_for_supported_syntax() {
    let blocks = vec![Block::Paragraph(Paragraph {
        runs: vec![Run {
            text: "site".to_string(),
            field: FieldRole::Hyperlink {
                url: "https://example.com".to_string(),
            },
            field_unsupported_reason: Some(FieldUnsupportedReason::UnsupportedSwitch),
            ..Run::default()
        }],
        ..Paragraph::default()
    })];

    let inventory = super::feature_inventory_for_model(&blocks);

    assert_eq!(inventory.fields, 1);
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![super::FieldKindCount {
            kind: FieldKind::Hyperlink,
            count: 1,
        }]
    );
    assert_eq!(
        inventory.unsupported_field_reasons,
        vec![super::FieldEvaluationReasonCount {
            reason: super::FieldEvaluationReason::UnsupportedSwitch,
            count: 1,
        }]
    );
}

#[cfg(feature = "docx")]
#[test]
fn model_inventory_recognizes_owned_context_free_computed_fields() {
    let blocks = vec![Block::Paragraph(Paragraph {
        runs: vec![
            Run {
                text: "Ready".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"QUOTE "Ready""#.to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "\u{2022}".to_string(),
                field: FieldRole::Simple {
                    instruction: r"SYMBOL 183 \f Symbol".to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "Ready".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"IF 2 > 1 "Ready" "Held""#.to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "1".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"COMPARE "A*" = "AB""#.to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "2.50".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"= 10 / 4 \# "0.00""#.to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "Acme".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"FILLIN "Client?" \d "Acme""#.to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "1/2".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"EQ \f(1,2)"#.to_string(),
                },
                ..Run::default()
            },
            Run {
                text: String::new(),
                field: FieldRole::Simple {
                    instruction: r#"ADVANCE \r2"#.to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "cached quote".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"QUOTE "broken"#.to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::UnsupportedSwitch),
                ..Run::default()
            },
            Run {
                text: "cached symbol".to_string(),
                field: FieldRole::Simple {
                    instruction: r"SYMBOL 66 \f Wingdings".to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::UnsupportedSwitch),
                ..Run::default()
            },
            Run {
                text: "cached bookmark IF".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"IF Gate = "Ready" "yes" "no""#.to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::NoComputedResult),
                ..Run::default()
            },
            Run {
                text: "cached nonfinite compare".to_string(),
                field: FieldRole::Simple {
                    instruction: "COMPARE 1e309 > 0".to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::UnsupportedSwitch),
                ..Run::default()
            },
            Run {
                text: "cached bookmark formula".to_string(),
                field: FieldRole::Simple {
                    instruction: "= Amount + 1".to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::NoComputedResult),
                ..Run::default()
            },
            Run {
                text: "cached DEFINED formula".to_string(),
                field: FieldRole::Simple {
                    instruction: "= DEFINED(Known)".to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::NoComputedResult),
                ..Run::default()
            },
            Run {
                text: "cached default-less FILLIN".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"FILLIN "Client?""#.to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::NoComputedResult),
                ..Run::default()
            },
            Run {
                text: "cached stateful ASK".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"ASK ClientCode "Client code?" \d "ac-42""#.to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::NoComputedResult),
                ..Run::default()
            },
            Run {
                text: "cached malformed EQ".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"EQ \f(1,"#.to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::UnsupportedSwitch),
                ..Run::default()
            },
            Run {
                text: "cached unsupported ADVANCE".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"ADVANCE \z 2"#.to_string(),
                },
                field_unsupported_reason: Some(FieldUnsupportedReason::UnsupportedSwitch),
                ..Run::default()
            },
        ],
        ..Paragraph::default()
    })];

    let inventory = super::feature_inventory_for_model(&blocks);

    assert_eq!(inventory.fields, 18);
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![
            super::FieldKindCount {
                kind: FieldKind::Dynamic("QUOTE".to_string()),
                count: 1,
            },
            super::FieldKindCount {
                kind: FieldKind::Display("SYMBOL".to_string()),
                count: 1,
            },
            super::FieldKindCount {
                kind: FieldKind::Dynamic("IF".to_string()),
                count: 1,
            },
            super::FieldKindCount {
                kind: FieldKind::Dynamic("COMPARE".to_string()),
                count: 1,
            },
            super::FieldKindCount {
                kind: FieldKind::Dynamic("=".to_string()),
                count: 2,
            },
            super::FieldKindCount {
                kind: FieldKind::Dynamic("FILLIN".to_string()),
                count: 1,
            },
            super::FieldKindCount {
                kind: FieldKind::Dynamic("ASK".to_string()),
                count: 1,
            },
            super::FieldKindCount {
                kind: FieldKind::Display("EQ".to_string()),
                count: 1,
            },
            super::FieldKindCount {
                kind: FieldKind::Display("ADVANCE".to_string()),
                count: 1,
            },
        ]
    );
    assert_eq!(
        inventory.unsupported_field_reasons,
        vec![
            super::FieldEvaluationReasonCount {
                reason: super::FieldEvaluationReason::UnsupportedSwitch,
                count: 5,
            },
            super::FieldEvaluationReasonCount {
                reason: super::FieldEvaluationReason::NoComputedResult,
                count: 5,
            },
        ]
    );

    #[cfg(feature = "render")]
    {
        let render_inventory = super::render_inventory_for_model(&blocks);
        assert_eq!(
            render_inventory.unsupported_field_kinds,
            inventory.unsupported_field_kinds
        );
        assert_eq!(
            render_inventory.unsupported_field_reasons,
            inventory.unsupported_field_reasons
        );
    }
}

#[cfg(feature = "docx")]
#[test]
fn owned_document_info_fields_use_the_note_writer_syntax_boundary() {
    let field = |instruction: &str| Field {
        kind: FieldKind::DocumentInfo("DOCPROPERTY".to_string()),
        instruction: instruction.to_string(),
        ..Field::default()
    };

    for instruction in [
        r#"DOCPROPERTY Subject \* Upper"#,
        r#"DOCPROPERTY "Client Name" \* Caps"#,
        r#"TITLE \* Upper"#,
        r#"CREATEDATE \@ "yyyy-MM-dd""#,
    ] {
        assert!(
            super::supports_owned_computed_field_evaluation(&field(instruction)),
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
            !super::supports_owned_computed_field_evaluation(&field(instruction)),
            "{instruction}"
        );
    }
}

#[cfg(feature = "docx")]
#[test]
fn owned_revision_number_fields_use_the_note_writer_syntax_boundary() {
    let field = |instruction: &str| Field {
        kind: FieldKind::DocumentStructure("REVNUM".to_string()),
        instruction: instruction.to_string(),
        ..Field::default()
    };

    for instruction in ["REVNUM", r#"REVNUM \* Upper"#, r#"REVNUM \* Caps"#] {
        assert!(
            super::supports_owned_computed_field_evaluation(&field(instruction)),
            "{instruction}"
        );
    }
    for instruction in [r#"REVNUM \x"#, r#"REVNUM "broken"#, "SECTION"] {
        assert!(
            !super::supports_owned_computed_field_evaluation(&field(instruction)),
            "{instruction}"
        );
    }
}

#[cfg(feature = "render")]
#[test]
fn render_model_page_support_is_syntax_gated() {
    let blocks = vec![Block::Paragraph(Paragraph {
        runs: vec![
            Run {
                text: "7".to_string(),
                field: FieldRole::Simple {
                    instruction: " PAGE ".to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "bad".to_string(),
                field: FieldRole::Simple {
                    instruction: "PAGE \\x".to_string(),
                },
                ..Run::default()
            },
        ],
        ..Paragraph::default()
    })];

    let inventory = super::render_inventory_for_model(&blocks);

    assert_eq!(inventory.fields, 2);
    assert_eq!(
        inventory.field_kinds,
        vec![super::FieldKindCount {
            kind: FieldKind::Page,
            count: 2,
        }]
    );
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![super::FieldKindCount {
            kind: FieldKind::Page,
            count: 1,
        }]
    );
    assert_eq!(
        inventory.unsupported_field_reasons,
        vec![super::FieldEvaluationReasonCount {
            reason: super::FieldEvaluationReason::UnsupportedSwitch,
            count: 1,
        }]
    );
}

#[cfg(feature = "render")]
#[test]
fn render_model_inventory_preserves_explicit_unsupported_reason_for_supported_syntax() {
    let blocks = vec![Block::Paragraph(Paragraph {
        runs: vec![Run {
            text: "7".to_string(),
            field: FieldRole::Simple {
                instruction: "PAGE".to_string(),
            },
            field_unsupported_reason: Some(FieldUnsupportedReason::NoComputedResult),
            ..Run::default()
        }],
        ..Paragraph::default()
    })];

    let inventory = super::render_inventory_for_model(&blocks);

    assert_eq!(inventory.fields, 1);
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![super::FieldKindCount {
            kind: FieldKind::Page,
            count: 1,
        }]
    );
    assert_eq!(
        inventory.unsupported_field_reasons,
        vec![super::FieldEvaluationReasonCount {
            reason: super::FieldEvaluationReason::NoComputedResult,
            count: 1,
        }]
    );
}

#[test]
fn model_toc_scope_reasons_use_model_bookmarks() {
    let blocks = vec![Block::Paragraph(Paragraph {
        runs: vec![
            Run {
                text: "Scoped target".to_string(),
                bookmark: Some("ExistingScope".to_string()),
                ..Run::default()
            },
            Run {
                text: "cached existing scope toc".to_string(),
                field: FieldRole::Simple {
                    instruction: r"TOC \b ExistingScope".to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "cached missing scope toc".to_string(),
                field: FieldRole::Simple {
                    instruction: r"TOC \b MissingScope".to_string(),
                },
                ..Run::default()
            },
        ],
        ..Paragraph::default()
    })];

    let inventory = super::feature_inventory_for_model(&blocks);

    assert_eq!(inventory.fields, 2);
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![super::FieldKindCount {
            kind: FieldKind::Toc,
            count: 2,
        }]
    );
    assert_eq!(
        inventory.unsupported_field_reasons,
        vec![
            super::FieldEvaluationReasonCount {
                reason: super::FieldEvaluationReason::NoComputedResult,
                count: 1,
            },
            super::FieldEvaluationReasonCount {
                reason: super::FieldEvaluationReason::UnresolvedBookmark,
                count: 1,
            },
        ]
    );
}

#[cfg(feature = "render")]
#[test]
fn render_model_fields_coalesce_contiguous_result_runs() {
    let blocks = vec![Block::Paragraph(Paragraph {
        runs: vec![
            Run {
                text: "A".to_string(),
                field: FieldRole::Simple {
                    instruction: r#" TOC \o "1-3" "#.to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "B".to_string(),
                field: FieldRole::Simple {
                    instruction: r#"TOC \o "1-3""#.to_string(),
                },
                ..Run::default()
            },
        ],
        ..Paragraph::default()
    })];

    let inventory = super::render_inventory_for_model(&blocks);

    assert_eq!(inventory.fields, 1);
    assert_eq!(
        inventory.field_kinds,
        vec![super::FieldKindCount {
            kind: FieldKind::Toc,
            count: 1,
        }]
    );
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![super::FieldKindCount {
            kind: FieldKind::Toc,
            count: 1,
        }]
    );
}

#[cfg(feature = "render")]
#[test]
fn render_model_toc_scope_reasons_use_model_bookmarks() {
    let blocks = vec![Block::Paragraph(Paragraph {
        runs: vec![
            Run {
                text: "Scoped target".to_string(),
                bookmark: Some("ExistingScope".to_string()),
                ..Run::default()
            },
            Run {
                text: "cached existing scope toc".to_string(),
                field: FieldRole::Simple {
                    instruction: r"TOC \b ExistingScope".to_string(),
                },
                ..Run::default()
            },
            Run {
                text: "cached missing scope toc".to_string(),
                field: FieldRole::Simple {
                    instruction: r"TOC \b MissingScope".to_string(),
                },
                ..Run::default()
            },
        ],
        ..Paragraph::default()
    })];

    let inventory = super::render_inventory_for_model(&blocks);

    assert_eq!(inventory.fields, 2);
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![super::FieldKindCount {
            kind: FieldKind::Toc,
            count: 2,
        }]
    );
    assert_eq!(
        inventory.unsupported_field_reasons,
        vec![
            super::FieldEvaluationReasonCount {
                reason: super::FieldEvaluationReason::NoComputedResult,
                count: 1,
            },
            super::FieldEvaluationReasonCount {
                reason: super::FieldEvaluationReason::UnresolvedBookmark,
                count: 1,
            },
        ]
    );
}

#[test]
fn unsupported_render_features_include_unsupported_field_evaluation() {
    assert!(!super::FeatureInventory::default().has_unsupported_render_features());
    assert!(super::FeatureInventory {
        unsupported_field_kinds: vec![super::FieldKindCount {
            kind: FieldKind::Toc,
            count: 1,
        }],
        ..super::FeatureInventory::default()
    }
    .has_unsupported_render_features());
}

#[test]
fn flattened_legacy_doc_warning_requires_non_body_counts() {
    assert_eq!(
        super::legacy_doc_flattened_subdocuments_warning(0, 0, 0, 0, 0),
        None
    );

    assert_eq!(
        super::legacy_doc_flattened_subdocuments_warning(2, 3, 4, 5, 6),
        Some(super::DocumentWarning::LegacyDocFlattenedSubdocuments {
            footnotes: 2,
            headers_footers: 3,
            annotations: 4,
            endnotes: 5,
            text_boxes: 6,
        })
    );
}
