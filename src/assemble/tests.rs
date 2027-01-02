use super::*;
use crate::list::Lists;

/// Run the assembler over a bare unit stream (FCs = 1:1 with index, no
/// styling/list tables) and return the resulting blocks.
fn run_units(units: &[u16]) -> Vec<Block> {
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::default();
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);
    asm.run(units, &fcs);
    asm.finish()
}

fn push_test_section_column_count(grpprl: &mut Vec<u8>, columns_minus_one: u16) {
    grpprl.extend_from_slice(&SPRM_S_C_COLUMNS.to_le_bytes());
    grpprl.extend_from_slice(&columns_minus_one.to_le_bytes());
}

fn push_test_section_evenly_spaced(grpprl: &mut Vec<u8>, evenly_spaced: u8) {
    grpprl.extend_from_slice(&SPRM_S_F_EVENLY_SPACED.to_le_bytes());
    grpprl.push(evenly_spaced);
}

fn push_test_section_indexed_column_value(grpprl: &mut Vec<u8>, sprm: u16, index: u8, twips: u16) {
    grpprl.extend_from_slice(&sprm.to_le_bytes());
    grpprl.push(index);
    grpprl.extend_from_slice(&twips.to_le_bytes());
}

#[test]
fn legacy_assembly_aligns_row_pagination_with_emitted_blocks() {
    let units = [b'A' as u16, CELL_MARK, CELL_MARK, b'X' as u16, PARA_MARK];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::from_test_entries(&[
        (2, true, false, false),
        (3, true, true, true),
        (5, false, false, false),
    ]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert!(matches!(assembled.blocks[0], Block::Table(_)));
    assert!(matches!(assembled.blocks[1], Block::Paragraph(_)));
    assert_eq!(assembled.table_row_pagination.len(), assembled.blocks.len());
    assert_eq!(assembled.table_row_pagination[0].len(), 1);
    assert!(assembled.table_row_pagination[0][0].cant_split);
    assert!(assembled.table_row_pagination[1].is_empty());
}

#[test]
fn legacy_assembly_records_manual_column_break_offsets() {
    let units = [
        b'A' as u16,
        0x000E,
        b'B' as u16,
        0x000E,
        b'C' as u16,
        PARA_MARK,
    ];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::default();
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert_eq!(assembled.blocks.len(), 1);
    let Block::Paragraph(paragraph) = &assembled.blocks[0] else {
        panic!("legacy block must be a paragraph");
    };
    assert_eq!(paragraph.text(), "A\nB\nC");
    assert_eq!(assembled.column_break_offsets, vec![vec![1, 3]]);
}

#[test]
fn legacy_assembly_keeps_marker_only_column_break_paragraphs() {
    let units = [0x000E, PARA_MARK, b'X' as u16, PARA_MARK];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::default();
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert_eq!(assembled.blocks.len(), 2);
    assert_eq!(assembled.column_break_offsets, vec![vec![0], vec![]]);
    let Block::Paragraph(marker) = &assembled.blocks[0] else {
        panic!("marker block must be a paragraph");
    };
    assert_eq!(marker.text(), "\n");
}

#[test]
fn legacy_assembly_aligns_table_cell_column_break_offsets() {
    let units = [
        b'A' as u16,
        0x000E,
        CELL_MARK,
        CELL_MARK,
        b'X' as u16,
        PARA_MARK,
    ];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::from_test_entries(&[
        (3, true, false, false),
        (4, true, true, true),
        (6, false, false, false),
    ]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert!(matches!(assembled.blocks[0], Block::Table(_)));
    assert!(matches!(assembled.blocks[1], Block::Paragraph(_)));
    assert_eq!(assembled.column_break_offsets, vec![vec![], vec![]]);
    #[cfg(feature = "docx")]
    assert_eq!(
        assembled.table_cell_column_break_offsets,
        vec![vec![vec![vec![vec![1]]]], Vec::new()]
    );
}

#[test]
fn legacy_page_break_promotion_remaps_column_offsets() {
    let units = [
        b'A' as u16,
        0x000E,
        b'B' as u16,
        0x000C,
        b'C' as u16,
        0x000E,
        b'D' as u16,
        PARA_MARK,
    ];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::default();
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let mut assembled = asm.finish_with_render_hints();
    assert_eq!(assembled.column_break_offsets, vec![vec![1, 5]]);
    assert_eq!(assembled.page_break_offsets, vec![vec![3]]);
    assembled.line_spacing_hints[0] = Some(LineSpacingHint::Exact(8.0));
    #[cfg(any(feature = "docx", feature = "render"))]
    {
        assembled.tab_stops[0] = vec![TabStop {
            position_pt: 54.0,
            alignment: crate::model::TabAlignment::Right,
            leader: crate::model::TabLeader::Dot,
        }];
    }

    let promoted = promote_legacy_manual_page_breaks(assembled);
    let [Block::Paragraph(before), Block::PageBreak, Block::Paragraph(after)] =
        promoted.blocks.as_slice()
    else {
        panic!("manual page break must split the paragraph");
    };
    assert_eq!(before.text(), "A\nB");
    assert_eq!(after.text(), "C\nD");
    assert_eq!(
        promoted.column_break_offsets,
        vec![vec![1], vec![], vec![1]]
    );
    assert_eq!(
        promoted.line_spacing_hints,
        vec![
            Some(LineSpacingHint::Exact(8.0)),
            None,
            Some(LineSpacingHint::Exact(8.0))
        ]
    );
    #[cfg(any(feature = "docx", feature = "render"))]
    assert_eq!(
        promoted.tab_stops,
        vec![
            vec![TabStop {
                position_pt: 54.0,
                alignment: crate::model::TabAlignment::Right,
                leader: crate::model::TabLeader::Dot,
            }],
            vec![],
            vec![TabStop {
                position_pt: 54.0,
                alignment: crate::model::TabAlignment::Right,
                leader: crate::model::TabLeader::Dot,
            }],
        ]
    );
    assert!(promoted.page_break_offsets.iter().all(Vec::is_empty));
}

#[test]
fn legacy_page_break_promotion_keeps_repeated_marker_only_breaks() {
    let units = [0x000C, 0x000C, b'X' as u16, PARA_MARK];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::default();
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let promoted = promote_legacy_manual_page_breaks(asm.finish_with_render_hints());

    assert!(matches!(promoted.blocks[0], Block::PageBreak));
    assert!(matches!(promoted.blocks[1], Block::PageBreak));
    let Block::Paragraph(after) = &promoted.blocks[2] else {
        panic!("text after repeated page breaks must remain a paragraph");
    };
    assert_eq!(after.text(), "X");
}

#[test]
fn legacy_assembly_does_not_promote_table_cell_page_breaks() {
    let units = [
        b'A' as u16,
        0x000C,
        b'B' as u16,
        CELL_MARK,
        CELL_MARK,
        b'X' as u16,
        PARA_MARK,
    ];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::from_test_entries(&[
        (4, true, false, false),
        (5, true, true, true),
        (7, false, false, false),
    ]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    let Block::Table(table) = &assembled.blocks[0] else {
        panic!("first block must remain a table");
    };
    assert_eq!(table.rows[0].cells[0].text(), "A\nB");
    assert!(assembled.page_break_offsets.iter().all(Vec::is_empty));
}

#[test]
fn legacy_assembly_maps_and_aligns_direct_paragraph_pagination() {
    let units = [
        b'A' as u16,
        PARA_MARK,
        b'B' as u16,
        PARA_MARK,
        b'C' as u16,
        PARA_MARK,
    ];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let first = crate::papx::ParagraphPagination {
        keep_next: true,
        keep_lines: true,
        page_break_before: true,
        widow_control: false,
    };
    let second = crate::papx::ParagraphPagination::default();
    let third = crate::papx::ParagraphPagination {
        widow_control: false,
        ..crate::papx::ParagraphPagination::default()
    };
    let papx = PapxTable::from_test_entries_with_pagination(&[
        (2, false, false, false, first),
        (4, false, false, false, second),
        (6, false, false, false, third),
    ]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert_eq!(assembled.blocks.len(), 3);
    assert_eq!(
        assembled.pagination_hints,
        vec![
            PaginationHint {
                keep_next: true,
                keep_lines: true,
                widow_control: false,
                after_blank: false,
            },
            PaginationHint {
                widow_control: true,
                ..PaginationHint::default()
            },
            PaginationHint::default(),
        ]
    );
    assert!(assembled.table_cell_pagination.iter().all(Vec::is_empty));
    let Block::Paragraph(first_paragraph) = &assembled.blocks[0] else {
        panic!("first block must be a paragraph");
    };
    assert!(first_paragraph.props.page_break_before);
    let Block::Paragraph(second_paragraph) = &assembled.blocks[1] else {
        panic!("second block must be a paragraph");
    };
    assert!(!second_paragraph.props.page_break_before);
}

#[test]
fn logical_indents_map_signed_edges_and_zero_by_direction() {
    let source = ParagraphIndentOverrides {
        logical_left_twips: Some(-720),
        logical_right_twips: Some(360),
        nest_twips: Some(-120),
        first_line_twips: Some(-360),
    };
    assert_eq!(
        resolve_paragraph_indent(source, false),
        Indent {
            left_pt: Some(-42.0),
            right_pt: Some(18.0),
            first_line_pt: None,
            hanging_pt: Some(18.0),
        }
    );
    assert_eq!(
        resolve_paragraph_indent(source, true),
        Indent {
            left_pt: Some(18.0),
            right_pt: Some(-42.0),
            first_line_pt: None,
            hanging_pt: Some(18.0),
        }
    );
    assert_eq!(
        resolve_paragraph_indent(
            ParagraphIndentOverrides {
                logical_left_twips: Some(0),
                logical_right_twips: Some(0),
                nest_twips: Some(0),
                first_line_twips: Some(0),
            },
            false,
        ),
        Indent::default()
    );
    assert_eq!(
        resolve_paragraph_indent(
            ParagraphIndentOverrides {
                nest_twips: Some(120),
                ..ParagraphIndentOverrides::default()
            },
            false,
        ),
        Indent::default()
    );
    let style = ParagraphIndentOverrides {
        logical_left_twips: Some(720),
        logical_right_twips: Some(1440),
        first_line_twips: Some(-360),
        ..ParagraphIndentOverrides::default()
    };
    let direct = ParagraphIndentOverrides {
        logical_left_twips: Some(1000),
        nest_twips: Some(120),
        first_line_twips: Some(240),
        ..ParagraphIndentOverrides::default()
    };
    assert_eq!(
        resolve_paragraph_indent(style.apply(direct), true),
        Indent {
            left_pt: Some(72.0),
            right_pt: Some(56.0),
            first_line_pt: Some(12.0),
            hanging_pt: None,
        }
    );
}

#[test]
fn legacy_assembly_aligns_table_cell_paragraph_pagination() {
    let units = [b'A' as u16, PARA_MARK, b'B' as u16, CELL_MARK, CELL_MARK];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let first = crate::papx::ParagraphPagination {
        keep_next: true,
        page_break_before: true,
        widow_control: false,
        ..crate::papx::ParagraphPagination::default()
    };
    let second = crate::papx::ParagraphPagination {
        keep_lines: true,
        ..crate::papx::ParagraphPagination::default()
    };
    let papx = PapxTable::from_test_entries_with_pagination(&[
        (2, true, false, false, first),
        (4, true, false, false, second),
        (
            5,
            true,
            true,
            false,
            crate::papx::ParagraphPagination::default(),
        ),
    ]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert_eq!(assembled.blocks.len(), 1);
    assert_eq!(
        assembled.table_cell_pagination,
        vec![vec![vec![vec![
            Some(PaginationHint {
                keep_next: true,
                widow_control: false,
                ..PaginationHint::default()
            }),
            Some(PaginationHint {
                keep_lines: true,
                widow_control: true,
                ..PaginationHint::default()
            }),
        ]]]]
    );
    let Block::Table(table) = &assembled.blocks[0] else {
        panic!("assembled block must be a table");
    };
    let Block::Paragraph(first_paragraph) = &table.rows[0].cells[0].blocks[0] else {
        panic!("first cell block must be a paragraph");
    };
    assert!(first_paragraph.props.page_break_before);
}

#[test]
fn legacy_assembly_resolves_table_cell_style_pagination_before_direct_overrides() {
    let units = [b'A' as u16, PARA_MARK, b'B' as u16, CELL_MARK, CELL_MARK];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::from_test_entries_with_style_pagination(&[
        (
            2,
            true,
            false,
            false,
            1,
            crate::papx::ParagraphPaginationOverrides {
                keep_next: Some(false),
                page_break_before: Some(false),
                ..Default::default()
            },
        ),
        (4, true, false, false, 1, Default::default()),
        (5, true, true, false, 0, Default::default()),
    ]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::from_test_pagination(vec![
        crate::papx::ParagraphPagination::default(),
        crate::papx::ParagraphPagination {
            keep_next: true,
            keep_lines: true,
            page_break_before: true,
            widow_control: false,
        },
    ]);
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert_eq!(
        assembled.table_cell_pagination,
        vec![vec![vec![vec![
            Some(PaginationHint {
                keep_next: false,
                keep_lines: true,
                widow_control: false,
                after_blank: false,
            }),
            Some(PaginationHint {
                keep_next: true,
                keep_lines: true,
                widow_control: false,
                after_blank: false,
            }),
        ]]]]
    );
    let Block::Table(table) = &assembled.blocks[0] else {
        panic!("assembled block must be a table");
    };
    let Block::Paragraph(first) = &table.rows[0].cells[0].blocks[0] else {
        panic!("first cell block must be a paragraph");
    };
    let Block::Paragraph(second) = &table.rows[0].cells[0].blocks[1] else {
        panic!("second cell block must be a paragraph");
    };
    assert!(!first.props.page_break_before);
    assert!(second.props.page_break_before);
}

#[test]
fn dangling_legacy_row_defaults_to_splittable() {
    let units = [b'A' as u16, CELL_MARK];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::from_test_entries(&[(2, true, false, true)]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert_eq!(assembled.table_row_pagination.len(), 1);
    assert_eq!(assembled.table_row_pagination[0].len(), 1);
    assert!(!assembled.table_row_pagination[0][0].cant_split);
}

#[test]
fn legacy_row_pagination_stays_aligned_across_separated_tables() {
    let units = [
        b'A' as u16,
        CELL_MARK,
        CELL_MARK,
        b'X' as u16,
        PARA_MARK,
        b'B' as u16,
        CELL_MARK,
        CELL_MARK,
    ];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::from_test_entries(&[
        (2, true, false, false),
        (3, true, true, true),
        (5, false, false, false),
        (7, true, false, false),
        (8, true, true, false),
    ]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert!(matches!(
        assembled.blocks.as_slice(),
        [Block::Table(_), Block::Paragraph(_), Block::Table(_)]
    ));
    assert_eq!(assembled.table_row_pagination.len(), 3);
    assert!(assembled.table_row_pagination[0][0].cant_split);
    assert!(assembled.table_row_pagination[1].is_empty());
    assert!(!assembled.table_row_pagination[2][0].cant_split);
}

#[test]
fn legacy_table_direction_splits_rows_without_misaligning_sidecars() {
    let units = [
        b'A' as u16,
        CELL_MARK,
        CELL_MARK,
        b'B' as u16,
        CELL_MARK,
        CELL_MARK,
        b'C' as u16,
        CELL_MARK,
        CELL_MARK,
    ];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::from_test_entries_with_table_bidi(&[
        (2, true, false, false, false),
        (3, true, true, true, true),
        (5, true, false, false, false),
        (6, true, true, false, true),
        (8, true, false, false, false),
        (9, true, true, true, false),
    ]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    assert_eq!(assembled.blocks.len(), 2);
    let Block::Table(first) = &assembled.blocks[0] else {
        panic!("first block must be a table");
    };
    let Block::Table(second) = &assembled.blocks[1] else {
        panic!("second block must be a table");
    };
    assert!(first.bidi_visual);
    assert!(!second.bidi_visual);
    assert_eq!(first.rows.len(), 2);
    assert_eq!(second.rows.len(), 1);
    assert_eq!(
        assembled.table_row_pagination,
        vec![
            vec![
                TableRowPaginationHint::cant_split(true),
                TableRowPaginationHint::cant_split(false),
            ],
            vec![TableRowPaginationHint::cant_split(true)],
        ]
    );
    assert_eq!(assembled.table_cell_pagination[0].len(), 2);
    assert_eq!(assembled.table_cell_pagination[1].len(), 1);
}

#[test]
fn dangling_legacy_row_inherits_the_active_table_direction() {
    let units = [b'A' as u16, CELL_MARK, CELL_MARK, b'B' as u16, CELL_MARK];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let papx = PapxTable::from_test_entries_with_table_bidi(&[
        (2, true, false, false, false),
        (3, true, true, false, true),
        (5, true, false, false, false),
    ]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run(&units, &fcs);
    let assembled = asm.finish_with_render_hints();

    let [Block::Table(table)] = assembled.blocks.as_slice() else {
        panic!("rows must remain one table");
    };
    assert!(table.bidi_visual);
    assert_eq!(table.rows.len(), 2);
    assert_eq!(assembled.table_row_pagination[0].len(), 2);
    assert_eq!(assembled.table_cell_pagination[0].len(), 2);
}

#[test]
fn legacy_page_number_format_maps_bounded_msonfc_subset() {
    let exact = [
        (0x00, PageNumberFormat::Decimal),
        (0x01, PageNumberFormat::UpperRoman),
        (0x02, PageNumberFormat::LowerRoman),
        (0x03, PageNumberFormat::UpperLetter),
        (0x04, PageNumberFormat::LowerLetter),
        (0x05, PageNumberFormat::Ordinal),
        (0x06, PageNumberFormat::CardinalText),
        (0x07, PageNumberFormat::OrdinalText),
        (0x0E, PageNumberFormat::DecimalFullWidth),
        (0x0F, PageNumberFormat::DecimalHalfWidth),
        (0x12, PageNumberFormat::DecimalEnclosedCircle),
        (0x13, PageNumberFormat::DecimalFullWidth2),
        (0x16, PageNumberFormat::DecimalZero),
        (0x18, PageNumberFormat::Ganada),
        (0x19, PageNumberFormat::Chosung),
        (0x1A, PageNumberFormat::DecimalEnclosedFullstop),
        (0x1B, PageNumberFormat::DecimalEnclosedParen),
        (0x28, PageNumberFormat::Decimal),
        (0x29, PageNumberFormat::KoreanDigital),
        (0x2A, PageNumberFormat::KoreanCounting),
        (0x2B, PageNumberFormat::KoreanLegal),
        (0x2C, PageNumberFormat::KoreanDigital2),
        (0x39, PageNumberFormat::NumberInDash),
    ];

    for (nfc, expected) in exact {
        assert_eq!(legacy_page_number_format(nfc), Some(expected));
    }
    for fallback in [0x08, 0x0A, 0x17, 0x2D, 0x3A, 0x3B, 0xFF] {
        assert_eq!(
            legacy_page_number_format(fallback),
            Some(PageNumberFormat::Decimal)
        );
    }
    for invalid in [0x3C, 0x7F, 0xFE] {
        assert_eq!(legacy_page_number_format(invalid), None);
    }
}

#[test]
fn legacy_sepx_scanner_keeps_last_valid_values() {
    let mut grpprl = vec![
        0x00, 0xC0, 0x02, 0xAA, 0xBB, // unknown variable-length sprm
        0x1D, 0x30, 0x02, // landscape
    ];
    for value in [12_240u16, 15_840, 100] {
        grpprl.extend_from_slice(&SPRM_S_XA_PAGE.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    }
    grpprl.extend_from_slice(&SPRM_S_DXA_LEFT.to_le_bytes());
    grpprl.extend_from_slice(&0u16.to_le_bytes());
    for value in [1_440i16, -720] {
        grpprl.extend_from_slice(&SPRM_S_DYA_TOP.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    }
    grpprl.extend_from_slice(&SPRM_S_B_ORIENTATION.to_le_bytes());
    grpprl.push(0);

    let properties = scan_legacy_section_grpprl(&grpprl).unwrap();

    assert_eq!(properties.page.width_pt, 792.0);
    assert_eq!(properties.page.margin_left_pt, Some(0.0));
    assert_eq!(properties.page.margin_top_pt, Some(72.0));
    assert!(properties.page.landscape);
    assert_eq!(properties.section_break, SectionBreakKind::NextPage);

    let push_break = |grpprl: &mut Vec<u8>, value| {
        grpprl.extend_from_slice(&SPRM_S_BKC.to_le_bytes());
        grpprl.push(value);
    };
    push_break(&mut grpprl, 3);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().section_break,
        SectionBreakKind::EvenPage
    );
    push_break(&mut grpprl, 5);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().section_break,
        SectionBreakKind::EvenPage
    );
    push_break(&mut grpprl, 2);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().section_break,
        SectionBreakKind::NextPage
    );
    push_break(&mut grpprl, 3);
    push_break(&mut grpprl, 1);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().section_break,
        SectionBreakKind::NextPage
    );
    push_break(&mut grpprl, 4);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().section_break,
        SectionBreakKind::OddPage
    );
    push_break(&mut grpprl, 0);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().section_break,
        SectionBreakKind::NextPage
    );
}

#[test]
fn legacy_sepx_scanner_preserves_bounded_running_surface_distances() {
    let mut grpprl = Vec::new();
    let push_distance = |grpprl: &mut Vec<u8>, sprm: u16, value: u16| {
        grpprl.extend_from_slice(&sprm.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    };

    let defaults = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(defaults.header_distance_pt, None);
    assert_eq!(defaults.footer_distance_pt, None);

    push_distance(&mut grpprl, SPRM_S_DYA_HDR_TOP, 0);
    push_distance(&mut grpprl, SPRM_S_DYA_HDR_BOTTOM, 31_680);
    let bounds = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(bounds.header_distance_pt, Some(0.0));
    assert_eq!(bounds.footer_distance_pt, Some(1_584.0));

    push_distance(&mut grpprl, SPRM_S_DYA_HDR_TOP, 720);
    push_distance(&mut grpprl, SPRM_S_DYA_HDR_BOTTOM, 1_440);
    for invalid in [31_681, u16::MAX] {
        push_distance(&mut grpprl, SPRM_S_DYA_HDR_TOP, invalid);
        push_distance(&mut grpprl, SPRM_S_DYA_HDR_BOTTOM, invalid);
    }
    let last_valid = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(last_valid.header_distance_pt, Some(36.0));
    assert_eq!(last_valid.footer_distance_pt, Some(72.0));

    push_distance(&mut grpprl, SPRM_S_DYA_HDR_TOP, 2_000);
    push_distance(&mut grpprl, SPRM_S_DYA_HDR_BOTTOM, 3_000);
    let replaced = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(replaced.header_distance_pt, Some(100.0));
    assert_eq!(replaced.footer_distance_pt, Some(150.0));
}

#[test]
fn legacy_sepx_scanner_preserves_bounded_column_counts() {
    let mut grpprl = Vec::new();
    let push_columns = |grpprl: &mut Vec<u8>, value: u16| {
        grpprl.extend_from_slice(&SPRM_S_C_COLUMNS.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    };

    assert_eq!(scan_legacy_section_grpprl(&grpprl).unwrap().columns, None);
    push_columns(&mut grpprl, 44);
    assert_eq!(scan_legacy_section_grpprl(&grpprl).unwrap().columns, None);
    push_columns(&mut grpprl, 0u16);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().columns,
        Some(1)
    );
    push_columns(&mut grpprl, 43);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().columns,
        Some(44)
    );
    for invalid in [44, u16::MAX] {
        push_columns(&mut grpprl, invalid);
        assert_eq!(
            scan_legacy_section_grpprl(&grpprl).unwrap().columns,
            Some(44)
        );
    }
}

#[test]
fn legacy_sepx_scanner_applies_strict_equal_spacing_in_source_order() {
    let mut grpprl = Vec::new();
    let push_columns = |grpprl: &mut Vec<u8>, value: u16| {
        grpprl.extend_from_slice(&SPRM_S_C_COLUMNS.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    };
    let push_evenly_spaced = |grpprl: &mut Vec<u8>, value| {
        grpprl.extend_from_slice(&SPRM_S_F_EVENLY_SPACED.to_le_bytes());
        grpprl.push(value);
    };

    push_columns(&mut grpprl, 2u16);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().columns,
        Some(3)
    );
    push_evenly_spaced(&mut grpprl, 2);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().columns,
        Some(3)
    );
    push_evenly_spaced(&mut grpprl, 0);
    assert_eq!(scan_legacy_section_grpprl(&grpprl).unwrap().columns, None);
    push_columns(&mut grpprl, 4);
    push_evenly_spaced(&mut grpprl, 2);
    assert_eq!(scan_legacy_section_grpprl(&grpprl).unwrap().columns, None);
    push_evenly_spaced(&mut grpprl, 1);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().columns,
        Some(5)
    );
}

#[test]
fn legacy_sepx_scanner_applies_column_separator_bool8_in_source_order() {
    let mut grpprl = Vec::new();
    let push_separator = |grpprl: &mut Vec<u8>, value| {
        grpprl.extend_from_slice(&SPRM_S_L_BETWEEN.to_le_bytes());
        grpprl.push(value);
    };

    assert!(
        !scan_legacy_section_grpprl(&grpprl)
            .unwrap()
            .column_separator
    );
    push_separator(&mut grpprl, 1);
    assert!(
        scan_legacy_section_grpprl(&grpprl)
            .unwrap()
            .column_separator
    );
    push_separator(&mut grpprl, 2);
    assert!(
        scan_legacy_section_grpprl(&grpprl)
            .unwrap()
            .column_separator
    );
    push_separator(&mut grpprl, 0);
    assert!(
        !scan_legacy_section_grpprl(&grpprl)
            .unwrap()
            .column_separator
    );
    push_separator(&mut grpprl, u8::MAX);
    assert!(
        !scan_legacy_section_grpprl(&grpprl)
            .unwrap()
            .column_separator
    );
    push_separator(&mut grpprl, 1);
    assert!(
        scan_legacy_section_grpprl(&grpprl)
            .unwrap()
            .column_separator
    );
}

#[test]
fn legacy_sepx_scanner_applies_section_bidi_bool8_in_source_order() {
    let mut grpprl = Vec::new();
    let push_bidi = |grpprl: &mut Vec<u8>, value| {
        grpprl.extend_from_slice(&SPRM_S_F_BIDI.to_le_bytes());
        grpprl.push(value);
    };

    assert!(!scan_legacy_section_grpprl(&grpprl).unwrap().column_rtl);
    push_bidi(&mut grpprl, 1);
    assert!(scan_legacy_section_grpprl(&grpprl).unwrap().column_rtl);
    push_bidi(&mut grpprl, 2);
    assert!(scan_legacy_section_grpprl(&grpprl).unwrap().column_rtl);
    push_bidi(&mut grpprl, 0);
    assert!(!scan_legacy_section_grpprl(&grpprl).unwrap().column_rtl);
    push_bidi(&mut grpprl, u8::MAX);
    assert!(!scan_legacy_section_grpprl(&grpprl).unwrap().column_rtl);
    push_bidi(&mut grpprl, 1);
    assert!(scan_legacy_section_grpprl(&grpprl).unwrap().column_rtl);
}

#[test]
fn legacy_sepx_scanner_recovers_complete_unequal_column_count() {
    let mut grpprl = Vec::new();
    push_test_section_column_count(&mut grpprl, 1);
    for (index, width_twips) in [(0, 2_000u16), (1, 4_000)] {
        push_test_section_indexed_column_value(
            &mut grpprl,
            SPRM_S_DXA_COL_WIDTH,
            index,
            width_twips,
        );
    }
    push_test_section_evenly_spaced(&mut grpprl, 0);

    let properties = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(properties.columns, Some(2));
    assert_eq!(
        properties.column_layout,
        Some(SectionColumnLayoutHints {
            columns: vec![
                SectionColumnHint {
                    width_pt: 100.0,
                    space_after_pt: 0.0,
                },
                SectionColumnHint {
                    width_pt: 200.0,
                    space_after_pt: 0.0,
                },
            ],
        })
    );
    assert_eq!(properties.column_gap_pt, None);
}

#[test]
fn legacy_sepx_scanner_bounds_custom_columns_and_keeps_last_valid_values() {
    let mut grpprl = Vec::new();
    push_test_section_column_count(&mut grpprl, 1);
    push_test_section_indexed_column_value(&mut grpprl, SPRM_S_DXA_COL_WIDTH, 0, 718);
    push_test_section_indexed_column_value(&mut grpprl, SPRM_S_DXA_COL_WIDTH, 1, 31_680);
    push_test_section_indexed_column_value(&mut grpprl, SPRM_S_DXA_COL_SPACING, 0, 31_680);
    push_test_section_evenly_spaced(&mut grpprl, 0);

    let bounded = scan_legacy_section_grpprl(&grpprl).unwrap();
    let bounded_layout = bounded.column_layout.unwrap();
    assert_eq!(bounded_layout.columns[0].width_pt, 35.9);
    assert_eq!(bounded_layout.columns[0].space_after_pt, 1_584.0);
    assert_eq!(bounded_layout.columns[1].width_pt, 1_584.0);

    for (sprm, index, value) in [
        (SPRM_S_DXA_COL_WIDTH, 0, 717),
        (SPRM_S_DXA_COL_WIDTH, 1, 31_681),
        (SPRM_S_DXA_COL_WIDTH, 44, 2_000),
        (SPRM_S_DXA_COL_SPACING, 0, 31_681),
        (SPRM_S_DXA_COL_SPACING, 44, 720),
    ] {
        push_test_section_indexed_column_value(&mut grpprl, sprm, index, value);
    }
    let retained = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(retained.column_layout, Some(bounded_layout));

    push_test_section_indexed_column_value(&mut grpprl, SPRM_S_DXA_COL_WIDTH, 0, 1_440);
    push_test_section_indexed_column_value(&mut grpprl, SPRM_S_DXA_COL_SPACING, 0, 720);
    let replaced = scan_legacy_section_grpprl(&grpprl).unwrap();
    let replaced_layout = replaced.column_layout.unwrap();
    assert_eq!(replaced_layout.columns[0].width_pt, 72.0);
    assert_eq!(replaced_layout.columns[0].space_after_pt, 36.0);
}

#[test]
fn legacy_sepx_scanner_requires_complete_final_custom_geometry() {
    let mut grpprl = Vec::new();
    push_test_section_column_count(&mut grpprl, 1);
    push_test_section_indexed_column_value(&mut grpprl, SPRM_S_DXA_COL_WIDTH, 0, 2_000);
    push_test_section_evenly_spaced(&mut grpprl, 0);

    let incomplete = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(incomplete.columns, None);
    assert_eq!(incomplete.column_layout, None);

    push_test_section_indexed_column_value(&mut grpprl, SPRM_S_DXA_COL_WIDTH, 1, 4_000);
    let complete = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(complete.columns, Some(2));
    assert_eq!(
        complete.column_layout.unwrap().columns[0].space_after_pt,
        0.0
    );

    push_test_section_evenly_spaced(&mut grpprl, 1);
    grpprl.extend_from_slice(&SPRM_S_DXA_COLUMNS.to_le_bytes());
    grpprl.extend_from_slice(&800u16.to_le_bytes());
    let equal = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(equal.columns, Some(2));
    assert_eq!(equal.column_gap_pt, Some(40.0));
    assert_eq!(equal.column_layout, None);

    push_test_section_evenly_spaced(&mut grpprl, 0);
    push_test_section_column_count(&mut grpprl, 2);
    let changed_count = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(changed_count.columns, None);
    assert_eq!(changed_count.column_layout, None);

    push_test_section_indexed_column_value(&mut grpprl, SPRM_S_DXA_COL_WIDTH, 2, 3_000);
    push_test_section_evenly_spaced(&mut grpprl, 2);
    let completed_changed_count = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(completed_changed_count.columns, Some(3));
    assert_eq!(
        completed_changed_count.column_layout.unwrap().columns.len(),
        3
    );

    push_test_section_column_count(&mut grpprl, 0);
    let single = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(single.columns, Some(1));
    assert_eq!(single.column_layout, None);
}

#[test]
fn legacy_sepx_scanner_accepts_the_exact_custom_column_cap() {
    let mut grpprl = Vec::new();
    push_test_section_column_count(&mut grpprl, 43);
    for index in 0..44 {
        push_test_section_indexed_column_value(
            &mut grpprl,
            SPRM_S_DXA_COL_WIDTH,
            index,
            718 + u16::from(index),
        );
    }
    push_test_section_indexed_column_value(&mut grpprl, SPRM_S_DXA_COL_SPACING, 43, 1_440);
    push_test_section_evenly_spaced(&mut grpprl, 0);

    let capped = scan_legacy_section_grpprl(&grpprl).unwrap();
    let capped_layout = capped.column_layout.unwrap();
    assert_eq!(capped.columns, Some(44));
    assert_eq!(capped_layout.columns.len(), 44);
    assert_eq!(capped_layout.columns[43].width_pt, twips_to_points(761));
    assert_eq!(capped_layout.columns[43].space_after_pt, 0.0);

    push_test_section_column_count(&mut grpprl, 44);
    let invalid_count = scan_legacy_section_grpprl(&grpprl).unwrap();
    assert_eq!(invalid_count.columns, Some(44));
    assert_eq!(invalid_count.column_layout, Some(capped_layout));
}

#[test]
fn legacy_sepx_scanner_preserves_bounded_equal_column_spacing() {
    let mut grpprl = Vec::new();
    let push_columns = |grpprl: &mut Vec<u8>, value: u16| {
        grpprl.extend_from_slice(&SPRM_S_C_COLUMNS.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    };
    let push_spacing = |grpprl: &mut Vec<u8>, value: u16| {
        grpprl.extend_from_slice(&SPRM_S_DXA_COLUMNS.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    };
    let push_evenly_spaced = |grpprl: &mut Vec<u8>, value| {
        grpprl.extend_from_slice(&SPRM_S_F_EVENLY_SPACED.to_le_bytes());
        grpprl.push(value);
    };

    push_spacing(&mut grpprl, 720);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().column_gap_pt,
        None
    );

    push_columns(&mut grpprl, 1);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().column_gap_pt,
        Some(36.0)
    );

    for invalid in [31_681, u16::MAX] {
        push_spacing(&mut grpprl, invalid);
        assert_eq!(
            scan_legacy_section_grpprl(&grpprl).unwrap().column_gap_pt,
            Some(36.0)
        );
    }

    push_evenly_spaced(&mut grpprl, 0);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().column_gap_pt,
        None
    );
    push_evenly_spaced(&mut grpprl, 1);
    push_spacing(&mut grpprl, 0);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().column_gap_pt,
        Some(0.0)
    );

    push_columns(&mut grpprl, 0);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().column_gap_pt,
        None
    );
}

#[test]
fn legacy_sepx_scanner_preserves_bounded_document_grid_state() {
    let mut grpprl = Vec::new();
    let push_mode = |grpprl: &mut Vec<u8>, value: u16| {
        grpprl.extend_from_slice(&SPRM_S_CLM.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    };
    let push_line_pitch = |grpprl: &mut Vec<u8>, value: u16| {
        grpprl.extend_from_slice(&SPRM_S_DYA_LINE_PITCH.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    };
    let push_character_space = |grpprl: &mut Vec<u8>, value: i32| {
        grpprl.extend_from_slice(&SPRM_S_DXT_CHAR_SPACE.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    };

    push_mode(&mut grpprl, 1);
    push_character_space(&mut grpprl, 40_960);
    assert_eq!(scan_legacy_section_grpprl(&grpprl).unwrap().doc_grid, None);

    push_line_pitch(&mut grpprl, 360);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().doc_grid,
        Some(DocGrid {
            grid_type: DocGridType::LinesAndChars,
            line_pitch: Some(360),
            character_space: Some(40_960),
        })
    );

    push_mode(&mut grpprl, 4);
    push_line_pitch(&mut grpprl, 0);
    push_line_pitch(&mut grpprl, 31_681);
    push_character_space(&mut grpprl, 6_488_065);
    push_character_space(&mut grpprl, -670_926);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().doc_grid,
        Some(DocGrid {
            grid_type: DocGridType::LinesAndChars,
            line_pitch: Some(360),
            character_space: Some(40_960),
        })
    );

    push_character_space(&mut grpprl, -4_096);
    push_line_pitch(&mut grpprl, 720);
    push_mode(&mut grpprl, 3);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().doc_grid,
        Some(DocGrid {
            grid_type: DocGridType::SnapToChars,
            line_pitch: Some(720),
            character_space: None,
        })
    );

    push_mode(&mut grpprl, 0);
    assert_eq!(scan_legacy_section_grpprl(&grpprl).unwrap().doc_grid, None);

    let mut lines_only = Vec::new();
    push_mode(&mut lines_only, 2);
    push_line_pitch(&mut lines_only, 480);
    assert_eq!(
        scan_legacy_section_grpprl(&lines_only).unwrap().doc_grid,
        Some(DocGrid {
            grid_type: DocGridType::Lines,
            line_pitch: Some(480),
            character_space: None,
        })
    );
}

#[test]
fn legacy_sepx_scanner_preserves_bounded_text_direction_state() {
    use crate::model::TextDirection;

    let push_text_flow = |grpprl: &mut Vec<u8>, value: u16| {
        grpprl.extend_from_slice(&0x5033u16.to_le_bytes());
        grpprl.extend_from_slice(&value.to_le_bytes());
    };
    let expected = [
        TextDirection::LeftToRightTopToBottom,
        TextDirection::TopToBottomRightToLeft,
        TextDirection::BottomToTopLeftToRight,
        TextDirection::TopToBottomRightToLeftVertical,
        TextDirection::LeftToRightTopToBottomVertical,
        TextDirection::TopToBottomLeftToRightVertical,
    ];

    assert_eq!(
        scan_legacy_section_grpprl(&[]).unwrap().text_direction,
        None
    );
    for (value, expected) in expected.into_iter().enumerate() {
        let mut grpprl = Vec::new();
        push_text_flow(&mut grpprl, value as u16);
        assert_eq!(
            scan_legacy_section_grpprl(&grpprl).unwrap().text_direction,
            Some(expected)
        );
    }

    let mut grpprl = Vec::new();
    push_text_flow(&mut grpprl, 1);
    push_text_flow(&mut grpprl, 6);
    push_text_flow(&mut grpprl, u16::MAX);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().text_direction,
        Some(TextDirection::TopToBottomRightToLeft)
    );
    push_text_flow(&mut grpprl, 5);
    assert_eq!(
        scan_legacy_section_grpprl(&grpprl).unwrap().text_direction,
        Some(TextDirection::TopToBottomLeftToRightVertical)
    );
}

