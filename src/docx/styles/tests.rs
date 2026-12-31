use super::*;

#[test]
fn heading_from_style_id_name_and_outline() {
    let xml = r#"<w:styles>
        <w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="heading 1"/></w:style>
        <w:style w:type="paragraph" w:styleId="KrTitle"><w:name w:val="제목 2"/></w:style>
        <w:style w:type="paragraph" w:styleId="CustomH"><w:name w:val="MyStyle"/>
            <w:pPr><w:outlineLvl w:val=" 2 "/></w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Normal"><w:name w:val="Normal"/></w:style>
    </w:styles>"#;
    let s = parse(xml);
    assert_eq!(s.heading_level("Heading1"), Some(1));
    assert_eq!(s.heading_level("KrTitle"), Some(2)); // 제목 2
    assert_eq!(s.heading_level("CustomH"), Some(3)); // outlineLvl 2 → h3
    assert_eq!(s.heading_level("Normal"), None);
    assert_eq!(s.name("KrTitle"), Some("제목 2"));
}

#[test]
fn uses_single_alternate_content_branch() {
    let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
        <mc:AlternateContent>
            <mc:Choice Requires="w14">
                <w:style w:type="paragraph" w:styleId="ChoiceHeading"><w:name w:val="heading 1"/></w:style>
            </mc:Choice>
            <mc:Fallback>
                <w:style w:type="paragraph" w:styleId="FallbackHeading"><w:name w:val="heading 1"/></w:style>
            </mc:Fallback>
        </mc:AlternateContent>
    </w:styles>"#;
    let s = parse(xml);

    assert_eq!(s.heading_level("ChoiceHeading"), Some(1));
    assert_eq!(s.name("ChoiceHeading"), Some("heading 1"));
    assert_eq!(s.heading_level("FallbackHeading"), None);
    assert_eq!(s.name("FallbackHeading"), None);
}

#[test]
fn resolves_inherited_paragraph_direction_alignment_and_logical_indents() {
    let xml = r#"<w:styles>
        <w:docDefaults><w:pPrDefault><w:pPr><w:jc w:val="left"/></w:pPr></w:pPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:styleId="RtlBase">
            <w:pPr><w:bidi/><w:jc w:val="start"/><w:ind w:start="720" w:end="1440"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="RtlDerived"><w:basedOn w:val="RtlBase"/></w:style>
        <w:style w:type="paragraph" w:styleId="LtrOverride"><w:basedOn w:val="RtlBase"/>
            <w:pPr><w:bidi w:val="0"/><w:jc w:val="end"/></w:pPr>
        </w:style>
    </w:styles>"#;
    let styles = parse(xml);
    let defaults = styles.paragraph_props(None);
    let inherited = styles.paragraph_props(Some("RtlDerived"));
    let overridden = styles.paragraph_props(Some("LtrOverride"));

    assert_eq!(defaults.jc, Some(Jc::Left));
    assert_eq!(inherited.bidi, Some(true));
    assert_eq!(inherited.jc, Some(Jc::Start));
    assert_eq!(inherited.indent_start_pt, Some(36.0));
    assert_eq!(inherited.indent_end_pt, Some(72.0));
    assert_eq!(overridden.bidi, Some(false));
    assert_eq!(overridden.jc, Some(Jc::End));
}

#[test]
fn resolves_inherited_pagination_controls_and_explicit_off_values() {
    let xml = r#"<w:styles>
        <w:docDefaults><w:pPrDefault><w:pPr><w:widowControl/></w:pPr></w:pPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:styleId="KeepBase">
            <w:pPr><w:keepNext/><w:keepLines/><w:widowControl w:val="0"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="KeepDerived"><w:basedOn w:val="KeepBase"/>
            <w:pPr><w:keepLines w:val="off"/><w:widowControl/></w:pPr>
        </w:style>
    </w:styles>"#;
    let styles = parse(xml);
    let defaults = styles.paragraph_props(None);
    let base = styles.paragraph_props(Some("KeepBase"));
    let derived = styles.paragraph_props(Some("KeepDerived"));

    assert_eq!(defaults.widow_control, Some(true));
    assert_eq!(base.keep_next, Some(true));
    assert_eq!(base.keep_lines, Some(true));
    assert_eq!(base.widow_control, Some(false));
    assert_eq!(derived.keep_next, Some(true));
    assert_eq!(derived.keep_lines, Some(false));
    assert_eq!(derived.widow_control, Some(true));
}

#[test]
fn default_paragraph_style_applies_only_without_an_explicit_style() {
    let xml = r#"<w:styles>
        <w:docDefaults>
            <w:rPrDefault><w:rPr><w:i/></w:rPr></w:rPrDefault>
            <w:pPrDefault><w:pPr><w:spacing w:before="60"/></w:pPr></w:pPrDefault>
        </w:docDefaults>
        <w:style w:type="paragraph" w:default="1" w:styleId="OldDefault">
            <w:pPr><w:spacing w:before="120"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:default="off" w:styleId="DisabledDefault">
            <w:pPr><w:spacing w:before="180"/></w:pPr>
        </w:style>
        <w:style w:default="true" w:styleId="CurrentDefault">
            <w:pPr><w:spacing w:before="240"/><w:pageBreakBefore/></w:pPr>
            <w:rPr><w:b/></w:rPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="Explicit">
            <w:pPr><w:spacing w:before="360"/></w:pPr>
        </w:style>
    </w:styles>"#;
    let styles = parse(xml);

    let implicit = styles.paragraph_props(None);
    assert_eq!(implicit.layout.spacing().before_pt, Some(12.0));
    assert!(implicit.layout.page_break_before());

    let explicit = styles.paragraph_props(Some("Explicit"));
    assert_eq!(explicit.layout.spacing().before_pt, Some(18.0));
    assert!(!explicit.layout.page_break_before());

    let missing = styles.paragraph_props(Some("Missing"));
    assert_eq!(missing.layout.spacing().before_pt, Some(3.0));
    assert!(!missing.layout.page_break_before());

    let implicit_run = styles.resolved_run_props(None, None);
    assert!(implicit_run.bold.expect("default paragraph run property"));
    assert!(implicit_run.italic.expect("document run default"));
    let explicit_run = styles.resolved_run_props(Some("Explicit"), None);
    assert_eq!(explicit_run.bold, None);
    assert!(explicit_run.italic.expect("document run default"));
}

