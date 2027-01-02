use super::*;
use crate::model::{Block, TabLeader, VertAlign};

type ParsedWithRenderHints = (
    Vec<Block>,
    Vec<PaginationHint>,
    Vec<Vec<TabStop>>,
    Vec<Vec<TableRowPaginationHint>>,
    Vec<TableCellPaginationHints>,
    Vec<TableCellNestedPaginationHints>,
    Vec<TableCellLineSpacingHints>,
);

fn parse(xml: &str) -> Vec<Block> {
    parse_with_media(xml, HashMap::new())
}

fn parse_with_media(xml: &str, media: HashMap<String, Image>) -> Vec<Block> {
    parse_with_media_and_styles(xml, media, Styles::default())
}

fn parse_with_styles(xml: &str, styles_xml: &str) -> Vec<Block> {
    parse_with_media_and_styles(xml, HashMap::new(), super::super::styles::parse(styles_xml))
}

fn parse_with_media_and_styles(
    xml: &str,
    media: HashMap<String, Image>,
    styles: Styles,
) -> Vec<Block> {
    parse_with_media_styles_and_pagination(xml, media, styles, false).0
}

fn parse_with_media_styles_and_pagination(
    xml: &str,
    media: HashMap<String, Image>,
    styles: Styles,
    capture_pagination: bool,
) -> ParsedWithRenderHints {
    let numbering = Numbering::default();
    let rels = HashMap::new();
    let charts = HashMap::new();
    let alt_chunks = HashMap::new();
    let ref_targets = HashMap::new();
    let ref_position_context = super::super::fields::RefPositionContext::default();
    let ref_number_context = super::super::fields::RefNumberContext::empty();
    let page_ref_context = super::super::fields::PageRefContext::empty();
    let note_ref_context = super::super::fields::NoteRefContext::empty();
    let section_context = super::super::fields::SectionContext::empty();
    let style_ref_context = super::super::fields::StyleRefContext::default();
    let legacy_form_context = super::super::fields::LegacyFormContext::default();
    let table_formula_context = super::super::fields::TableFormulaContext::default();
    let toc_entries = Vec::new();
    let bookmark_names = HashSet::new();
    let core_properties = crate::CoreProperties::default();
    let custom_properties = HashMap::new();
    let document_variables = HashMap::new();
    let extended_properties = HashMap::new();
    let ctx = Ctx {
        styles: &styles,
        numbering: &numbering,
        rels: &rels,
        media: &media,
        charts: &charts,
        alt_chunks: &alt_chunks,
        seen_altchunk_rids: Default::default(),
        seen_image_rids: Default::default(),
        ref_targets: &ref_targets,
        ref_position_context: &ref_position_context,
        ref_number_context: &ref_number_context,
        page_ref_context: &page_ref_context,
        note_ref_context: &note_ref_context,
        section_context: &section_context,
        style_ref_context: &style_ref_context,
        legacy_form_context: &legacy_form_context,
        table_formula_context: &table_formula_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
        core_properties: &core_properties,
        custom_properties: &custom_properties,
        document_variables: &document_variables,
        extended_properties: &extended_properties,
        file_size_bytes: None,
        preserve_note_local_fields: false,
        ref_field_cursor: Default::default(),
        page_field_cursor: Default::default(),
        last_page_field_unsupported_display_format: Default::default(),
        page_ref_field_cursor: Default::default(),
        note_ref_field_cursor: Default::default(),
        section_field_cursor: Default::default(),
        style_ref_field_cursor: Default::default(),
        form_field_cursor: Default::default(),
        formula_field_cursor: Default::default(),
        last_formula_field_used_table_context: Default::default(),
        sequence_counters: Default::default(),
        sequence_heading_counts: Default::default(),
        sequence_heading_scopes: Default::default(),
        autonum_counter: Default::default(),
        listnum_counter: Default::default(),
        field_bookmarks: Default::default(),
        counters: Default::default(),
        paragraph_charts: Default::default(),
        content_too_deep: Default::default(),
        text_budget: None,
        section_column_capture: Default::default(),
        pagination_capture: Default::default(),
        well_formed_xml: Default::default(),
        rpr_cache: Default::default(),
        paragraph_runs_scratch: Default::default(),
        note_ref_capture: Default::default(),
        #[cfg(feature = "render")]
        render_notes: None,
        #[cfg(feature = "render")]
        render_note_entry: Default::default(),
    };
    if capture_pagination {
        *ctx.pagination_capture.borrow_mut() = Some(PaginationCapture::default());
    }
    let blocks = parse_document(xml, &ctx);
    let (hints, tab_stops, table_rows, table_cells, table_nested, table_cell_line_spacing) = ctx
        .pagination_capture
        .borrow_mut()
        .take()
        .map(|capture| {
            (
                capture.hints,
                capture.tab_stops,
                capture.table_row_pagination,
                capture.table_cell_pagination,
                capture.table_nested_pagination,
                capture.table_cell_line_spacing,
            )
        })
        .unwrap_or_default();
    (
        blocks,
        hints,
        tab_stops,
        table_rows,
        table_cells,
        table_nested,
        table_cell_line_spacing,
    )
}

#[test]
fn reading_a_table_measures_each_row_once() {
    use crate::util::work::{during, Work};

    for rows in [10, 40] {
        let table = format!(
            "<w:document><w:body><w:tbl>{}<w:tr><w:tc><w:tcPr><w:gridSpan w:val=\"3\"/></w:tcPr>\
             <w:p/></w:tc></w:tr></w:tbl></w:body></w:document>",
            "<w:tr><w:tc><w:p/></w:tc></w:tr>".repeat(rows - 1)
        );
        let (measured, blocks) = during(Work::MeasuredRows, || parse(&table));
        assert_eq!(measured, rows);
        assert!(matches!(&blocks[..], [Block::Table(table)] if table.rows.len() == rows));
    }
}

#[test]
fn captures_resolved_top_level_pagination_hints_in_block_order() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="paragraph" w:styleId="Kept">
                <w:pPr><w:keepNext/><w:keepLines/></w:pPr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document><w:body>
        <w:p><w:r><w:t>default widow</w:t></w:r></w:p>
        <w:sdt><w:sdtContent><w:p><w:pPr><w:pStyle w:val="Kept"/><w:keepNext w:val="0"/><w:widowControl w:val="off"/></w:pPr><w:r><w:t>styled</w:t></w:r></w:p></w:sdtContent></w:sdt>
        <w:tbl><w:tr><w:tc><w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>before</w:t><w:br w:type="page"/><w:t>after</w:t></w:r></w:p>
    </w:body></w:document>"#;

    let (blocks, hints, _, _, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(blocks.len(), 6);
    assert_eq!(hints.len(), blocks.len());
    assert_eq!(
        hints,
        vec![
            PaginationHint {
                widow_control: true,
                ..PaginationHint::default()
            },
            PaginationHint {
                keep_next: false,
                keep_lines: true,
                widow_control: false,
                after_blank: false,
            },
            PaginationHint::default(),
            PaginationHint {
                keep_lines: true,
                widow_control: true,
                ..PaginationHint::default()
            },
            PaginationHint::default(),
            PaginationHint {
                keep_lines: true,
                widow_control: true,
                ..PaginationHint::default()
            },
        ]
    );
}

#[test]
fn captures_resolved_style_and_direct_tab_stops_in_block_order() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:docDefaults><w:pPrDefault><w:pPr><w:tabs>
                <w:tab w:val="left" w:pos="720"/>
            </w:tabs></w:pPr></w:pPrDefault></w:docDefaults>
            <w:style w:type="paragraph" w:styleId="TabBase"><w:pPr><w:tabs>
                <w:tab w:val="decimal" w:pos="2880"/>
            </w:tabs></w:pPr></w:style>
            <w:style w:type="paragraph" w:styleId="TabDerived">
                <w:basedOn w:val="TabBase"/><w:pPr><w:tabs>
                    <w:tab w:val="center" w:pos="1440"/>
                </w:tabs></w:pPr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document><w:body>
        <w:p><w:pPr><w:pStyle w:val="TabDerived"/><w:tabs>
            <w:tab w:val="clear" w:pos="720"/>
            <w:tab w:val="right" w:pos="2160"/>
        </w:tabs></w:pPr><w:r><w:t>A</w:t><w:tab/><w:t>B</w:t></w:r></w:p>
        <w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
    </w:body></w:document>"#;

    let (blocks, hints, tab_stops, _, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(hints.len(), blocks.len());
    assert_eq!(tab_stops.len(), blocks.len());
    assert_eq!(
        tab_stops[0],
        vec![
            TabStop {
                position_pt: 72.0,
                alignment: TabAlignment::Center,
                leader: TabLeader::None,
            },
            TabStop {
                position_pt: 108.0,
                alignment: TabAlignment::Right,
                leader: TabLeader::None,
            },
            TabStop {
                position_pt: 144.0,
                alignment: TabAlignment::Decimal,
                leader: TabLeader::None,
            },
        ]
    );
    assert!(tab_stops[1].is_empty());
}

#[test]
fn captures_direct_table_row_pagination_in_source_order() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:p><w:r><w:t>before</w:t></w:r></w:p>
        <w:tbl>
            <w:tr><w:tc><w:p><w:r><w:t>default</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:p><w:r><w:t>kept</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cantSplit w:val="off"/></w:trPr><w:tc><w:p><w:r><w:t>disabled</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:trPrChange><w:trPr><w:cantSplit/></w:trPr></w:trPrChange></w:trPr><w:tc><w:p><w:r><w:t>historical</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:cantSplit w:val="0"/></mc:Choice>
                <mc:Fallback><w:cantSplit/></mc:Fallback>
            </mc:AlternateContent></w:trPr><w:tc><w:p><w:r><w:t>choice off</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:cantSplit/></mc:Choice>
                <mc:Fallback><w:cantSplit w:val="false"/></mc:Fallback>
            </mc:AlternateContent></w:trPr><w:tc><w:p><w:r><w:t>choice on</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:p><w:r><w:t>after</w:t></w:r></w:p>
    </w:body></w:document>"#;

    let (blocks, _, _, table_rows, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), Styles::default(), true);

    assert_eq!(table_rows.len(), blocks.len());
    assert!(table_rows[0].is_empty());
    assert_eq!(
        table_rows[1],
        vec![
            TableRowPaginationHint::cant_split(false),
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(false),
            TableRowPaginationHint::cant_split(false),
            TableRowPaginationHint::cant_split(false),
            TableRowPaginationHint::cant_split(true),
        ]
    );
    assert!(table_rows[2].is_empty());
}

#[test]
fn table_row_pagination_uses_table_style_with_direct_row_precedence() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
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
        </w:styles>"#,
    );
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="KeepDerived"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>inherited on</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cantSplit w:val="off"/></w:trPr><w:tc><w:p><w:r><w:t>direct off</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="AllowDerived"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>inherited off</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:p><w:r><w:t>direct on</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:tblStyle w:val="KeepDerived"/></mc:Choice>
                <mc:Fallback><w:tblStyle w:val="AllowDerived"/></mc:Fallback>
            </mc:AlternateContent></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>choice on</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblPrChange><w:tblPr><w:tblStyle w:val="KeepDerived"/></w:tblPr></w:tblPrChange></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>history ignored</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (blocks, _, _, table_rows, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(table_rows.len(), blocks.len());
    assert_eq!(
        table_rows,
        vec![
            vec![
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
            ],
            vec![
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(true),
            ],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(false)],
        ]
    );
}

#[test]
fn table_row_pagination_uses_first_row_conditional_table_style() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="ConditionalKeep">
                <w:tblStylePr w:type="firstRow">
                    <w:trPr><w:cantSplit/></w:trPr>
                </w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document><w:body>
        <w:tbl>
            <w:tblPr>
                <w:tblStyle w:val="ConditionalKeep"/>
                <w:tblLook w:firstRow="1"/>
            </w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>first</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>second</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (_, _, _, table_rows, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(
        table_rows,
        vec![vec![
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(false),
        ]]
    );
}

#[test]
fn table_row_pagination_uses_horizontal_style_bands() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="Banded">
                <w:tblPr><w:tblStyleRowBandSize w:val="1"/></w:tblPr>
                <w:tblStylePr w:type="band1Horz">
                    <w:trPr><w:cantSplit/></w:trPr>
                </w:tblStylePr>
                <w:tblStylePr w:type="band2Horz">
                    <w:trPr><w:cantSplit w:val="off"/></w:trPr>
                </w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document><w:body>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Banded"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 2</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 1 again</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 2 again</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (_, _, _, table_rows, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(
        table_rows,
        vec![vec![
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(false),
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(false),
        ]]
    );
}

#[test]
fn horizontal_style_band_sizes_and_region_precedence_are_bounded() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="SizedBands">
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
                <w:tblStylePr w:type="lastRow">
                    <w:trPr><w:cantSplit/></w:trPr>
                </w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:styleId="OmittedSize">
                <w:tblStylePr w:type="band1Horz">
                    <w:trPr><w:cantSplit/></w:trPr>
                </w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="SizedBands"/><w:tblLook w:firstRow="1" w:lastRow="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>first overrides band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 2</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 2</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>last overrides band 1</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr>
                <w:tblStyle w:val="SizedBands"/>
                <w:tblStyleRowBandSize w:val="3"/>
                <w:tblStyleRowBandSize w:val="9"/>
                <w:tblLook w:firstRow="0" w:lastRow="0"/>
            </w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 2</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 2</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>band 2</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr>
                <w:tblStyle w:val="SizedBands"/>
                <w:tblStyleRowBandSize w:val="0"/>
                <w:tblLook w:firstRow="0" w:lastRow="0"/>
            </w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>disabled</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>disabled</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr>
                <w:tblStyle w:val="SizedBands"/>
                <mc:AlternateContent>
                    <mc:Choice Requires="w14"><w:tblStyleRowBandSize w:val="2"/></mc:Choice>
                    <mc:Fallback><w:tblStyleRowBandSize w:val="3"/></mc:Fallback>
                </mc:AlternateContent>
                <w:tblLook w:firstRow="0" w:lastRow="0"/>
            </w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>choice band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>choice band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>choice band 2</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>choice band 2</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="OmittedSize"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>Word default size zero</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="SizedBands"/><w:tblStyleRowBandSize w:val="1"/></w:tblPr>
            <w:tr><w:trPr><w:cantSplit w:val="off"/></w:trPr><w:tc><w:p><w:r><w:t>direct off</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:p><w:r><w:t>direct on</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr>
                <w:tblStyle w:val="SizedBands"/>
                <w:tblStyleRowBandSize w:val="1"/>
                <w:tblPrChange><w:tblPr><w:tblStyleRowBandSize w:val="2"/></w:tblPr></w:tblPrChange>
                <w:tblLook w:firstRow="0" w:lastRow="0"/>
            </w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>current size band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>current size band 2</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (_, _, _, table_rows, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(
        table_rows,
        vec![
            vec![
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(true),
            ],
            vec![
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(false),
            ],
            vec![
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(false),
            ],
            vec![
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(false),
            ],
            vec![TableRowPaginationHint::cant_split(false)],
            vec![
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(true),
            ],
            vec![
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
            ],
        ]
    );
}

#[test]
fn horizontal_style_bands_honor_table_look_and_explicit_row_masks() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="Bands">
                <w:tblPr><w:tblStyleRowBandSize w:val="1"/></w:tblPr>
                <w:tblStylePr w:type="band1Horz">
                    <w:trPr><w:cantSplit/></w:trPr>
                </w:tblStylePr>
                <w:tblStylePr w:type="band2Horz">
                    <w:trPr><w:cantSplit w:val="off"/></w:trPr>
                </w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document><w:body>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Bands"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>omitted look</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>omitted look</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Bands"/><w:tblLook w:noHBand="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>named disabled</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Bands"/><w:tblLook w:val="0200"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>mask disabled</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Bands"/><w:tblLook w:noHBand="0" w:val="0200"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>named wins</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Bands"/><w:tblLook w:noHBand="1"/></w:tblPr>
            <w:tr><w:trPr><w:cnfStyle w:oddHBand="1"/></w:trPr><w:tc><w:p><w:r><w:t>explicit band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:evenHBand="1"/></w:trPr><w:tc><w:p><w:r><w:t>explicit band 2</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Bands"/><w:tblLook w:noHBand="1"/></w:tblPr>
            <w:tr><w:trPr><w:cnfStyle w:val="000000100000"/></w:trPr><w:tc><w:p><w:r><w:t>mask band 1</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:val="000000010000"/></w:trPr><w:tc><w:p><w:r><w:t>mask band 2</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Bands"/></w:tblPr>
            <w:tr><w:trPr><w:cnfStyle w:evenHBand="0" w:val="000000100000"/></w:trPr><w:tc><w:p><w:r><w:t>named row mask wins</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Bands"/></w:tblPr>
            <w:tr><w:trPr><w:cnfStyle w:val="malformed"/></w:trPr><w:tc><w:p><w:r><w:t>malformed falls back</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (_, _, _, table_rows, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(
        table_rows,
        vec![
            vec![
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
            ],
            vec![TableRowPaginationHint::cant_split(false)],
            vec![TableRowPaginationHint::cant_split(false)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
            ],
            vec![
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
            ],
            vec![TableRowPaginationHint::cant_split(false)],
            vec![TableRowPaginationHint::cant_split(true)],
        ]
    );
}