#[test]
fn legacy_sepx_parser_rejects_malformed_payloads() {
    assert!(scan_legacy_section_grpprl(&[0x1D]).is_none());
    assert!(scan_legacy_section_grpprl(&[0x00, 0xC0, 0x02, 0xAA]).is_none());
    let [text_flow_lo, text_flow_hi] = SPRM_S_TEXT_FLOW.to_le_bytes();
    assert!(scan_legacy_section_grpprl(&[text_flow_lo, text_flow_hi, 0x01]).is_none());
    assert!(parse_legacy_sepx_section_properties(&(-1i16).to_le_bytes(), 0).is_none());

    let truncated = [4, 0, 0x1D, 0x30, 0x01];
    assert!(parse_legacy_sepx_section_properties(&truncated, 0).is_none());
    for fc_sepx in [-1, 0, i32::MAX] {
        let properties = legacy_sepx_section_properties_at(&truncated, fc_sepx);
        assert_eq!(properties.page.width_pt, 612.0);
        assert_eq!(properties.page.height_pt, 792.0);
        assert!(!properties.page.landscape);
        assert_eq!(properties.columns, None);
        assert_eq!(properties.text_direction, None);
        assert_eq!(properties.section_break, SectionBreakKind::NextPage);
    }
}

#[test]
fn legacy_section_break_keeps_row_pagination_sidecar_aligned() {
    let units = [b'A' as u16, PARA_MARK, b'B' as u16, PARA_MARK];
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let prms = [0; 4];
    let papx = PapxTable::default();
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let limits = DocumentLimits::default();
    let source = LegacySource {
        units: &units,
        fcs: &fcs,
        prms: &prms,
        prm1_patches: &[],
        papx: &papx,
        chpx: &chpx,
        stylesheet: &stsh,
        data: &[],
        fonts: &[],
        limits: &limits,
    };
    let mut output = LegacyRegionOutput::default();

    push_legacy_main_section_regions(
        &source,
        &mut numberer,
        &mut output,
        0,
        &[
            LegacySectionSpan {
                start_cp: 0,
                end_cp: 2,
                page: PageSetup::default(),
                columns: Some(2),
                column_gap_pt: None,
                column_layout: None,
                column_separator: false,
                column_rtl: false,
                title_page: false,
                page_number_start: None,
                page_number_format: None,
                text_direction: None,
                doc_grid: None,
                header_distance_pt: None,
                footer_distance_pt: None,
                section_break: SectionBreakKind::NextPage,
            },
            LegacySectionSpan {
                start_cp: 2,
                end_cp: 4,
                page: PageSetup::default(),
                columns: Some(3),
                column_gap_pt: None,
                column_layout: None,
                column_separator: false,
                column_rtl: false,
                title_page: false,
                page_number_start: None,
                page_number_format: None,
                text_direction: None,
                doc_grid: None,
                header_distance_pt: None,
                footer_distance_pt: None,
                section_break: SectionBreakKind::NextPage,
            },
        ],
    );

    assert!(matches!(
        output.blocks.as_slice(),
        [
            Block::Paragraph(_),
            Block::SectionBreak(_),
            Block::Paragraph(_)
        ]
    ));
    let Block::SectionBreak(setup) = &output.blocks[1] else {
        unreachable!()
    };
    assert_eq!(setup.columns, Some(2));
    assert_eq!(output.table_row_pagination.len(), output.blocks.len());
    assert!(output.table_row_pagination.iter().all(Vec::is_empty));
    assert_eq!(output.pagination_hints.len(), output.blocks.len());
    assert!(output.pagination_hints[0].widow_control);
    assert_eq!(output.pagination_hints[1], PaginationHint::default());
    assert!(output.pagination_hints[2].widow_control);
    assert_eq!(output.table_cell_pagination.len(), output.blocks.len());
    assert!(output.table_cell_pagination.iter().all(Vec::is_empty));
}