#[test]
fn resolves_paragraph_layout_only_from_paragraph_property_scope() {
    let xml = r#"<w:styles xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
        <w:docDefaults>
            <w:rPrDefault><w:rPr>
                <w:spacing w:before="120"/><w:ind w:firstLine="120"/>
                <w:shd w:val="clear" w:fill="112233"/><w:pageBreakBefore/>
            </w:rPr></w:rPrDefault>
            <w:pPrDefault><w:pPr><w:rPr>
                <w:spacing w:before="180"/><w:ind w:firstLine="180"/>
                <w:shd w:val="clear" w:fill="182838"/><w:pageBreakBefore/>
            </w:rPr></w:pPr></w:pPrDefault>
        </w:docDefaults>
        <w:style w:type="character" w:styleId="Character">
            <w:pPr><w:spacing w:before="240"/><w:ind w:firstLine="240"/>
                <w:shd w:val="clear" w:fill="223344"/><w:pageBreakBefore/>
            </w:pPr>
        </w:style>
        <w:style w:type="table" w:styleId="Table">
            <w:pPr><w:spacing w:before="360"/><w:ind w:firstLine="360"/>
                <w:shd w:val="clear" w:fill="334455"/><w:pageBreakBefore/>
            </w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="Paragraph">
            <w:rPr><w:spacing w:before="480"/><w:ind w:firstLine="480"/>
                <w:shd w:val="clear" w:fill="445566"/><w:pageBreakBefore/>
            </w:rPr>
            <w:pPr>
                <w:tcPr><w:spacing w:before="540"/><w:ind w:firstLine="540"/>
                    <w:shd w:val="clear" w:fill="556677"/><w:pageBreakBefore/>
                </w:tcPr>
                <w:numPr><w:spacing w:before="600"/><w:ind w:firstLine="600"/>
                    <w:shd w:val="clear" w:fill="667788"/><w:pageBreakBefore/>
                </w:numPr>
                <w:tabs>
                    <mc:AlternateContent>
                        <mc:Choice Requires="w14">
                            <w:tab w:val="right" w:pos="720"/>
                            <w:spacing w:before="720"/><w:ind w:firstLine="720"/>
                            <w:shd w:val="clear" w:fill="8899AA"/><w:pageBreakBefore/>
                        </mc:Choice>
                        <mc:Fallback><w:tab w:val="left" w:pos="1440"/></mc:Fallback>
                    </mc:AlternateContent>
                </w:tabs>
            </w:pPr>
        </w:style>
        <w:style w:type="table" w:styleId="ConditionalTable">
            <w:tblStylePr w:type="firstRow"><w:pPr>
                <w:spacing w:before="660"/><w:ind w:firstLine="660"/>
                <w:shd w:val="clear" w:fill="778899"/><w:pageBreakBefore/>
            </w:pPr></w:tblStylePr>
        </w:style>
    </w:styles>"#;
    let styles = parse(xml);

    for props in [
        styles.paragraph_props(None),
        styles.paragraph_props(Some("Character")),
        styles.paragraph_props(Some("Table")),
        styles.paragraph_props(Some("Paragraph")),
        styles.paragraph_props(Some("ConditionalTable")),
    ] {
        let mut indent = Indent::default();
        props.layout.apply_indent(&mut indent);
        assert_eq!(props.layout.spacing(), Spacing::default());
        assert_eq!(indent.first_line_pt, None);
        assert_eq!(indent.hanging_pt, None);
        assert_eq!(props.layout.shading(), None);
        assert!(!props.layout.page_break_before());
    }
    assert_eq!(
        styles.paragraph_props(Some("Paragraph")).tab_stops,
        vec![TabStop {
            position_pt: 36.0,
            alignment: TabAlignment::Right,
            leader: TabLeader::None,
        }]
    );
}

#[test]
fn paragraph_layout_suppresses_unrepresented_nearer_values() {
    let xml = r#"<w:styles>
        <w:style w:type="paragraph" w:styleId="Base"><w:pPr>
            <w:spacing w:before="120" w:after="240" w:line="360"/>
            <w:ind w:firstLine="200"/>
            <w:shd w:val="clear" w:fill="112233"/>
            <w:pageBreakBefore/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Automatic"><w:basedOn w:val="Base"/><w:pPr>
            <w:spacing w:beforeAutospacing="1" w:afterAutospacing="true"
                       w:line="360" w:lineRule="atLeast"/>
            <w:ind w:hangingChars="100"/>
            <w:shd w:val="nil" w:fill="445566"/>
            <w:pageBreakBefore w:val="false"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Malformed"><w:basedOn w:val="Base"/><w:pPr>
            <w:spacing w:before="-1" w:after="bad" w:line="NaN"/>
            <w:ind w:firstLine="-20"/>
            <w:shd w:val="clear" w:fill="auto"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="Both"><w:basedOn w:val="Base"/><w:pPr>
            <w:ind w:firstLine="320" w:hanging="440"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="InvalidToggle"><w:basedOn w:val="Base"/><w:pPr>
            <w:pageBreakBefore w:val="TRUE"/>
        </w:pPr></w:style>
    </w:styles>"#;
    let styles = parse(xml);

    for id in ["Automatic", "Malformed"] {
        let props = styles.paragraph_props(Some(id));
        let mut indent = Indent::default();
        props.layout.apply_indent(&mut indent);
        assert_eq!(props.layout.spacing(), Spacing::default(), "{id}");
        assert_eq!(indent.first_line_pt, None, "{id}");
        assert_eq!(indent.hanging_pt, None, "{id}");
        assert_eq!(props.layout.shading(), None, "{id}");
    }
    assert!(!styles
        .paragraph_props(Some("Automatic"))
        .layout
        .page_break_before());
    assert!(styles
        .paragraph_props(Some("Malformed"))
        .layout
        .page_break_before());

    let both = styles.paragraph_props(Some("Both"));
    let mut indent = Indent::default();
    both.layout.apply_indent(&mut indent);
    assert_eq!(indent.first_line_pt, None);
    assert_eq!(indent.hanging_pt, Some(22.0));
    assert!(!styles
        .paragraph_props(Some("InvalidToggle"))
        .layout
        .page_break_before());
}

#[test]
fn tab_stops_preserve_supported_leaders_and_bar_alignment() {
    let styles = parse(
        r#"<w:styles><w:style w:type="paragraph" w:styleId="Tabs"><w:pPr><w:tabs>
            <w:tab w:val="right" w:pos="1440" w:leader="dot"/>
            <w:tab w:val="bar" w:pos="2160"/>
            <w:tab w:val="decimal" w:pos="2880" w:leader="middleDot"/>
        </w:tabs></w:pPr></w:style></w:styles>"#,
    );

    assert_eq!(
        styles.paragraph_props(Some("Tabs")).tab_stops,
        vec![
            TabStop {
                position_pt: 72.0,
                alignment: TabAlignment::Right,
                leader: TabLeader::Dot,
            },
            TabStop {
                position_pt: 108.0,
                alignment: TabAlignment::Bar,
                leader: TabLeader::None,
            },
            TabStop {
                position_pt: 144.0,
                alignment: TabAlignment::Decimal,
                leader: TabLeader::MiddleDot,
            },
        ]
    );
}

#[test]
fn paragraph_layout_cascades_dependent_attributes_before_evaluation() {
    let xml = r#"<w:styles>
        <w:style w:type="paragraph" w:styleId="Automatic"><w:pPr>
            <w:spacing w:before="120" w:after="240"
                w:beforeAutospacing="1" w:afterAutospacing="true"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="AutomaticManual"><w:basedOn w:val="Automatic"/>
            <w:pPr><w:spacing w:before="480" w:after="600"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="AutomaticOff"><w:basedOn w:val="Automatic"/>
            <w:pPr><w:spacing w:beforeAutospacing="0" w:afterAutospacing="off"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="Exact"><w:pPr>
            <w:spacing w:line="360" w:lineRule="exact"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="ExactLine"><w:basedOn w:val="Exact"/>
            <w:pPr><w:spacing w:line="480"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="ExactAuto"><w:basedOn w:val="Exact"/>
            <w:pPr><w:spacing w:lineRule="auto"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="CharacterIndent"><w:pPr>
            <w:ind w:hangingChars="100"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="CharacterIndentTwips">
            <w:basedOn w:val="CharacterIndent"/>
            <w:pPr><w:ind w:firstLine="240"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="LineUnits"><w:pPr>
            <w:spacing w:before="120" w:after="240"
                w:beforeLines="100" w:afterLines="100"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="LineUnitsZero">
            <w:basedOn w:val="LineUnits"/>
            <w:pPr><w:spacing w:beforeLines="-0" w:afterLines="+0"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="StandaloneLineUnitsZero"><w:pPr>
            <w:spacing w:beforeLines="0" w:afterLines="0"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="FirstLineChars"><w:pPr>
            <w:ind w:firstLineChars="100"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="FirstLineCharsZero">
            <w:basedOn w:val="FirstLineChars"/>
            <w:pPr><w:ind w:firstLineChars="-0" w:firstLine="240"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="HangingChars"><w:pPr>
            <w:ind w:hangingChars="100"/>
        </w:pPr></w:style>
        <w:style w:type="paragraph" w:styleId="HangingCharsZero">
            <w:basedOn w:val="HangingChars"/>
            <w:pPr><w:ind w:hangingChars="+0" w:hanging="240"/></w:pPr>
        </w:style>
    </w:styles>"#;
    let styles = parse(xml);

    assert_eq!(
        styles
            .paragraph_props(Some("AutomaticManual"))
            .layout
            .spacing(),
        Spacing::default()
    );
    assert_eq!(
        styles
            .paragraph_props(Some("AutomaticOff"))
            .layout
            .spacing(),
        Spacing {
            before_pt: Some(6.0),
            after_pt: Some(12.0),
            line_pct: None,
        }
    );
    assert_eq!(
        styles
            .paragraph_props(Some("ExactLine"))
            .layout
            .spacing()
            .line_pct,
        Some(2.0)
    );
    assert_eq!(
        styles
            .paragraph_props(Some("ExactAuto"))
            .layout
            .spacing()
            .line_pct,
        Some(1.5)
    );
    assert_eq!(
        styles
            .paragraph_props(Some("LineUnitsZero"))
            .layout
            .spacing(),
        Spacing {
            before_pt: Some(6.0),
            after_pt: Some(12.0),
            line_pct: None,
        }
    );
    assert_eq!(
        styles
            .paragraph_props(Some("StandaloneLineUnitsZero"))
            .layout
            .spacing(),
        Spacing {
            before_pt: Some(0.0),
            after_pt: Some(0.0),
            line_pct: None,
        }
    );

    let mut indent = Indent::default();
    styles
        .paragraph_props(Some("CharacterIndentTwips"))
        .layout
        .apply_indent(&mut indent);
    assert_eq!(indent.first_line_pt, None);
    assert_eq!(indent.hanging_pt, None);

    let mut indent = Indent::default();
    styles
        .paragraph_props(Some("FirstLineCharsZero"))
        .layout
        .apply_indent(&mut indent);
    assert_eq!(indent.first_line_pt, Some(12.0));
    assert_eq!(indent.hanging_pt, None);

    let mut indent = Indent::default();
    styles
        .paragraph_props(Some("HangingCharsZero"))
        .layout
        .apply_indent(&mut indent);
    assert_eq!(indent.first_line_pt, None);
    assert_eq!(indent.hanging_pt, Some(12.0));
}