#[test]
fn table_row_pagination_uses_all_explicit_conditional_region_masks() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="AllRows">
                <w:tblStylePr w:type="band1Vert"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="band2Vert"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="firstCol"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="lastCol"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="nwCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="neCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="swCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="seCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:styleId="CornersOnly">
                <w:tblStylePr w:type="nwCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="neCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="swCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="seCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document><w:body>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="AllRows"/><w:tblLook w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr><w:trPr><w:cnfStyle w:oddVBand="1"/></w:trPr><w:tc><w:p><w:r><w:t>band one</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:evenVBand="1"/></w:trPr><w:tc><w:p><w:r><w:t>band two</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:firstColumn="1"/></w:trPr><w:tc><w:p><w:r><w:t>first column</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:lastColumn="1"/></w:trPr><w:tc><w:p><w:r><w:t>last column</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:firstRowFirstColumn="1"/></w:trPr><w:tc><w:p><w:r><w:t>north west</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:firstRowLastColumn="1"/></w:trPr><w:tc><w:p><w:r><w:t>north east</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:lastRowFirstColumn="1"/></w:trPr><w:tc><w:p><w:r><w:t>south west</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:lastRowLastColumn="1"/></w:trPr><w:tc><w:p><w:r><w:t>south east</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:val="111111111111"/></w:trPr><w:tc><w:p><w:r><w:t>all regions mask</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (_, _, _, table_rows, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(
        table_rows,
        vec![vec![
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(true),
            TableRowPaginationHint::cant_split(true),
        ]]
    );
}

#[test]
fn table_row_pagination_uses_table_look_for_vertical_and_corner_regions() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="AllRows">
                <w:tblPr><w:tblStyleColBandSize w:val="1"/></w:tblPr>
                <w:tblStylePr w:type="band1Vert"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="band2Vert"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="firstCol"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="lastCol"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="nwCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="neCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="swCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
                <w:tblStylePr w:type="seCell"><w:trPr><w:cantSplit/></w:trPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document><w:body>
        <w:tbl><w:tblPr><w:tblStyle w:val="AllRows"/><w:tblLook w:noHBand="1" w:noVBand="0"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>band one</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl><w:tblPr><w:tblStyle w:val="AllRows"/><w:tblLook w:noHBand="1" w:noVBand="0"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>band two a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>band two b</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl><w:tblPr><w:tblStyle w:val="AllRows"/><w:tblLook w:firstColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>first column</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl><w:tblPr><w:tblStyle w:val="AllRows"/><w:tblLook w:lastColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>last column</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl><w:tblPr><w:tblStyle w:val="AllRows"/><w:tblLook w:firstRow="1" w:firstColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>north west</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl><w:tblPr><w:tblStyle w:val="AllRows"/><w:tblLook w:firstRow="1" w:lastColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>north east</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl><w:tblPr><w:tblStyle w:val="AllRows"/><w:tblLook w:lastRow="1" w:firstColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>south west</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl><w:tblPr><w:tblStyle w:val="AllRows"/><w:tblLook w:lastRow="1" w:lastColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>south east</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl><w:tblPr><w:tblStyle w:val="CornersOnly"/><w:tblLook w:firstColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>corner selector disabled</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (_, _, _, table_rows, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(
        table_rows,
        vec![
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(false)],
        ]
    );
}

#[test]
fn conditional_cell_regions_follow_table_look_bands_and_precedence() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="Regions">
                <w:tblPr><w:tblStyleColBandSize w:val="2"/></w:tblPr>
                <w:tblStylePr w:type="wholeTable"><w:tcPr><w:shd w:fill="010101"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="band1Vert"><w:tcPr><w:shd w:fill="210001"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="band2Vert"><w:tcPr><w:shd w:fill="220002"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="firstCol"><w:tcPr><w:shd w:fill="410001"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="lastCol"><w:tcPr><w:shd w:fill="420002"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:fill="510001"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="lastRow"><w:tcPr><w:shd w:fill="520002"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="nwCell"><w:tcPr><w:shd w:fill="710001"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="neCell"><w:tcPr><w:shd w:fill="720002"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="swCell"><w:tcPr><w:shd w:fill="730003"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="seCell"><w:tcPr><w:shd w:fill="740004"/></w:tcPr></w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:styleId="OmittedSize">
                <w:tblStylePr w:type="wholeTable"><w:tcPr><w:shd w:fill="010101"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="band1Vert"><w:tcPr><w:shd w:fill="210001"/></w:tcPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let cells = |count: usize| {
        (0..count)
            .map(|index| format!(r#"<w:tc><w:p><w:r><w:t>{index}</w:t></w:r></w:p></w:tc>"#))
            .collect::<String>()
    };
    let xml = format!(
        r#"<w:document><w:body>
            <w:tbl>
                <w:tblPr><w:tblStyle w:val="Regions"/><w:tblLook w:val="01E0"/></w:tblPr>
                <w:tr>{}</w:tr><w:tr>{}</w:tr><w:tr>{}</w:tr>
            </w:tbl>
            <w:tbl>
                <w:tblPr>
                    <w:tblStyle w:val="Regions"/>
                    <w:tblStyleColBandSize w:val="1"/>
                    <w:tblStyleColBandSize w:val="9"/>
                    <w:tblLook w:val="0000"/>
                </w:tblPr>
                <w:tr>{}</w:tr>
            </w:tbl>
            <w:tbl>
                <w:tblPr><w:tblStyle w:val="OmittedSize"/><w:tblLook w:val="0000"/></w:tblPr>
                <w:tr>{}</w:tr>
            </w:tbl>
        </w:body></w:document>"#,
        cells(4),
        cells(4),
        cells(4),
        cells(4),
        cells(1),
    );
    let blocks = parse_with_media_and_styles(&xml, HashMap::new(), styles);

    let tables = blocks
        .iter()
        .map(|block| match block {
            Block::Table(table) => table,
            _ => panic!("table"),
        })
        .collect::<Vec<_>>();
    let shades = |table: &Table| {
        table
            .rows
            .iter()
            .map(|row| {
                row.cells
                    .iter()
                    .map(|cell| cell.shading)
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>()
    };
    let color = |value: u32| {
        Some(Color::rgb(
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
        ))
    };

    assert_eq!(
        shades(tables[0]),
        vec![
            vec![
                color(0x710001),
                color(0x510001),
                color(0x510001),
                color(0x720002)
            ],
            vec![
                color(0x410001),
                color(0x210001),
                color(0x220002),
                color(0x420002)
            ],
            vec![
                color(0x730003),
                color(0x520002),
                color(0x520002),
                color(0x740004)
            ],
        ]
    );
    assert_eq!(
        shades(tables[1]),
        vec![vec![
            color(0x210001),
            color(0x220002),
            color(0x210001),
            color(0x220002),
        ]]
    );
    assert_eq!(shades(tables[2]), vec![vec![color(0x010101)]]);
}

#[test]
fn explicit_cell_masks_and_rtl_corners_keep_distinct_semantics() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="Corners">
                <w:tblStylePr w:type="wholeTable"><w:tcPr><w:shd w:fill="010101"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="firstCol"><w:tcPr><w:shd w:fill="110001"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="lastCol"><w:tcPr><w:shd w:fill="120002"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="nwCell"><w:tcPr><w:shd w:fill="210001"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="neCell"><w:tcPr><w:shd w:fill="220002"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="swCell"><w:tcPr><w:shd w:fill="230003"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="seCell"><w:tcPr><w:shd w:fill="240004"/></w:tcPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Corners"/><w:tblLook w:firstColumn="1" w:lastColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr>
                <w:tc><w:tcPr><w:cnfStyle w:firstColumn="0" w:val="001000000000"/></w:tcPr><w:p/></w:tc>
                <w:tc><w:tcPr><mc:AlternateContent>
                    <mc:Choice Requires="w14"><w:cnfStyle w:lastColumn="1"/></mc:Choice>
                    <mc:Fallback><w:cnfStyle w:firstColumn="1"/></mc:Fallback>
                </mc:AlternateContent></w:tcPr><w:p/></w:tc>
                <w:tc><w:tcPr><w:cnfStyle w:firstRowFirstColumn="1"/></w:tcPr><w:p/></w:tc>
                <w:tc><w:tcPr><w:cnfStyle w:val="000000001000"/></w:tcPr><w:p/></w:tc>
                <w:tc><w:tcPr><w:tcPrChange><w:tcPr><w:cnfStyle w:firstColumn="1"/></w:tcPr></w:tcPrChange></w:tcPr><w:p/></w:tc>
                <w:tc><w:tcPr><w:cnfStyle w:val="malformed"/></w:tcPr><w:p/></w:tc>
            </w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Corners"/><w:bidiVisual/><w:tblLook w:firstRow="1" w:lastRow="1" w:firstColumn="1" w:lastColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
            <w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Corners"/><w:bidiVisual/><w:tblLook w:firstRow="0" w:lastRow="0" w:firstColumn="0" w:lastColumn="0" w:noHBand="1" w:noVBand="1"/></w:tblPr>
            <w:tr>
                <w:tc><w:tcPr><w:cnfStyle w:firstRowFirstColumn="1"/></w:tcPr><w:p/></w:tc>
                <w:tc><w:tcPr><w:cnfStyle w:val="000000000100"/></w:tcPr><w:p/></w:tc>
            </w:tr>
        </w:tbl>
    </w:body></w:document>"#;
    let blocks = parse_with_media_and_styles(xml, HashMap::new(), styles);
    let tables = blocks
        .iter()
        .map(|block| match block {
            Block::Table(table) => table,
            _ => panic!("table"),
        })
        .collect::<Vec<_>>();
    let color = |value: u32| {
        Some(Color::rgb(
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
        ))
    };
    let row_shades = |table: &Table, row: usize| {
        table.rows[row]
            .cells
            .iter()
            .map(|cell| cell.shading)
            .collect::<Vec<_>>()
    };

    assert_eq!(
        row_shades(tables[0], 0),
        vec![
            color(0x010101),
            color(0x120002),
            color(0x210001),
            color(0x220002),
            color(0x010101),
            color(0x120002),
        ]
    );
    assert!(tables[1].bidi_visual);
    assert_eq!(
        row_shades(tables[1], 0),
        vec![color(0x220002), color(0x210001)]
    );
    assert_eq!(
        row_shades(tables[1], 1),
        vec![color(0x240004), color(0x230003)]
    );
    assert_eq!(
        row_shades(tables[2], 0),
        vec![color(0x220002), color(0x210001)]
    );
}

#[test]
fn conditional_cell_regions_respect_headers_spans_and_merge_owners() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="table" w:styleId="Lifecycle">
                <w:tblStylePr w:type="wholeTable"><w:tcPr><w:shd w:fill="010101"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="firstRow"><w:tcPr><w:shd w:fill="110001"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="firstCol"><w:tcPr><w:shd w:fill="120002"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="lastCol"><w:tcPr><w:shd w:fill="130003"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="nwCell"><w:tcPr><w:shd w:fill="210001"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="neCell"><w:tcPr><w:shd w:fill="220002"/></w:tcPr></w:tblStylePr>
                <w:tblStylePr w:type="seCell"><w:tcPr><w:shd w:fill="240004"/></w:tcPr></w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let two_cells = r#"<w:tc><w:p/></w:tc><w:tc><w:p/></w:tc>"#;
    let xml = format!(
        r#"<w:document><w:body>
            <w:tbl>
                <w:tblPr><w:tblStyle w:val="Lifecycle"/><w:tblLook w:firstRow="1" w:firstColumn="1" w:lastColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
                <w:tr><w:trPr><w:tblHeader/></w:trPr>{two_cells}</w:tr>
                <w:tr><w:trPr><w:tblHeader/></w:trPr>{two_cells}</w:tr>
                <w:tr><w:trPr><w:tblHeader/><w:cnfStyle w:firstRow="0"/></w:trPr>{two_cells}</w:tr>
                <w:tr>{two_cells}</w:tr>
            </w:tbl>
            <w:tbl>
                <w:tblPr><w:tblStyle w:val="Lifecycle"/><w:tblLook w:firstRow="1" w:firstColumn="1" w:lastColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
                <w:tr><w:tc><w:tcPr><w:gridSpan w:val="3"/></w:tcPr><w:p/></w:tc></w:tr>
                <w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
                <w:tr><w:tc><w:p/></w:tc></w:tr>
            </w:tbl>
            <w:tbl>
                <w:tblPr><w:tblStyle w:val="Lifecycle"/><w:tblLook w:firstRow="1" w:lastRow="1" w:firstColumn="1" w:lastColumn="1" w:noHBand="1" w:noVBand="1"/></w:tblPr>
                <w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p/></w:tc></w:tr>
                <w:tr><w:tc><w:tcPr><w:vMerge/><w:cnfStyle w:lastRowLastColumn="1"/></w:tcPr><w:p/></w:tc></w:tr>
            </w:tbl>
        </w:body></w:document>"#,
    );
    let blocks = parse_with_media_and_styles(&xml, HashMap::new(), styles);
    let tables = blocks
        .iter()
        .map(|block| match block {
            Block::Table(table) => table,
            _ => panic!("table"),
        })
        .collect::<Vec<_>>();
    let color = |value: u32| {
        Some(Color::rgb(
            ((value >> 16) & 0xff) as u8,
            ((value >> 8) & 0xff) as u8,
            (value & 0xff) as u8,
        ))
    };
    let row_shades = |table: &Table, row: usize| {
        table.rows[row]
            .cells
            .iter()
            .map(|cell| cell.shading)
            .collect::<Vec<_>>()
    };

    assert_eq!(tables[0].header_rows, 3);
    assert_eq!(
        row_shades(tables[0], 0),
        vec![color(0x210001), color(0x220002)]
    );
    assert_eq!(
        row_shades(tables[0], 1),
        vec![color(0x110001), color(0x110001)]
    );
    assert_eq!(
        row_shades(tables[0], 2),
        vec![color(0x120002), color(0x130003)]
    );
    assert_eq!(
        row_shades(tables[0], 3),
        vec![color(0x120002), color(0x130003)]
    );

    assert_eq!(row_shades(tables[1], 0), vec![color(0x220002)]);
    assert_eq!(
        row_shades(tables[1], 1),
        vec![color(0x120002), color(0x130003)]
    );
    assert_eq!(row_shades(tables[1], 2), vec![color(0x120002)]);

    assert_eq!(tables[2].rows[0].cells[0].row_span, 2);
    assert_eq!(tables[2].rows[0].cells[0].shading, color(0x220002));
    assert!(tables[2].rows[1].cells.is_empty());
}

#[test]
fn conditional_table_row_style_selection_and_precedence_are_bounded() {
    let styles = super::super::styles::parse(
        r#"<w:styles xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
            <w:style w:type="table" w:styleId="Precedence">
                <w:tblStylePr w:type="wholeTable">
                    <w:trPr><w:cantSplit/></w:trPr>
                </w:tblStylePr>
                <w:tblStylePr w:type="firstRow">
                    <w:trPr><w:cantSplit w:val="off"/></w:trPr>
                </w:tblStylePr>
                <w:tblStylePr w:type="lastRow">
                    <w:trPr><w:cantSplit/></w:trPr>
                </w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:styleId="Derived">
                <w:basedOn w:val="Precedence"/>
                <w:tblStylePr w:type="lastRow">
                    <w:trPr><w:cantSplit w:val="off"/></w:trPr>
                </w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:styleId="FirstOnly">
                <w:tblStylePr w:type="firstRow">
                    <w:trPr><w:cantSplit/></w:trPr>
                </w:tblStylePr>
            </w:style>
            <w:style w:type="table" w:styleId="LastOnly">
                <w:tblStylePr w:type="lastRow">
                    <w:trPr><w:cantSplit/></w:trPr>
                </w:tblStylePr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Precedence"/><w:tblLook w:firstRow="1" w:lastRow="1"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>first off</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>whole on</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>last on</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Derived"/><w:tblLook w:val="0060"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>both, last off</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Precedence"/><w:tblLook w:firstRow="0" w:lastRow="0" w:val="0060"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>named attributes win</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="FirstOnly"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>Word default first</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:tc><w:p><w:r><w:t>not first</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Precedence"/><w:tblLook w:firstRow="0" w:lastRow="0"/></w:tblPr>
            <w:tr><w:trPr><w:cnfStyle w:firstRow="1"/></w:trPr><w:tc><w:p><w:r><w:t>explicit first off</w:t></w:r></w:p></w:tc></w:tr>
            <w:tr><w:trPr><w:cnfStyle w:val="010000000000"/></w:trPr><w:tc><w:p><w:r><w:t>explicit last on</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="FirstOnly"/><w:tblLook w:firstRow="1"/></w:tblPr>
            <w:tr><w:trPr><w:cnfStyle w:firstRow="0"/></w:trPr><w:tc><w:p><w:r><w:t>explicit mask suppresses position</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="FirstOnly"/><w:tblLook w:firstRow="1"/></w:tblPr>
            <w:tr><w:trPr><w:cnfStyle w:val="malformed"/></w:trPr><w:tc><w:p><w:r><w:t>malformed mask falls back</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="FirstOnly"/><w:tblLook w:firstRow="0"/></w:tblPr>
            <w:tr><w:trPr><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:cnfStyle w:firstRow="1"/></mc:Choice>
                <mc:Fallback><w:cnfStyle w:firstRow="0"/></mc:Fallback>
            </mc:AlternateContent></w:trPr><w:tc><w:p><w:r><w:t>selected row mask</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="LastOnly"/><w:tblPrChange><w:tblPr><w:tblLook w:lastRow="1"/></w:tblPr></w:tblPrChange></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>history ignored</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Precedence"/><w:tblLook w:firstRow="1" w:lastRow="1"/></w:tblPr>
            <w:tr><w:trPr><w:cantSplit w:val="off"/></w:trPr><w:tc><w:p><w:r><w:t>direct off wins</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="Derived"/><w:tblLook w:firstRow="1" w:lastRow="1"/></w:tblPr>
            <w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:p><w:r><w:t>direct on wins</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:tblStyle w:val="FirstOnly"/><mc:AlternateContent>
                <mc:Choice Requires="w14"><w:tblLook w:firstRow="1"/></mc:Choice>
                <mc:Fallback><w:tblLook w:firstRow="0"/></mc:Fallback>
            </mc:AlternateContent></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>selected table look</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (_, _, _, table_rows, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(
        table_rows,
        vec![
            vec![
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(true),
            ],
            vec![TableRowPaginationHint::cant_split(false)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
            ],
            vec![
                TableRowPaginationHint::cant_split(false),
                TableRowPaginationHint::cant_split(true),
            ],
            vec![TableRowPaginationHint::cant_split(false)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(false)],
            vec![TableRowPaginationHint::cant_split(false)],
            vec![TableRowPaginationHint::cant_split(true)],
            vec![TableRowPaginationHint::cant_split(true)],
        ]
    );
}

#[test]
fn captures_direct_table_cell_pagination_with_surviving_cell_alignment() {
    let styles = super::super::styles::parse(
        r#"<w:styles>
            <w:style w:type="paragraph" w:styleId="Kept">
                <w:pPr><w:keepNext/><w:keepLines/><w:widowControl w:val="off"/></w:pPr>
            </w:style>
        </w:styles>"#,
    );
    let xml = r#"<w:document><w:body>
        <w:p><w:r><w:t>before</w:t></w:r></w:p>
        <w:tbl>
            <w:tr>
                <w:tc><w:p><w:pPr><w:pStyle w:val="Kept"/><w:keepNext w:val="0"/></w:pPr><w:r><w:t>one</w:t><w:br w:type="page"/><w:t>two</w:t></w:r></w:p></w:tc>
                <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>owner</w:t></w:r></w:p></w:tc>
                <w:tc><w:sdt><w:sdtContent><w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>wrapped ceiling</w:t></w:r></w:p></w:sdtContent></w:sdt></w:tc>
            </w:tr>
            <w:tr>
                <w:tc><w:p><w:pPr><w:widowControl w:val="off"/></w:pPr><w:r><w:t>disabled</w:t></w:r></w:p></w:tc>
                <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>dropped continuation</w:t></w:r></w:p></w:tc>
                <w:tc><w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>survivor</w:t></w:r></w:p></w:tc>
            </w:tr>
        </w:tbl>
        <w:p><w:r><w:t>after</w:t></w:r></w:p>
    </w:body></w:document>"#;

    let (blocks, _, _, _, table_cells, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), styles, true);

    assert_eq!(table_cells.len(), blocks.len());
    assert!(table_cells[0].is_empty());
    assert_eq!(
        table_cells[1],
        vec![
            vec![
                vec![
                    Some(PaginationHint {
                        keep_next: false,
                        keep_lines: true,
                        widow_control: false,
                        after_blank: false,
                    }),
                    None,
                    Some(PaginationHint {
                        keep_next: false,
                        keep_lines: true,
                        widow_control: false,
                        after_blank: false,
                    }),
                ],
                vec![Some(PaginationHint {
                    widow_control: true,
                    ..PaginationHint::default()
                })],
                vec![Some(PaginationHint {
                    keep_lines: true,
                    widow_control: true,
                    ..PaginationHint::default()
                })],
            ],
            vec![
                vec![Some(PaginationHint::default())],
                vec![Some(PaginationHint {
                    keep_next: true,
                    widow_control: true,
                    ..PaginationHint::default()
                })],
            ],
        ]
    );
    assert!(table_cells[2].is_empty());
}

#[test]
fn captures_wrapped_table_cell_pagination_in_selected_block_order() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl><w:tr>
            <w:tc><w:sdt><w:sdtContent>
                <w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>sdt</w:t></w:r></w:p>
            </w:sdtContent></w:sdt></w:tc>
            <w:tc><w:customXml>
                <w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>custom</w:t></w:r></w:p>
            </w:customXml></w:tc>
            <w:tc><w:smartTag>
                <w:p><w:pPr><w:widowControl w:val="off"/></w:pPr><w:r><w:t>smart</w:t></w:r></w:p>
            </w:smartTag></w:tc>
            <w:tc><w:ins>
                <w:p><w:pPr><w:keepLines w:val="off"/></w:pPr><w:r><w:t>inserted</w:t></w:r></w:p>
            </w:ins></w:tc>
            <w:tc><w:moveTo>
                <w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>moved</w:t></w:r></w:p>
            </w:moveTo></w:tc>
            <w:tc><mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>choice</w:t></w:r></w:p>
                </mc:Choice>
                <mc:Fallback>
                    <w:p><w:pPr><w:keepLines w:val="off"/></w:pPr><w:r><w:t>fallback</w:t></w:r></w:p>
                </mc:Fallback>
            </mc:AlternateContent></w:tc>
            <w:tc><w:customXml><w:ins><w:sdtContent>
                <w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>before</w:t><w:br w:type="page"/><w:t>after</w:t></w:r></w:p>
            </w:sdtContent></w:ins></w:customXml></w:tc>
            <w:tc><w:customXml>
                <w:tbl><w:tr><w:tc><w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>nested</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            </w:customXml></w:tc>
        </w:tr></w:tbl>
    </w:body></w:document>"#;

    let (blocks, _, _, _, table_cells, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), Styles::default(), true);

    assert_eq!(blocks.len(), 1);
    assert_eq!(table_cells.len(), blocks.len());
    assert_eq!(
        table_cells[0][0],
        vec![
            vec![Some(PaginationHint {
                keep_lines: true,
                widow_control: true,
                ..PaginationHint::default()
            })],
            vec![Some(PaginationHint {
                keep_next: true,
                widow_control: true,
                ..PaginationHint::default()
            })],
            vec![Some(PaginationHint::default())],
            vec![Some(PaginationHint {
                widow_control: true,
                ..PaginationHint::default()
            })],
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
            vec![
                Some(PaginationHint {
                    keep_next: true,
                    widow_control: true,
                    ..PaginationHint::default()
                }),
                None,
                Some(PaginationHint {
                    keep_next: true,
                    widow_control: true,
                    ..PaginationHint::default()
                }),
            ],
            vec![None],
        ]
    );
}