#[test]
fn legacy_running_tables_lose_every_row_hint() {
    let kept = TableRowPaginationHint {
        cant_split: true,
        keep_next: true,
        height: None,
    };
    let blocks = vec![Block::Table(crate::model::Table::default()); 2];
    let regions = [SourceRegion {
        kind: SourceRegionKind::HeaderFooter,
        source_story_index: None,
        block_start: 1,
        block_end: 2,
        source_start_cp: 0,
        source_len_cp: 0,
        text_start: 0,
        text_len: 0,
    }];
    let mut rows = vec![vec![kept]; 2];
    clear_legacy_running_layout_hints(
        &blocks,
        &regions,
        &mut [],
        &mut [],
        &mut rows,
        &mut [],
        &mut [],
    );
    assert_eq!(rows, [[kept], [TableRowPaginationHint::default()]]);
}

fn all_text(blocks: &[Block]) -> String {
    blocks
        .iter()
        .filter_map(|b| match b {
            Block::Paragraph(p) => Some(p.text()),
            _ => None,
        })
        .collect()
}

fn us(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn minimal_fib_for_header_footer(ccp_hdd: u32, lcb_plcf_hdd: usize) -> Fib {
    Fib {
        nfib: 0x00D9,
        lid: 0x0409,
        encrypted: false,
        obfuscated: false,
        complex: false,
        which_table_stream_one: false,
        fc_clx: 0,
        lcb_clx: 0,
        fc_plcf_bte_papx: 0,
        lcb_plcf_bte_papx: 0,
        fc_plcf_bte_chpx: 0,
        lcb_plcf_bte_chpx: 0,
        fc_stshf: 0,
        lcb_stshf: 0,
        fc_sttbf_ffn: 0,
        lcb_sttbf_ffn: 0,
        fc_plf_lst: 0,
        lcb_plf_lst: 0,
        fc_plf_lfo: 0,
        lcb_plf_lfo: 0,
        fc_plcf_hdd: 0,
        lcb_plcf_hdd,
        fc_plcfand_ref: 0,
        lcb_plcfand_ref: 0,
        fc_grp_xst_atn_owners: 0,
        lcb_grp_xst_atn_owners: 0,
        ccp_text: 0,
        ccp_ftn: 0,
        ccp_hdd,
        ccp_atn: 0,
        ccp_edn: 0,
        ccp_txbx: 0,
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
#[test]
fn legacy_running_line_spacing_maps_six_story_slots_per_section() {
    let mut blocks = vec![
        Block::PageBreak,
        Block::SectionBreak(SectionSetup::default()),
        Block::PageBreak,
    ];
    blocks.extend((0..12).map(|_| Block::PageBreak));
    let mut line_spacing = vec![None; blocks.len()];
    let mut table_cell_line_spacing = vec![Vec::new(); blocks.len()];
    let mut regions = Vec::new();
    for story_offset in 0..12 {
        let block_index = story_offset + 3;
        line_spacing[block_index] = Some(LineSpacingHint::Exact((story_offset + 1) as f32));
        table_cell_line_spacing[block_index] = vec![vec![vec![Some(LineSpacingHint::AtLeast(
            (story_offset + 101) as f32,
        ))]]];
        regions.push(SourceRegion {
            kind: SourceRegionKind::HeaderFooter,
            source_story_index: Some(HEADER_FOOTER_STORY_BASE + story_offset),
            block_start: block_index,
            block_end: block_index + 1,
            source_start_cp: story_offset,
            source_len_cp: 1,
            text_start: 0,
            text_len: 0,
        });
    }

    let mapped = legacy_running_line_spacing_from_regions(
        &blocks,
        &regions,
        &line_spacing,
        &table_cell_line_spacing,
        usize::MAX,
    );
    let values = |hints: &RunningSurfaceLineSpacingHints| {
        [
            hints.even_header.first().copied().flatten(),
            hints.header.first().copied().flatten(),
            hints.even_footer.first().copied().flatten(),
            hints.footer.first().copied().flatten(),
            hints.first_header.first().copied().flatten(),
            hints.first_footer.first().copied().flatten(),
        ]
    };
    let table_values = |hints: &RunningSurfaceLineSpacingHints| {
        [
            &hints.even_header_table_cells,
            &hints.header_table_cells,
            &hints.even_footer_table_cells,
            &hints.footer_table_cells,
            &hints.first_header_table_cells,
            &hints.first_footer_table_cells,
        ]
        .map(|blocks| blocks[0][0][0][0])
    };

    assert_eq!(mapped.len(), 2);
    assert_eq!(
        values(&mapped[0]),
        [
            Some(LineSpacingHint::Exact(1.0)),
            Some(LineSpacingHint::Exact(2.0)),
            Some(LineSpacingHint::Exact(3.0)),
            Some(LineSpacingHint::Exact(4.0)),
            Some(LineSpacingHint::Exact(5.0)),
            Some(LineSpacingHint::Exact(6.0)),
        ]
    );
    assert_eq!(
        values(&mapped[1]),
        [
            Some(LineSpacingHint::Exact(7.0)),
            Some(LineSpacingHint::Exact(8.0)),
            Some(LineSpacingHint::Exact(9.0)),
            Some(LineSpacingHint::Exact(10.0)),
            Some(LineSpacingHint::Exact(11.0)),
            Some(LineSpacingHint::Exact(12.0)),
        ]
    );
    assert_eq!(
        table_values(&mapped[0]),
        [
            Some(LineSpacingHint::AtLeast(101.0)),
            Some(LineSpacingHint::AtLeast(102.0)),
            Some(LineSpacingHint::AtLeast(103.0)),
            Some(LineSpacingHint::AtLeast(104.0)),
            Some(LineSpacingHint::AtLeast(105.0)),
            Some(LineSpacingHint::AtLeast(106.0)),
        ]
    );
    assert_eq!(
        table_values(&mapped[1]),
        [
            Some(LineSpacingHint::AtLeast(107.0)),
            Some(LineSpacingHint::AtLeast(108.0)),
            Some(LineSpacingHint::AtLeast(109.0)),
            Some(LineSpacingHint::AtLeast(110.0)),
            Some(LineSpacingHint::AtLeast(111.0)),
            Some(LineSpacingHint::AtLeast(112.0)),
        ]
    );
}

#[cfg(any(feature = "docx", feature = "render"))]
#[test]
fn legacy_running_line_spacing_repeats_unindexed_header_fallback() {
    let blocks = vec![
        Block::SectionBreak(SectionSetup::default()),
        Block::PageBreak,
    ];
    let regions = vec![SourceRegion {
        kind: SourceRegionKind::HeaderFooter,
        source_story_index: None,
        block_start: 1,
        block_end: 2,
        source_start_cp: 0,
        source_len_cp: 1,
        text_start: 0,
        text_len: 0,
    }];
    let line_spacing = vec![None, Some(LineSpacingHint::AtLeast(24.0))];
    let table_cell_line_spacing = vec![
        Vec::new(),
        vec![vec![vec![Some(LineSpacingHint::Exact(7.0))]]],
    ];

    let mapped = legacy_running_line_spacing_from_regions(
        &blocks,
        &regions,
        &line_spacing,
        &table_cell_line_spacing,
        usize::MAX,
    );

    assert_eq!(mapped.len(), 2);
    for section in mapped {
        assert_eq!(section.header, vec![Some(LineSpacingHint::AtLeast(24.0))]);
        assert_eq!(
            section.header_table_cells,
            vec![vec![vec![vec![Some(LineSpacingHint::Exact(7.0))]]]]
        );
        assert!(section.even_header.is_empty());
        assert!(section.even_header_table_cells.is_empty());
        assert!(section.first_header.is_empty());
        assert!(section.first_header_table_cells.is_empty());
        assert!(section.footer.is_empty());
        assert!(section.footer_table_cells.is_empty());
        assert!(section.even_footer.is_empty());
        assert!(section.even_footer_table_cells.is_empty());
        assert!(section.first_footer.is_empty());
        assert!(section.first_footer_table_cells.is_empty());
    }
}

#[cfg(feature = "docx")]
#[test]
fn legacy_running_column_breaks_map_six_story_slots_per_section_and_keep_first_owner() {
    let blocks = vec![
        Block::PageBreak,
        Block::SectionBreak(SectionSetup::default()),
        Block::PageBreak,
    ];
    let mut regions = (0..12)
        .map(|story_offset| LegacyRunningColumnBreakRegion {
            source_story_index: Some(HEADER_FOOTER_STORY_BASE + story_offset),
            column_break_offsets: vec![vec![story_offset + 1]],
        })
        .collect::<Vec<_>>();
    regions.push(LegacyRunningColumnBreakRegion {
        source_story_index: Some(HEADER_FOOTER_STORY_BASE),
        column_break_offsets: vec![vec![999]],
    });

    let mapped = legacy_running_column_breaks_from_regions(&blocks, &regions, usize::MAX);
    let values = |hints: &RunningSurfaceColumnBreakHints| {
        [
            &hints.even_header,
            &hints.header,
            &hints.even_footer,
            &hints.footer,
            &hints.first_header,
            &hints.first_footer,
        ]
        .map(|blocks| blocks[0][0])
    };

    assert_eq!(mapped.len(), 2);
    assert_eq!(values(&mapped[0]), [1, 2, 3, 4, 5, 6]);
    assert_eq!(values(&mapped[1]), [7, 8, 9, 10, 11, 12]);
}

#[cfg(feature = "docx")]
#[test]
fn legacy_running_column_breaks_repeat_unindexed_header_fallback() {
    let blocks = vec![
        Block::SectionBreak(SectionSetup::default()),
        Block::PageBreak,
    ];
    let regions = [LegacyRunningColumnBreakRegion {
        source_story_index: None,
        column_break_offsets: vec![vec![4]],
    }];

    let mapped = legacy_running_column_breaks_from_regions(&blocks, &regions, usize::MAX);

    assert_eq!(mapped.len(), 2);
    for section in mapped {
        assert_eq!(section.header, vec![vec![4]]);
        assert!(section.even_header.is_empty());
        assert!(section.first_header.is_empty());
        assert!(section.footer.is_empty());
        assert!(section.even_footer.is_empty());
        assert!(section.first_footer.is_empty());
    }
}

#[cfg(any(feature = "docx", feature = "render"))]
#[test]
fn legacy_running_tabs_map_six_story_slots_per_section_and_keep_first_owner() {
    let blocks = vec![
        Block::PageBreak,
        Block::SectionBreak(SectionSetup::default()),
        Block::PageBreak,
    ];
    let tab = |position_pt| TabStop {
        position_pt,
        alignment: crate::model::TabAlignment::Left,
        leader: crate::model::TabLeader::None,
    };
    let mut regions = (0..12)
        .map(|story_offset| LegacyRunningTabRegion {
            source_story_index: Some(HEADER_FOOTER_STORY_BASE + story_offset),
            tab_stops: vec![vec![tab((story_offset + 1) as f32)]],
            table_cell_tab_stops: vec![vec![vec![vec![vec![tab((story_offset + 101) as f32)]]]]],
        })
        .collect::<Vec<_>>();
    regions.push(LegacyRunningTabRegion {
        source_story_index: Some(HEADER_FOOTER_STORY_BASE),
        tab_stops: vec![vec![tab(999.0)]],
        table_cell_tab_stops: vec![vec![vec![vec![vec![tab(1_999.0)]]]]],
    });

    let (paragraphs, tables) = legacy_running_tab_stops_from_regions(&blocks, &regions, usize::MAX);
    let paragraph_values = |hints: &RunningSurfaceTabStopHints| {
        [
            &hints.even_header,
            &hints.header,
            &hints.even_footer,
            &hints.footer,
            &hints.first_header,
            &hints.first_footer,
        ]
        .map(|blocks| blocks[0][0].position_pt)
    };
    let table_values = |hints: &RunningSurfaceTableCellTabStopHints| {
        [
            &hints.even_header,
            &hints.header,
            &hints.even_footer,
            &hints.footer,
            &hints.first_header,
            &hints.first_footer,
        ]
        .map(|blocks| blocks[0][0][0][0][0].position_pt)
    };

    assert_eq!(paragraphs.len(), 2);
    assert_eq!(tables.len(), 2);
    assert_eq!(
        paragraph_values(&paragraphs[0]),
        [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
    );
    assert_eq!(
        paragraph_values(&paragraphs[1]),
        [7.0, 8.0, 9.0, 10.0, 11.0, 12.0]
    );
    assert_eq!(
        table_values(&tables[0]),
        [101.0, 102.0, 103.0, 104.0, 105.0, 106.0]
    );
    assert_eq!(
        table_values(&tables[1]),
        [107.0, 108.0, 109.0, 110.0, 111.0, 112.0]
    );
}

#[cfg(any(feature = "docx", feature = "render"))]
#[test]
fn legacy_running_tabs_repeat_unindexed_header_fallback() {
    let blocks = vec![
        Block::SectionBreak(SectionSetup::default()),
        Block::PageBreak,
    ];
    let paragraph_tab = TabStop {
        position_pt: 36.0,
        alignment: crate::model::TabAlignment::Center,
        leader: crate::model::TabLeader::Dot,
    };
    let table_tab = TabStop {
        position_pt: 72.0,
        alignment: crate::model::TabAlignment::Right,
        leader: crate::model::TabLeader::Hyphen,
    };
    let regions = [LegacyRunningTabRegion {
        source_story_index: None,
        tab_stops: vec![Vec::new(), vec![paragraph_tab]],
        table_cell_tab_stops: vec![
            vec![vec![vec![vec![table_tab]]]],
            TableCellTabStopHints::new(),
        ],
    }];

    let (paragraphs, tables) = legacy_running_tab_stops_from_regions(&blocks, &regions, usize::MAX);
    assert_eq!(paragraphs.len(), 2);
    assert_eq!(tables.len(), 2);
    for (paragraph, table) in paragraphs.iter().zip(tables) {
        assert_eq!(paragraph.header, vec![Vec::new(), vec![paragraph_tab]]);
        assert_eq!(
            table.header,
            vec![vec![vec![vec![vec![table_tab]]]], Vec::new()]
        );
        assert!(paragraph.even_header.is_empty());
        assert!(paragraph.first_header.is_empty());
        assert!(paragraph.footer.is_empty());
        assert!(table.even_header.is_empty());
        assert!(table.first_header.is_empty());
        assert!(table.footer.is_empty());
    }
}

#[cfg(feature = "render")]
#[test]
fn legacy_note_tab_overlay_requires_exact_alignment() {
    let base = vec![vec![1], vec![2], vec![3]];
    let overlay = vec![Vec::new(), vec![20], Vec::new()];
    assert_eq!(
        overlay_aligned_nonempty(&base, &overlay),
        vec![vec![1], vec![20], vec![3]]
    );
    assert_eq!(
        overlay_aligned_nonempty(&base, &overlay[..2]),
        base,
        "a truncated note sidecar must not shift any value"
    );
}

#[test]
fn field_without_separator_does_not_swallow_following_text() {
    // 0x13 "AB" 0x15 (field begin, instruction, end — NO 0x14 separator),
    // then body "CD". The body must survive: a single in-instruction bool
    // would stay stuck after 0x15 and drop everything after it.
    let mut units = vec![FIELD_BEGIN];
    units.extend(us("AB"));
    units.push(FIELD_END);
    units.extend(us("CD"));
    units.push(PARA_MARK);
    assert_eq!(all_text(&run_units(&units)), "CD");
}

#[test]
fn legacy_header_footer_falls_back_when_plcf_hdd_has_no_setup_stories() {
    let mut units = us("HDR");
    units.push(PARA_MARK);
    let fcs: Vec<u32> = (0..units.len() as u32).collect();
    let prms = vec![0; units.len()];
    let mut plcf_hdd = Vec::new();
    for cp in [0u32, units.len() as u32, units.len() as u32] {
        plcf_hdd.extend_from_slice(&cp.to_le_bytes());
    }
    #[cfg(not(any(feature = "docx", feature = "render")))]
    let papx = PapxTable::default();
    #[cfg(any(feature = "docx", feature = "render"))]
    let papx = PapxTable::from_test_entries_with_tab_grpprls(&[(
        units.len() as u32,
        &[0x0D, 0xC6, 5, 0, 1, 0xD0, 0x02, 0],
    )]);
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let fib = minimal_fib_for_header_footer(units.len() as u32, plcf_hdd.len());

    let limits = DocumentLimits::default();
    let src = LegacySource {
        units: &units,
        fcs: &fcs,
        prms: &prms,
        prm1_patches: &[],
        papx: &papx,
        chpx: &chpx,
        stylesheet: &stsh,
        data: &[],
        fonts: &[],
        limits: &limits,
    };
    let LegacyRegionOutput {
        blocks,
        regions,
        pagination_hints,
        line_spacing_hints,
        #[cfg(any(feature = "docx", feature = "render"))]
        tab_stops,
        #[cfg(feature = "render")]
        note_tab_stops,
        #[cfg(feature = "docx")]
        note_reference_anchors,
        column_break_offsets,
        #[cfg(feature = "docx")]
        table_cell_column_break_offsets,
        table_row_pagination,
        table_cell_pagination,
        table_cell_line_spacing,
        #[cfg(any(feature = "docx", feature = "render"))]
        table_cell_tab_stops,
        #[cfg(feature = "render")]
        note_table_cell_tab_stops,
        #[cfg(any(feature = "docx", feature = "render"))]
        running_tab_regions,
        #[cfg(feature = "docx")]
        running_column_break_regions,
        text_start: _,
        pictures: _,
    } = build_legacy_region_blocks(
        &src,
        &mut numberer,
        &[],
        &fib,
        &plcf_hdd,
        &[],
        &DocumentLimits::default(),
    );
    assert_eq!(pagination_hints.len(), blocks.len());
    assert_eq!(line_spacing_hints.len(), blocks.len());
    #[cfg(any(feature = "docx", feature = "render"))]
    {
        assert_eq!(tab_stops.len(), blocks.len());
        assert!(tab_stops.iter().all(Vec::is_empty));
    }
    assert_eq!(column_break_offsets.len(), blocks.len());
    #[cfg(feature = "docx")]
    assert_eq!(table_cell_column_break_offsets.len(), blocks.len());
    assert_eq!(table_row_pagination.len(), blocks.len());
    assert_eq!(table_cell_pagination.len(), blocks.len());
    assert_eq!(table_cell_line_spacing.len(), blocks.len());
    #[cfg(any(feature = "docx", feature = "render"))]
    {
        assert_eq!(table_cell_tab_stops.len(), blocks.len());
        assert!(table_cell_tab_stops.iter().all(Vec::is_empty));
        assert_eq!(running_tab_regions.len(), 1);
        assert_eq!(running_tab_regions[0].source_story_index, None);
        assert_eq!(running_tab_regions[0].tab_stops.len(), 1);
        assert_eq!(
            running_tab_regions[0].table_cell_tab_stops,
            vec![TableCellTabStopHints::new()]
        );
        assert_eq!(running_tab_regions[0].tab_stops[0].len(), 1);
        assert_eq!(running_tab_regions[0].tab_stops[0][0].position_pt, 36.0);

        let (running_tabs, running_table_tabs) =
            legacy_running_tab_stops_from_regions(&blocks, &running_tab_regions, usize::MAX);
        assert_eq!(running_tabs.len(), 1);
        assert_eq!(running_tabs[0].header, running_tab_regions[0].tab_stops);
        assert_eq!(running_table_tabs.len(), 1);
        assert_eq!(
            running_table_tabs[0].header,
            running_tab_regions[0].table_cell_tab_stops
        );
    }
    #[cfg(feature = "render")]
    {
        assert_eq!(note_tab_stops, vec![Vec::new(); blocks.len()]);
        assert_eq!(
            note_table_cell_tab_stops,
            vec![TableCellTabStopHints::new(); blocks.len()]
        );
    }
    #[cfg(feature = "docx")]
    {
        assert_eq!(note_reference_anchors, vec![Vec::new(); blocks.len()]);
        assert_eq!(running_column_break_regions.len(), 1);
        assert_eq!(running_column_break_regions[0].source_story_index, None);
        assert_eq!(
            running_column_break_regions[0].column_break_offsets.len(),
            1
        );
        assert!(running_column_break_regions[0].column_break_offsets[0].is_empty());
    }

    let header_region = regions
        .iter()
        .find(|region| region.kind == SourceRegionKind::HeaderFooter)
        .expect("header/footer region should fall back to flat preservation");
    assert_eq!(header_region.source_story_index, None);
    assert_eq!(header_region.source_start_cp, 0);
    assert_eq!(header_region.source_len_cp, units.len());
    assert_eq!(header_region.text_len, 3);
    assert_eq!(
        all_text(&blocks[header_region.block_start..header_region.block_end]),
        "HDR"
    );
}

#[test]
fn hyperlink_field_result_is_kept_and_linked() {
    // 0x13 ` HYPERLINK "http://x" ` 0x14 `link` 0x15, then body.
    let mut units = vec![FIELD_BEGIN];
    units.extend(us(" HYPERLINK \"http://x\" "));
    units.push(FIELD_SEP);
    units.extend(us("link"));
    units.push(FIELD_END);
    units.extend(us(" tail"));
    units.push(PARA_MARK);
    let blocks = run_units(&units);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("expected paragraph");
    };
    // The HYPERLINK instruction is dropped; only the result text + tail remain.
    assert_eq!(p.text(), "link tail");
    let linked = p
        .runs
        .iter()
        .find(|r| matches!(&r.field, FieldRole::Hyperlink { .. }));
    match linked.map(|r| (&r.text, &r.field)) {
        Some((t, FieldRole::Hyperlink { url })) => {
            assert_eq!(t, "link");
            assert_eq!(url, "http://x");
        }
        other => panic!("expected linked result run, got {other:?}"),
    }
    // The url does not leak onto the post-field tail.
    let tail = p.runs.iter().find(|r| r.text == " tail").unwrap();
    assert_eq!(tail.field, FieldRole::None);
}

#[test]
fn mixed_case_hyperlink_field_result_is_linked() {
    let mut units = vec![FIELD_BEGIN];
    units.extend(us(" hYpErLiNk \"http://x\" "));
    units.push(FIELD_SEP);
    units.extend(us("link"));
    units.push(FIELD_END);
    units.push(PARA_MARK);
    let blocks = run_units(&units);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("expected paragraph");
    };
    assert!(matches!(
        &p.runs[0].field,
        FieldRole::Hyperlink { url } if url == "http://x"
    ));
    assert!(parse_hyperlink(" HYPERLINKBASE \"http://x\" ").is_none());
}

#[test]
fn simple_field_result_keeps_instruction_on_result_run() {
    let mut units = vec![FIELD_BEGIN];
    units.extend(us(" PAGE "));
    units.push(FIELD_SEP);
    units.extend(us("7"));
    units.push(FIELD_END);
    units.extend(us(" tail"));
    units.push(PARA_MARK);
    let blocks = run_units(&units);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("expected paragraph");
    };

    assert_eq!(p.text(), "7 tail");
    let page = p.runs.iter().find(|r| r.text == "7").unwrap();
    assert_eq!(
        page.field,
        FieldRole::Simple {
            instruction: "PAGE".to_string()
        }
    );
    let tail = p.runs.iter().find(|r| r.text == " tail").unwrap();
    assert_eq!(tail.field, FieldRole::None);
}

#[test]
fn nested_field_returns_to_outer_instruction_then_result() {
    // Outer field whose instruction itself contains a nested field:
    // 0x13 "A" 0x13 "B" 0x14 "C" 0x15 "D" 0x14 "RESULT" 0x15.
    // "A".."D" are all outer-instruction (dropped); only "RESULT" shows.
    let mut units = vec![FIELD_BEGIN];
    units.extend(us("A"));
    units.push(FIELD_BEGIN);
    units.extend(us("B"));
    units.push(FIELD_SEP);
    units.extend(us("C"));
    units.push(FIELD_END);
    units.extend(us("D"));
    units.push(FIELD_SEP);
    units.extend(us("RESULT"));
    units.push(FIELD_END);
    units.push(PARA_MARK);
    assert_eq!(all_text(&run_units(&units)), "RESULT");
}

#[test]
fn many_separated_fields_then_text_stays_linear_and_visible() {
    // Adversarial field shape: N [FIELD_BEGIN, FIELD_SEP] pairs leave N separated fields
    // on the stack, then N text chars + a paragraph mark. The old per-code-unit
    // `field_stack` scan made this O(N²); the `unseparated` counter keeps it O(N).
    // All fields are separated, so the trailing text is visible content.
    let n = 100_000;
    let mut units = Vec::with_capacity(n * 2 + n + 1);
    for _ in 0..n {
        units.push(FIELD_BEGIN);
        units.push(FIELD_SEP);
    }
    units.resize(units.len() + n, b'A' as u16);
    units.push(PARA_MARK);
    let text = all_text(&run_units(&units));
    assert_eq!(text.len(), n);
    assert!(text.chars().all(|c| c == 'A'));
}

#[test]
fn repeated_picture_runs_are_deduped_and_byte_budget_bounds_total() {
    // Data stream: one PICF (cbHeader=8) + 33-byte blip header + a PNG signature
    // (mirrors image.rs::finds_png_after_blip_header).
    let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3];
    let payload_len = 33 + png.len();
    let lcb = 8 + payload_len;
    let mut data = Vec::new();
    data.extend_from_slice(&(lcb as u32).to_le_bytes());
    data.extend_from_slice(&8u16.to_le_bytes());
    data.extend_from_slice(&[0u8; 2]); // pad to cbHeader = 8
    data.extend_from_slice(&[0u8; 33]); // blip header
    data.extend_from_slice(&png);

    let papx = PapxTable::default();
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &data, &[], &mut numberer);

    // Dedup: many runs at the same fcPic scan the Data once (one cache entry).
    let first = asm.pictures.get(&data, 0);
    assert!(first.bytes.is_some(), "first extraction finds the PNG");
    for _ in 0..50 {
        let _ = asm.pictures.get(&data, 0);
    }
    assert_eq!(
        asm.pictures.by_location.len(),
        1,
        "same fcPic scanned/cached once"
    );

    // Byte budget bounds total materialized image bytes: once spent, further
    // picture runs become metadata-only placeholders instead of byte copies.
    let img_bytes = first.bytes.as_ref().unwrap().len();
    asm.pictures.repeats_left = img_bytes; // room for exactly one more full copy
    assert!(asm.pictures.get(&data, 0).bytes.is_some());
    assert_eq!(asm.pictures.omitted, 0);
    let over = asm.pictures.get(&data, 0);
    assert!(over.bytes.is_none(), "over-budget picture is a placeholder");
    assert_eq!(asm.pictures.omitted, 1);
    assert_eq!(
        over.mime.as_deref(),
        Some("image/png"),
        "placeholder keeps mime"
    );
}