#[test]
fn paragraph_layout_on_off_lexical_forms_are_exact() {
    for (value, expected) in [
        ("1", true),
        ("true", true),
        ("on", true),
        ("0", false),
        ("false", false),
        ("off", false),
    ] {
        assert_eq!(strict_on_off(value), Some(expected), "{value}");
    }
    for value in ["TRUE", "False", "ON", " true", "true ", "\t0"] {
        assert_eq!(strict_on_off(value), None, "{value:?}");
    }
}

#[test]
fn paragraph_layout_rejects_non_schema_numeric_forms() {
    let xml = r#"<w:styles>
        <w:style w:type="paragraph" w:styleId="Extreme"><w:pPr>
            <w:spacing w:before="INF" w:after="3.4028235e38" w:line="1e-9999"/>
            <w:ind w:firstLine="1e999" w:hanging="-INF"/>
        </w:pPr></w:style>
    </w:styles>"#;
    let props = parse(xml).paragraph_props(Some("Extreme"));
    let mut indent = Indent::default();
    props.layout.apply_indent(&mut indent);

    assert_eq!(props.layout.spacing(), Spacing::default());
    assert_eq!(indent.first_line_pt, None);
    assert_eq!(indent.hanging_pt, None);
}

#[test]
fn paragraph_absolute_line_spacing_resolves_twips_after_style_cascade() {
    let styles = parse(
        r#"<w:styles>
            <w:style w:type="paragraph" w:styleId="Exact"><w:pPr>
                <w:spacing w:line="360" w:lineRule="exact"/>
            </w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="InheritedAtLeast">
                <w:basedOn w:val="Exact"/><w:pPr>
                    <w:spacing w:lineRule="atLeast"/>
                </w:pPr>
            </w:style>
            <w:style w:type="paragraph" w:styleId="DirectLineDefaultsAuto">
                <w:basedOn w:val="Exact"/><w:pPr>
                    <w:spacing w:line="480"/>
                </w:pPr>
            </w:style>
            <w:style w:type="paragraph" w:styleId="Malformed"><w:pPr>
                <w:spacing w:line="-20" w:lineRule="exact"/>
            </w:pPr></w:style>
        </w:styles>"#,
    );

    assert_eq!(
        styles
            .paragraph_props(Some("Exact"))
            .layout
            .line_spacing_hint(),
        Some(crate::model::LineSpacingHint::Exact(18.0))
    );
    assert_eq!(
        styles
            .paragraph_props(Some("InheritedAtLeast"))
            .layout
            .line_spacing_hint(),
        Some(crate::model::LineSpacingHint::AtLeast(18.0))
    );
    assert_eq!(
        styles
            .paragraph_props(Some("DirectLineDefaultsAuto"))
            .layout
            .line_spacing_hint(),
        None
    );
    assert_eq!(
        styles
            .paragraph_props(Some("Malformed"))
            .layout
            .line_spacing_hint(),
        None
    );
}

#[test]
fn paragraph_layout_cycles_are_root_local_and_deterministic() {
    let xml = r#"<w:styles>
        <w:style w:type="paragraph" w:styleId="TwoA"><w:basedOn w:val="TwoB"/>
            <w:pPr><w:spacing w:before="120"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="TwoB"><w:basedOn w:val="TwoA"/>
            <w:pPr><w:spacing w:before="240"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="ThreeA"><w:basedOn w:val="ThreeB"/>
            <w:pPr><w:ind w:firstLine="180"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="ThreeB"><w:basedOn w:val="ThreeC"/>
            <w:pPr><w:ind w:firstLine="300"/></w:pPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="ThreeC"><w:basedOn w:val="ThreeA"/>
            <w:pPr><w:ind w:firstLine="420"/></w:pPr>
        </w:style>
    </w:styles>"#;

    for _ in 0..16 {
        let styles = parse(xml);
        assert_eq!(
            styles
                .paragraph_props(Some("TwoA"))
                .layout
                .spacing()
                .before_pt,
            Some(6.0)
        );
        assert_eq!(
            styles
                .paragraph_props(Some("TwoB"))
                .layout
                .spacing()
                .before_pt,
            Some(12.0)
        );
        for (id, expected) in [("ThreeA", 9.0), ("ThreeB", 15.0), ("ThreeC", 21.0)] {
            let mut indent = Indent::default();
            styles
                .paragraph_props(Some(id))
                .layout
                .apply_indent(&mut indent);
            assert_eq!(indent.first_line_pt, Some(expected), "{id}");
        }
    }
}

#[test]
fn utf8_styles_xml_declarations_parse() {
    let document = r#"<w:styles>
        <w:style w:type="paragraph" w:styleId="Body">
            <w:name w:val="Body"/>
        </w:style>
    </w:styles>"#;

    for declaration in [
        r#"<?xml version="1.0"?>"#,
        r#"<?xml version="1.0" encoding="UTF-8"?>"#,
        r#"<?xml version="1.0" encoding="utf-8" standalone="yes"?>"#,
    ] {
        assert_eq!(
            parse(&format!("{declaration}{document}")).name("Body"),
            Some("Body"),
            "{declaration}"
        );
    }
}

#[test]
fn malformed_styles_xml_fails_empty() {
    let prefix = r#"<w:styles>
        <w:docDefaults><w:pPrDefault><w:pPr>
            <w:spacing w:before="120"/><w:pageBreakBefore/>
        </w:pPr></w:pPrDefault></w:docDefaults>
        <w:style w:type="paragraph" w:styleId="Completed"><w:pPr>
            <w:ind w:firstLine="240"/><w:shd w:val="clear" w:fill="112233"/>
        </w:pPr></w:style>"#;
    let assert_empty = |xml: &str, label: &str| {
        let styles = parse(xml);
        for props in [
            styles.paragraph_props(None),
            styles.paragraph_props(Some("Completed")),
        ] {
            let mut indent = Indent::default();
            props.layout.apply_indent(&mut indent);
            assert_eq!(props.layout.spacing(), Spacing::default(), "{label}");
            assert_eq!(indent, Indent::default(), "{label}");
            assert_eq!(props.layout.shading(), None, "{label}");
            assert!(!props.layout.page_break_before(), "{label}");
        }
        assert_eq!(styles.name("Completed"), None, "{label}");
    };
    for suffix in [
        "<w:broken></w:styles>",
        "<w:broken w:value=bad/></w:styles>",
        r#"<w:broken w:value="1" w:value="2"/></w:styles>"#,
        "<w:broken>&bogus;</w:broken></w:styles>",
        "<w:broken>&#1;</w:broken></w:styles>",
        r#"<w:broken w:value="&#1;"/></w:styles>"#,
        "</w:styles><w:styles/>",
        "</w:styles>not-whitespace",
    ] {
        let xml = format!("{prefix}{suffix}");
        assert_empty(&xml, suffix);
    }

    let complete = format!("{prefix}</w:styles>");
    for declaration in [
        r#"<!DOCTYPE w:styles><?xml version="1.0"?>"#,
        r#"<?xml version="1.0" version="1.1"?>"#,
        r#"<?xml version="1.2"?>"#,
        r#"<?xml version="1&#46;0"?>"#,
        r#"<?xml version="1.0" encoding="UT&#70;-8"?>"#,
        r#"<?xml version="1.0" encoding="UTF-16"?>"#,
        r#"<?xml version="1.0" standalone="maybe"?>"#,
        r#"<?xml version="1.0" standalone="y&#101;s"?>"#,
        r#" <?xml version="1.0"?>"#,
    ] {
        let xml = format!("{declaration}{complete}");
        assert_empty(&xml, declaration);
    }
}

