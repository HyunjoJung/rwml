use super::{
    action_field_syntax, advance_field_syntax, barcode_field_syntax, compare_field_syntax,
    direct_ref_field_syntax, eq_enclosed_operand, eq_fraction_operands, eq_list_operands,
    eq_numeric_prefix_option, eq_parenthesized_operand, eq_prefix_switch_tail, eq_radical_operands,
    hyperlink_field_target, if_field_syntax, legacy_form_field_syntax, merge_control_field_syntax,
    merge_field_name, merge_field_syntax, normalized_field_instruction, note_ref_field_syntax,
    opaque_field_syntax, page_ref_field_syntax, ref_field_syntax, style_ref_field_syntax,
    symbol_field_syntax, toc_field_syntax, FieldNumberFormat, FieldTextFormat, StyleRefResult,
    TocSequenceFilter, TocTcFilter,
};

#[test]
fn action_field_syntax_accepts_computed_and_target_only_forms() {
    assert!(action_field_syntax(r#"GOTOBUTTON TargetBookmark "Jump Now""#).is_some());
    assert!(action_field_syntax(r#"PRINT \p ReportBox "0 0 moveto""#).is_some());
    assert!(action_field_syntax(r#"MACROBUTTON RunReport \* MERGEFORMAT"#).is_some());
    assert!(action_field_syntax(r#"MACROBUTTON RunReport Run \* Upper Again"#).is_none());
}

#[test]
fn dynamic_control_wrapper_syntax_accepts_shared_comparison_forms() {
    assert!(compare_field_syntax(
        r#"COMPARE CustomerTier="Gold" \* MERGEFORMAT"#
    ));
    assert!(if_field_syntax(r#"IF 1 = 1 "ship" "hold" \* Upper"#));
    assert!(merge_control_field_syntax(
        r#"NEXTIF City = "Tokyo" \* CHARFORMAT"#
    ));
    assert!(merge_control_field_syntax(r#"NEXT \* MERGEFORMAT"#));
    assert!(!compare_field_syntax(r#"COMPARE \o = "Gold""#));
    assert!(!if_field_syntax(r#"IF 1 = 1 "ship" \* Upper Again"#));
    assert!(!merge_control_field_syntax(r#"NEXTIF 1e309 = 1"#));
}

#[test]
fn opaque_field_syntax_accepts_literal_payloads_and_format_tails() {
    fn inserted_kind(kind: &str) -> bool {
        kind.eq_ignore_ascii_case("INCLUDETEXT")
    }

    assert!(opaque_field_syntax(
        r#"INCLUDETEXT "chapter.docx" \* Upper"#,
        inserted_kind
    ));
    assert!(opaque_field_syntax(
        r#"INCLUDETEXT "chapter.docx" \* MERGEFORMAT"#,
        inserted_kind
    ));
    assert!(!opaque_field_syntax(
        r#"INCLUDETEXT "chapter.docx" \* BadFormat"#,
        inserted_kind
    ));
    assert!(!opaque_field_syntax(
        r#"INCLUDETEXT "chapter.docx"#,
        inserted_kind
    ));
    assert!(!opaque_field_syntax(
        r#"LINK "chapter.docx""#,
        inserted_kind
    ));
}

#[test]
fn legacy_form_field_syntax_accepts_text_format_tails() {
    let form = legacy_form_field_syntax(r#"FORMDROPDOWN \* Upper"#).unwrap();
    assert_eq!(form.kind, "FORMDROPDOWN");
    assert_eq!(form.text_format, Some(FieldTextFormat::Upper));
    let compact = legacy_form_field_syntax(r#"FORMTEXT \*Upper"#).unwrap();
    assert_eq!(compact.kind, "FORMTEXT");
    assert_eq!(compact.text_format, Some(FieldTextFormat::Upper));
    assert!(legacy_form_field_syntax(r#"FORMTEXT \* MERGEFORMAT"#).is_some());
    assert!(legacy_form_field_syntax(r#"FORMCHECKBOX"#).is_some());
    assert!(legacy_form_field_syntax(r#"FORMTEXT \x"#).is_none());
    assert!(legacy_form_field_syntax(r#"FORMTEXT \* BadFormat"#).is_none());
    assert!(legacy_form_field_syntax("FORMFIELD").is_none());
}

#[test]
fn style_ref_field_syntax_accepts_compact_number_switches() {
    let compact = style_ref_field_syntax(r#"STYLEREF NumberedTarget \n\t"#)
        .expect("valid compact numbered style ref syntax");
    assert_eq!(compact.style_identifier, "NumberedTarget");
    assert_eq!(compact.result, StyleRefResult::ParagraphNumber);
    assert!(compact.suppress_non_numeric);

    let compact_context = style_ref_field_syntax(r#"STYLEREF NumberedTarget \t\w"#)
        .expect("valid compact full-context style ref syntax");
    assert_eq!(compact_context.result, StyleRefResult::FullContextNumber);
    assert!(compact_context.suppress_non_numeric);

    let switch_first = style_ref_field_syntax(r#"STYLEREF \p "Heading 1""#)
        .expect("valid switch-first relative style ref syntax");
    assert_eq!(switch_first.style_identifier, "Heading 1");
    assert_eq!(switch_first.result, StyleRefResult::RelativePosition);
    assert!(!switch_first.suppress_non_numeric);

    assert!(style_ref_field_syntax(r#"STYLEREF NumberedTarget \n\r"#).is_none());
    assert!(style_ref_field_syntax(r#"STYLEREF NumberedTarget \t\t"#).is_none());
    assert!(style_ref_field_syntax(r#"STYLEREF NumberedTarget \p\t"#).is_none());
    assert!(style_ref_field_syntax(r#"STYLEREF NumberedTarget \x"#).is_none());
}

#[test]
fn page_ref_field_syntax_accepts_target_relative_and_format_tail() {
    let page_ref = page_ref_field_syntax(r#"PAGEREF Figure1 \h \p \* Arabic \* Upper"#)
        .expect("valid page ref syntax");
    assert_eq!(page_ref.target, "Figure1");
    assert_eq!(page_ref.number_format, Some(FieldNumberFormat::Arabic));
    assert_eq!(page_ref.text_format, Some(FieldTextFormat::Upper));
    assert!(page_ref.relative);
    let compact =
        page_ref_field_syntax(r#"PAGEREF Figure1 \h\p"#).expect("valid compact page ref syntax");
    assert_eq!(compact.target, "Figure1");
    assert!(compact.relative);
    assert!(page_ref_field_syntax(r#"PAGEREF Figure1 \* ArAbIc"#).is_some());
    assert!(page_ref_field_syntax(r#"PAGEREF Figure1 \p \p"#).is_none());
    assert!(page_ref_field_syntax(r#"PAGEREF Figure1 \p\p"#).is_none());
    assert!(page_ref_field_syntax(r#"PAGEREF \p Figure1"#).is_none());
    assert!(page_ref_field_syntax(r#"PAGEREF "Figure List""#).is_none());
    assert!(page_ref_field_syntax(r#"PAGEREF Figure1 \x"#).is_none());
}

#[test]
fn note_ref_field_syntax_accepts_target_relative_and_format_tail() {
    let note_ref = note_ref_field_syntax(r#"NOTEREF FootOne \f \* OrdText \* Upper"#)
        .expect("valid note ref syntax");
    assert_eq!(note_ref.target, "FootOne");
    assert_eq!(note_ref.number_format, Some(FieldNumberFormat::OrdText));
    assert_eq!(note_ref.text_format, Some(FieldTextFormat::Upper));
    assert!(!note_ref.relative);

    let relative = note_ref_field_syntax(r#"NOTEREF LaterNote \p \* Upper"#)
        .expect("valid relative note ref syntax");
    assert_eq!(relative.target, "LaterNote");
    assert_eq!(relative.text_format, Some(FieldTextFormat::Upper));
    assert!(relative.relative);

    let compact =
        note_ref_field_syntax(r#"NOTEREF FootOne \h\f"#).expect("valid compact note ref syntax");
    assert_eq!(compact.target, "FootOne");
    assert!(!compact.relative);
    let compact_relative = note_ref_field_syntax(r#"NOTEREF LaterNote \h\p"#)
        .expect("valid compact relative note ref syntax");
    assert_eq!(compact_relative.target, "LaterNote");
    assert!(compact_relative.relative);

    assert!(note_ref_field_syntax(r#"FTNREF FootOne \h"#).is_some());
    assert!(note_ref_field_syntax(r#"NOTEREF FootOne \p \p"#).is_none());
    assert!(note_ref_field_syntax(r#"NOTEREF FootOne \p\p"#).is_none());
    assert!(note_ref_field_syntax(r#"NOTEREF FootOne \f \f"#).is_none());
    assert!(note_ref_field_syntax(r#"NOTEREF FootOne \f\f"#).is_none());
    assert!(note_ref_field_syntax(r#"NOTEREF LaterNote \p \* roman"#).is_none());
    assert!(note_ref_field_syntax(r#"NOTEREF \p FootOne"#).is_none());
    assert!(note_ref_field_syntax(r#"NOTEREF "Foot One""#).is_none());
    assert!(note_ref_field_syntax(r#"NOTEREF FootOne \x"#).is_none());
}

#[test]
fn ref_field_syntax_accepts_explicit_and_direct_bookmark_forms() {
    let note_ref =
        ref_field_syntax(r#"REF FootOne \f \* roman \* Upper"#).expect("valid note REF syntax");
    assert_eq!(note_ref.target, "FootOne");
    assert_eq!(note_ref.number_format, Some(FieldNumberFormat::RomanLower));
    assert_eq!(note_ref.text_format, Some(FieldTextFormat::Upper));
    assert!(note_ref.note_reference);
    assert!(!note_ref.sequence_separator);

    let direct = direct_ref_field_syntax(r#"Figure1 \p \* FirstCap"#)
        .expect("valid direct bookmark REF syntax");
    assert_eq!(direct.target, "Figure1");
    assert_eq!(direct.text_format, Some(FieldTextFormat::FirstCap));
    assert!(direct.relative);

    let compact_number =
        ref_field_syntax(r#"REF Figure1 \n\p"#).expect("valid compact numbered REF syntax");
    assert!(compact_number.paragraph_number);
    assert!(compact_number.relative);

    let compact_direct = direct_ref_field_syntax(r#"Figure1 \n\t"#)
        .expect("valid compact direct numbered REF syntax");
    assert!(compact_direct.paragraph_number);
    assert!(compact_direct.suppress_non_numeric);

    let sequence =
        ref_field_syntax(r#"REF Figure1 \d-"#).expect("valid compact sequence separator");
    assert_eq!(sequence.target, "Figure1");
    assert!(sequence.sequence_separator);
    assert_eq!(sequence.sequence_separator_value.as_deref(), Some("-"));

    let quoted_sequence =
        ref_field_syntax(r#"REF Figure1 \d "-""#).expect("valid quoted sequence separator");
    assert!(quoted_sequence.sequence_separator);
    assert_eq!(
        quoted_sequence.sequence_separator_value.as_deref(),
        Some("-")
    );

    assert!(direct_ref_field_syntax("REF Figure1").is_none());
    let numeric =
        ref_field_syntax(r#"REF Figure1 \* roman"#).expect("valid numeric REF format syntax");
    assert_eq!(numeric.number_format, Some(FieldNumberFormat::RomanLower));
    assert!(ref_field_syntax(r#"REF Figure1 \p \* roman"#).is_none());
    assert!(ref_field_syntax(r#"REF FootOne \f \p"#).is_none());
    assert!(ref_field_syntax(r#"REF Figure1 \t"#).is_none());
    assert!(ref_field_syntax(r#"REF \h Figure1"#).is_none());
    assert!(direct_ref_field_syntax(r#"\h Figure1"#).is_none());
    assert!(direct_ref_field_syntax(r#"Figure1 \d"-"#).is_none());
}

#[test]
fn toc_field_syntax_accepts_table_of_contents_forms() {
    let scoped = toc_field_syntax(r#"TOC \b ChapterList \o "1-2" \t "Custom Heading,3" \* Upper"#)
        .expect("valid scoped TOC syntax");
    assert_eq!(scoped.bookmark.as_deref(), Some("ChapterList"));
    assert_eq!((scoped.start, scoped.end), (1, 2));
    assert_eq!(scoped.custom_styles[0].name, "Custom Heading");
    assert_eq!(scoped.custom_styles[0].level, 3);
    assert_eq!(scoped.text_format, Some(FieldTextFormat::Upper));

    let tc = toc_field_syntax(r#"TOC \f A \l 2-3"#).expect("valid TC TOC syntax");
    assert_eq!(tc.tc_filter, Some(TocTcFilter::EntryType("A".to_string())));
    assert_eq!(tc.tc_level_range, Some((2, 3)));
    assert!(!tc.include_standard);

    let sequence = toc_field_syntax(r#"TOC \c Figure \p """#).expect("valid sequence TOC syntax");
    assert_eq!(
        sequence.sequence_filter,
        Some(TocSequenceFilter::FullCaption("Figure".to_string()))
    );

    assert!(toc_field_syntax(r#"TOC \f A \f B"#).is_none());
    assert!(toc_field_syntax(r#"TOC \o "1-2"#).is_none());
    assert!(toc_field_syntax(r#"TOC \b "Chapter List""#).is_none());
}

#[test]
fn display_field_syntax_accepts_advance_and_symbol_forms() {
    assert!(advance_field_syntax(r#"ADVANCE \r 2 \d4 \* MERGEFORMAT"#));
    assert!(advance_field_syntax(r#"ADVANCE \r"2" \* Upper"#));
    assert!(!advance_field_syntax(r#"ADVANCE \z 2"#));
    assert!(!advance_field_syntax(r#"ADVANCE \r "2"#));

    let symbol = symbol_field_syntax(r#"SYMBOL 0x0063 \u \f "Symbol" \s12 \* Upper"#)
        .expect("valid symbol syntax");
    assert_eq!(symbol.code, 0x0063);
    assert!(symbol.unicode);
    assert_eq!(symbol.font.as_deref(), Some("Symbol"));
    assert_eq!(symbol.text_format, Some(FieldTextFormat::Upper));

    assert!(symbol_field_syntax(r#"SYMBOL "65""#).is_some());
    assert!(symbol_field_syntax(r#"SYMBOL 65 \f"Symbol"#).is_none());
    assert!(symbol_field_syntax(r#"SYMBOL 65 \s "12"#).is_none());
    assert!(symbol_field_syntax(r#"SYMBOL 65 \j"#).is_none());
}

#[test]
fn eq_scanners_handle_nested_quotes_and_prefix_options() {
    assert_eq!(
        eq_prefix_switch_tail(r"\li(Title)", r"\li"),
        Some("(Title)")
    );
    assert_eq!(eq_prefix_switch_tail(r"\left", r"\li"), None);

    let (points, rest) = eq_numeric_prefix_option(r"\fo10.5(A)", r"\fo").unwrap();
    assert_eq!(points, 10.5);
    assert_eq!(rest, "(A)");
    assert!(eq_numeric_prefix_option(r"\foe10(A)", r"\fo").is_none());

    assert_eq!(
        eq_parenthesized_operand(r#"(A,\f(1,2),"B,C")tail"#),
        Some((r#"A,\f(1,2),"B,C""#, "tail"))
    );
    assert_eq!(
        eq_enclosed_operand(r#"(A,\f(1,2),"B,C")"#),
        Some(r#"A,\f(1,2),"B,C""#)
    );
    assert!(eq_enclosed_operand(r#"(A) tail"#).is_none());

    assert_eq!(
        eq_fraction_operands(r#"A,\f(1,2)"#),
        Some(("A", r"\f(1,2)"))
    );
    assert_eq!(eq_radical_operands(r#"3,27"#), Some(("3", Some("27"))));
    assert_eq!(eq_radical_operands("27"), Some(("27", None)));
    assert_eq!(eq_list_operands(r#"A,"B,C",\f(1,2)"#).unwrap().len(), 3);
    assert!(eq_list_operands(r#"A,"B,C"#).is_none());
}

#[test]
fn barcode_field_syntax_accepts_known_switches_and_rejects_malformed_forms() {
    assert!(barcode_field_syntax(r#"DISPLAYBARCODE "12345" QR \q H"#));
    assert!(barcode_field_syntax(r#"DISPLAYBARCODE "12345" QR \qH"#));
    assert!(barcode_field_syntax(
        r#"MERGEBARCODE Zip JPPOST \h1440 \s100 \r1 \f0x000000 \bFFFFFF \t \a"#
    ));
    assert!(barcode_field_syntax(r#"BARCODE "9781234567890""#));
    assert!(!barcode_field_syntax(r#"DISPLAYBARCODE "12345" QR \h"#));
    assert!(!barcode_field_syntax(r#"DISPLAYBARCODE "12345" QR \z"#));
    assert!(!barcode_field_syntax(r#"DISPLAYBARCODE "12345" BADTYPE"#));
    assert!(!barcode_field_syntax(r#"DISPLAYBARCODE "12345" QR \s 1"#));
}

#[test]
fn hyperlink_field_target_accepts_target_and_anchor_forms() {
    assert_eq!(
        hyperlink_field_target(r#" HYPERLINK "https://example.com" \o "tip" "#).as_deref(),
        Some("https://example.com")
    );
    assert_eq!(
        hyperlink_field_target(
            r#"HYPERLINK "https://example.com" \o Client portal tooltip \t NewWindow"#
        )
        .as_deref(),
        Some("https://example.com")
    );
    assert_eq!(
        hyperlink_field_target(r#"HYPERLINK "https://example.com" \m \n \o "tip" \t NewWindow"#)
            .as_deref(),
        Some("https://example.com")
    );
    assert_eq!(
        hyperlink_field_target(r#"HYPERLINK \l "AnchorName""#).as_deref(),
        Some("AnchorName")
    );
    assert!(hyperlink_field_target(r#"HYPERLINK "https://example.com" extra"#).is_none());
    assert!(hyperlink_field_target(r#"HYPERLINK "https://example.com" \x bad"#).is_none());
    assert!(hyperlink_field_target(r#"HYPERLINK "https://example.com" \n "extra""#).is_none());
    assert!(hyperlink_field_target(r#"HYPERLINK \o "tip""#).is_none());
    assert!(hyperlink_field_target(r#"HYPERLINKBASE "https://example.com""#).is_none());
}

#[test]
fn merge_field_name_accepts_quoted_and_unquoted_names() {
    assert_eq!(
        merge_field_name(r#"MERGEFIELD ClientName \* MERGEFORMAT"#).as_deref(),
        Some("ClientName")
    );
    assert_eq!(
        merge_field_name(r#"MERGEFIELD "Client Name" \* MERGEFORMAT"#).as_deref(),
        Some("Client Name")
    );
    assert_eq!(
        merge_field_name(r#"MERGEFIELD Client Name \* MERGEFORMAT"#).as_deref(),
        Some("Client Name")
    );
    assert_eq!(
        merge_field_name(r#"MERGEFIELD Client Name"#).as_deref(),
        Some("Client Name")
    );
    assert!(merge_field_name(r#"MERGEFIELD \* MERGEFORMAT ClientName"#).is_none());
    assert!(merge_field_name(r#"MERGEFIELD "Client Name"#).is_none());
    assert!(merge_field_name(r#"MERGEFIELD "Client"Name""#).is_none());
}

#[test]
fn merge_field_syntax_validates_common_switch_tails() {
    assert!(merge_field_syntax(
        r#"MERGEFIELD ClientName \b "Before " \f " After" \* MERGEFORMAT"#
    ));
    assert!(merge_field_syntax(
        r#"MERGEFIELD Client Name \f suffix text"#
    ));
    assert!(merge_field_syntax(
        r#"MERGEFIELD ClientName \bPrefix \fSuffix"#
    ));
    assert!(!merge_field_syntax(r#"MERGEFIELD ClientName \b"#));
    assert!(!merge_field_syntax(r#"MERGEFIELD ClientName \x"#));
    assert!(!merge_field_syntax(
        r#"MERGEFIELD ClientName \b "Before " trailing"#
    ));
}

#[test]
fn normalized_field_instruction_preserves_quoted_whitespace() {
    assert_eq!(
        normalized_field_instruction(r#" DOCPROPERTY   "Client Name"   \*  MERGEFORMAT "#),
        r#"DOCPROPERTY "Client Name" \* MERGEFORMAT"#
    );
    assert_eq!(
        normalized_field_instruction(r#"TITLE   "Unclosed value   tail"#),
        r#"TITLE "Unclosed value   tail"#
    );
}