#[test]
fn captures_nested_table_cell_pagination_recursively() {
    let xml = r#"<w:document><w:body>
        <w:tbl><w:tr><w:tc>
            <w:tbl><w:tr><w:tc>
                <w:p><w:pPr><w:keepLines/><w:widowControl w:val="off"/></w:pPr>
                    <w:r><w:t>nested</w:t></w:r>
                </w:p>
            </w:tc></w:tr></w:tbl>
            <w:p/>
        </w:tc></w:tr></w:tbl>
    </w:body></w:document>"#;

    let (blocks, _, _, _, _, nested_tables, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), Styles::default(), true);

    let nested = nested_tables[0][0][0][0]
        .as_ref()
        .expect("nested table block carries recursive pagination state");
    assert_eq!(nested.rows, vec![TableRowPaginationHint::cant_split(false)]);
    assert_eq!(
        nested.cells,
        vec![vec![vec![Some(PaginationHint {
            keep_lines: true,
            widow_control: false,
            ..PaginationHint::default()
        })]]]
    );
    assert!(nested.nested.is_empty());
    assert_eq!(blocks.len(), 1);
}

#[test]
fn table_cell_line_spacing_tracks_fragments_nested_tables_and_merge_owners() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tr>
                <w:tc>
                    <w:tcPr><w:vMerge w:val="restart"/></w:tcPr>
                    <w:p><w:pPr><w:spacing w:line="240" w:lineRule="exact"/></w:pPr>
                        <w:r><w:t>before</w:t><w:br w:type="page"/><w:t>after</w:t></w:r>
                    </w:p>
                </w:tc>
                <w:tc><w:customXml><mc:AlternateContent>
                    <mc:Choice Requires="w14">
                        <w:tbl><w:tr><w:tc>
                            <w:p><w:pPr><w:spacing w:line="800" w:lineRule="atLeast"/></w:pPr>
                                <w:r><w:t>selected nested</w:t></w:r>
                            </w:p>
                        </w:tc></w:tr></w:tbl>
                    </mc:Choice>
                    <mc:Fallback>
                        <w:p><w:pPr><w:spacing w:line="1980" w:lineRule="exact"/></w:pPr>
                            <w:r><w:t>fallback</w:t></w:r>
                        </w:p>
                    </mc:Fallback>
                </mc:AlternateContent></w:customXml></w:tc>
            </w:tr>
            <w:tr>
                <w:tc>
                    <w:tcPr><w:vMerge/></w:tcPr>
                    <w:p><w:pPr><w:spacing w:line="2000" w:lineRule="exact"/></w:pPr>
                        <w:r><w:t>dropped continuation</w:t></w:r>
                    </w:p>
                </w:tc>
                <w:tc><w:p><w:pPr><w:spacing w:line="600" w:lineRule="atLeast"/></w:pPr>
                    <w:r><w:t>survivor</w:t></w:r>
                </w:p></w:tc>
            </w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (blocks, _, _, _, _, nested_tables, table_cell_line_spacing) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), Styles::default(), true);

    assert_eq!(table_cell_line_spacing.len(), blocks.len());
    assert_eq!(table_cell_line_spacing[0].len(), 2);
    assert_eq!(table_cell_line_spacing[0][0].len(), 2);
    assert_eq!(table_cell_line_spacing[0][1].len(), 1);
    assert_eq!(
        table_cell_line_spacing[0][0][0],
        vec![
            Some(LineSpacingHint::Exact(12.0)),
            None,
            Some(LineSpacingHint::Exact(12.0)),
        ]
    );
    assert_eq!(table_cell_line_spacing[0][0][1], vec![None]);
    assert_eq!(
        table_cell_line_spacing[0][1][0],
        vec![Some(LineSpacingHint::AtLeast(30.0))]
    );

    let nested = nested_tables[0][0][1][0]
        .as_ref()
        .expect("selected nested table carries line-spacing state");
    assert_eq!(
        nested.cell_line_spacing,
        vec![vec![vec![Some(LineSpacingHint::AtLeast(40.0))]]]
    );
    assert!(nested.nested.is_empty());
}

#[test]
fn nested_table_pagination_tracks_selected_wrappers_and_merge_survivors() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tr>
                <w:tc>
                    <w:tcPr><w:vMerge w:val="restart"/></w:tcPr>
                    <w:tbl><w:tr><w:tc>
                        <w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>owner</w:t></w:r></w:p>
                    </w:tc></w:tr></w:tbl>
                </w:tc>
                <w:tc><w:p><w:r><w:t>peer</w:t></w:r></w:p></w:tc>
            </w:tr>
            <w:tr>
                <w:tc>
                    <w:tcPr><w:vMerge/></w:tcPr>
                    <w:tbl><w:tr><w:tc>
                        <w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>dropped</w:t></w:r></w:p>
                    </w:tc></w:tr></w:tbl>
                </w:tc>
                <w:tc>
                    <w:tcPr><w:gridSpan w:val="2"/></w:tcPr>
                    <w:customXml><mc:AlternateContent>
                        <mc:Choice Requires="w14">
                            <w:tbl><w:tr><w:tc>
                                <w:sdt><w:sdtContent>
                                    <w:tbl><w:tr><w:tc>
                                        <w:p><w:pPr><w:keepLines/><w:widowControl w:val="off"/></w:pPr>
                                            <w:r><w:t>deep</w:t></w:r>
                                        </w:p>
                                    </w:tc></w:tr></w:tbl>
                                </w:sdtContent></w:sdt>
                                <w:p><w:pPr><w:keepNext/></w:pPr><w:r><w:t>trail</w:t></w:r></w:p>
                            </w:tc></w:tr></w:tbl>
                        </mc:Choice>
                        <mc:Fallback>
                            <w:tbl><w:tr><w:tc>
                                <w:p><w:r><w:t>fallback</w:t></w:r></w:p>
                            </w:tc></w:tr></w:tbl>
                        </mc:Fallback>
                    </mc:AlternateContent></w:customXml>
                </w:tc>
            </w:tr>
        </w:tbl>
    </w:body></w:document>"#;

    let (blocks, _, _, _, _, nested_tables, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), Styles::default(), true);

    let Block::Table(outer) = &blocks[0] else {
        panic!("outer table");
    };
    assert_eq!(outer.rows[0].cells[0].row_span, 2);
    assert_eq!(outer.rows[1].cells.len(), 1);
    assert_eq!(outer.rows[1].cells[0].col_span, 2);
    let Block::Table(selected_table) = &outer.rows[1].cells[0].blocks[0] else {
        panic!("selected nested table");
    };
    let Block::Table(deep_table) = &selected_table.rows[0].cells[0].blocks[0] else {
        panic!("second nested table level");
    };
    let Block::Paragraph(deep_paragraph) = &deep_table.rows[0].cells[0].blocks[0] else {
        panic!("deep paragraph");
    };
    let Block::Paragraph(trail_paragraph) = &selected_table.rows[0].cells[0].blocks[1] else {
        panic!("selected trailing paragraph");
    };
    assert_eq!(deep_paragraph.text(), "deep");
    assert_eq!(trail_paragraph.text(), "trail");

    let outer_nested = &nested_tables[0];
    assert_eq!(outer_nested.len(), 2);
    assert_eq!(outer_nested[0].len(), 2);
    assert_eq!(outer_nested[1].len(), 1);
    let selected = outer_nested[1][0][0]
        .as_ref()
        .expect("surviving selected nested table");
    assert_eq!(
        selected.cells[0][0],
        vec![
            None,
            Some(PaginationHint {
                keep_next: true,
                widow_control: true,
                ..PaginationHint::default()
            }),
        ]
    );
    let deep = selected.nested[0][0][0]
        .as_ref()
        .expect("second nested level");
    assert_eq!(
        deep.cells[0][0],
        vec![Some(PaginationHint {
            keep_lines: true,
            widow_control: false,
            ..PaginationHint::default()
        })]
    );
    assert!(deep.nested.is_empty());
}

#[test]
fn deeply_nested_table_pagination_stops_at_the_depth_limit() {
    let nesting = MAX_DEPTH + 4;
    let mut xml = String::from("<w:document><w:body>");
    for _ in 0..nesting {
        xml.push_str("<w:tbl><w:tr><w:tc>");
    }
    xml.push_str("<w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>too deep</w:t></w:r></w:p>");
    for _ in 0..nesting {
        xml.push_str("</w:tc></w:tr></w:tbl>");
    }
    xml.push_str("</w:body></w:document>");

    let (blocks, _, _, _, _, nested_tables, table_cell_line_spacing) =
        parse_with_media_styles_and_pagination(&xml, HashMap::new(), Styles::default(), true);

    assert_eq!(blocks.len(), 1);
    assert_eq!(nested_tables.len(), blocks.len());
    assert_eq!(table_cell_line_spacing.len(), blocks.len());
}

#[test]
fn malformed_nested_table_pagination_remains_aligned() {
    let xml = r#"<w:document><w:body><w:tbl><w:tr><w:tc>
        <w:tbl><w:tr><w:tc>
            <w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>truncated</w:t></w:r>"#;

    let (blocks, _, _, _, _, nested_tables, table_cell_line_spacing) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), Styles::default(), true);

    assert_eq!(nested_tables.len(), blocks.len());
    assert_eq!(table_cell_line_spacing.len(), blocks.len());
}

#[test]
fn deeply_wrapped_table_cell_pagination_stops_at_the_depth_limit() {
    let nesting = MAX_DEPTH + 4;
    let mut xml = String::from("<w:document><w:body><w:tbl><w:tr><w:tc>");
    for _ in 0..nesting {
        xml.push_str("<w:customXml>");
    }
    xml.push_str("<w:p><w:pPr><w:keepLines/></w:pPr><w:r><w:t>too deep</w:t></w:r></w:p>");
    for _ in 0..nesting {
        xml.push_str("</w:customXml>");
    }
    xml.push_str("</w:tc></w:tr></w:tbl></w:body></w:document>");

    let (blocks, _, _, _, table_cells, _, _) =
        parse_with_media_styles_and_pagination(&xml, HashMap::new(), Styles::default(), true);

    assert_eq!(blocks.len(), 1);
    assert_eq!(table_cells.len(), blocks.len());
    assert_eq!(table_cells[0][0], vec![Vec::new()]);
}