#[test]
fn paragraph_layout_ignores_historical_property_changes() {
    let xml = r#"<w:styles>
        <w:style w:type="paragraph" w:styleId="Current"><w:pPr>
            <w:spacing w:before="120"/>
            <w:pPrChange><w:pPr>
                <w:spacing w:before="480"/>
                <w:ind w:hanging="600"/>
                <w:shd w:val="clear" w:fill="AABBCC"/>
                <w:pageBreakBefore/>
            </w:pPr></w:pPrChange>
            <w:ind w:firstLine="360"/>
            <w:shd w:val="clear" w:fill="112233"/>
            <w:pageBreakBefore w:val="0"/>
        </w:pPr></w:style>
    </w:styles>"#;
    let props = parse(xml).paragraph_props(Some("Current"));
    let mut indent = Indent::default();
    props.layout.apply_indent(&mut indent);

    assert_eq!(props.layout.spacing().before_pt, Some(6.0));
    assert_eq!(props.layout.spacing().after_pt, None);
    assert_eq!(indent.first_line_pt, Some(18.0));
    assert_eq!(indent.hanging_pt, None);
    assert_eq!(props.layout.shading(), Some(Color::rgb(0x11, 0x22, 0x33)));
    assert!(!props.layout.page_break_before());
}

#[test]
fn paragraph_layout_uses_one_alternate_content_branch_and_chain_limit() {
    let mut xml = String::from(
        r#"<w:styles xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
            <w:style w:type="paragraph" w:styleId="Choice"><w:pPr>
                <mc:AlternateContent>
                    <mc:Choice Requires="w14">
                        <w:spacing w:before="120"/><w:ind w:firstLine="240"/>
                        <w:shd w:val="clear" w:fill="112233"/><w:pageBreakBefore/>
                    </mc:Choice>
                    <mc:Fallback>
                        <w:spacing w:before="360"/><w:ind w:hanging="480"/>
                        <w:shd w:val="clear" w:fill="AABBCC"/>
                        <w:pageBreakBefore w:val="0"/>
                    </mc:Fallback>
                </mc:AlternateContent>
            </w:pPr></w:style>"#,
    );
    for index in 0..=STYLE_CHAIN_LIMIT {
        let base = if index == STYLE_CHAIN_LIMIT {
            String::new()
        } else {
            format!(r#"<w:basedOn w:val="Depth{}"/>"#, index + 1)
        };
        let layout = if index == STYLE_CHAIN_LIMIT {
            r#"<w:pPr><w:spacing w:after="240"/></w:pPr>"#
        } else {
            ""
        };
        xml.push_str(&format!(
            r#"<w:style w:type="paragraph" w:styleId="Depth{index}">{base}{layout}</w:style>"#
        ));
    }
    xml.push_str("</w:styles>");

    let styles = parse(&xml);
    let choice = styles.paragraph_props(Some("Choice"));
    let mut indent = Indent::default();
    choice.layout.apply_indent(&mut indent);
    assert_eq!(choice.layout.spacing().before_pt, Some(6.0));
    assert_eq!(indent.first_line_pt, Some(12.0));
    assert_eq!(indent.hanging_pt, None);
    assert_eq!(choice.layout.shading(), Some(Color::rgb(0x11, 0x22, 0x33)));
    assert!(choice.layout.page_break_before());

    assert_eq!(
        styles
            .paragraph_props(Some("Depth0"))
            .layout
            .spacing()
            .after_pt,
        None
    );
    assert_eq!(
        styles
            .paragraph_props(Some("Depth1"))
            .layout
            .spacing()
            .after_pt,
        Some(12.0)
    );
}

#[test]
fn resolves_nonconditional_table_row_pagination_through_table_style_chains() {
    let xml = r#"<w:styles xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
        <w:style w:type="table" w:styleId="KeepBase">
            <w:trPr><w:cantSplit/></w:trPr>
        </w:style>
        <w:style w:type="table" w:styleId="KeepDerived">
            <w:basedOn w:val="KeepBase"/>
        </w:style>
        <w:style w:type="table" w:styleId="AllowDerived">
            <w:basedOn w:val="KeepBase"/>
            <w:trPr><w:cantSplit w:val="off"/></w:trPr>
        </w:style>
        <w:style w:type="table" w:styleId="ChoiceOff">
            <w:trPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:cantSplit w:val="0"/></mc:Choice>
                <mc:Fallback><w:cantSplit/></mc:Fallback>
            </mc:AlternateContent></w:trPr>
        </w:style>
        <w:style w:type="table" w:styleId="ConditionalOnly">
            <w:tblStylePr w:type="firstRow"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="HistoricalOnly">
            <w:trPr><w:trPrChange><w:trPr><w:cantSplit/></w:trPr></w:trPrChange></w:trPr>
        </w:style>
        <w:style w:type="table" w:styleId="CycleA"><w:basedOn w:val="CycleB"/></w:style>
        <w:style w:type="table" w:styleId="CycleB"><w:basedOn w:val="CycleA"/></w:style>
        <w:style w:type="paragraph" w:styleId="WrongKind">
            <w:trPr><w:cantSplit/></w:trPr>
        </w:style>
        <w:style w:type="table" w:styleId="CrossKind">
            <w:basedOn w:val="WrongKind"/>
        </w:style>
    </w:styles>"#;
    let styles = parse(xml);

    assert_eq!(styles.table_row_cant_split(Some("KeepBase")), Some(true));
    assert_eq!(styles.table_row_cant_split(Some("KeepDerived")), Some(true));
    assert_eq!(
        styles.table_row_cant_split(Some("AllowDerived")),
        Some(false)
    );
    assert_eq!(styles.table_row_cant_split(Some("ChoiceOff")), Some(false));
    assert_eq!(styles.table_row_cant_split(Some("ConditionalOnly")), None);
    assert_eq!(styles.table_row_cant_split(Some("HistoricalOnly")), None);
    assert_eq!(styles.table_row_cant_split(Some("CycleA")), None);
    assert_eq!(styles.table_row_cant_split(Some("CrossKind")), None);
    assert_eq!(styles.table_row_cant_split(Some("missing")), None);
    assert_eq!(styles.table_row_cant_split(None), None);
}

#[test]
fn table_row_style_resolution_stops_at_the_chain_limit() {
    let mut xml = String::from("<w:styles>");
    for index in 0..=STYLE_CHAIN_LIMIT {
        xml.push_str(&format!(
            r#"<w:style w:type="table" w:styleId="S{index}"><w:basedOn w:val="S{}"/></w:style>"#,
            index + 1
        ));
    }
    xml.push_str(&format!(
        r#"<w:style w:type="table" w:styleId="S{}"><w:trPr><w:cantSplit/></w:trPr><w:tblStylePr w:type="firstRow"><w:trPr><w:cantSplit/></w:trPr><w:tcPr><w:shd w:fill="123456"/></w:tcPr></w:tblStylePr></w:style></w:styles>"#,
        STYLE_CHAIN_LIMIT + 1
    ));

    let styles = parse(&xml);

    assert_eq!(styles.table_row_cant_split(Some("S0")), None);
    assert_eq!(
        styles.table_row_cant_split(Some(&format!("S{}", STYLE_CHAIN_LIMIT))),
        Some(true)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(
            Some("S0"),
            TableRowStyleRegions {
                first_row: true,
                ..Default::default()
            },
        ),
        None
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(
            Some(&format!("S{}", STYLE_CHAIN_LIMIT)),
            TableRowStyleRegions {
                first_row: true,
                ..Default::default()
            },
        ),
        Some(true)
    );
    let first = TableRowStyleRegions {
        first_row: true,
        ..Default::default()
    };
    assert_eq!(
        styles
            .table_cell_presentation_for_regions(Some("S0"), first)
            .defaults
            .shading(),
        None
    );
    assert_eq!(
        styles
            .table_cell_presentation_for_regions(Some(&format!("S{}", STYLE_CHAIN_LIMIT)), first,)
            .defaults
            .shading(),
        Some(Color::rgb(0x12, 0x34, 0x56))
    );
}

#[test]
fn resolves_bounded_conditional_table_row_pagination_with_region_precedence() {
    let xml = r#"<w:styles xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
        <w:style w:type="table" w:styleId="ConditionalBase">
            <w:trPr><w:cantSplit/></w:trPr>
            <w:tblStylePr w:type="wholeTable">
                <w:trPr><w:cantSplit w:val="off"/></w:trPr>
            </w:tblStylePr>
            <w:tblStylePr w:type="firstRow">
                <w:trPr><w:cantSplit/></w:trPr>
            </w:tblStylePr>
            <w:tblStylePr w:type="lastRow">
                <w:trPr><w:cantSplit w:val="off"/></w:trPr>
            </w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="ConditionalDerived">
            <w:basedOn w:val="ConditionalBase"/>
            <w:tblStylePr w:type="lastRow">
                <w:trPr><w:cantSplit/></w:trPr>
            </w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="ChoiceOff">
            <w:tblStylePr w:type="firstRow"><mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:trPr><w:cantSplit w:val="0"/></w:trPr>
                </mc:Choice>
                <mc:Fallback>
                    <w:trPr><w:cantSplit/></w:trPr>
                </mc:Fallback>
            </mc:AlternateContent></w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="DeferredBand">
            <w:tblStylePr w:type="band1Horz">
                <w:trPr><w:cantSplit/></w:trPr>
            </w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="HistoricalConditional">
            <w:tblStylePr w:type="firstRow"><w:trPr>
                <w:trPrChange><w:trPr><w:cantSplit/></w:trPr></w:trPrChange>
            </w:trPr></w:tblStylePr>
        </w:style>
    </w:styles>"#;
    let styles = parse(xml);
    let neither = TableRowStyleRegions::default();
    let first = TableRowStyleRegions {
        first_row: true,
        ..Default::default()
    };
    let last = TableRowStyleRegions {
        last_row: true,
        ..Default::default()
    };
    let both = TableRowStyleRegions {
        first_row: true,
        last_row: true,
        ..Default::default()
    };
    let band1 = TableRowStyleRegions {
        band1_horizontal: true,
        ..Default::default()
    };

    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("ConditionalBase"), neither),
        Some(false)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("ConditionalBase"), first),
        Some(true)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("ConditionalBase"), last),
        Some(false)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("ConditionalBase"), both),
        Some(false)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("ConditionalDerived"), last),
        Some(true)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("ChoiceOff"), first),
        Some(false)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("DeferredBand"), band1),
        Some(true)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("HistoricalConditional"), first),
        None
    );
}