#[test]
fn same_property_content_coalesces_into_one_run() {
    // Consecutive chars with identical (default) properties must coalesce into a single
    // run — confirming the per-run (not per-code-unit) property build still merges runs.
    let mut units = us("HELLOWORLD");
    units.push(PARA_MARK);
    let blocks = run_units(&units);
    let Block::Paragraph(p) = &blocks[0] else {
        panic!("expected paragraph");
    };
    assert_eq!(p.runs.len(), 1);
    assert_eq!(p.runs[0].text, "HELLOWORLD");
}

#[test]
fn pcd_prm0_identity_splits_runs_when_units_share_an_fc() {
    let units = [b'A' as u16, b'B' as u16, PARA_MARK];
    let fcs = [0, 0, 0];
    let prms = [0x01AA, 0x01AC, 0];
    let papx = PapxTable::default();
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);

    asm.run_with_prms(&units, &fcs, &prms, 0);
    let blocks = asm.finish();
    let [Block::Paragraph(paragraph)] = blocks.as_slice() else {
        panic!("expected one paragraph");
    };
    assert_eq!(paragraph.runs.len(), 2);
    assert_eq!(paragraph.runs[0].text, "A");
    assert!(paragraph.runs[0].props.bold);
    assert!(!paragraph.runs[0].props.italic);
    assert_eq!(paragraph.runs[1].text, "B");
    assert!(!paragraph.runs[1].props.bold);
    assert!(paragraph.runs[1].props.italic);
}