#[test]
fn hyperlink_instruction_rejects_trailing_non_switch_tokens() {
    assert_eq!(
        hyperlink_instr_url(r#"HYPERLINK "https://example.com" \o "tip""#).as_deref(),
        Some("https://example.com")
    );
    assert_eq!(
        hyperlink_instr_url(r#"HYPERLINK "https://example.com" "extra "#),
        None
    );
    assert_eq!(
        hyperlink_instr_url(r#"HYPERLINK "https://example.com" extra"#),
        None
    );
}

#[test]
fn hyperlink_anchor_trims_ooxml_value() {
    let xml = r#"<w:document><w:body><w:p>
        <w:hyperlink w:anchor=" TargetBookmark "><w:r><w:t>Jump</w:t></w:r></w:hyperlink>
    </w:p></w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para");
    };
    assert!(matches!(
        &p.runs[0].field,
        FieldRole::Hyperlink { url } if url == "#TargetBookmark"
    ));
}

#[test]
fn empty_unsupported_simple_fields_are_counted_in_model_inventory() {
    let xml = r#"<w:document><w:body><w:p>
        <w:fldSimple w:instr=" DOESNOTEXIST "/>
        <w:fldSimple w:instr=" CUSTOMEMPTY "></w:fldSimple>
    </w:p></w:body></w:document>"#;
    let blocks = parse(xml);

    let inventory = crate::report::feature_inventory_for_model(&blocks);

    assert_eq!(inventory.fields, 2);
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![
            crate::FieldKindCount {
                kind: FieldKind::Unknown("DOESNOTEXIST".to_string()),
                count: 1,
            },
            crate::FieldKindCount {
                kind: FieldKind::Unknown("CUSTOMEMPTY".to_string()),
                count: 1,
            },
        ]
    );
    assert_eq!(
        inventory.unsupported_field_reasons,
        vec![crate::FieldEvaluationReasonCount {
            reason: crate::FieldEvaluationReason::UnknownField,
            count: 2,
        }]
    );
    #[cfg(feature = "render")]
    {
        let render_inventory = crate::report::render_inventory_for_model(&blocks);
        assert_eq!(render_inventory.fields, inventory.fields);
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

#[test]
fn empty_unsupported_complex_fields_are_counted_in_model_inventory() {
    let xml = r#"<w:document><w:body><w:p>
        <w:r><w:fldChar w:fldCharType="begin"/></w:r>
        <w:r><w:instrText> CUSTOMCOMPLEX </w:instrText></w:r>
        <w:r><w:fldChar w:fldCharType="end"/></w:r>
    </w:p></w:body></w:document>"#;
    let blocks = parse(xml);

    let inventory = crate::report::feature_inventory_for_model(&blocks);

    assert_eq!(inventory.fields, 1);
    assert_eq!(
        inventory.unsupported_field_kinds,
        vec![crate::FieldKindCount {
            kind: FieldKind::Unknown("CUSTOMCOMPLEX".to_string()),
            count: 1,
        }]
    );
    assert_eq!(
        inventory.unsupported_field_reasons,
        vec![crate::FieldEvaluationReasonCount {
            reason: crate::FieldEvaluationReason::UnknownField,
            count: 1,
        }]
    );
    #[cfg(feature = "render")]
    {
        let render_inventory = crate::report::render_inventory_for_model(&blocks);
        assert_eq!(render_inventory.fields, inventory.fields);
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

fn raw_merge_cell(vmerge: VMerge) -> CellRaw {
    CellRaw {
        blocks: Vec::new(),
        pagination: Vec::new(),
        line_spacing: Vec::new(),
        nested_tables: Vec::new(),
        tab_stops: Vec::new(),
        column_break_offsets: Vec::new(),
        blank_paragraphs: Vec::new(),
        col_span: 1,
        vmerge,
        shading: None,
        shading_declared: false,
        valign: VCell::Top,
        valign_declared: false,
        width_pct: None,
        width_pct_declared: false,
        margins: CellMarginSpec::default(),
        style_regions: None,
        leading_keep_next: false,
    }
}

#[test]
fn paragraph_runs_with_emphasis() {
    let xml = r#"<w:document><w:body>
        <w:p><w:r><w:t>plain </w:t></w:r>
             <w:r><w:rPr><w:b/></w:rPr><w:t>bold</w:t></w:r>
             <w:r><w:rPr><w:i/></w:rPr><w:t> ital</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para");
    };
    assert_eq!(p.text(), "plain bold ital");
    assert!(p.runs[1].props.bold);
    assert!(p.runs[2].props.italic);
}

#[test]
fn paragraph_and_run_string_attrs_trim_ooxml_values() {
    let xml = r#"<w:document><w:body>
        <w:p><w:pPr><w:jc w:val=" center "/></w:pPr>
            <w:r><w:rPr><w:rFonts w:ascii=" Arial " w:eastAsia=" 맑은 고딕 "/><w:highlight w:val=" yellow "/></w:rPr><w:t>Styled</w:t></w:r>
        </w:p>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para");
    };
    assert_eq!(p.props.align, Align::Center);
    assert_eq!(p.runs[0].props.font.as_deref(), Some("맑은 고딕"));
    assert_eq!(p.runs[0].props.highlight.as_deref(), Some("yellow"));
}

#[test]
fn extracts_textbox_text_once_across_alternate_content() {
    // The same box is serialized as a DrawingML Choice and a VML Fallback; its
    // text must be recovered exactly once.
    let xml = r#"<w:document><w:body>
        <w:p>
            <w:r><w:t>본문 </w:t></w:r>
            <w:r><w:drawing><mc:AlternateContent>
                <mc:Choice Requires="wps"><wps:wsp><wps:txbx><w:txbxContent>
                    <w:p><w:r><w:t>박스 텍스트</w:t></w:r></w:p>
                </w:txbxContent></wps:txbx></wps:wsp></mc:Choice>
                <mc:Fallback><w:pict><v:shape><v:textbox><w:txbxContent>
                    <w:p><w:r><w:t>박스 텍스트</w:t></w:r></w:p>
                </w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback>
            </mc:AlternateContent></w:drawing></w:r>
        </w:p>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para")
    };
    let text = p.text();
    assert!(text.contains("본문"), "body run lost: {text:?}");
    assert!(
        text.contains("박스 텍스트"),
        "textbox text missing: {text:?}"
    );
    assert_eq!(
        text.matches("박스 텍스트").count(),
        1,
        "textbox text double-counted across AlternateContent: {text:?}"
    );
}

#[test]
fn extracts_floating_shape_text_at_run_level() {
    // A floating shape sits as <w:r><mc:AlternateContent> (Choice=DrawingML,
    // Fallback=VML) directly under the run — its text box must be recovered
    // once, not skipped (the previous behavior dropped the whole shape).
    let xml = r#"<w:document><w:body><w:p>
        <w:r><w:t>본문 </w:t></w:r>
        <w:r><mc:AlternateContent>
            <mc:Choice Requires="wps"><w:drawing><wps:wsp><wps:txbx><w:txbxContent>
                <w:p><w:r><w:t>도형 속 글자</w:t></w:r></w:p>
            </w:txbxContent></wps:txbx></wps:wsp></w:drawing></mc:Choice>
            <mc:Fallback><w:pict><v:shape><v:textbox><w:txbxContent>
                <w:p><w:r><w:t>도형 속 글자</w:t></w:r></w:p>
            </w:txbxContent></v:textbox></v:shape></w:pict></mc:Fallback>
        </mc:AlternateContent></w:r>
    </w:p></w:body></w:document>"#;
    let Block::Paragraph(p) = &parse(xml)[0] else {
        panic!("para")
    };
    let t = p.text();
    assert!(t.contains("본문"), "body lost: {t:?}");
    assert!(t.contains("도형 속 글자"), "shape text missing: {t:?}");
    assert_eq!(
        t.matches("도형 속 글자").count(),
        1,
        "shape text doubled: {t:?}"
    );
}

#[test]
fn image_rotation_trims_ooxml_units() {
    let mut media = HashMap::new();
    media.insert("rIdImg".to_string(), Image::default());
    let xml = r#"<w:document><w:body><w:p><w:r><w:drawing><wp:inline>
        <a:blip r:embed="rIdImg"/>
        <a:xfrm rot=" 5400000 "/>
    </wp:inline></w:drawing></w:r></w:p></w:body></w:document>"#;
    let blocks = parse_with_media(xml, media);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para");
    };
    let image = p
        .runs
        .iter()
        .find_map(|run| run.image.as_ref())
        .expect("image run");
    assert_eq!(image.rotation_degrees, Some(90));
}

#[test]
fn drawing_image_uses_selected_docpr_description_as_alt_text() {
    let mut media = HashMap::new();
    media.insert("rIdImg".to_string(), Image::default());
    let xml = r#"<w:document><w:body><w:p><w:r><w:drawing>
        <mc:AlternateContent>
            <mc:Choice Requires="w14"><wp:inline>
                <wp:docPr id="1" name="Choice" descr=" Choice &amp; alt "/>
                <a:blip r:embed="rIdImg"/>
            </wp:inline></mc:Choice>
            <mc:Fallback><wp:inline>
                <wp:docPr id="2" name="Fallback" descr="Fallback alt"/>
                <a:blip r:embed="rIdImg"/>
            </wp:inline></mc:Fallback>
        </mc:AlternateContent>
    </w:drawing></w:r></w:p></w:body></w:document>"#;
    let blocks = parse_with_media(xml, media);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para");
    };
    let image = p
        .runs
        .iter()
        .find_map(|run| run.image.as_ref())
        .expect("image run");
    assert_eq!(image.alt.as_deref(), Some("Choice & alt"));
}

#[test]
fn drawing_alt_text_is_scoped_per_media_occurrence() {
    let mut media = HashMap::new();
    media.insert("rIdShared".to_string(), Image::default());
    let xml = r#"<w:document><w:body>
        <w:p><w:r><w:drawing><wp:inline>
            <wp:docPr id="1" name="First" descr="First alt"/>
            <a:blip r:embed="rIdShared"/>
        </wp:inline></w:drawing></w:r></w:p>
        <w:p><w:r><w:drawing><wp:inline>
            <wp:docPr id="2" name="Second" descr="Second alt"/>
            <a:blip r:embed="rIdShared"/>
        </wp:inline></w:drawing></w:r></w:p>
    </w:body></w:document>"#;
    let blocks = parse_with_media(xml, media);
    let observed = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Paragraph(paragraph) => paragraph
                .runs
                .iter()
                .find_map(|run| run.image.as_ref())
                .and_then(|image| image.alt.as_deref()),
            _ => None,
        })
        .collect::<Vec<_>>();

    assert_eq!(observed, ["First alt", "Second alt"]);
}

#[test]
fn floating_image_offsets_trim_relative_from() {
    let mut media = HashMap::new();
    media.insert("rIdImg".to_string(), Image::default());
    let xml = r#"<w:document><w:body><w:p><w:r><w:drawing><wp:anchor>
        <wp:positionH relativeFrom=" page "><wp:posOffset>91440</wp:posOffset></wp:positionH>
        <wp:positionV relativeFrom=" page "><wp:posOffset>182880</wp:posOffset></wp:positionV>
        <a:blip r:embed="rIdImg"/>
    </wp:anchor></w:drawing></w:r></w:p></w:body></w:document>"#;
    let blocks = parse_with_media(xml, media);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para");
    };
    let image = p
        .runs
        .iter()
        .find_map(|run| run.image.as_ref())
        .expect("image run");
    assert_eq!(image.floating_offset_emu, Some((91440, 182880)));
}

#[test]
fn scans_header_footer_references() {
    let xml = r#"<w:document><w:body>
        <w:p><w:r><w:t>x</w:t></w:r></w:p>
        <w:sectPr>
            <w:headerReference w:type="default" r:id="rIdH"/>
            <w:headerReference w:type=" " r:id=" rIdDefault "/>
            <w:headerReference w:type="first" r:id=" "/>
            <w:footerReference w:type="default" r:id="rIdF"/>
            <w:footerReference w:type="even" r:id=" "/>
            <w:headerReference w:type="first" r:id="rIdH1"/>
        </w:sectPr>
    </w:body></w:document>"#;
    let (headers, footers) = scan_hf_refs(xml);
    assert_eq!(
        headers,
        vec![
            HeaderFooterRef {
                rel_id: "rIdH".to_string(),
                type_name: "default".to_string()
            },
            HeaderFooterRef {
                rel_id: "rIdDefault".to_string(),
                type_name: "default".to_string()
            },
            HeaderFooterRef {
                rel_id: "rIdH1".to_string(),
                type_name: "first".to_string()
            }
        ]
    );
    assert_eq!(
        footers,
        vec![HeaderFooterRef {
            rel_id: "rIdF".to_string(),
            type_name: "default".to_string()
        }]
    );
}

#[test]
fn scans_header_footer_references_use_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:sectPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:headerReference w:type="default" r:id="rIdChoiceHeader"/>
                    <w:footerReference w:type="first" r:id="rIdChoiceFooter"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:headerReference w:type="default" r:id="rIdFallbackHeader"/>
                    <w:footerReference w:type="first" r:id="rIdFallbackFooter"/>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:sectPr>
    </w:body></w:document>"#;
    let (headers, footers) = scan_hf_refs(xml);
    assert_eq!(
        headers,
        vec![HeaderFooterRef {
            rel_id: "rIdChoiceHeader".to_string(),
            type_name: "default".to_string()
        }]
    );
    assert_eq!(
        footers,
        vec![HeaderFooterRef {
            rel_id: "rIdChoiceFooter".to_string(),
            type_name: "first".to_string()
        }]
    );
}

#[test]
fn scans_header_footer_distances_by_revision_view_and_selected_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:del><w:sectPr><w:pgMar w:header="100" w:footer="200"/></w:sectPr></w:del>
        <w:ins><w:sectPr><w:pgMar w:header="300" w:footer="400"/></w:sectPr></w:ins>
        <w:sectPr>
            <w:sectPrChange><w:sectPr><w:pgMar w:header="500" w:footer="600"/></w:sectPr></w:sectPrChange>
            <mc:AlternateContent>
                <mc:Choice Requires="w14"><w:pgMar w:header="700" w:footer="800"/></mc:Choice>
                <mc:Fallback><w:pgMar w:header="900" w:footer="1000"/></mc:Fallback>
            </mc:AlternateContent>
        </w:sectPr>
    </w:body></w:document>"#;

    let accepted = scan_hf_ref_sections(xml);
    assert_eq!(accepted.len(), 2);
    assert_eq!(accepted[0].header_distance_twips, Some(300));
    assert_eq!(accepted[0].footer_distance_twips, Some(400));
    assert_eq!(accepted[1].header_distance_twips, Some(700));
    assert_eq!(accepted[1].footer_distance_twips, Some(800));

    let rejected = scan_hf_ref_sections_for_revision_reject(xml);
    assert_eq!(rejected.len(), 2);
    assert_eq!(rejected[0].header_distance_twips, Some(100));
    assert_eq!(rejected[0].footer_distance_twips, Some(200));
    assert_eq!(rejected[1].header_distance_twips, Some(700));
    assert_eq!(rejected[1].footer_distance_twips, Some(800));
}

#[test]
fn header_footer_distance_scanner_ignores_invalid_unsigned_twips() {
    let xml = r#"<w:document><w:body>
        <w:p><w:pPr><w:sectPr><w:pgMar w:header="-1" w:footer="invalid"/></w:sectPr></w:pPr></w:p>
        <w:sectPr><w:pgMar w:header=" 720 " w:footer="4294967296"/></w:sectPr>
    </w:body></w:document>"#;
    let sections = scan_hf_ref_sections(xml);

    assert_eq!(sections.len(), 2);
    assert_eq!(sections[0].header_distance_twips, None);
    assert_eq!(sections[0].footer_distance_twips, None);
    assert_eq!(sections[1].header_distance_twips, Some(720));
    assert_eq!(sections[1].footer_distance_twips, None);
}

#[test]
fn scans_final_section_page_number_start_only() {
    let no_final_restart = r#"<w:document><w:body>
        <w:p><w:pPr><w:sectPr><w:pgNumType w:start="3" w:fmt="upperRoman"/></w:sectPr></w:pPr></w:p>
        <w:sectPr/>
    </w:body></w:document>"#;
    assert_eq!(scan_page_number_start(no_final_restart), None);
    assert_eq!(scan_page_number_format(no_final_restart), None);

    let final_restart = r#"<w:document><w:body>
        <w:p><w:pPr><w:sectPr><w:pgNumType w:start="3"/></w:sectPr></w:pPr></w:p>
        <w:sectPr><w:pgNumType w:start="7" w:fmt="decimalZero"/></w:sectPr>
    </w:body></w:document>"#;
    assert_eq!(scan_page_number_start(final_restart), Some(7));
    assert_eq!(
        scan_page_number_format(final_restart),
        Some(PageNumberFormat::DecimalZero)
    );
}

#[test]
fn scans_final_section_page_number_uses_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:sectPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:pgNumType w:start="7" w:fmt="decimalZero"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:pgNumType w:start="12" w:fmt="upperRoman"/>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:sectPr>
    </w:body></w:document>"#;
    assert_eq!(scan_page_number_start(xml), Some(7));
    assert_eq!(
        scan_page_number_format(xml),
        Some(PageNumberFormat::DecimalZero)
    );
}

#[test]
fn page_orientation_trims_ooxml_value() {
    let xml = r#"<w:document><w:body>
        <w:p><w:pPr><w:sectPr><w:pgSz w:w="15840" w:h="12240" w:orient=" landscape "/></w:sectPr></w:pPr><w:r><w:t>x</w:t></w:r></w:p>
    </w:body></w:document>"#;
    assert!(scan_page_setup(xml).landscape);
    let blocks = parse(xml);
    let section = blocks
        .iter()
        .find_map(|block| match block {
            Block::SectionBreak(section) => Some(section),
            _ => None,
        })
        .expect("section break");
    assert!(section.page.landscape);
}