#[test]
fn conditional_cell_presentation_recovers_after_mce_depth_limit() {
    let mut nested = String::new();
    for _ in 0..STYLE_CHAIN_LIMIT + 2 {
        nested.push_str("<mc:AlternateContent><mc:Choice Requires=\"w\">");
    }
    nested.push_str("<w:tcPr><w:shd w:fill=\"FFFFFF\"/></w:tcPr>");
    for _ in 0..STYLE_CHAIN_LIMIT + 2 {
        nested.push_str(
            "</mc:Choice><mc:Fallback><w:tcPr><w:shd w:fill=\"EEEEEE\"/></w:tcPr></mc:Fallback></mc:AlternateContent>",
        );
    }
    let xml = format!(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
            <w:style w:type="table" w:styleId="Bounded">
                <w:tblStylePr w:type="firstRow">{nested}
                    <w:tcPr>
                        <w:shd w:fill="123456"/>
                        <w:vAlign w:val="bottom"/>
                        <w:tcW w:w="2500" w:type="pct"/>
                    </w:tcPr>
                </w:tblStylePr>
            </w:style>
        </w:styles>"#
    );
    let styles = parse(&xml);
    let presentation = styles.table_cell_presentation_for_regions(
        Some("Bounded"),
        TableRowStyleRegions {
            first_row: true,
            ..Default::default()
        },
    );

    assert_eq!(
        presentation.defaults.shading(),
        Some(Color::rgb(0x12, 0x34, 0x56))
    );
    assert_eq!(
        presentation.defaults.valign(),
        Some(crate::model::VCell::Bottom)
    );
    assert_eq!(presentation.defaults.width_pct(), Some(0.5));
}

#[test]
fn conditional_cell_region_precedence_applies_after_based_on_resolution() {
    let styles = parse(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="table" w:styleId="Base">
                <w:tblStylePr w:type="firstRow"><w:tcPr>
                    <w:shd w:fill="112233"/>
                </w:tcPr></w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:styleId="Derived">
                <w:basedOn w:val="Base"/>
                <w:tblStylePr w:type="wholeTable"><w:tcPr>
                    <w:shd w:fill="AABBCC"/>
                </w:tcPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );

    let first = styles.table_cell_presentation_for_regions(
        Some("Derived"),
        TableRowStyleRegions {
            first_row: true,
            ..Default::default()
        },
    );
    let ordinary = styles
        .table_cell_presentation_for_regions(Some("Derived"), TableRowStyleRegions::default());
    assert_eq!(first.defaults.shading(), Some(Color::rgb(0x11, 0x22, 0x33)));
    assert_eq!(
        ordinary.defaults.shading(),
        Some(Color::rgb(0xAA, 0xBB, 0xCC))
    );
}

#[test]
fn conditional_cell_declarations_clear_inherited_values_and_bound_percentages() {
    let styles = parse(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="table" w:styleId="Base">
                <w:tblStylePr w:type="wholeTable"><w:tcPr>
                    <w:shd w:fill="112233"/>
                    <w:tcW w:w="2500" w:type="pct"/>
                </w:tcPr></w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:styleId="Derived">
                <w:basedOn w:val="Base"/>
                <w:tblStylePr w:type="band1Horz"><w:tcPr>
                    <w:shd w:val="nil" w:fill="AABBCC"/>
                    <w:tcW w:w="1440" w:type="dxa"/>
                </w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="band2Horz"><w:tcPr>
                    <w:shd w:fill="auto"/>
                    <w:tcW w:w="NaN" w:type="pct"/>
                </w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="firstRow"><w:tcPr>
                    <w:tcW w:w="-1" w:type="pct"/>
                </w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="lastRow"><w:tcPr>
                    <w:tcW w:w="5001" w:type="pct"/>
                </w:tcPr></w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:styleId="Bounds">
                <w:tblStylePr w:type="firstRow"><w:tcPr>
                    <w:tcW w:w="0" w:type="pct"/>
                </w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="lastRow"><w:tcPr>
                    <w:tcW w:w="5000" w:type="pct"/>
                </w:tcPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );

    for regions in [
        TableRowStyleRegions {
            band1_horizontal: true,
            ..Default::default()
        },
        TableRowStyleRegions {
            band2_horizontal: true,
            ..Default::default()
        },
    ] {
        let presentation = styles.table_cell_presentation_for_regions(Some("Derived"), regions);
        assert_eq!(presentation.defaults.shading(), None);
        assert_eq!(presentation.defaults.width_pct(), None);
    }
    for regions in [
        TableRowStyleRegions {
            first_row: true,
            ..Default::default()
        },
        TableRowStyleRegions {
            last_row: true,
            ..Default::default()
        },
    ] {
        let presentation = styles.table_cell_presentation_for_regions(Some("Derived"), regions);
        assert_eq!(
            presentation.defaults.shading(),
            Some(Color::rgb(0x11, 0x22, 0x33))
        );
        assert_eq!(presentation.defaults.width_pct(), None);
    }

    let both_bounds = styles.table_cell_presentation_for_regions(
        Some("Bounds"),
        TableRowStyleRegions {
            first_row: true,
            last_row: true,
            ..Default::default()
        },
    );
    assert_eq!(both_bounds.defaults.width_pct(), Some(1.0));
}