#[test]
fn pcd_prm1_identity_splits_runs_when_units_share_an_fc() {
    let units = [b'A' as u16, b'B' as u16, PARA_MARK];
    let fcs = [0, 0, 0];
    let prms = [1, 3, 0];
    let prm1_patches =
        crate::chpx::compile_pcd_prm1_patches(&[vec![0x35, 0x08, 1], vec![0x36, 0x08, 1]]);
    let papx = PapxTable::default();
    let chpx = ChpxTable::default();
    let stsh = StyleSheet::default();
    let lists = Lists::default();
    let mut numberer = Numberer::new(&lists);
    let mut asm = Asm::new(&papx, &chpx, &stsh, &[], &[], &mut numberer);
    asm.prm1_patches = &prm1_patches;

    asm.run_with_prms(&units, &fcs, &prms, 0);
    let blocks = asm.finish();
    let [Block::Paragraph(paragraph)] = blocks.as_slice() else {
        panic!("expected one paragraph");
    };
    assert_eq!(paragraph.runs.len(), 2);
    assert_eq!(paragraph.runs[0].text, "A");
    assert!(paragraph.runs[0].props.bold);
    assert!(!paragraph.runs[0].props.italic);
    assert_eq!(paragraph.runs[1].text, "B");
    assert!(!paragraph.runs[1].props.bold);
    assert!(paragraph.runs[1].props.italic);
}