#[test]
fn page_setup_uses_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:sectPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>
                    <w:pgMar w:left="720" w:right="1080" w:top="1440" w:bottom="1800"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:pgSz w:w="12240" w:h="15840"/>
                    <w:pgMar w:left="1440" w:right="1440" w:top="1440" w:bottom="1440"/>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:sectPr>
    </w:body></w:document>"#;
    let page = scan_page_setup(xml);

    assert!(page.landscape);
    assert_eq!(page.width_pt, 792.0);
    assert_eq!(page.height_pt, 612.0);
    assert_eq!(page.margin_pt, 36.0);
    assert_eq!(page.margin_left_pt, Some(36.0));
    assert_eq!(page.margin_right_pt, Some(54.0));
    assert_eq!(page.margin_top_pt, Some(72.0));
    assert_eq!(page.margin_bottom_pt, Some(90.0));
}

#[test]
fn final_section_setup_scanners_use_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:sectPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:cols w:num="2"/>
                    <w:textDirection w:val="tbRl"/>
                    <w:docGrid w:type="lines" w:linePitch="360" w:charSpace="120"/>
                    <w:titlePg/>
                </mc:Choice>
                <mc:Fallback>
                    <w:cols w:num="5"/>
                    <w:textDirection w:val="lrTb"/>
                    <w:docGrid w:type="snapToChars" w:linePitch="720" w:charSpace="240"/>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:sectPr>
    </w:body></w:document>"#;

    assert_eq!(scan_section_columns(xml), Some(2));
    assert_eq!(
        scan_section_text_direction(xml),
        Some(TextDirection::TopToBottomRightToLeft)
    );
    assert_eq!(
        scan_section_doc_grid(xml),
        Some(DocGrid {
            grid_type: DocGridType::Lines,
            line_pitch: Some(360),
            character_space: Some(120),
        })
    );
    assert!(scan_section_title_page(xml));
}

#[test]
fn final_section_column_spacing_uses_equal_current_branch_only() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:sectPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:cols w:num="2" w:equalWidth="true" w:space="960"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:cols w:num="2" w:space="240"/>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:sectPr>
    </w:body></w:document>"#;

    assert_eq!(scan_final_section_column_hints(xml).gap_pt, Some(48.0));

    let unequal = r#"<w:document><w:body><w:sectPr>
        <w:cols w:num="2" w:equalWidth="0" w:space="960">
            <w:col w:w="2400" w:space="480"/>
            <w:col w:w="4800"/>
        </w:cols>
    </w:sectPr></w:body></w:document>"#;
    assert_eq!(scan_final_section_column_hints(unequal).gap_pt, None);
}

#[test]
fn final_section_column_separator_follows_on_off_and_default_values() {
    for value in ["true", "TRUE", "on", "1", "unexpected"] {
        let xml = format!(
            r#"<w:document><w:body><w:sectPr><w:cols w:num="2" w:sep="{value}"/></w:sectPr></w:body></w:document>"#
        );
        assert!(scan_final_section_column_hints(&xml).separator, "{value}");
    }
    for value in ["false", "FALSE", "off", "0"] {
        let xml = format!(
            r#"<w:document><w:body><w:sectPr><w:cols w:num="2" w:sep="{value}"/></w:sectPr></w:body></w:document>"#
        );
        assert!(!scan_final_section_column_hints(&xml).separator, "{value}");
    }

    let omitted =
        r#"<w:document><w:body><w:sectPr><w:cols w:num="2"/></w:sectPr></w:body></w:document>"#;
    assert!(!scan_final_section_column_hints(omitted).separator);

    let last_definition_wins = r#"<w:document><w:body><w:sectPr>
        <w:cols w:num="2" w:sep="1"/><w:cols w:num="2"/>
    </w:sectPr></w:body></w:document>"#;
    assert!(!scan_final_section_column_hints(last_definition_wins).separator);
}

#[test]
fn section_column_separator_uses_selected_mce_branch_and_survives_bad_geometry() {
    let selected = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><w:sectPr>
        <mc:AlternateContent>
            <mc:Choice Requires="w14"><w:cols w:num="2" w:sep="on"/></mc:Choice>
            <mc:Fallback><w:cols w:num="2" w:sep="off"/></mc:Fallback>
        </mc:AlternateContent>
    </w:sectPr></w:body></w:document>"#;
    assert!(scan_final_section_column_hints(selected).separator);

    let malformed = r#"<w:document><w:body><w:sectPr>
        <w:cols w:equalWidth="0" w:sep="1"><w:col w:w="0"/></w:cols>
    </w:sectPr></w:body></w:document>"#;
    let malformed = scan_final_section_column_hints(malformed);
    assert_eq!(malformed.layout, None);
    assert!(malformed.separator);
}

#[test]
fn final_section_column_rtl_follows_on_off_source_order_and_selected_mce_branch() {
    for value in ["1", "true", "on"] {
        let xml = format!("<w:document><w:body><w:sectPr><w:bidi w:val=\"{value}\"/></w:sectPr></w:body></w:document>");
        assert!(scan_final_section_column_hints(&xml).rtl, "{value}");
    }
    for value in ["0", "false", "off"] {
        let xml = format!("<w:document><w:body><w:sectPr><w:bidi w:val=\"{value}\"/></w:sectPr></w:body></w:document>");
        assert!(!scan_final_section_column_hints(&xml).rtl, "{value}");
    }
    assert!(
        scan_final_section_column_hints(
            "<w:document><w:body><w:sectPr><w:bidi></w:bidi></w:sectPr></w:body></w:document>"
        )
        .rtl
    );
    assert!(!scan_final_section_column_hints(
        "<w:document><w:body><w:sectPr><w:bidi/><w:bidi w:val=\"0\"/></w:sectPr></w:body></w:document>"
    )
    .rtl);

    let selected = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><w:sectPr>
        <mc:AlternateContent><mc:Choice Requires="w14"><w:bidi/></mc:Choice><mc:Fallback><w:bidi w:val="0"/></mc:Fallback></mc:AlternateContent>
    </w:sectPr></w:body></w:document>"#;
    assert!(scan_final_section_column_hints(selected).rtl);

    let empty_choice = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><w:sectPr>
        <mc:AlternateContent><mc:Choice Requires="w14"/><mc:Fallback><w:bidi/></mc:Fallback></mc:AlternateContent>
    </w:sectPr></w:body></w:document>"#;
    assert!(!scan_final_section_column_hints(empty_choice).rtl);
}

#[test]
fn final_unequal_columns_use_direct_child_count() {
    let xml = r#"<w:document><w:body><w:sectPr>
        <w:cols w:num="9" w:equalWidth="0">
            <w:col w:w="2400" w:space="480"/>
            <w:col w:w="4800"/>
        </w:cols>
    </w:sectPr></w:body></w:document>"#;

    assert_eq!(scan_section_columns(xml), Some(2));
}

#[test]
fn final_unequal_columns_preserve_bounded_direct_geometry() {
    let xml = r#"<w:document><w:body><w:sectPr>
        <w:cols w:num="9" w:equalWidth="false" w:space="960">
            <w:col w:w="2400" w:space="480"/>
            <w:col w:w="4800" w:space="120"/>
        </w:cols>
    </w:sectPr></w:body></w:document>"#;

    let hints = scan_final_section_column_hints(xml);
    let layout = hints.layout.expect("unequal column geometry");
    assert_eq!(layout.columns.len(), 2);
    assert_eq!(layout.columns[0].width_pt, 120.0);
    assert_eq!(layout.columns[0].space_after_pt, 24.0);
    assert_eq!(layout.columns[1].width_pt, 240.0);
    assert_eq!(layout.columns[1].space_after_pt, 6.0);
    assert_eq!(hints.gap_pt, None);
}