#[test]
fn conditional_cell_region_order_uses_the_last_matching_region() {
    let styles = parse(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="table" w:styleId="Order">
                <w:tblPr><w:tblCellMar><w:top w:w="10"/></w:tblCellMar></w:tblPr>
                <w:tblStylePr w:type="wholeTable"><w:tcPr><w:tcMar><w:top w:w="20"/></w:tcMar></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="band1Horz"><w:tcPr><w:tcMar><w:top w:w="30"/></w:tcMar></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="band2Horz"><w:tcPr><w:tcMar><w:top w:w="40"/></w:tcMar></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="firstRow"><w:tcPr><w:tcMar><w:top w:w="50"/></w:tcMar></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="lastRow"><w:tcPr><w:tcMar><w:top w:w="60"/></w:tcMar></w:tcPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let presentation = styles.table_cell_presentation_for_regions(
        Some("Order"),
        TableRowStyleRegions {
            first_row: true,
            last_row: true,
            band1_horizontal: true,
            band2_horizontal: true,
            ..Default::default()
        },
    );

    assert_eq!(presentation.margins.logical_values().0, Some(60));
}

#[test]
fn nonconditional_table_properties_ignore_history_and_unknown_wrappers() {
    let styles = parse(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
            <w:style w:type="table" w:styleId="Scoped">
                <w:tblPr>
                    <w:tblCellMar><w:top w:w="100"/></w:tblCellMar>
                    <w:tblW w:w="2500" w:type="pct"/>
                    <w:tblStyleRowBandSize w:val="2"/>
                    <w:tblPrChange><w:tblPr>
                        <w:tblCellMar><w:top w:w="900"/></w:tblCellMar>
                        <w:tblW w:w="4500" w:type="pct"/>
                        <w:tblStyleRowBandSize w:val="3"/>
                    </w:tblPr></w:tblPrChange>
                    <w:unknown>
                        <w:tblCellMar><w:top w:w="901"/></w:tblCellMar>
                        <w:tblW w:w="4000" w:type="pct"/>
                        <w:tblStyleRowBandSize w:val="1"/>
                    </w:unknown>
                </w:tblPr>
                <w:unknown><w:tblPr>
                    <w:tblCellMar><w:top w:w="902"/></w:tblCellMar>
                    <w:tblW w:w="3500" w:type="pct"/>
                    <w:tblStyleRowBandSize w:val="3"/>
                </w:tblPr></w:unknown>
            </w:style>
        </w:styles>"#,
    );
    let presentation =
        styles.table_cell_presentation_for_regions(Some("Scoped"), TableRowStyleRegions::default());

    assert_eq!(presentation.margins.logical_values().0, Some(100));
    assert_eq!(styles.table_geometry(Some("Scoped")).width_pct, Some(0.5));
    assert_eq!(styles.table_row_band_size(Some("Scoped")), Some(2));
}

#[test]
fn conditional_cell_mce_selects_one_branch_and_recovers_siblings() {
    let styles = parse(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
            <w:style w:type="table" w:styleId="Mce">
                <w:tblStylePr w:type="firstRow"><w:tcPr>
                    <mc:AlternateContent>
                        <mc:Choice Requires="w"/>
                        <mc:Fallback><w:shd w:fill="EEEEEE"/></mc:Fallback>
                    </mc:AlternateContent>
                    <w:tcMar><mc:AlternateContent>
                        <mc:Choice Requires="w"><w:top w:w="120"/></mc:Choice>
                        <mc:Fallback><w:top w:w="920"/></mc:Fallback>
                    </mc:AlternateContent><w:bottom w:w="240"/></w:tcMar>
                    <w:shd w:fill="123456"/>
                </w:tcPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let presentation = styles.table_cell_presentation_for_regions(
        Some("Mce"),
        TableRowStyleRegions {
            first_row: true,
            ..Default::default()
        },
    );

    assert_eq!(presentation.margins.logical_values().0, Some(120));
    assert_eq!(presentation.margins.logical_values().2, Some(240));
    assert_eq!(
        presentation.defaults.shading(),
        Some(Color::rgb(0x12, 0x34, 0x56))
    );
}

#[test]
fn conditional_cell_mce_depth_limits_recover_inside_tcpr_and_tcmar() {
    let mut tcpr_nested = String::new();
    for _ in 0..STYLE_CHAIN_LIMIT + 2 {
        tcpr_nested.push_str("<mc:AlternateContent><mc:Choice Requires=\"w\">");
    }
    tcpr_nested.push_str("<w:shd w:fill=\"EEEEEE\"/>");
    for _ in 0..STYLE_CHAIN_LIMIT + 2 {
        tcpr_nested.push_str(
            "</mc:Choice><mc:Fallback><w:shd w:fill=\"DDDDDD\"/></mc:Fallback></mc:AlternateContent>",
        );
    }

    let mut margin_nested = String::new();
    for _ in 0..132 {
        margin_nested.push_str("<mc:AlternateContent><mc:Choice Requires=\"w\">");
    }
    margin_nested.push_str("<w:top w:w=\"900\"/>");
    for _ in 0..132 {
        margin_nested.push_str(
            "</mc:Choice><mc:Fallback><w:top w:w=\"901\"/></mc:Fallback></mc:AlternateContent>",
        );
    }

    let xml = format!(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"
            xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
            <w:style w:type="table" w:styleId="Deep">
                <w:tblStylePr w:type="firstRow"><w:tcPr>
                    {tcpr_nested}<w:shd w:fill="123456"/>
                </w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="lastRow"><w:tcPr><w:tcMar>
                    {margin_nested}<w:bottom w:w="240"/>
                </w:tcMar></w:tcPr></w:tblStylePr>
            </w:style>
        </w:styles>"#
    );
    let styles = parse(&xml);
    let first = styles.table_cell_presentation_for_regions(
        Some("Deep"),
        TableRowStyleRegions {
            first_row: true,
            ..Default::default()
        },
    );
    let last = styles.table_cell_presentation_for_regions(
        Some("Deep"),
        TableRowStyleRegions {
            last_row: true,
            ..Default::default()
        },
    );

    assert_eq!(first.defaults.shading(), Some(Color::rgb(0x12, 0x34, 0x56)));
    assert_eq!(last.margins.logical_values().0, None);
    assert_eq!(last.margins.logical_values().2, Some(240));
}

#[test]
fn resolves_horizontal_table_bands_and_inherited_band_sizes() {
    let xml = r#"<w:styles xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
        <w:style w:type="table" w:styleId="BandBase">
            <w:tblPr><w:tblStyleRowBandSize w:val="2"/></w:tblPr>
            <w:tblStylePr w:type="band1Horz">
                <w:trPr><w:cantSplit/></w:trPr>
            </w:tblStylePr>
            <w:tblStylePr w:type="band2Horz">
                <w:trPr><w:cantSplit w:val="off"/></w:trPr>
            </w:tblStylePr>
            <w:tblStylePr w:type="firstRow">
                <w:trPr><w:cantSplit w:val="off"/></w:trPr>
            </w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="BandDerived">
            <w:basedOn w:val="BandBase"/>
            <w:tblPr><w:tblStyleRowBandSize w:val="3"/></w:tblPr>
            <w:tblStylePr w:type="band2Horz">
                <w:trPr><w:cantSplit/></w:trPr>
            </w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="InvalidKeepsBase">
            <w:basedOn w:val="BandBase"/>
            <w:tblPr><w:tblStyleRowBandSize w:val="4"/></w:tblPr>
        </w:style>
        <w:style w:type="table" w:styleId="ZeroDisables">
            <w:basedOn w:val="BandBase"/>
            <w:tblPr><w:tblStyleRowBandSize w:val="0"/></w:tblPr>
        </w:style>
        <w:style w:type="table" w:styleId="LastValidWins">
            <w:basedOn w:val="BandBase"/>
            <w:tblPr>
                <w:tblStyleRowBandSize w:val="1"/>
                <w:tblStyleRowBandSize w:val="invalid"/>
                <w:tblStyleRowBandSize w:val="3"/>
                <w:tblStyleRowBandSize w:val="9"/>
            </w:tblPr>
        </w:style>
        <w:style w:type="table" w:styleId="SelectedChoice">
            <w:basedOn w:val="BandBase"/>
            <w:tblPr><mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:tblStyleRowBandSize w:val="1"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:tblStyleRowBandSize w:val="3"/>
                </mc:Fallback>
            </mc:AlternateContent></w:tblPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="WrongKind">
            <w:tblStyleRowBandSize w:val="3"/>
            <w:tblStylePr w:type="band1Horz">
                <w:trPr><w:cantSplit/></w:trPr>
            </w:tblStylePr>
        </w:style>
    </w:styles>"#;
    let styles = parse(xml);
    let band1 = TableRowStyleRegions {
        band1_horizontal: true,
        ..Default::default()
    };
    let band2 = TableRowStyleRegions {
        band2_horizontal: true,
        ..Default::default()
    };
    let band1_first = TableRowStyleRegions {
        first_row: true,
        band1_horizontal: true,
        ..Default::default()
    };
    let both_bands = TableRowStyleRegions {
        band1_horizontal: true,
        band2_horizontal: true,
        ..Default::default()
    };

    assert_eq!(styles.table_row_band_size(Some("BandBase")), Some(2));
    assert_eq!(styles.table_row_band_size(Some("BandDerived")), Some(3));
    assert_eq!(
        styles.table_row_band_size(Some("InvalidKeepsBase")),
        Some(2)
    );
    assert_eq!(styles.table_row_band_size(Some("ZeroDisables")), Some(0));
    assert_eq!(styles.table_row_band_size(Some("LastValidWins")), Some(3));
    assert_eq!(styles.table_row_band_size(Some("SelectedChoice")), Some(1));
    assert_eq!(styles.table_row_band_size(Some("WrongKind")), None);
    assert_eq!(styles.table_row_band_size(Some("missing")), None);
    assert_eq!(styles.table_row_band_size(None), None);

    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("BandBase"), band1),
        Some(true)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("BandBase"), band2),
        Some(false)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("BandBase"), band1_first),
        Some(false)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("BandBase"), both_bands),
        Some(false)
    );
    assert_eq!(
        styles.table_row_cant_split_for_regions(Some("BandDerived"), band2),
        Some(true)
    );
}