#[test]
fn rich_decode_keeps_fc_and_prm_aligned_across_encodings() {
    use crate::clx::Piece;
    // cp1252 piece: 'A', 0x81 (undefined → U+FFFD), 'B'. Each source byte is
    // one char, so FCs must be base, base+1, base+2 — not blown out by the
    // U+FFFD re-encoding into a numeric character reference. A following
    // UTF-16 surrogate pair carries one piece PRM on both code units.
    let base = 0x200usize;
    let mut word = vec![0u8; base];
    word.extend_from_slice(&[b'A', 0x81, b'B']);
    word.extend_from_slice(&[0x3D, 0xD8, 0x00, 0xDE]);
    let pieces = [
        Piece {
            cch: 3,
            fc: base,
            compressed: true,
            prm: 0x01AA,
        },
        Piece {
            cch: 2,
            fc: base + 3,
            compressed: false,
            prm: 0x01AC,
        },
    ];
    let (units, fcs, prms) = decode_with_fc_and_prm(&word, &pieces, encoding_rs::WINDOWS_1252);
    assert_eq!(units.len(), 5);
    assert_eq!(
        fcs,
        vec![
            base as u32,
            base as u32 + 1,
            base as u32 + 2,
            base as u32 + 3,
            base as u32 + 5,
        ]
    );
    assert_eq!(prms, vec![0x01AA, 0x01AA, 0x01AA, 0x01AC, 0x01AC]);
    assert_eq!(units[0], b'A' as u16);
    assert_eq!(units[2], b'B' as u16);
    assert_eq!(&units[3..], &[0xD83D, 0xDE00]);
}