#[test]
fn unequal_columns_reject_malformed_or_excessive_direct_geometry() {
    for cols in [
        r#"<w:col w:w="0"/><w:col w:w="2400"/>"#,
        r#"<w:col/><w:col w:w="2400"/>"#,
        r#"<w:col w:w="31681"/><w:col w:w="2400"/>"#,
        r#"<w:col w:w="2400" w:space="invalid"/><w:col w:w="2400"/>"#,
        r#"<w:col w:w="2400" w:space="31681"/><w:col w:w="2400"/>"#,
    ] {
        let xml = format!(
            r#"<w:document><w:body><w:sectPr><w:cols w:num="7" w:equalWidth="0">{cols}</w:cols></w:sectPr></w:body></w:document>"#
        );
        assert_eq!(scan_section_columns(&xml), None, "{cols}");
        assert_eq!(scan_final_section_column_hints(&xml).layout, None, "{cols}");
    }

    let sixty_four = (0..64)
        .map(|_| r#"<w:col w:w="2400"/>"#)
        .collect::<String>();
    let accepted = format!(
        r#"<w:document><w:body><w:sectPr><w:cols w:equalWidth="0">{sixty_four}</w:cols></w:sectPr></w:body></w:document>"#
    );
    assert_eq!(scan_section_columns(&accepted), Some(64));
    assert_eq!(
        scan_final_section_column_hints(&accepted)
            .layout
            .expect("64 direct columns")
            .columns
            .len(),
        64
    );

    let sixty_five = format!(r#"{sixty_four}<w:col w:w="2400"/>"#);
    let rejected = format!(
        r#"<w:document><w:body><w:sectPr><w:cols w:num="9" w:equalWidth="0">{sixty_five}</w:cols></w:sectPr></w:body></w:document>"#
    );
    assert_eq!(scan_section_columns(&rejected), None);
    assert_eq!(scan_final_section_column_hints(&rejected).layout, None);
}

#[test]
fn unequal_columns_follow_selected_alternate_content_branch() {
    let xml = r#"<w:document><w:body><w:sectPr><mc:AlternateContent>
        <mc:Choice Requires="w14"><w:cols w:num="8" w:equalWidth="off">
            <w:col w:w="2000" w:space="400"/><w:col w:w="4000"/>
        </w:cols></mc:Choice>
        <mc:Fallback><w:cols w:num="5"/></mc:Fallback>
    </mc:AlternateContent></w:sectPr></w:body></w:document>"#;

    assert_eq!(scan_section_columns(xml), Some(2));
    let layout = scan_final_section_column_hints(xml)
        .layout
        .expect("selected Choice geometry");
    assert_eq!(layout.columns[0].width_pt, 100.0);
    assert_eq!(layout.columns[0].space_after_pt, 20.0);
    assert_eq!(layout.columns[1].width_pt, 200.0);
}

#[test]
fn equal_columns_ignore_direct_geometry() {
    let xml = r#"<w:document><w:body><w:sectPr>
        <w:cols w:num="3" w:equalWidth="true" w:space="360">
            <w:col w:w="2400"/><w:col w:w="4800"/>
        </w:cols>
    </w:sectPr></w:body></w:document>"#;

    assert_eq!(scan_section_columns(xml), Some(3));
    let hints = scan_final_section_column_hints(xml);
    assert_eq!(hints.gap_pt, Some(18.0));
    assert_eq!(hints.layout, None);
}

#[test]
fn section_props_use_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:p><w:pPr><w:sectPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:type w:val="nextPage"/>
                    <w:pgSz w:w="15840" w:h="12240" w:orient="landscape"/>
                    <w:pgNumType w:start="3" w:fmt="upperRoman"/>
                    <w:cols w:num="2"/>
                    <w:textDirection w:val="tbRl"/>
                    <w:docGrid w:type="lines" w:linePitch="360" w:charSpace="120"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:type w:val="continuous"/>
                    <w:pgSz w:w="12240" w:h="15840"/>
                    <w:pgNumType w:start="9" w:fmt="decimalZero"/>
                    <w:cols w:num="5"/>
                    <w:textDirection w:val="lrTb"/>
                    <w:docGrid w:type="snapToChars" w:linePitch="720" w:charSpace="240"/>
                    <w:titlePg/>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:sectPr></w:pPr></w:p>
    </w:body></w:document>"#;
    let section = parse(xml)
        .into_iter()
        .find_map(|block| match block {
            Block::SectionBreak(section) => Some(section),
            _ => None,
        })
        .expect("section break");

    assert_eq!(section.section_break, Some(SectionBreakKind::NextPage));
    assert!(section.page.landscape);
    assert_eq!(section.page_number_start, Some(3));
    assert_eq!(
        section.page_number_format,
        Some(PageNumberFormat::UpperRoman)
    );
    assert_eq!(section.columns, Some(2));
    assert_eq!(
        section.text_direction,
        Some(TextDirection::TopToBottomRightToLeft)
    );
    assert_eq!(
        section.doc_grid,
        Some(DocGrid {
            grid_type: DocGridType::Lines,
            line_pitch: Some(360),
            character_space: Some(120),
        })
    );
    assert!(!section.title_page);
}

#[test]
fn parses_real_notes_skipping_separators() {
    let styles = Styles::default();
    let numbering = Numbering::default();
    let rels = HashMap::new();
    let media = HashMap::new();
    let charts = HashMap::new();
    let alt_chunks = HashMap::new();
    let ref_targets = HashMap::new();
    let ref_position_context = super::super::fields::RefPositionContext::default();
    let ref_number_context = super::super::fields::RefNumberContext::empty();
    let page_ref_context = super::super::fields::PageRefContext::empty();
    let note_ref_context = super::super::fields::NoteRefContext::empty();
    let section_context = super::super::fields::SectionContext::empty();
    let style_ref_context = super::super::fields::StyleRefContext::default();
    let legacy_form_context = super::super::fields::LegacyFormContext::default();
    let table_formula_context = super::super::fields::TableFormulaContext::default();
    let toc_entries = Vec::new();
    let bookmark_names = HashSet::new();
    let core_properties = crate::CoreProperties::default();
    let custom_properties = HashMap::new();
    let document_variables = HashMap::new();
    let extended_properties = HashMap::new();
    let ctx = Ctx {
        styles: &styles,
        numbering: &numbering,
        rels: &rels,
        media: &media,
        charts: &charts,
        alt_chunks: &alt_chunks,
        seen_altchunk_rids: Default::default(),
        seen_image_rids: Default::default(),
        ref_targets: &ref_targets,
        ref_position_context: &ref_position_context,
        ref_number_context: &ref_number_context,
        page_ref_context: &page_ref_context,
        note_ref_context: &note_ref_context,
        section_context: &section_context,
        style_ref_context: &style_ref_context,
        legacy_form_context: &legacy_form_context,
        table_formula_context: &table_formula_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
        core_properties: &core_properties,
        custom_properties: &custom_properties,
        document_variables: &document_variables,
        extended_properties: &extended_properties,
        file_size_bytes: None,
        preserve_note_local_fields: false,
        ref_field_cursor: Default::default(),
        page_field_cursor: Default::default(),
        last_page_field_unsupported_display_format: Default::default(),
        page_ref_field_cursor: Default::default(),
        note_ref_field_cursor: Default::default(),
        section_field_cursor: Default::default(),
        style_ref_field_cursor: Default::default(),
        form_field_cursor: Default::default(),
        formula_field_cursor: Default::default(),
        last_formula_field_used_table_context: Default::default(),
        sequence_counters: Default::default(),
        sequence_heading_counts: Default::default(),
        sequence_heading_scopes: Default::default(),
        autonum_counter: Default::default(),
        listnum_counter: Default::default(),
        field_bookmarks: Default::default(),
        counters: Default::default(),
        paragraph_charts: Default::default(),
        content_too_deep: Default::default(),
        text_budget: None,
        section_column_capture: Default::default(),
        pagination_capture: Default::default(),
        well_formed_xml: Default::default(),
        rpr_cache: Default::default(),
        paragraph_runs_scratch: Default::default(),
        note_ref_capture: Default::default(),
        #[cfg(feature = "render")]
        render_notes: None,
        #[cfg(feature = "render")]
        render_note_entry: Default::default(),
    };
    let xml = r#"<w:footnotes>
        <w:footnote w:type=" separator " w:id="-1"><w:p><w:r><w:t>SEP</w:t></w:r></w:p></w:footnote>
        <w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:t>CONT</w:t></w:r></w:p></w:footnote>
        <w:footnote w:id="1"><w:p><w:r><w:t>실제 각주 내용</w:t></w:r></w:p></w:footnote>
    </w:footnotes>"#;
    let blocks = parse_notes(xml, &ctx, b"footnote");
    let text: String = blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => Some(p.text()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("|");
    assert_eq!(text, "실제 각주 내용", "got: {text:?}");
}

#[test]
fn note_entries_use_single_alternate_content_branch() {
    let styles = Styles::default();
    let numbering = Numbering::default();
    let rels = HashMap::new();
    let media = HashMap::new();
    let charts = HashMap::new();
    let alt_chunks = HashMap::new();
    let ref_targets = HashMap::new();
    let ref_position_context = super::super::fields::RefPositionContext::default();
    let ref_number_context = super::super::fields::RefNumberContext::empty();
    let page_ref_context = super::super::fields::PageRefContext::empty();
    let note_ref_context = super::super::fields::NoteRefContext::empty();
    let section_context = super::super::fields::SectionContext::empty();
    let style_ref_context = super::super::fields::StyleRefContext::default();
    let legacy_form_context = super::super::fields::LegacyFormContext::default();
    let table_formula_context = super::super::fields::TableFormulaContext::default();
    let toc_entries = Vec::new();
    let bookmark_names = HashSet::new();
    let core_properties = crate::CoreProperties::default();
    let custom_properties = HashMap::new();
    let document_variables = HashMap::new();
    let extended_properties = HashMap::new();
    let ctx = Ctx {
        styles: &styles,
        numbering: &numbering,
        rels: &rels,
        media: &media,
        charts: &charts,
        alt_chunks: &alt_chunks,
        seen_altchunk_rids: Default::default(),
        seen_image_rids: Default::default(),
        ref_targets: &ref_targets,
        ref_position_context: &ref_position_context,
        ref_number_context: &ref_number_context,
        page_ref_context: &page_ref_context,
        note_ref_context: &note_ref_context,
        section_context: &section_context,
        style_ref_context: &style_ref_context,
        legacy_form_context: &legacy_form_context,
        table_formula_context: &table_formula_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
        core_properties: &core_properties,
        custom_properties: &custom_properties,
        document_variables: &document_variables,
        extended_properties: &extended_properties,
        file_size_bytes: None,
        preserve_note_local_fields: false,
        ref_field_cursor: Default::default(),
        page_field_cursor: Default::default(),
        last_page_field_unsupported_display_format: Default::default(),
        page_ref_field_cursor: Default::default(),
        note_ref_field_cursor: Default::default(),
        section_field_cursor: Default::default(),
        style_ref_field_cursor: Default::default(),
        form_field_cursor: Default::default(),
        formula_field_cursor: Default::default(),
        last_formula_field_used_table_context: Default::default(),
        sequence_counters: Default::default(),
        sequence_heading_counts: Default::default(),
        sequence_heading_scopes: Default::default(),
        autonum_counter: Default::default(),
        listnum_counter: Default::default(),
        field_bookmarks: Default::default(),
        counters: Default::default(),
        paragraph_charts: Default::default(),
        content_too_deep: Default::default(),
        text_budget: None,
        section_column_capture: Default::default(),
        pagination_capture: Default::default(),
        well_formed_xml: Default::default(),
        rpr_cache: Default::default(),
        paragraph_runs_scratch: Default::default(),
        note_ref_capture: Default::default(),
        #[cfg(feature = "render")]
        render_notes: None,
        #[cfg(feature = "render")]
        render_note_entry: Default::default(),
    };
    let xml = r#"<w:footnotes xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006">
        <mc:AlternateContent>
            <mc:Choice Requires="w14">
                <w:footnote w:id="1"><w:p><w:r><w:t>Choice note</w:t></w:r></w:p></w:footnote>
            </mc:Choice>
            <mc:Fallback>
                <w:footnote w:id="9"><w:p><w:r><w:t>Fallback note</w:t></w:r></w:p></w:footnote>
            </mc:Fallback>
        </mc:AlternateContent>
    </w:footnotes>"#;

    let entries = parse_note_entries(xml, &ctx, b"footnote");
    let notes: Vec<_> = entries
        .iter()
        .map(|(id, blocks)| {
            let text = blocks
                .iter()
                .filter_map(|block| match block {
                    Block::Paragraph(paragraph) => Some(paragraph.text()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join("|");
            (id.as_str(), text)
        })
        .collect();

    assert_eq!(notes, vec![("1", "Choice note".to_string())]);
}

#[test]
fn parses_header_part_blocks() {
    let styles = Styles::default();
    let numbering = Numbering::default();
    let rels = HashMap::new();
    let media = HashMap::new();
    let charts = HashMap::new();
    let alt_chunks = HashMap::new();
    let ref_targets = HashMap::new();
    let ref_position_context = super::super::fields::RefPositionContext::default();
    let ref_number_context = super::super::fields::RefNumberContext::empty();
    let page_ref_context = super::super::fields::PageRefContext::empty();
    let note_ref_context = super::super::fields::NoteRefContext::empty();
    let section_context = super::super::fields::SectionContext::empty();
    let style_ref_context = super::super::fields::StyleRefContext::default();
    let legacy_form_context = super::super::fields::LegacyFormContext::default();
    let table_formula_context = super::super::fields::TableFormulaContext::default();
    let toc_entries = Vec::new();
    let bookmark_names = HashSet::new();
    let core_properties = crate::CoreProperties::default();
    let custom_properties = HashMap::new();
    let document_variables = HashMap::new();
    let extended_properties = HashMap::new();
    let ctx = Ctx {
        styles: &styles,
        numbering: &numbering,
        rels: &rels,
        media: &media,
        charts: &charts,
        alt_chunks: &alt_chunks,
        seen_altchunk_rids: Default::default(),
        seen_image_rids: Default::default(),
        ref_targets: &ref_targets,
        ref_position_context: &ref_position_context,
        ref_number_context: &ref_number_context,
        page_ref_context: &page_ref_context,
        note_ref_context: &note_ref_context,
        section_context: &section_context,
        style_ref_context: &style_ref_context,
        legacy_form_context: &legacy_form_context,
        table_formula_context: &table_formula_context,
        toc_entries: &toc_entries,
        bookmark_names: &bookmark_names,
        core_properties: &core_properties,
        custom_properties: &custom_properties,
        document_variables: &document_variables,
        extended_properties: &extended_properties,
        file_size_bytes: None,
        preserve_note_local_fields: false,
        ref_field_cursor: Default::default(),
        page_field_cursor: Default::default(),
        last_page_field_unsupported_display_format: Default::default(),
        page_ref_field_cursor: Default::default(),
        note_ref_field_cursor: Default::default(),
        section_field_cursor: Default::default(),
        style_ref_field_cursor: Default::default(),
        form_field_cursor: Default::default(),
        formula_field_cursor: Default::default(),
        last_formula_field_used_table_context: Default::default(),
        sequence_counters: Default::default(),
        sequence_heading_counts: Default::default(),
        sequence_heading_scopes: Default::default(),
        autonum_counter: Default::default(),
        listnum_counter: Default::default(),
        field_bookmarks: Default::default(),
        counters: Default::default(),
        paragraph_charts: Default::default(),
        content_too_deep: Default::default(),
        text_budget: None,
        section_column_capture: Default::default(),
        pagination_capture: Default::default(),
        well_formed_xml: Default::default(),
        rpr_cache: Default::default(),
        paragraph_runs_scratch: Default::default(),
        note_ref_capture: Default::default(),
        #[cfg(feature = "render")]
        render_notes: None,
        #[cfg(feature = "render")]
        render_note_entry: Default::default(),
    };
    let xml = r#"<w:hdr><w:p><w:r><w:t>헤더 텍스트</w:t></w:r></w:p></w:hdr>"#;
    let blocks = parse_hdrftr(xml, &ctx);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para")
    };
    assert_eq!(p.text(), "헤더 텍스트");
}

#[test]
fn reads_rich_char_para_and_cell_formatting() {
    use crate::model::{CellMargins, Color, VCell, VertAlign};
    let xml = r#"<w:document><w:body>
        <w:p>
            <w:pPr><w:spacing w:before="240" w:after="120" w:line="360"/><w:ind w:left="720" w:firstLine="240"/><w:shd w:fill=" EEEEEE "/></w:pPr>
            <w:r><w:rPr><w:rFonts w:ascii="Arial" w:eastAsia="맑은 고딕"/><w:sz w:val="24"/><w:color w:val=" FF0000 "/><w:vertAlign w:val=" superscript "/><w:caps/></w:rPr><w:t>빨강</w:t></w:r>
        </w:p>
        <w:tbl><w:tblPr><w:tblW w:w="4000" w:type=" pct "/><w:tblLayout w:type=" fixed "/><w:tblInd w:w="720" w:type=" dxa "/><w:jc w:val=" center "/></w:tblPr><w:tr><w:tc>
            <w:tcPr><w:shd w:fill=" DDDDDD "/><w:vAlign w:val=" center "/><w:tcW w:w="2500" w:type=" pct "/><w:tcMar><w:top w:w="120" w:type=" dxa "/><w:right w:w="240" w:type=" dxa "/></w:tcMar></w:tcPr>
            <w:p><w:r><w:t>셀</w:t></w:r></w:p>
        </w:tc></w:tr></w:tbl>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para")
    };
    let rp = &p.runs[0].props;
    assert_eq!(rp.font.as_deref(), Some("맑은 고딕")); // eastAsia preferred
    assert_eq!(rp.size_half_pt, Some(24));
    assert_eq!(rp.color, Some(Color { r: 255, g: 0, b: 0 }));
    assert_eq!(rp.vert_align, VertAlign::Super);
    assert!(rp.caps, "w:caps not captured");
    assert_eq!(p.props.spacing.before_pt, Some(12.0));
    assert_eq!(p.props.spacing.after_pt, Some(6.0));
    assert_eq!(p.props.spacing.line_pct, Some(1.5));
    assert_eq!(p.props.indent.left_pt, Some(36.0));
    assert_eq!(p.props.indent.first_line_pt, Some(12.0));
    assert_eq!(
        p.props.shading,
        Some(Color {
            r: 0xEE,
            g: 0xEE,
            b: 0xEE
        })
    );
    let Block::Table(t) = &blocks[1] else {
        panic!("table")
    };
    assert_eq!(t.width_pct, Some(0.8));
    assert!(t.fixed_layout);
    assert_eq!(t.indent_twips, Some(720));
    assert_eq!(t.align, Some(Align::Center));
    let c = &t.rows[0].cells[0];
    assert_eq!(
        c.shading,
        Some(Color {
            r: 0xDD,
            g: 0xDD,
            b: 0xDD
        })
    );
    assert_eq!(c.valign, VCell::Center);
    assert_eq!(c.width_pct, Some(0.5));
    assert_eq!(
        c.margins,
        Some(CellMargins {
            top: 120,
            right: 240,
            bottom: 0,
            left: DEFAULT_HORIZONTAL_CELL_MARGIN_TWIPS,
        })
    );
}

#[test]
fn underline_none_trims_ooxml_value() {
    let xml = r#"<w:document><w:body><w:p>
        <w:r><w:rPr><w:u w:val=" none "/></w:rPr><w:t>off</w:t></w:r>
        <w:r><w:rPr><w:u/></w:rPr><w:t>on</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("para");
    };
    assert!(!p.runs[0].props.underline);
    assert!(p.runs[1].props.underline);
}

#[test]
fn reads_rtl_onoff_properties() {
    let xml = r#"<w:document><w:body>
        <w:p><w:pPr><w:bidi/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Arial" w:cs="Noto Sans Arabic"/><w:rtl/></w:rPr><w:t>rtl</w:t></w:r></w:p>
        <w:p><w:pPr><w:bidi w:val="0"/></w:pPr><w:r><w:rPr><w:rtl w:val="0"/></w:rPr><w:t>ltr</w:t></w:r></w:p>
        <w:tbl><w:tblPr><w:bidiVisual/></w:tblPr><w:tr><w:tc><w:p><w:r><w:t>visual</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        <w:tbl><w:tblPr><w:bidiVisual w:val="0"/></w:tblPr><w:tr><w:tc><w:p><w:r><w:t>logical</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
    </w:body></w:document>"#;
    let blocks = parse(xml);

    let Block::Paragraph(rtl_para) = &blocks[0] else {
        panic!("rtl paragraph")
    };
    assert!(rtl_para.props.bidi);
    assert!(rtl_para.runs[0].props.rtl);
    assert_eq!(
        rtl_para.runs[0].props.font.as_deref(),
        Some("Noto Sans Arabic")
    );

    let Block::Paragraph(ltr_para) = &blocks[1] else {
        panic!("ltr paragraph")
    };
    assert!(!ltr_para.props.bidi);
    assert!(!ltr_para.runs[0].props.rtl);

    let Block::Table(visual_table) = &blocks[2] else {
        panic!("visual table")
    };
    assert!(visual_table.bidi_visual);

    let Block::Table(logical_table) = &blocks[3] else {
        panic!("logical table")
    };
    assert!(!logical_table.bidi_visual);
}

#[test]
fn resolves_logical_alignment_and_indents_by_paragraph_direction() {
    let xml = r#"<w:document><w:body>
        <w:p><w:pPr><w:jc w:val="start"/><w:ind w:start="720" w:end="1440"/></w:pPr><w:r><w:t>ltr start</w:t></w:r></w:p>
        <w:p><w:pPr><w:bidi/><w:jc w:val="start"/><w:ind w:start="720" w:end="1440"/></w:pPr><w:r><w:t>rtl start</w:t></w:r></w:p>
        <w:p><w:pPr><w:bidi/><w:jc w:val="end"/></w:pPr><w:r><w:t>rtl end</w:t></w:r></w:p>
        <w:p><w:pPr><w:bidi/><w:jc w:val="left"/></w:pPr><w:r><w:t>rtl physical left</w:t></w:r></w:p>
        <w:p><w:pPr><w:bidi/></w:pPr><w:r><w:t>rtl default</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let paragraphs = blocks
        .iter()
        .map(|block| match block {
            Block::Paragraph(paragraph) => paragraph,
            _ => panic!("paragraph"),
        })
        .collect::<Vec<_>>();

    assert_eq!(paragraphs[0].props.align, Align::Left);
    assert_eq!(paragraphs[0].props.indent.left_pt, Some(36.0));
    assert_eq!(paragraphs[0].props.indent.right_pt, Some(72.0));
    assert_eq!(paragraphs[1].props.align, Align::Right);
    assert_eq!(paragraphs[1].props.indent.left_pt, Some(72.0));
    assert_eq!(paragraphs[1].props.indent.right_pt, Some(36.0));
    assert_eq!(paragraphs[2].props.align, Align::Left);
    assert_eq!(paragraphs[3].props.align, Align::Left);
    assert_eq!(paragraphs[4].props.align, Align::Right);
}

#[test]
fn resolves_inherited_rtl_paragraph_and_complex_script_font() {
    let styles_xml = r#"<w:styles>
        <w:style w:type="paragraph" w:styleId="RtlBody">
            <w:pPr><w:bidi/><w:jc w:val="start"/><w:ind w:start="720" w:end="1440"/></w:pPr>
            <w:rPr><w:rFonts w:ascii="Arial" w:cs="Noto Sans Arabic"/><w:rtl/></w:rPr>
        </w:style>
    </w:styles>"#;
    let document_xml = r#"<w:document><w:body>
        <w:p><w:pPr><w:pStyle w:val="RtlBody"/></w:pPr><w:r><w:t>styled rtl</w:t></w:r></w:p>
        <w:p><w:pPr><w:pStyle w:val="RtlBody"/><w:bidi w:val="0"/><w:jc w:val="left"/></w:pPr><w:r><w:t>direct ltr</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let blocks = parse_with_styles(document_xml, styles_xml);
    let Block::Paragraph(inherited) = &blocks[0] else {
        panic!("inherited paragraph")
    };
    let Block::Paragraph(overridden) = &blocks[1] else {
        panic!("overridden paragraph")
    };

    assert!(inherited.props.bidi);
    assert_eq!(inherited.props.align, Align::Right);
    assert_eq!(inherited.props.indent.left_pt, Some(72.0));
    assert_eq!(inherited.props.indent.right_pt, Some(36.0));
    assert!(inherited.runs[0].props.rtl);
    assert_eq!(
        inherited.runs[0].props.font.as_deref(),
        Some("Noto Sans Arabic")
    );
    assert!(!overridden.props.bidi);
    assert_eq!(overridden.props.align, Align::Left);
}

#[test]
fn run_props_use_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><w:p>
        <w:r><w:rPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:b/>
                    <w:i/>
                    <w:u w:val="single"/>
                    <w:strike/>
                    <w:smallCaps/>
                    <w:caps/>
                    <w:rFonts w:ascii="Choice Latin" w:eastAsia="Choice Korean"/>
                    <w:sz w:val="28"/>
                    <w:color w:val="112233"/>
                    <w:highlight w:val="yellow"/>
                    <w:vertAlign w:val="superscript"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:b w:val="false"/>
                    <w:i w:val="false"/>
                    <w:u w:val="none"/>
                    <w:strike w:val="false"/>
                    <w:smallCaps w:val="false"/>
                    <w:caps w:val="false"/>
                    <w:rFonts w:ascii="Fallback Latin" w:eastAsia="Fallback Korean"/>
                    <w:sz w:val="20"/>
                    <w:color w:val="445566"/>
                    <w:highlight w:val="green"/>
                    <w:vertAlign w:val="subscript"/>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:rPr><w:t>Run properties</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let Block::Paragraph(p) = &parse(xml)[0] else {
        panic!("paragraph");
    };
    let props = &p.runs[0].props;

    assert!(props.bold);
    assert!(props.italic);
    assert!(props.underline);
    assert!(props.strike);
    assert!(props.small_caps);
    assert!(props.caps);
    assert_eq!(props.font.as_deref(), Some("Choice Korean"));
    assert_eq!(props.size_half_pt, Some(28));
    assert_eq!(
        props.color,
        Some(Color {
            r: 0x11,
            g: 0x22,
            b: 0x33
        })
    );
    assert_eq!(props.highlight.as_deref(), Some("yellow"));
    assert_eq!(props.vert_align, VertAlign::Super);
}

#[test]
fn preserves_significant_whitespace_in_t() {
    let xml = r#"<w:document><w:body><w:p>
        <w:r><w:t xml:space="preserve">a </w:t></w:r><w:r><w:t>b</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let Block::Paragraph(p) = &parse(xml)[0] else {
        panic!("para")
    };
    assert_eq!(p.text(), "a b");
}

#[test]
fn page_break_type_trims_ooxml_value() {
    let xml = r#"<w:document><w:body><w:p>
        <w:r><w:t>before</w:t><w:br w:type=" page "/><w:t>after</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let blocks = parse(xml);
    assert!(matches!(blocks.get(1), Some(Block::PageBreak)));
    let Block::Paragraph(after) = &blocks[2] else {
        panic!("paragraph after break");
    };
    assert_eq!(after.text(), "after");
}

#[test]
fn paragraph_spacing_line_rule_trims_ooxml_value() {
    let xml = r#"<w:document><w:body><w:p>
        <w:pPr><w:spacing w:line="360" w:lineRule=" exact "/></w:pPr>
        <w:r><w:t>exact line spacing</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let Block::Paragraph(p) = &parse(xml)[0] else {
        panic!("paragraph");
    };

    assert_eq!(p.props.spacing.line_pct, None);
}

#[test]
fn paragraph_props_use_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body><w:p>
        <w:pPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:jc w:val="center"/>
                    <w:spacing w:before="240" w:after="120" w:line="360"/>
                    <w:ind w:left="720" w:firstLine="240"/>
                    <w:shd w:fill="EEEEEE"/>
                    <w:pageBreakBefore w:val="true"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:jc w:val="right"/>
                    <w:spacing w:before="480" w:after="360" w:line="480"/>
                    <w:ind w:left="1440" w:firstLine="480"/>
                    <w:shd w:fill="111111"/>
                    <w:pageBreakBefore w:val="false"/>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:pPr>
        <w:r><w:t>Paragraph properties</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let Block::Paragraph(p) = &parse(xml)[0] else {
        panic!("paragraph");
    };

    assert_eq!(p.props.align, Align::Center);
    assert_eq!(p.props.spacing.before_pt, Some(12.0));
    assert_eq!(p.props.spacing.after_pt, Some(6.0));
    assert_eq!(p.props.spacing.line_pct, Some(1.5));
    assert_eq!(p.props.indent.left_pt, Some(36.0));
    assert_eq!(p.props.indent.first_line_pt, Some(12.0));
    assert_eq!(
        p.props.shading,
        Some(Color {
            r: 0xEE,
            g: 0xEE,
            b: 0xEE
        })
    );
    assert!(p.props.page_break_before);
}