#[test]
fn resolves_all_conditional_table_row_region_properties() {
    let styles = parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="AllRows">
                <w:tblStylePr w:type="band1Vert"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="band2Vert"><w:trPr><w:cantSplit w:val="off"/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="firstCol"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="lastCol"><w:trPr><w:cantSplit w:val="off"/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="nwCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="neCell"><w:trPr><w:cantSplit w:val="off"/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="swCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="seCell"><w:trPr><w:cantSplit w:val="off"/></w:trPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let region = |region: TableRowStyleRegions| {
        styles.table_row_cant_split_for_regions(Some("AllRows"), region)
    };

    assert_eq!(
        region(TableRowStyleRegions {
            band1_vertical: true,
            ..Default::default()
        }),
        Some(true)
    );
    assert_eq!(
        region(TableRowStyleRegions {
            band2_vertical: true,
            ..Default::default()
        }),
        Some(false)
    );
    assert_eq!(
        region(TableRowStyleRegions {
            first_column: true,
            ..Default::default()
        }),
        Some(true)
    );
    assert_eq!(
        region(TableRowStyleRegions {
            last_column: true,
            ..Default::default()
        }),
        Some(false)
    );
    assert_eq!(
        region(TableRowStyleRegions {
            north_west: true,
            ..Default::default()
        }),
        Some(true)
    );
    assert_eq!(
        region(TableRowStyleRegions {
            north_east: true,
            ..Default::default()
        }),
        Some(false)
    );
    assert_eq!(
        region(TableRowStyleRegions {
            south_west: true,
            ..Default::default()
        }),
        Some(true)
    );
    assert_eq!(
        region(TableRowStyleRegions {
            south_east: true,
            ..Default::default()
        }),
        Some(false)
    );
}

#[test]
fn resolves_complete_conditional_cell_regions_and_column_band_sizes() {
    let xml = r#"<w:styles xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
        <w:style w:type="table" w:styleId="AllRegions">
            <w:tblPr><w:tblStyleColBandSize w:val="2"/></w:tblPr>
            <w:tblStylePr w:type="wholeTable"><w:tcPr><w:shd w:fill="010101"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="band1Horz"><w:tcPr><w:shd w:fill="110001"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="band2Horz"><w:tcPr><w:shd w:fill="120002"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="band1Vert"><w:tcPr><w:shd w:fill="210001"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="band2Vert"><w:tcPr><w:shd w:fill="220002"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="firstCol"><w:tcPr><w:shd w:fill="310001"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="lastCol"><w:tcPr><w:shd w:fill="320002"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:fill="410001"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="lastRow"><w:tcPr><w:shd w:fill="420002"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="nwCell"><w:tcPr><w:shd w:fill="510001"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="neCell"><w:tcPr><w:shd w:fill="520002"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="swCell"><w:tcPr><w:shd w:fill="530003"/></w:tcPr></w:tblStylePr>
            <w:tblStylePr w:type="seCell"><w:tcPr><w:shd w:fill="540004"/></w:tcPr></w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="Derived">
            <w:basedOn w:val="AllRegions"/>
            <w:tblPr><w:tblStyleColBandSize w:val="3"/></w:tblPr>
            <w:tblStylePr w:type="neCell"><w:tcPr><w:shd w:fill="AABBCC"/></w:tcPr></w:tblStylePr>
        </w:style>
        <w:style w:type="table" w:styleId="InvalidKeepsBase">
            <w:basedOn w:val="AllRegions"/>
            <w:tblPr><w:tblStyleColBandSize w:val="4"/></w:tblPr>
        </w:style>
        <w:style w:type="table" w:styleId="ZeroDisables">
            <w:basedOn w:val="AllRegions"/>
            <w:tblPr><w:tblStyleColBandSize w:val="0"/></w:tblPr>
        </w:style>
        <w:style w:type="table" w:styleId="LastValidWins">
            <w:tblPr>
                <w:tblStyleColBandSize w:val="1"/>
                <w:tblStyleColBandSize w:val="invalid"/>
                <w:tblStyleColBandSize w:val="3"/>
                <w:tblStyleColBandSize w:val="9"/>
            </w:tblPr>
        </w:style>
        <w:style w:type="table" w:styleId="SelectedChoice">
            <w:tblPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:tblStyleColBandSize w:val="1"/></mc:Choice>
                <mc:Fallback><w:tblStyleColBandSize w:val="3"/></mc:Fallback>
            </mc:AlternateContent></w:tblPr>
        </w:style>
    </w:styles>"#;
    let styles = parse(xml);
    let shade = |regions| {
        styles
            .table_cell_props(Some("AllRegions"))
            .presentation_for_regions(regions)
            .defaults
            .shading()
    };
    let color = |value: u32| {
        Some(Color::rgb(
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
        ))
    };

    assert_eq!(shade(TableCellStyleRegions::default()), color(0x010101));
    for (regions, expected) in [
        (
            TableCellStyleRegions {
                band1_horizontal: true,
                ..Default::default()
            },
            0x110001,
        ),
        (
            TableCellStyleRegions {
                band2_horizontal: true,
                ..Default::default()
            },
            0x120002,
        ),
        (
            TableCellStyleRegions {
                band1_vertical: true,
                ..Default::default()
            },
            0x210001,
        ),
        (
            TableCellStyleRegions {
                band2_vertical: true,
                ..Default::default()
            },
            0x220002,
        ),
        (
            TableCellStyleRegions {
                first_column: true,
                ..Default::default()
            },
            0x310001,
        ),
        (
            TableCellStyleRegions {
                last_column: true,
                ..Default::default()
            },
            0x320002,
        ),
        (
            TableCellStyleRegions {
                first_row: true,
                ..Default::default()
            },
            0x410001,
        ),
        (
            TableCellStyleRegions {
                last_row: true,
                ..Default::default()
            },
            0x420002,
        ),
        (
            TableCellStyleRegions {
                north_west: true,
                ..Default::default()
            },
            0x510001,
        ),
        (
            TableCellStyleRegions {
                north_east: true,
                ..Default::default()
            },
            0x520002,
        ),
        (
            TableCellStyleRegions {
                south_west: true,
                ..Default::default()
            },
            0x530003,
        ),
        (
            TableCellStyleRegions {
                south_east: true,
                ..Default::default()
            },
            0x540004,
        ),
    ] {
        assert_eq!(shade(regions), color(expected), "{regions:?}");
    }

    assert_eq!(
        shade(TableCellStyleRegions {
            band2_horizontal: true,
            band1_vertical: true,
            first_column: true,
            last_column: true,
            first_row: true,
            last_row: true,
            north_west: true,
            north_east: true,
            south_west: true,
            south_east: true,
            ..Default::default()
        }),
        color(0x540004)
    );
    assert_eq!(
        styles
            .table_cell_props(Some("Derived"))
            .presentation_for_regions(TableCellStyleRegions {
                north_east: true,
                ..Default::default()
            })
            .defaults
            .shading(),
        color(0xAABBCC)
    );

    assert_eq!(styles.table_col_band_size(Some("AllRegions")), Some(2));
    assert_eq!(styles.table_col_band_size(Some("Derived")), Some(3));
    assert_eq!(
        styles.table_col_band_size(Some("InvalidKeepsBase")),
        Some(2)
    );
    assert_eq!(styles.table_col_band_size(Some("ZeroDisables")), Some(0));
    assert_eq!(styles.table_col_band_size(Some("LastValidWins")), Some(3));
    assert_eq!(styles.table_col_band_size(Some("SelectedChoice")), Some(1));
    assert_eq!(styles.table_col_band_size(Some("missing")), None);
    assert_eq!(styles.table_col_band_size(None), None);
}