#[test]
fn rich_decode_keeps_prm_identity_when_pieces_share_an_fc() {
    use crate::clx::Piece;
    let word = b"X\0";
    let pieces = [
        Piece {
            cch: 1,
            fc: 0,
            compressed: false,
            prm: 0x01AA,
        },
        Piece {
            cch: 1,
            fc: 0,
            compressed: false,
            prm: 0x01AC,
        },
    ];

    let (units, fcs, prms) = decode_with_fc_and_prm(word, &pieces, encoding_rs::WINDOWS_1252);
    assert_eq!(units, vec![b'X' as u16, b'X' as u16]);
    assert_eq!(fcs, vec![0, 0]);
    assert_eq!(prms, vec![0x01AA, 0x01AC]);
}

#[test]
fn hyperlink_instruction_parsing() {
    assert_eq!(
        parse_hyperlink(" HYPERLINK \"https://example.com\" \\o \"tip\" ").as_deref(),
        Some("https://example.com")
    );
    assert_eq!(parse_hyperlink(" PAGE "), None);
    assert_eq!(
        parse_hyperlink(" HYPERLINK \\l \"anchor\" ").as_deref(),
        Some("anchor")
    );
    assert_eq!(parse_hyperlink(" HYPERLINK \\o \"tip\" "), None);
    assert_eq!(
        parse_hyperlink(" HYPERLINK \"https://example.com\" \"extra "),
        None
    );
    assert_eq!(
        parse_hyperlink(" HYPERLINK \"https://example.com\" extra "),
        None
    );
}