#[test]
fn table_gridspan_and_vmerge() {
    // 2x2 grid: row 0 col 0 spans 2 columns (gridSpan) and starts a vertical
    // merge; row 1 col 0 continues it (dropped, owner row_span=2).
    let xml = r#"<w:document><w:body><w:tbl>
        <w:tr>
          <w:tc><w:tcPr><w:gridSpan w:val=" 2 "/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>
        </w:tr>
        <w:tr>
          <w:tc><w:tcPr><w:gridSpan w:val=" 2 "/><w:vMerge/></w:tcPr><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc>
        </w:tr>
    </w:tbl></w:body></w:document>"#;
    let Block::Table(t) = &parse(xml)[0] else {
        panic!("table")
    };
    assert_eq!(t.rows.len(), 2);
    assert_eq!(t.rows[0].cells.len(), 1);
    assert_eq!(t.rows[0].cells[0].col_span, 2);
    assert_eq!(t.rows[0].cells[0].row_span, 2);
    assert_eq!(t.rows[1].cells.len(), 0); // continuation dropped
}

#[test]
fn table_grid_widths_populate_model_proportions_in_logical_order() {
    let xml = r#"<w:document><w:body><w:tbl>
        <w:tblPr><w:bidiVisual/></w:tblPr>
        <w:tblGrid>
            <w:gridCol w:w=" 1200 "/>
            <w:gridCol w:w="2400"/>
            <w:gridCol w:w="3600"/>
        </w:tblGrid>
        <w:tr>
            <w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>
            <w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc>
        </w:tr>
    </w:tbl></w:body></w:document>"#;
    let Block::Table(table) = &parse(xml)[0] else {
        panic!("table")
    };

    assert!(table.bidi_visual);
    assert_eq!(table.rows[0].cells[0].col_span, 2);
    assert_eq!(table.col_widths_pct.len(), 3);
    for (actual, expected) in table
        .col_widths_pct
        .iter()
        .zip([1.0 / 6.0, 1.0 / 3.0, 1.0 / 2.0])
    {
        assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
    }
}

#[test]
fn table_grid_ignores_revision_history_and_rejects_incomplete_widths() {
    let xml = r#"<w:document><w:body>
        <w:tbl>
            <w:tblGrid>
                <w:gridCol w:w="1000"/>
                <w:gridCol w:w="3000"/>
                <w:tblGridChange w:id="7">
                    <w:tblGrid>
                        <w:gridCol w:w="9000"/>
                        <w:gridCol w:w="1000"/>
                    </w:tblGrid>
                </w:tblGridChange>
            </w:tblGrid>
            <w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblGrid><w:gridCol w:w="1000"/><w:gridCol/></w:tblGrid>
            <w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblGrid><w:gridCol w:w="0"/><w:gridCol w:w="1000"/></w:tblGrid>
            <w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblGrid><w:gridCol w:w="1000"/><w:gridCol w:w="invalid"/></w:tblGrid>
            <w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblGrid><w:gridCol w:w="1000"/></w:tblGrid>
            <w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let tables = blocks
        .iter()
        .map(|block| match block {
            Block::Table(table) => table,
            _ => panic!("table"),
        })
        .collect::<Vec<_>>();

    assert_eq!(tables.len(), 5);
    assert_eq!(tables[0].col_widths_pct, vec![0.25, 0.75]);
    for table in &tables[1..] {
        assert!(table.col_widths_pct.is_empty());
    }
}

#[test]
fn excessive_table_grid_widths_fall_back_without_panicking() {
    let mut xml = String::from("<w:document><w:body><w:tbl><w:tblGrid>");
    for _ in 0..=MAX_TABLE_GRID_COLS {
        xml.push_str(r#"<w:gridCol w:w="1"/>"#);
    }
    xml.push_str("</w:tblGrid><w:tr>");
    for _ in 0..=MAX_TABLE_GRID_COLS {
        xml.push_str("<w:tc><w:p/></w:tc>");
    }
    xml.push_str("</w:tr></w:tbl></w:body></w:document>");

    let Block::Table(table) = &parse(&xml)[0] else {
        panic!("table")
    };
    assert_eq!(table.rows[0].cells.len(), MAX_TABLE_GRID_COLS + 1);
    assert!(table.col_widths_pct.is_empty());
}

#[test]
fn table_vmerge_restart_trims_ooxml_value() {
    let xml = r#"<w:document><w:body><w:tbl>
        <w:tr>
          <w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc>
        </w:tr>
        <w:tr>
          <w:tc><w:tcPr><w:vMerge w:val=" restart "/></w:tcPr><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc>
        </w:tr>
        <w:tr>
          <w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc>
        </w:tr>
    </w:tbl></w:body></w:document>"#;
    let Block::Table(t) = &parse(xml)[0] else {
        panic!("table")
    };

    assert_eq!(t.rows[0].cells[0].row_span, 1);
    assert_eq!(t.rows[1].cells[0].text(), "B");
    assert_eq!(t.rows[1].cells[0].row_span, 2);
    assert_eq!(t.rows[2].cells.len(), 0);
}

#[test]
fn vertical_merge_row_span_saturates_instead_of_overflowing() {
    let mut rows = Vec::with_capacity(u16::MAX as usize + 1);
    rows.push(RowRaw {
        cells: vec![raw_merge_cell(VMerge::Restart)],
        props: RowProps::default(),
    });
    rows.extend((0..u16::MAX as usize).map(|_| RowRaw {
        cells: vec![raw_merge_cell(VMerge::Continue)],
        props: RowProps::default(),
    }));

    let row_regions = vec![TableRowStyleRegions::default(); rows.len()];
    let table = build_table(
        rows,
        TableProps::default(),
        Vec::new(),
        TableStyleCellProps::default(),
        row_regions,
        TableLook::word_default(),
        0,
    )
    .0;

    assert_eq!(table.rows[0].cells[0].row_span, u16::MAX);
}

#[test]
fn block_level_sdt_content_is_not_lost() {
    // A content control (w:sdt) wrapping body paragraphs is a transparent
    // block container — its paragraphs must survive, not be skipped.
    let xml = r#"<w:document><w:body>
        <w:p><w:r><w:t>before</w:t></w:r></w:p>
        <w:sdt><w:sdtPr></w:sdtPr><w:sdtContent>
            <w:p><w:r><w:t>inside_sdt</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
        </w:sdtContent></w:sdt>
        <w:p><w:r><w:t>after</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let joined = blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => p.text(),
            Block::Table(t) => t.rows[0].cells[0]
                .blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Paragraph(p) => Some(p.text()),
                    _ => None,
                })
                .collect(),
            Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {
                String::new()
            }
        })
        .collect::<Vec<_>>()
        .join("|");
    assert_eq!(joined, "before|inside_sdt|cell|after");
}

#[test]
fn content_control_binding_metadata_trims_ooxml_values() {
    let xml = r#"<w:document><w:body>
        <w:sdt><w:sdtPr>
            <w:alias w:val=" Bound alias "/>
            <w:tag w:val=" bound-tag "/>
            <w:dataBinding w:xpath=" /root/client " w:storeItemID=" {11111111-2222-3333-4444-555555555555} "/>
        </w:sdtPr><w:sdtContent>
            <w:p><w:r><w:t>Bound value</w:t></w:r></w:p>
        </w:sdtContent></w:sdt>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(paragraph) = &blocks[0] else {
        panic!("paragraph")
    };
    let control = paragraph.runs[0]
        .content_control
        .as_ref()
        .expect("content control metadata");
    assert_eq!(control.alias.as_deref(), Some("Bound alias"));
    assert_eq!(control.tag.as_deref(), Some("bound-tag"));
    assert_eq!(control.data_binding_xpath.as_deref(), Some("/root/client"));
    assert_eq!(
        control.data_binding_store_item_id.as_deref(),
        Some("{11111111-2222-3333-4444-555555555555}")
    );
}

#[test]
fn content_control_metadata_uses_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:sdt><w:sdtPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:alias w:val=" Choice alias "/>
                    <w:tag w:val=" choice-tag "/>
                    <w:dataBinding w:xpath=" /root/choice " w:storeItemID=" {11111111-2222-3333-4444-555555555555} "/>
                </mc:Choice>
                <mc:Fallback>
                    <w:alias w:val=" Fallback alias "/>
                    <w:tag w:val=" fallback-tag "/>
                    <w:dataBinding w:xpath=" /root/fallback " w:storeItemID=" {66666666-7777-8888-9999-AAAAAAAAAAAA} "/>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:sdtPr><w:sdtContent>
            <w:p><w:r><w:t>Controlled value</w:t></w:r></w:p>
        </w:sdtContent></w:sdt>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(paragraph) = &blocks[0] else {
        panic!("paragraph")
    };
    let control = paragraph.runs[0]
        .content_control
        .as_ref()
        .expect("content control metadata");

    assert_eq!(control.alias.as_deref(), Some("Choice alias"));
    assert_eq!(control.tag.as_deref(), Some("choice-tag"));
    assert_eq!(control.data_binding_xpath.as_deref(), Some("/root/choice"));
    assert_eq!(
        control.data_binding_store_item_id.as_deref(),
        Some("{11111111-2222-3333-4444-555555555555}")
    );
}

#[test]
fn block_content_control_uses_single_alternate_content_child_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:sdt>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:sdtPr>
                        <w:alias w:val=" Choice block "/>
                        <w:tag w:val="choice-block"/>
                    </w:sdtPr>
                    <w:sdtContent>
                        <w:p><w:r><w:t>Choice block</w:t></w:r></w:p>
                    </w:sdtContent>
                </mc:Choice>
                <mc:Fallback>
                    <w:sdtPr>
                        <w:alias w:val="Fallback block"/>
                        <w:tag w:val="fallback-block"/>
                    </w:sdtPr>
                    <w:sdtContent>
                        <w:p><w:r><w:t>Fallback block</w:t></w:r></w:p>
                    </w:sdtContent>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:sdt>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(paragraph) = &blocks[0] else {
        panic!("paragraph")
    };
    assert_eq!(paragraph.text(), "Choice block");
    let control = paragraph.runs[0]
        .content_control
        .as_ref()
        .expect("content control metadata");

    assert_eq!(control.alias.as_deref(), Some("Choice block"));
    assert_eq!(control.tag.as_deref(), Some("choice-block"));
}

#[test]
fn run_content_control_uses_single_alternate_content_child_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:p><w:sdt>
            <mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:sdtPr>
                        <w:alias w:val=" Choice run "/>
                        <w:tag w:val="choice-run"/>
                    </w:sdtPr>
                    <w:sdtContent>
                        <w:r><w:t>Choice run</w:t></w:r>
                    </w:sdtContent>
                </mc:Choice>
                <mc:Fallback>
                    <w:sdtPr>
                        <w:alias w:val="Fallback run"/>
                        <w:tag w:val="fallback-run"/>
                    </w:sdtPr>
                    <w:sdtContent>
                        <w:r><w:t>Fallback run</w:t></w:r>
                    </w:sdtContent>
                </mc:Fallback>
            </mc:AlternateContent>
        </w:sdt></w:p>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(paragraph) = &blocks[0] else {
        panic!("paragraph")
    };
    assert_eq!(paragraph.text(), "Choice run");
    let control = paragraph.runs[0]
        .content_control
        .as_ref()
        .expect("content control metadata");

    assert_eq!(control.alias.as_deref(), Some("Choice run"));
    assert_eq!(control.tag.as_deref(), Some("choice-run"));
}

#[test]
fn content_control_blank_metadata_is_ignored() {
    let xml = r#"<w:document><w:body>
        <w:sdt><w:sdtPr>
            <w:alias w:val=" "/>
            <w:tag w:val=" "/>
            <w:dataBinding w:xpath=" " w:storeItemID=" "/>
        </w:sdtPr><w:sdtContent>
            <w:p><w:r><w:t>Plain value</w:t></w:r></w:p>
        </w:sdtContent></w:sdt>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Paragraph(paragraph) = &blocks[0] else {
        panic!("paragraph")
    };

    assert!(paragraph.runs[0].content_control.is_none());
}

#[test]
fn deeply_nested_tables_do_not_overflow_the_stack() {
    // Thousands of nested table cells (cf. POI deep-table-cell.docx) must be
    // bounded by MAX_DEPTH and skipped iteratively, not recursed to a crash.
    let depth = 4000;
    let mut xml = String::from("<w:document><w:body>");
    for _ in 0..depth {
        xml.push_str("<w:tbl><w:tr><w:tc>");
    }
    xml.push_str("<w:p><w:r><w:t>deep</w:t></w:r></w:p>");
    for _ in 0..depth {
        xml.push_str("</w:tc></w:tr></w:tbl>");
    }
    xml.push_str("</w:body></w:document>");
    let blocks = parse(&xml); // returns instead of overflowing
    assert!(!blocks.is_empty());
}

#[test]
fn deeply_nested_textboxes_do_not_overflow_the_stack() {
    // The drawing → txbxContent → paragraph → run → drawing … cycle must be
    // bounded by the same MAX_DEPTH budget (threaded across the drawing
    // boundary), not recursed to a stack overflow on hostile input.
    let depth = 4000;
    let mut xml = String::from("<w:document><w:body>");
    for _ in 0..depth {
        xml.push_str("<w:p><w:r><w:drawing><w:txbxContent>");
    }
    xml.push_str("<w:p><w:r><w:t>deep</w:t></w:r></w:p>");
    for _ in 0..depth {
        xml.push_str("</w:txbxContent></w:drawing></w:r></w:p>");
    }
    xml.push_str("</w:body></w:document>");
    let _ = parse(&xml); // must return, not abort
}

#[test]
fn skips_field_and_deletion_but_keeps_body() {
    // w:del (tracked deletion) content must not appear; w:ins must.
    let xml = r#"<w:document><w:body><w:p>
        <w:del><w:r><w:delText>gone</w:delText></w:r></w:del>
        <w:ins><w:r><w:t>kept</w:t></w:r></w:ins>
    </w:p></w:body></w:document>"#;
    let Block::Paragraph(p) = &parse(xml)[0] else {
        panic!("para")
    };
    assert_eq!(p.text(), "kept");
}

#[test]
fn paragraph_property_change_keeps_visible_current_text() {
    let xml = r#"<w:document><w:body><w:p>
        <w:pPr>
            <w:pPrChange><w:pPr><w:jc w:val="center"/></w:pPr></w:pPrChange>
        </w:pPr>
        <w:r><w:t>Property change</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let Block::Paragraph(p) = &parse(xml)[0] else {
        panic!("para")
    };
    assert_eq!(p.text(), "Property change");
}