#[test]
fn parse_with_depth_limit_rejects_deep_nesting_and_malformed_subtrees() {
    // Depth exceeding MAX_WML_XML_DEPTH must return Err even when well-formed.
    let mut deep_valid = String::from("<w:styles>");
    for _ in 0..=MAX_WML_XML_DEPTH {
        deep_valid.push_str("<w:a>");
    }
    for _ in 0..=MAX_WML_XML_DEPTH {
        deep_valid.push_str("</w:a>");
    }
    deep_valid.push_str("</w:styles>");
    let err = parse_with_depth_limit(&deep_valid).expect_err("deep styles.xml must fail");
    assert!(err.contains("XML nesting exceeds"), "unexpected: {err}");

    // Deep nesting combined with mismatched end tags must still report depth error.
    let mut deep_malformed = String::from("<w:styles>");
    for _ in 0..=MAX_WML_XML_DEPTH {
        deep_malformed.push_str("<w:a>");
    }
    deep_malformed.push_str("</w:wrong></w:styles>");
    let err = parse_with_depth_limit(&deep_malformed)
        .expect_err("deep malformed styles.xml must still enforce depth limit");
    assert!(err.contains("XML nesting exceeds"), "unexpected: {err}");

    // Malformed XML inside delegated subtrees (`numPr`, `tblCellMar`, `tblBorders`)
    // must fail empty (Ok(Styles::default())), matching full well-formedness.
    for bad in [
        r#"<w:styles><w:style w:type="paragraph" w:styleId="P"><w:name w:val="P"/><w:pPr><w:numPr><w:numId w:val="1" w:val="2"/></w:numPr></w:pPr></w:style></w:styles>"#,
        r#"<w:styles><w:style w:type="table" w:styleId="T"><w:name w:val="T"/><w:tblPr><w:tblCellMar><w:top w:w="10"/></w:tblPr></w:style></w:styles>"#,
        r#"<w:styles><w:style w:type="table" w:styleId="T"><w:name w:val="T"/><w:tblPr><w:tblBorders><w:top w:val="single" w:color="&#1;"/></w:tblBorders></w:tblPr></w:style></w:styles>"#,
        // > 8 attributes with a duplicate attribute in the overflow region.
        r#"<w:styles><w:style w:type="paragraph" w:styleId="P" w:a1="1" w:a2="2" w:a3="3" w:a4="4" w:a5="5" w:a6="6" w:a7="7" w:a8="8" w:a9="9" w:a1="dup"><w:name w:val="P"/></w:style></w:styles>"#,
    ] {
        let parsed = parse_with_depth_limit(bad).expect("malformed styles returns empty");
        assert_eq!(parsed.name("P"), None, "should reject: {bad}");
        assert_eq!(parsed.name("T"), None, "should reject: {bad}");
    }

    // UTF-8 BOM-prefixed styles.xml with delegated `<w:tblCellMar>` and Heading1
    // must align slice validation offsets and parse cleanly.
    let bom_styles = "\u{FEFF}<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"yes\"?>\
        <w:styles xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">\
        <w:style w:type=\"table\" w:styleId=\"TableNormal\"><w:tblPr><w:tblCellMar>\
        <w:top w:w=\"0\" w:type=\"dxa\"/><w:left w:w=\"108\" w:type=\"dxa\"/>\
        </w:tblCellMar></w:tblPr></w:style>\
        <w:style w:type=\"paragraph\" w:styleId=\"Heading1\"><w:name w:val=\"heading 1\"/></w:style>\
        </w:styles>";
    let parsed = parse_with_depth_limit(bom_styles).expect("BOM styles.xml must parse");
    assert_eq!(parsed.heading_level("Heading1"), Some(1));
    assert_eq!(parsed.name("Heading1"), Some("heading 1"));
}

#[test]
fn tbl_borders_deep_alternate_content_returns_depth_error_without_stack_overflow() {
    let mut inner = String::new();
    for _ in 0..8_000 {
        inner.push_str(r#"<mc:AlternateContent><mc:Choice Requires="w14">"#);
    }
    for _ in 0..8_000 {
        inner.push_str("</mc:Choice></mc:AlternateContent>");
    }
    for wrapper in [
        format!(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:style w:type="table" w:styleId="T"><w:tblPr><w:tblBorders>{inner}</w:tblBorders></w:tblPr></w:style></w:styles>"#
        ),
        format!(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:style w:type="table" w:styleId="T"><w:tblStylePr w:type="firstRow"><w:tblPr><w:tblBorders>{inner}</w:tblBorders></w:tblPr></w:tblStylePr></w:style></w:styles>"#
        ),
    ] {
        let err = parse_with_depth_limit(&wrapper)
            .expect_err("8000-nested AlternateContent in tblBorders must fail with depth limit");
        assert!(
            err.contains("XML nesting exceeds 512 elements"),
            "unexpected error: {err}"
        );
    }
}

#[test]
fn nested_tbl_borders_inside_custom_child_preserves_following_styles() {
    let xml = r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
        <w:style w:type="table" w:styleId="T">
            <w:tblPr>
                <w:tblBorders>
                    <w:top w:val="single" w:sz="4" w:color="112233"/>
                    <w:custom><w:tblBorders></w:tblBorders></w:custom>
                    <mc:AlternateContent>
                        <mc:Choice Requires="w14">
                            <w:custom><w:tblBorders></w:tblBorders></w:custom>
                        </mc:Choice>
                    </mc:AlternateContent>
                </w:tblBorders>
            </w:tblPr>
        </w:style>
        <w:style w:type="paragraph" w:styleId="Heading1">
            <w:name w:val="heading 1"/>
        </w:style>
    </w:styles>"#;
    let parsed =
        parse_with_depth_limit(xml).expect("well-formed nested tblBorders must parse cleanly");
    assert_eq!(parsed.heading_level("Heading1"), Some(1));
    assert_eq!(parsed.name("Heading1"), Some("heading 1"));
}