#[test]
fn paragraph_layout_ignores_nested_property_containers() {
    let xml = r#"<w:document><w:body><w:p>
        <w:pPr>
            <w:spacing w:before="120" w:after="240"/>
            <w:ind w:firstLine="200"/>
            <w:shd w:val="clear" w:fill="112233"/>
            <w:pageBreakBefore w:val="0"/>
            <w:rPr>
                <w:spacing w:before="480"/><w:ind w:hanging="500"/>
                <w:shd w:val="clear" w:fill="AABBCC"/><w:pageBreakBefore/>
            </w:rPr>
            <w:tcPr>
                <w:spacing w:after="600"/><w:ind w:hanging="700"/>
                <w:shd w:val="clear" w:fill="BBCCDD"/><w:pageBreakBefore/>
            </w:tcPr>
            <w:numPr>
                <w:ilvl w:val="0"/><w:numId w:val="0"/>
                <w:spacing w:before="720"/><w:ind w:hanging="800"/>
                <w:shd w:val="clear" w:fill="CCDDEE"/><w:pageBreakBefore/>
            </w:numPr>
        </w:pPr>
        <w:r><w:t>Current layout</w:t></w:r>
    </w:p></w:body></w:document>"#;
    let Block::Paragraph(paragraph) = &parse(xml)[0] else {
        panic!("paragraph")
    };

    assert_eq!(paragraph.props.spacing.before_pt, Some(6.0));
    assert_eq!(paragraph.props.spacing.after_pt, Some(12.0));
    assert_eq!(paragraph.props.indent.first_line_pt, Some(10.0));
    assert_eq!(paragraph.props.indent.hanging_pt, None);
    assert_eq!(paragraph.props.shading, Some(Color::rgb(0x11, 0x22, 0x33)));
    assert!(!paragraph.props.page_break_before);
}

#[test]
fn deeply_nested_paragraph_alternate_content_is_bounded() {
    let mut xml = String::from(
        r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
            <w:p><w:pPr><w:spacing w:before="120" w:after="240"/>"#,
    );
    for _ in 0..(MAX_DEPTH + 8) {
        xml.push_str("<mc:AlternateContent><mc:Choice Requires=\"w14\">");
    }
    xml.push_str("<w:spacing w:before=\"480\"/>");
    for _ in 0..(MAX_DEPTH + 8) {
        xml.push_str(
            "</mc:Choice><mc:Fallback><w:spacing w:before=\"600\"/></mc:Fallback></mc:AlternateContent>",
        );
    }
    xml.push_str(
        r#"<w:ind w:firstLine="200"/></w:pPr>
            <w:r><w:t>Bounded layout</w:t></w:r>
        </w:p></w:body></w:document>"#,
    );

    let Block::Paragraph(paragraph) = &parse(&xml)[0] else {
        panic!("paragraph")
    };
    assert_eq!(paragraph.props.spacing.before_pt, Some(6.0));
    assert_eq!(paragraph.props.spacing.after_pt, Some(12.0));
    assert_eq!(paragraph.props.indent.first_line_pt, Some(10.0));
}

#[test]
fn paragraph_numbering_and_tabs_use_one_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:p><w:pPr>
            <w:numPr><mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:ilvl w:val="2"/><w:numId w:val="7"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:ilvl w:val="4"/><w:numId w:val="9"/>
                </mc:Fallback>
            </mc:AlternateContent></w:numPr>
            <w:tabs><mc:AlternateContent>
                <mc:Choice Requires="w14">
                    <w:tab w:val="right" w:pos="1440"/>
                </mc:Choice>
                <mc:Fallback>
                    <w:tab w:val="center" w:pos="2880"/>
                </mc:Fallback>
            </mc:AlternateContent></w:tabs>
        </w:pPr><w:r><w:t>Selected branch</w:t></w:r></w:p>
        <w:p><w:pPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14"/>
                <mc:Fallback><w:spacing w:before="240"/></mc:Fallback>
            </mc:AlternateContent>
            <w:numPr><mc:AlternateContent>
                <mc:Choice Requires="w14"/>
                <mc:Fallback>
                    <w:ilvl w:val="4"/><w:numId w:val="9"/>
                </mc:Fallback>
            </mc:AlternateContent></w:numPr>
            <w:tabs><mc:AlternateContent>
                <mc:Choice Requires="w14"/>
                <mc:Fallback>
                    <w:tab w:val="center" w:pos="2880"/>
                </mc:Fallback>
            </mc:AlternateContent></w:tabs>
        </w:pPr><w:r><w:t>Empty selected branch</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let (blocks, _, tab_stops, _, _, _, _) =
        parse_with_media_styles_and_pagination(xml, HashMap::new(), Styles::default(), true);
    let Block::Paragraph(paragraph) = &blocks[0] else {
        panic!("paragraph")
    };

    assert_eq!(
        paragraph.props.list.as_ref().map(|list| list.level),
        Some(2)
    );
    assert_eq!(
        tab_stops[0],
        vec![TabStop {
            position_pt: 72.0,
            alignment: TabAlignment::Right,
            leader: TabLeader::None,
        }]
    );
    let Block::Paragraph(empty_choice) = &blocks[1] else {
        panic!("second paragraph")
    };
    assert_eq!(empty_choice.props.list, None);
    assert_eq!(empty_choice.props.spacing.before_pt, None);
    assert!(tab_stops[1].is_empty());
}

#[test]
fn section_empty_alternate_content_choice_does_not_apply_fallback() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:p><w:pPr><w:sectPr>
            <mc:AlternateContent>
                <mc:Choice Requires="w14"/>
                <mc:Fallback>
                    <w:cols w:num="5"/>
                    <w:docGrid w:type="lines" w:linePitch="360"/>
                </mc:Fallback>
            </mc:AlternateContent>
            <w:type w:val="nextPage"/>
        </w:sectPr></w:pPr><w:r><w:t>Empty choice</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let section = parse(xml)
        .into_iter()
        .find_map(|block| match block {
            Block::SectionBreak(section) => Some(section),
            _ => None,
        })
        .expect("section break");

    assert_eq!(section.section_break, Some(SectionBreakKind::NextPage));
    assert_eq!(section.columns, None);
    assert_eq!(section.doc_grid, None);
}

#[test]
fn section_properties_ignore_unknown_nested_containers() {
    let xml = r#"<w:document><w:body>
        <w:p><w:pPr><w:sectPr>
            <w:unknown>
                <w:cols w:num="5"/>
                <w:docGrid w:type="lines" w:linePitch="360"/>
                <w:titlePg/>
            </w:unknown>
            <w:type w:val="nextPage"/>
            <w:cols w:num="2"/>
        </w:sectPr></w:pPr><w:r><w:t>Scoped section</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let section = parse(xml)
        .into_iter()
        .find_map(|block| match block {
            Block::SectionBreak(section) => Some(section),
            _ => None,
        })
        .expect("section break");

    assert_eq!(section.section_break, Some(SectionBreakKind::NextPage));
    assert_eq!(section.columns, Some(2));
    assert_eq!(section.doc_grid, None);
    assert!(!section.title_page);
}

#[test]
fn deeply_nested_section_alternate_content_is_bounded_and_recovers() {
    let mut xml = String::from(
        r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
            <w:p><w:pPr><w:sectPr><w:type w:val="nextPage"/>"#,
    );
    for _ in 0..(MAX_DEPTH + 8) {
        xml.push_str("<mc:AlternateContent><mc:Choice Requires=\"w14\">");
    }
    xml.push_str(r#"<w:docGrid w:type="lines" w:linePitch="360"/>"#);
    for _ in 0..(MAX_DEPTH + 8) {
        xml.push_str(
            "</mc:Choice><mc:Fallback><w:docGrid w:type=\"snapToChars\"/></mc:Fallback></mc:AlternateContent>",
        );
    }
    xml.push_str(
        r#"<w:cols w:num="3"/></w:sectPr></w:pPr>
            <w:r><w:t>Bounded section</w:t></w:r>
        </w:p></w:body></w:document>"#,
    );

    let section = parse(&xml)
        .into_iter()
        .find_map(|block| match block {
            Block::SectionBreak(section) => Some(section),
            _ => None,
        })
        .expect("section break");
    assert_eq!(section.section_break, Some(SectionBreakKind::NextPage));
    assert_eq!(section.doc_grid, None);
    assert_eq!(section.columns, Some(3));
}

#[test]
fn non_finite_twips_do_not_enter_paragraph_or_section_models() {
    let xml = r#"<w:document><w:body>
        <w:p><w:pPr>
            <w:ind w:left="NaN" w:right="inf" w:start="-inf" w:end="1e999"/>
            <w:sectPr>
                <w:pgSz w:w="NaN" w:h="12240"/>
                <w:pgMar w:left="inf" w:right="-inf" w:top="1e999" w:bottom="NaN"/>
            </w:sectPr>
        </w:pPr><w:r><w:t>Finite model</w:t></w:r></w:p>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let paragraph = blocks
        .iter()
        .find_map(|block| match block {
            Block::Paragraph(paragraph) => Some(paragraph),
            _ => None,
        })
        .expect("paragraph");
    let section = blocks
        .iter()
        .find_map(|block| match block {
            Block::SectionBreak(section) => Some(section),
            _ => None,
        })
        .expect("section break");

    assert_eq!(paragraph.props.indent.left_pt, None);
    assert_eq!(paragraph.props.indent.right_pt, None);
    assert!(section.page.width_pt.is_finite());
    assert!(section.page.height_pt.is_finite());
    assert_eq!(section.page.margin_left_pt, None);
    assert_eq!(section.page.margin_right_pt, None);
    assert_eq!(section.page.margin_top_pt, None);
    assert_eq!(section.page.margin_bottom_pt, None);
}

#[test]
fn run_property_change_keeps_visible_current_text() {
    let xml = r#"<w:document><w:body><w:p><w:r>
        <w:rPr>
            <w:rPrChange><w:rPr><w:b/></w:rPr></w:rPrChange>
        </w:rPr>
        <w:t>Run property change</w:t>
    </w:r></w:p></w:body></w:document>"#;
    let Block::Paragraph(p) = &parse(xml)[0] else {
        panic!("para")
    };
    assert_eq!(p.text(), "Run property change");
}

#[test]
fn table_property_changes_keep_visible_current_cells() {
    let xml = r#"<w:document><w:body><w:tbl>
        <w:tblPr>
            <w:tblPrChange><w:tblPr><w:tblW w:w="0"/></w:tblPr></w:tblPrChange>
        </w:tblPr>
        <w:tr>
            <w:trPr>
                <w:trPrChange><w:trPr><w:tblHeader/></w:trPr></w:trPrChange>
            </w:trPr>
            <w:tc>
                <w:tcPr>
                    <w:tcPrChange><w:tcPr><w:vAlign w:val="center"/></w:tcPr></w:tcPrChange>
                </w:tcPr>
                <w:p><w:r><w:t>Cell property change</w:t></w:r></w:p>
            </w:tc>
        </w:tr>
    </w:tbl></w:body></w:document>"#;
    let Block::Table(table) = &parse(xml)[0] else {
        panic!("table")
    };
    let Block::Paragraph(p) = &table.rows[0].cells[0].blocks[0] else {
        panic!("cell paragraph")
    };
    assert_eq!(p.text(), "Cell property change");
}

#[test]
fn table_props_use_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tblPr>
                <mc:AlternateContent>
                    <mc:Choice Requires="w14">
                        <w:tblW w:type="pct" w:w="4000"/>
                        <w:tblLayout w:type="fixed"/>
                        <w:jc w:val="center"/>
                    </mc:Choice>
                    <mc:Fallback>
                        <w:tblW w:type="pct" w:w="7000"/>
                        <w:tblLayout w:type="autofit"/>
                        <w:jc w:val="right"/>
                    </mc:Fallback>
                </mc:AlternateContent>
            </w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>Table properties</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;
    let Block::Table(table) = &parse(xml)[0] else {
        panic!("table")
    };

    assert_eq!(table.width_pct, Some(0.8));
    assert!(table.fixed_layout);
    assert_eq!(table.align, Some(Align::Center));
}

#[test]
fn table_logical_alignment_accepts_start_and_end_in_selected_paths() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tblPr><w:jc w:val="start"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>Direct start</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr><w:jc w:val="end"/></w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>Direct end</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
        <w:tbl>
            <w:tblPr>
                <mc:AlternateContent>
                    <mc:Choice Requires="w14"><w:jc w:val="end"/></mc:Choice>
                    <mc:Fallback><w:jc w:val="start"/></mc:Fallback>
                </mc:AlternateContent>
            </w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>Selected end</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let alignments = blocks
        .iter()
        .map(|block| match block {
            Block::Table(table) => table.align,
            _ => panic!("table"),
        })
        .collect::<Vec<_>>();

    assert_eq!(
        alignments,
        vec![Some(Align::Left), Some(Align::Right), Some(Align::Right)]
    );
}

#[test]
fn table_border_props_use_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tblPr>
                <w:tblBorders>
                    <mc:AlternateContent>
                        <mc:Choice Requires="w14">
                            <w:top w:val="double" w:sz="8" w:color="112233"/>
                            <w:left w:val="double" w:sz="8" w:color="112233"/>
                            <w:bottom w:val="double" w:sz="8" w:color="112233"/>
                            <w:right w:val="double" w:sz="8" w:color="112233"/>
                            <w:insideH w:val="double" w:sz="8" w:color="112233"/>
                            <w:insideV w:val="double" w:sz="8" w:color="112233"/>
                        </mc:Choice>
                        <mc:Fallback>
                            <w:top w:val="dotted" w:sz="12" w:color="445566"/>
                            <w:left w:val="dotted" w:sz="12" w:color="445566"/>
                            <w:bottom w:val="dotted" w:sz="12" w:color="445566"/>
                            <w:right w:val="dotted" w:sz="12" w:color="445566"/>
                            <w:insideH w:val="dotted" w:sz="12" w:color="445566"/>
                            <w:insideV w:val="dotted" w:sz="12" w:color="445566"/>
                        </mc:Fallback>
                    </mc:AlternateContent>
                </w:tblBorders>
            </w:tblPr>
            <w:tr><w:tc><w:p><w:r><w:t>Table borders</w:t></w:r></w:p></w:tc></w:tr>
        </w:tbl>
    </w:body></w:document>"#;
    let Block::Table(table) = &parse(xml)[0] else {
        panic!("table")
    };

    let choice_color = Color {
        r: 0x11,
        g: 0x22,
        b: 0x33,
    };
    assert_eq!(table.border_color, Some(choice_color));
    assert_eq!(table.border_colors.top, Some(choice_color));
    assert_eq!(table.border_size_eighths, Some(8));
    assert_eq!(table.border_sizes.top, Some(8));
    assert_eq!(table.border_style, Some(TableBorderStyle::Double));
    assert_eq!(table.border_styles.top, Some(TableBorderStyle::Double));
}

#[test]
fn table_cell_margins_use_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tr>
                <w:tc>
                    <w:tcPr>
                        <w:tcMar>
                            <mc:AlternateContent>
                                <mc:Choice Requires="w14">
                                    <w:top w:w="120" w:type="dxa"/>
                                    <w:right w:w="240" w:type="dxa"/>
                                    <w:bottom w:w="360" w:type="dxa"/>
                                    <w:left w:w="480" w:type="dxa"/>
                                </mc:Choice>
                                <mc:Fallback>
                                    <w:top w:w="720" w:type="dxa"/>
                                    <w:right w:w="840" w:type="dxa"/>
                                    <w:bottom w:w="960" w:type="dxa"/>
                                    <w:left w:w="1080" w:type="dxa"/>
                                </mc:Fallback>
                            </mc:AlternateContent>
                        </w:tcMar>
                    </w:tcPr>
                    <w:p><w:r><w:t>Margin cell</w:t></w:r></w:p>
                </w:tc>
            </w:tr>
        </w:tbl>
    </w:body></w:document>"#;
    let Block::Table(table) = &parse(xml)[0] else {
        panic!("table")
    };

    assert_eq!(
        table.rows[0].cells[0].margins,
        Some(CellMargins {
            top: 120,
            right: 240,
            bottom: 360,
            left: 480,
        })
    );
}

#[test]
fn table_row_props_use_single_alternate_content_branch() {
    let xml = r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>
        <w:tbl>
            <w:tr>
                <w:trPr>
                    <mc:AlternateContent>
                        <mc:Choice Requires="w14"><w:cantSplit/></mc:Choice>
                        <mc:Fallback><w:tblHeader/></mc:Fallback>
                    </mc:AlternateContent>
                </w:trPr>
                <w:tc><w:p><w:r><w:t>Body row</w:t></w:r></w:p></w:tc>
            </w:tr>
        </w:tbl>
        <w:tbl>
            <w:tr>
                <w:trPr>
                    <mc:AlternateContent>
                        <mc:Choice Requires="w14"><w:tblHeader/></mc:Choice>
                        <mc:Fallback><w:cantSplit/></mc:Fallback>
                    </mc:AlternateContent>
                </w:trPr>
                <w:tc><w:p><w:r><w:t>Header row</w:t></w:r></w:p></w:tc>
            </w:tr>
        </w:tbl>
    </w:body></w:document>"#;
    let blocks = parse(xml);
    let Block::Table(body_table) = &blocks[0] else {
        panic!("first table")
    };
    let Block::Table(header_table) = &blocks[1] else {
        panic!("second table")
    };

    assert_eq!(body_table.header_rows, 0);
    assert!(!body_table.rows[0].cells[0].is_header);
    assert_eq!(header_table.header_rows, 1);
    assert!(header_table.rows[0].cells[0].is_header);
}
