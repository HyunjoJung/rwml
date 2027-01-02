//! `.docx` style sheet (`word/styles.xml`) → paragraph-style heading levels,
//! display names, and inherited run defaults, the OOXML analogue of the `.doc`
//! STSH resolver (`stsh.rs`).
//!
//! A heading level is derived from the `w:styleId` (`Heading1`…), the localized
//! `w:name` (`heading 1` / `제목 1`), or the style's own `w:outlineLvl` — reusing
//! [`crate::stsh::heading_from_name`] so both backends recognize the same names.

use std::collections::HashMap;
use std::sync::Arc;

use quick_xml::events::{BytesDecl, BytesStart, Event};
use quick_xml::Reader;

use super::xml_text::{
    check_xml_depth, resolve_reference, skip_alternate_content_branch, AlternateContentBranchState,
    MAX_WML_XML_DEPTH,
};
use super::{
    attr_local_cow, attr_local_trimmed, attr_toggle, attr_u16, attr_u32, attr_u8, local,
    parse_rgb_hex_color,
};
use crate::model::{
    CharProps, Color, Indent, LineSpacingHint, Spacing, TabAlignment, TabLeader, TabStop,
    TableRowHeightHint, TableRowHeightRule, VertAlign, MAX_TAB_STOPS,
};
use crate::stsh::heading_from_name;

const STYLE_CHAIN_LIMIT: usize = 32;

/// Resolved per-`styleId` heading level, display name, and run defaults.
#[derive(Debug, Default)]
pub(crate) struct Styles {
    heading: HashMap<String, u8>,
    name: HashMap<String, String>,
    doc_defaults_run: RunProps,
    doc_defaults_paragraph: ParagraphProps,
    default_paragraph_style: Option<String>,
    paragraph_run: HashMap<String, RunProps>,
    paragraph: HashMap<String, ParagraphProps>,
    character_run: HashMap<String, RunProps>,
    table_row: HashMap<String, TableRowStyleProps>,
    table_cell: HashMap<String, TableStyleCellProps>,
    table_borders: HashMap<String, super::body::TableBorderTuple>,
    table_geometry: HashMap<String, super::body::TableStyleGeometry>,
}

impl Styles {
    /// Heading level (1–9) for a paragraph `styleId`, or `None` for body styles.
    pub(crate) fn heading_level(&self, style_id: &str) -> Option<u8> {
        self.heading.get(style_id).copied()
    }

    /// Display name for a `styleId` (e.g. `heading 1`, `제목 1`), if known.
    pub(crate) fn name(&self, style_id: &str) -> Option<&str> {
        self.name
            .get(style_id)
            .map(String::as_str)
            .filter(|s| !s.is_empty())
    }

    pub(crate) fn resolved_run_props_ref(&self, paragraph_style_id: Option<&str>) -> &RunProps {
        paragraph_style_id
            .or(self.default_paragraph_style.as_deref())
            .and_then(|style_id| self.paragraph_run.get(style_id))
            .unwrap_or(&self.doc_defaults_run)
    }

    pub(crate) fn character_run_props_ref(&self, character_style_id: &str) -> Option<&RunProps> {
        self.character_run.get(character_style_id)
    }

    #[cfg(test)]
    pub(crate) fn resolved_run_props(
        &self,
        paragraph_style_id: Option<&str>,
        character_style_id: Option<&str>,
    ) -> RunProps {
        let mut props = self.resolved_run_props_ref(paragraph_style_id).clone();
        if let Some(style_id) = character_style_id {
            if let Some(style_props) = self.character_run.get(style_id) {
                props.overlay(style_props);
            }
        }
        props
    }

    /// Resolve inherited paragraph + character style run properties merged with
    /// direct run overrides straight into `CharProps`, without cloning intermediate
    /// `RunProps` or wrapping direct strings in `Arc<str>`.
    pub(crate) fn apply_resolved_run_props_with_p_and_c(
        p: &RunProps,
        c: Option<&RunProps>,
        direct: DirectRunPropsValues,
        props: &mut CharProps,
    ) {
        if let Some(v) = direct.bold.or_else(|| c.and_then(|x| x.bold)).or(p.bold) {
            props.bold = v;
        }
        if let Some(v) = direct
            .italic
            .or_else(|| c.and_then(|x| x.italic))
            .or(p.italic)
        {
            props.italic = v;
        }
        if let Some(v) = direct
            .underline
            .or_else(|| c.and_then(|x| x.underline))
            .or(p.underline)
        {
            props.underline = v;
        }
        if let Some(v) = direct
            .strike
            .or_else(|| c.and_then(|x| x.strike))
            .or(p.strike)
        {
            props.strike = v;
        }
        if let Some(v) = direct
            .hidden
            .or_else(|| c.and_then(|x| x.hidden))
            .or(p.hidden)
        {
            props.hidden = v;
        }
        if let Some(v) = direct
            .size_half_pt
            .or_else(|| c.and_then(|x| x.size_half_pt))
            .or(p.size_half_pt)
        {
            props.size_half_pt = Some(v);
        }
        if let Some(v) = direct.color.or_else(|| c.and_then(|x| x.color)).or(p.color) {
            props.color = Some(v);
        }
        if let Some(v) = direct.highlight.or_else(|| {
            c.and_then(|x| x.highlight.as_ref())
                .or(p.highlight.as_ref())
                .map(|s| s.as_ref().to_owned())
        }) {
            props.highlight = Some(v);
        }
        if let Some(v) = direct
            .vert_align
            .or_else(|| c.and_then(|x| x.vert_align))
            .or(p.vert_align)
        {
            props.vert_align = v;
        }
        if let Some(v) = direct
            .small_caps
            .or_else(|| c.and_then(|x| x.small_caps))
            .or(p.small_caps)
        {
            props.small_caps = v;
        }
        if let Some(v) = direct.caps.or_else(|| c.and_then(|x| x.caps)).or(p.caps) {
            props.caps = v;
        }
        if let Some(v) = direct.rtl.or_else(|| c.and_then(|x| x.rtl)).or(p.rtl) {
            props.rtl = v;
        }
        if props.rtl {
            if let Some(v) = direct
                .bold_cs
                .or_else(|| c.and_then(|x| x.bold_cs))
                .or(p.bold_cs)
            {
                props.bold = v;
            }
            if let Some(v) = direct
                .italic_cs
                .or_else(|| c.and_then(|x| x.italic_cs))
                .or(p.italic_cs)
            {
                props.italic = v;
            }
            if let Some(v) = direct
                .size_half_pt_cs
                .or_else(|| c.and_then(|x| x.size_half_pt_cs))
                .or(p.size_half_pt_cs)
            {
                props.size_half_pt = Some(v);
            }
            let font_cs = direct.font_cs.or_else(|| {
                c.and_then(|x| x.font_cs.as_ref())
                    .or(p.font_cs.as_ref())
                    .map(|s| s.as_ref().to_owned())
            });
            if let Some(v) = font_cs {
                props.font = Some(v);
            } else if let Some(v) = direct.font.or_else(|| {
                c.and_then(|x| x.font.as_ref())
                    .or(p.font.as_ref())
                    .map(|s| s.as_ref().to_owned())
            }) {
                props.font = Some(v);
            }
        } else if let Some(v) = direct.font.or_else(|| {
            c.and_then(|x| x.font.as_ref())
                .or(p.font.as_ref())
                .map(|s| s.as_ref().to_owned())
        }) {
            props.font = Some(v);
        }
    }

    pub(crate) fn paragraph_props_ref(&self, style_id: Option<&str>) -> &ParagraphProps {
        style_id
            .or(self.default_paragraph_style.as_deref())
            .and_then(|style_id| self.paragraph.get(style_id))
            .unwrap_or(&self.doc_defaults_paragraph)
    }

    #[cfg(test)]
    pub(crate) fn paragraph_props(&self, style_id: Option<&str>) -> ParagraphProps {
        self.paragraph_props_ref(style_id).clone()
    }

    #[cfg(test)]
    fn table_row_cant_split(&self, style_id: Option<&str>) -> Option<bool> {
        style_id
            .and_then(|style_id| self.table_row.get(style_id))
            .and_then(|props| props.direct.cant_split)
    }

    pub(crate) fn table_row_cant_split_for_regions(
        &self,
        style_id: Option<&str>,
        regions: TableRowStyleRegions,
    ) -> Option<bool> {
        let props = style_id.and_then(|style_id| self.table_row.get(style_id))?;
        let mut value = props.direct.cant_split;
        // ISO/IEC 29500-1 17.7.6.6: later matching conditional regions
        // override earlier ones; direct row formatting is applied by body.rs.
        overlay_cant_split(&mut value, props.whole_table);
        if regions.band1_horizontal {
            overlay_cant_split(&mut value, props.band1_horizontal);
        }
        if regions.band2_horizontal {
            overlay_cant_split(&mut value, props.band2_horizontal);
        }
        if regions.band1_vertical {
            overlay_cant_split(&mut value, props.band1_vertical);
        }
        if regions.band2_vertical {
            overlay_cant_split(&mut value, props.band2_vertical);
        }
        if regions.first_column {
            overlay_cant_split(&mut value, props.first_column);
        }
        if regions.last_column {
            overlay_cant_split(&mut value, props.last_column);
        }
        if regions.first_row {
            overlay_cant_split(&mut value, props.first_row);
        }
        if regions.last_row {
            overlay_cant_split(&mut value, props.last_row);
        }
        if regions.north_west {
            overlay_cant_split(&mut value, props.north_west);
        }
        if regions.north_east {
            overlay_cant_split(&mut value, props.north_east);
        }
        if regions.south_west {
            overlay_cant_split(&mut value, props.south_west);
        }
        if regions.south_east {
            overlay_cant_split(&mut value, props.south_east);
        }
        value
    }

    pub(crate) fn table_row_height_for_regions(
        &self,
        style_id: Option<&str>,
        regions: TableRowStyleRegions,
    ) -> Option<TableRowHeightHint> {
        let props = style_id.and_then(|style_id| self.table_row.get(style_id))?;
        let mut value = props.direct.height;
        overlay_row_height(&mut value, props.whole_table);
        if regions.band1_horizontal {
            overlay_row_height(&mut value, props.band1_horizontal);
        }
        if regions.band2_horizontal {
            overlay_row_height(&mut value, props.band2_horizontal);
        }
        if regions.band1_vertical {
            overlay_row_height(&mut value, props.band1_vertical);
        }
        if regions.band2_vertical {
            overlay_row_height(&mut value, props.band2_vertical);
        }
        if regions.first_column {
            overlay_row_height(&mut value, props.first_column);
        }
        if regions.last_column {
            overlay_row_height(&mut value, props.last_column);
        }
        if regions.first_row {
            overlay_row_height(&mut value, props.first_row);
        }
        if regions.last_row {
            overlay_row_height(&mut value, props.last_row);
        }
        if regions.north_west {
            overlay_row_height(&mut value, props.north_west);
        }
        if regions.north_east {
            overlay_row_height(&mut value, props.north_east);
        }
        if regions.south_west {
            overlay_row_height(&mut value, props.south_west);
        }
        if regions.south_east {
            overlay_row_height(&mut value, props.south_east);
        }
        value.flatten()
    }

    #[cfg(test)]
    pub(crate) fn table_cell_presentation_for_regions(
        &self,
        style_id: Option<&str>,
        regions: TableRowStyleRegions,
    ) -> TableStyleCellPresentation {
        self.table_cell_props(style_id)
            .presentation_for_regions(regions.into())
    }

    pub(crate) fn table_cell_props(&self, style_id: Option<&str>) -> TableStyleCellProps {
        style_id
            .and_then(|style_id| self.table_cell.get(style_id))
            .copied()
            .unwrap_or_default()
    }

    /// A table style's borders, resolved through `basedOn` with its
    /// `wholeTable` region applied last. Row- and column-scoped regions stay
    /// unsupported.
    pub(crate) fn table_borders(
        &self,
        style_id: Option<&str>,
    ) -> Option<super::body::TableBorderTuple> {
        style_id
            .and_then(|style_id| self.table_borders.get(style_id))
            .copied()
    }

    /// A table style's own width, indent, and alignment, resolved through
    /// `basedOn` with its `wholeTable` region applied last.
    pub(crate) fn table_geometry(&self, style_id: Option<&str>) -> super::body::TableStyleGeometry {
        style_id
            .and_then(|style_id| self.table_geometry.get(style_id))
            .copied()
            .unwrap_or_default()
    }

    pub(crate) fn table_row_band_size(&self, style_id: Option<&str>) -> Option<u8> {
        style_id
            .and_then(|style_id| self.table_row.get(style_id))
            .and_then(|props| props.row_band_size)
    }

    pub(crate) fn table_col_band_size(&self, style_id: Option<&str>) -> Option<u8> {
        style_id
            .and_then(|style_id| self.table_cell.get(style_id))
            .and_then(|props| props.col_band_size)
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TableRowStyleRegions {
    pub(crate) first_row: bool,
    pub(crate) last_row: bool,
    pub(crate) first_column: bool,
    pub(crate) last_column: bool,
    pub(crate) band1_vertical: bool,
    pub(crate) band2_vertical: bool,
    pub(crate) band1_horizontal: bool,
    pub(crate) band2_horizontal: bool,
    pub(crate) north_west: bool,
    pub(crate) north_east: bool,
    pub(crate) south_west: bool,
    pub(crate) south_east: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct TableCellStyleRegions {
    pub(crate) first_row: bool,
    pub(crate) last_row: bool,
    pub(crate) first_column: bool,
    pub(crate) last_column: bool,
    pub(crate) band1_vertical: bool,
    pub(crate) band2_vertical: bool,
    pub(crate) band1_horizontal: bool,
    pub(crate) band2_horizontal: bool,
    pub(crate) north_east: bool,
    pub(crate) north_west: bool,
    pub(crate) south_east: bool,
    pub(crate) south_west: bool,
}

impl From<TableRowStyleRegions> for TableCellStyleRegions {
    fn from(regions: TableRowStyleRegions) -> Self {
        Self {
            first_row: regions.first_row,
            last_row: regions.last_row,
            first_column: regions.first_column,
            last_column: regions.last_column,
            band1_vertical: regions.band1_vertical,
            band2_vertical: regions.band2_vertical,
            band1_horizontal: regions.band1_horizontal,
            band2_horizontal: regions.band2_horizontal,
            north_west: regions.north_west,
            north_east: regions.north_east,
            south_west: regions.south_west,
            south_east: regions.south_east,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TableStyleCellPresentation {
    pub(crate) margins: super::body::CellMarginSpec,
    pub(crate) defaults: super::body::TableStyleCellDefaults,
}

impl TableStyleCellPresentation {
    fn overlay(&mut self, other: Self) {
        self.margins.overlay(other.margins);
        self.defaults.overlay(other.defaults);
    }

    fn is_empty(self) -> bool {
        self.margins.is_empty() && self.defaults.is_empty()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
enum CascadedValue<T> {
    #[default]
    Inherit,
    Value(T),
    Suppress,
}

impl<T: Copy> CascadedValue<T> {
    fn overlay(&mut self, other: Self) {
        if !matches!(other, Self::Inherit) {
            *self = other;
        }
    }

    fn value(self) -> Option<T> {
        match self {
            Self::Value(value) => Some(value),
            Self::Inherit | Self::Suppress => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParagraphLineRule {
    Auto,
    Exact,
    AtLeast,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RelativeUnitValue {
    Zero,
    NonZero,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct ParagraphLayoutProps {
    before_pt: CascadedValue<f32>,
    before_lines: CascadedValue<RelativeUnitValue>,
    before_auto: CascadedValue<bool>,
    after_pt: CascadedValue<f32>,
    after_lines: CascadedValue<RelativeUnitValue>,
    after_auto: CascadedValue<bool>,
    line: CascadedValue<f32>,
    line_rule: CascadedValue<ParagraphLineRule>,
    first_line_pt: CascadedValue<f32>,
    hanging_pt: CascadedValue<f32>,
    first_line_chars: CascadedValue<RelativeUnitValue>,
    hanging_chars: CascadedValue<RelativeUnitValue>,
    shading: CascadedValue<Color>,
    page_break_before: CascadedValue<bool>,
}

impl ParagraphLayoutProps {
    pub(crate) fn overlay(&mut self, other: Self) {
        self.before_pt.overlay(other.before_pt);
        self.before_lines.overlay(other.before_lines);
        self.before_auto.overlay(other.before_auto);
        self.after_pt.overlay(other.after_pt);
        self.after_lines.overlay(other.after_lines);
        self.after_auto.overlay(other.after_auto);
        self.line.overlay(other.line);
        self.line_rule.overlay(other.line_rule);
        self.first_line_pt.overlay(other.first_line_pt);
        self.hanging_pt.overlay(other.hanging_pt);
        self.first_line_chars.overlay(other.first_line_chars);
        self.hanging_chars.overlay(other.hanging_chars);
        self.shading.overlay(other.shading);
        self.page_break_before.overlay(other.page_break_before);
    }

    pub(crate) fn spacing(self) -> Spacing {
        Spacing {
            before_pt: resolved_paragraph_spacing(
                self.before_pt,
                self.before_lines,
                self.before_auto,
            ),
            after_pt: resolved_paragraph_spacing(self.after_pt, self.after_lines, self.after_auto),
            line_pct: match (self.line, self.line_rule) {
                (
                    CascadedValue::Value(line),
                    CascadedValue::Inherit | CascadedValue::Value(ParagraphLineRule::Auto),
                ) => {
                    let value = line / 240.0;
                    value
                        .is_finite()
                        .then_some(value)
                        .filter(|value| *value > 0.0)
                }
                _ => None,
            },
        }
    }

    pub(crate) fn line_spacing_hint(self) -> Option<LineSpacingHint> {
        let CascadedValue::Value(line) = self.line else {
            return None;
        };
        let points = line / 20.0;
        if !points.is_finite() || points <= 0.0 {
            return None;
        }
        match self.line_rule {
            CascadedValue::Value(ParagraphLineRule::Exact) => Some(LineSpacingHint::Exact(points)),
            CascadedValue::Value(ParagraphLineRule::AtLeast) => {
                Some(LineSpacingHint::AtLeast(points))
            }
            CascadedValue::Inherit
            | CascadedValue::Value(ParagraphLineRule::Auto)
            | CascadedValue::Suppress => None,
        }
    }

    pub(crate) fn apply_indent(self, indent: &mut Indent) {
        if !relative_unit_allows_twips(self.first_line_chars)
            || !relative_unit_allows_twips(self.hanging_chars)
        {
            indent.first_line_pt = None;
            indent.hanging_pt = None;
            return;
        }
        indent.first_line_pt = self.first_line_pt.value();
        indent.hanging_pt = self.hanging_pt.value();
    }

    pub(crate) fn shading(self) -> Option<Color> {
        self.shading.value()
    }

    pub(crate) fn page_break_before(self) -> bool {
        self.page_break_before.value().unwrap_or(false)
    }
}

fn resolved_paragraph_spacing(
    twips: CascadedValue<f32>,
    lines: CascadedValue<RelativeUnitValue>,
    automatic: CascadedValue<bool>,
) -> Option<f32> {
    if !matches!(
        automatic,
        CascadedValue::Inherit | CascadedValue::Value(false)
    ) {
        return None;
    }
    match lines {
        CascadedValue::Inherit => twips.value(),
        CascadedValue::Value(RelativeUnitValue::Zero) => match twips {
            CascadedValue::Inherit => Some(0.0),
            CascadedValue::Value(value) => Some(value),
            CascadedValue::Suppress => None,
        },
        CascadedValue::Value(RelativeUnitValue::NonZero) | CascadedValue::Suppress => None,
    }
}

fn relative_unit_allows_twips(value: CascadedValue<RelativeUnitValue>) -> bool {
    matches!(
        value,
        CascadedValue::Inherit | CascadedValue::Value(RelativeUnitValue::Zero)
    )
}

/// Parsed `<w:jc w:val="..."/>` alignment keyword (zero-allocation `Copy` enum).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Jc {
    Left,
    Center,
    Right,
    Start,
    End,
    Both,
    Distribute,
    Other,
}

impl Jc {
    pub(crate) fn from_attr(value: &str) -> Self {
        match value.trim() {
            "left" => Self::Left,
            "center" => Self::Center,
            "right" => Self::Right,
            "start" => Self::Start,
            "end" => Self::End,
            "both" => Self::Both,
            "distribute" => Self::Distribute,
            _ => Self::Other,
        }
    }

    pub(crate) fn from_element(e: &BytesStart<'_>) -> Option<Self> {
        attr_local_cow(e, b"val").and_then(|v| {
            let trimmed = v.trim();
            (!trimmed.is_empty()).then(|| Self::from_attr(trimmed))
        })
    }

    pub(crate) fn resolve_align(jc: Option<Self>, bidi: bool) -> crate::model::Align {
        use crate::model::Align;
        match jc {
            Some(Self::Center) => Align::Center,
            Some(Self::Left) => Align::Left,
            Some(Self::Right) => Align::Right,
            Some(Self::Start) => {
                if bidi {
                    Align::Right
                } else {
                    Align::Left
                }
            }
            Some(Self::End) => {
                if bidi {
                    Align::Left
                } else {
                    Align::Right
                }
            }
            Some(Self::Both | Self::Distribute) => Align::Justify,
            _ if bidi => Align::Right,
            _ => Align::Left,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ParagraphProps {
    pub(crate) bidi: Option<bool>,
    pub(crate) keep_next: Option<bool>,
    pub(crate) keep_lines: Option<bool>,
    pub(crate) widow_control: Option<bool>,
    pub(crate) jc: Option<Jc>,
    pub(crate) indent_left_pt: Option<f32>,
    pub(crate) indent_right_pt: Option<f32>,
    pub(crate) indent_start_pt: Option<f32>,
    pub(crate) indent_end_pt: Option<f32>,
    pub(crate) tab_stops: Vec<TabStop>,
    pub(crate) layout: ParagraphLayoutProps,
    /// List membership a paragraph style declares (`w:numPr`).
    pub(crate) num: Option<(String, u8)>,
}

impl ParagraphProps {
    fn overlay(&mut self, other: &ParagraphProps) {
        if other.num.is_some() {
            self.num = other.num.clone();
        }
        if other.bidi.is_some() {
            self.bidi = other.bidi;
        }
        if other.keep_next.is_some() {
            self.keep_next = other.keep_next;
        }
        if other.keep_lines.is_some() {
            self.keep_lines = other.keep_lines;
        }
        if other.widow_control.is_some() {
            self.widow_control = other.widow_control;
        }
        if other.jc.is_some() {
            self.jc = other.jc;
        }
        if other.indent_left_pt.is_some() {
            self.indent_left_pt = other.indent_left_pt;
        }
        if other.indent_right_pt.is_some() {
            self.indent_right_pt = other.indent_right_pt;
        }
        if other.indent_start_pt.is_some() {
            self.indent_start_pt = other.indent_start_pt;
        }
        if other.indent_end_pt.is_some() {
            self.indent_end_pt = other.indent_end_pt;
        }
        let remaining = MAX_TAB_STOPS.saturating_sub(self.tab_stops.len());
        self.tab_stops
            .extend(other.tab_stops.iter().take(remaining).copied());
        self.layout.overlay(other.layout);
    }
}

fn parse_twips_str(value: &str) -> Option<f32> {
    value
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| value / 20.0)
}

fn nonnegative_twips_str(value: Option<&str>) -> CascadedValue<f32> {
    let Some(value) = value else {
        return CascadedValue::Inherit;
    };
    value
        .trim()
        .parse::<u64>()
        .ok()
        .map(|value| value as f64 / 20.0)
        .filter(|value| value.is_finite() && *value <= f64::from(f32::MAX))
        .map(|value| CascadedValue::Value(value as f32))
        .unwrap_or(CascadedValue::Suppress)
}

fn positive_integer_str(value: Option<&str>) -> CascadedValue<f32> {
    let Some(value) = value else {
        return CascadedValue::Inherit;
    };
    value
        .trim()
        .parse::<u64>()
        .ok()
        .filter(|value| *value > 0)
        .map(|value| value as f64)
        .filter(|value| value.is_finite() && *value <= f64::from(f32::MAX))
        .map(|value| CascadedValue::Value(value as f32))
        .unwrap_or(CascadedValue::Suppress)
}

fn relative_unit_str(value: Option<&str>) -> CascadedValue<RelativeUnitValue> {
    let Some(value) = value else {
        return CascadedValue::Inherit;
    };
    match value.trim().parse::<i32>() {
        Ok(0) => CascadedValue::Value(RelativeUnitValue::Zero),
        Ok(_) => CascadedValue::Value(RelativeUnitValue::NonZero),
        Err(_) => CascadedValue::Suppress,
    }
}

fn strict_on_off(value: &str) -> Option<bool> {
    match value {
        "1" | "true" | "on" => Some(true),
        "0" | "false" | "off" => Some(false),
        _ => None,
    }
}

fn on_off_attribute_str(value: Option<&str>) -> CascadedValue<bool> {
    let Some(value) = value else {
        return CascadedValue::Inherit;
    };
    strict_on_off(value)
        .map(CascadedValue::Value)
        .unwrap_or(CascadedValue::Suppress)
}

fn on_off_element(e: &BytesStart<'_>) -> CascadedValue<bool> {
    attr_local_cow(e, b"val").map_or(CascadedValue::Value(true), |value| {
        strict_on_off(&value)
            .map(CascadedValue::Value)
            .unwrap_or(CascadedValue::Suppress)
    })
}

fn line_rule_str(value: Option<&str>) -> CascadedValue<ParagraphLineRule> {
    let Some(value) = value else {
        return CascadedValue::Inherit;
    };
    match value.trim() {
        "auto" => CascadedValue::Value(ParagraphLineRule::Auto),
        "exact" => CascadedValue::Value(ParagraphLineRule::Exact),
        "atLeast" => CascadedValue::Value(ParagraphLineRule::AtLeast),
        _ => CascadedValue::Suppress,
    }
}

fn paragraph_spacing(props: &mut ParagraphLayoutProps, e: &BytesStart<'_>) {
    let mut before = None;
    let mut before_lines = None;
    let mut before_auto = None;
    let mut after = None;
    let mut after_lines = None;
    let mut after_auto = None;
    let mut line = None;
    let mut line_rule_value = None;
    for attr in e.attributes().with_checks(false).flatten() {
        let key = local(attr.key.as_ref());
        let Ok(val) =
            attr.decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
        else {
            continue;
        };
        match key {
            b"before" if before.is_none() => before = Some(val),
            b"beforeLines" if before_lines.is_none() => before_lines = Some(val),
            b"beforeAutospacing" if before_auto.is_none() => before_auto = Some(val),
            b"after" if after.is_none() => after = Some(val),
            b"afterLines" if after_lines.is_none() => after_lines = Some(val),
            b"afterAutospacing" if after_auto.is_none() => after_auto = Some(val),
            b"line" if line.is_none() => line = Some(val),
            b"lineRule" if line_rule_value.is_none() => line_rule_value = Some(val),
            _ => {}
        }
    }
    props
        .before_pt
        .overlay(nonnegative_twips_str(before.as_deref()));
    props
        .before_lines
        .overlay(relative_unit_str(before_lines.as_deref()));
    props
        .before_auto
        .overlay(on_off_attribute_str(before_auto.as_deref()));
    props
        .after_pt
        .overlay(nonnegative_twips_str(after.as_deref()));
    props
        .after_lines
        .overlay(relative_unit_str(after_lines.as_deref()));
    props
        .after_auto
        .overlay(on_off_attribute_str(after_auto.as_deref()));
    props.line.overlay(positive_integer_str(line.as_deref()));
    if line_rule_value.is_some() {
        props
            .line_rule
            .overlay(line_rule_str(line_rule_value.as_deref()));
    } else if line.is_some() {
        props
            .line_rule
            .overlay(CascadedValue::Value(ParagraphLineRule::Auto));
    }
}

pub(crate) fn apply_paragraph_first_line_indent_values(
    props: &mut ParagraphLayoutProps,
    hanging_chars: Option<&str>,
    hanging: Option<&str>,
    first_line_chars: Option<&str>,
    first_line: Option<&str>,
) {
    props
        .hanging_chars
        .overlay(relative_unit_str(hanging_chars));
    props
        .first_line_chars
        .overlay(relative_unit_str(first_line_chars));
    if hanging.is_some() {
        props.first_line_pt = CascadedValue::Suppress;
        props.hanging_pt = nonnegative_twips_str(hanging);
    } else if first_line.is_some() {
        props.first_line_pt = nonnegative_twips_str(first_line);
        props.hanging_pt = CascadedValue::Suppress;
    }
}

fn paragraph_first_line_indent(props: &mut ParagraphLayoutProps, e: &BytesStart<'_>) {
    let mut hanging_chars = None;
    let mut hanging = None;
    let mut first_line_chars = None;
    let mut first_line = None;
    for attr in e.attributes().with_checks(false).flatten() {
        let key = local(attr.key.as_ref());
        let Ok(val) =
            attr.decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
        else {
            continue;
        };
        match key {
            b"hangingChars" if hanging_chars.is_none() => hanging_chars = Some(val),
            b"hanging" if hanging.is_none() => hanging = Some(val),
            b"firstLineChars" if first_line_chars.is_none() => first_line_chars = Some(val),
            b"firstLine" if first_line.is_none() => first_line = Some(val),
            _ => {}
        }
    }
    apply_paragraph_first_line_indent_values(
        props,
        hanging_chars.as_deref(),
        hanging.as_deref(),
        first_line_chars.as_deref(),
        first_line.as_deref(),
    );
}

fn paragraph_shading(e: &BytesStart<'_>) -> CascadedValue<Color> {
    let mut unsupported_theme = false;
    let mut val = None;
    let mut fill = None;
    for attr in e.attributes().with_checks(false).flatten() {
        let key = local(attr.key.as_ref());
        match key {
            b"themeFill" | b"themeFillTint" | b"themeFillShade"
                if attr
                    .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
                    .is_ok() =>
            {
                unsupported_theme = true;
            }
            b"val" if val.is_none() => {
                val = attr
                    .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
                    .ok();
            }
            b"fill" if fill.is_none() => {
                fill = attr
                    .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
                    .ok();
            }
            _ => {}
        }
    }
    let supported_pattern = val.as_deref().is_none_or(|value| value.trim() == "clear");
    if unsupported_theme || !supported_pattern {
        return CascadedValue::Suppress;
    }
    fill.as_deref()
        .and_then(parse_rgb_hex_color)
        .map(CascadedValue::Value)
        .unwrap_or(CascadedValue::Suppress)
}

pub(crate) fn apply_paragraph_layout_child(props: &mut ParagraphLayoutProps, e: &BytesStart<'_>) {
    match local(e.name().as_ref()) {
        b"spacing" => paragraph_spacing(props, e),
        b"ind" => paragraph_first_line_indent(props, e),
        b"shd" => props.shading = paragraph_shading(e),
        b"pageBreakBefore" => {
            props.page_break_before.overlay(on_off_element(e));
        }
        _ => {}
    }
}

pub(super) fn tab_stop(e: &BytesStart<'_>) -> Option<TabStop> {
    let mut pos = None;
    let mut val = None;
    let mut leader_val = None;
    for attr in e.attributes().with_checks(false).flatten() {
        let key = local(attr.key.as_ref());
        let Ok(v) =
            attr.decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
        else {
            continue;
        };
        match key {
            b"pos" if pos.is_none() => pos = Some(v),
            b"val" if val.is_none() => val = Some(v),
            b"leader" if leader_val.is_none() => leader_val = Some(v),
            _ => {}
        }
    }
    let position_pt = pos
        .as_deref()
        .and_then(parse_twips_str)
        .filter(|position| *position >= 0.0)?;
    let alignment = match val.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None | Some("left") | Some("start") => TabAlignment::Left,
        Some("center") => TabAlignment::Center,
        Some("right") | Some("end") => TabAlignment::Right,
        Some("decimal") | Some("num") => TabAlignment::Decimal,
        Some("bar") => TabAlignment::Bar,
        Some("clear") => TabAlignment::Clear,
        _ => return None,
    };
    let leader = match leader_val
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some("dot") => TabLeader::Dot,
        Some("hyphen") => TabLeader::Hyphen,
        Some("underscore") => TabLeader::Underscore,
        Some("heavy") => TabLeader::Heavy,
        Some("middleDot") => TabLeader::MiddleDot,
        _ => TabLeader::None,
    };
    Some(TabStop {
        position_pt,
        alignment,
        leader,
    })
}

fn apply_paragraph_props_child(props: &mut ParagraphProps, e: &BytesStart<'_>) {
    match local(e.name().as_ref()) {
        b"spacing" | b"shd" | b"pageBreakBefore" => {
            apply_paragraph_layout_child(&mut props.layout, e);
        }
        b"bidi" => props.bidi = Some(attr_toggle(e, b"val")),
        b"keepNext" => props.keep_next = Some(attr_toggle(e, b"val")),
        b"keepLines" => props.keep_lines = Some(attr_toggle(e, b"val")),
        b"widowControl" => props.widow_control = Some(attr_toggle(e, b"val")),
        b"jc" => props.jc = Jc::from_element(e),
        b"ind" => {
            let mut left = None;
            let mut right = None;
            let mut start = None;
            let mut end = None;
            let mut hanging_chars = None;
            let mut hanging = None;
            let mut first_line_chars = None;
            let mut first_line = None;
            for attr in e.attributes().with_checks(false).flatten() {
                let key = local(attr.key.as_ref());
                let Ok(val) = attr
                    .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
                else {
                    continue;
                };
                match key {
                    b"left" if left.is_none() => left = Some(val),
                    b"right" if right.is_none() => right = Some(val),
                    b"start" if start.is_none() => start = Some(val),
                    b"end" if end.is_none() => end = Some(val),
                    b"hangingChars" if hanging_chars.is_none() => hanging_chars = Some(val),
                    b"hanging" if hanging.is_none() => hanging = Some(val),
                    b"firstLineChars" if first_line_chars.is_none() => first_line_chars = Some(val),
                    b"firstLine" if first_line.is_none() => first_line = Some(val),
                    _ => {}
                }
            }
            props.indent_left_pt = left.as_deref().and_then(parse_twips_str);
            props.indent_right_pt = right.as_deref().and_then(parse_twips_str);
            props.indent_start_pt = start.as_deref().and_then(parse_twips_str);
            props.indent_end_pt = end.as_deref().and_then(parse_twips_str);
            apply_paragraph_first_line_indent_values(
                &mut props.layout,
                hanging_chars.as_deref(),
                hanging.as_deref(),
                first_line_chars.as_deref(),
                first_line.as_deref(),
            );
        }
        b"tab" if props.tab_stops.len() < MAX_TAB_STOPS => {
            if let Some(tab) = tab_stop(e) {
                props.tab_stops.push(tab);
            }
        }
        _ => {}
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct RunProps {
    bold: Option<bool>,
    bold_cs: Option<bool>,
    italic: Option<bool>,
    italic_cs: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
    hidden: Option<bool>,
    font: Option<Arc<str>>,
    font_cs: Option<Arc<str>>,
    size_half_pt: Option<u16>,
    size_half_pt_cs: Option<u16>,
    color: Option<Color>,
    highlight: Option<Arc<str>>,
    vert_align: Option<VertAlign>,
    small_caps: Option<bool>,
    caps: Option<bool>,
    rtl: Option<bool>,
}

impl RunProps {
    #[cfg(test)]
    pub(crate) fn apply_to(&self, props: &mut CharProps) {
        if let Some(value) = self.bold {
            props.bold = value;
        }
        if let Some(value) = self.italic {
            props.italic = value;
        }
        if let Some(value) = self.underline {
            props.underline = value;
        }
        if let Some(value) = self.strike {
            props.strike = value;
        }
        if let Some(value) = self.hidden {
            props.hidden = value;
        }
        if let Some(value) = &self.font {
            props.font = Some(value.as_ref().to_owned());
        }
        if let Some(value) = self.size_half_pt {
            props.size_half_pt = Some(value);
        }
        if let Some(value) = self.color {
            props.color = Some(value);
        }
        if let Some(value) = &self.highlight {
            props.highlight = Some(value.as_ref().to_owned());
        }
        if let Some(value) = self.vert_align {
            props.vert_align = value;
        }
        if let Some(value) = self.small_caps {
            props.small_caps = value;
        }
        if let Some(value) = self.caps {
            props.caps = value;
        }
        if let Some(value) = self.rtl {
            props.rtl = value;
        }
        if props.rtl {
            if let Some(value) = self.bold_cs {
                props.bold = value;
            }
            if let Some(value) = self.italic_cs {
                props.italic = value;
            }
            if let Some(value) = &self.font_cs {
                props.font = Some(value.as_ref().to_owned());
            }
            if let Some(value) = self.size_half_pt_cs {
                props.size_half_pt = Some(value);
            }
        }
    }

    pub(crate) fn overlay(&mut self, other: &RunProps) {
        if other.bold.is_some() {
            self.bold = other.bold;
        }
        if other.bold_cs.is_some() {
            self.bold_cs = other.bold_cs;
        }
        if other.italic.is_some() {
            self.italic = other.italic;
        }
        if other.italic_cs.is_some() {
            self.italic_cs = other.italic_cs;
        }
        if other.underline.is_some() {
            self.underline = other.underline;
        }
        if other.strike.is_some() {
            self.strike = other.strike;
        }
        if other.hidden.is_some() {
            self.hidden = other.hidden;
        }
        if let Some(font) = &other.font {
            self.font = Some(Arc::clone(font));
        }
        if let Some(font_cs) = &other.font_cs {
            self.font_cs = Some(Arc::clone(font_cs));
        }
        if other.size_half_pt.is_some() {
            self.size_half_pt = other.size_half_pt;
        }
        if other.size_half_pt_cs.is_some() {
            self.size_half_pt_cs = other.size_half_pt_cs;
        }
        if other.color.is_some() {
            self.color = other.color;
        }
        if let Some(highlight) = &other.highlight {
            self.highlight = Some(Arc::clone(highlight));
        }
        if other.vert_align.is_some() {
            self.vert_align = other.vert_align;
        }
        if other.small_caps.is_some() {
            self.small_caps = other.small_caps;
        }
        if other.caps.is_some() {
            self.caps = other.caps;
        }
        if other.rtl.is_some() {
            self.rtl = other.rtl;
        }
    }
}

/// Owned direct `<w:rPr>` overrides for one body run, holding `String`s directly
/// so they move into [`CharProps`] without intermediate `Arc<str>` allocation.
#[derive(Default)]
pub(crate) struct DirectRunPropsValues {
    pub(crate) bold: Option<bool>,
    pub(crate) bold_cs: Option<bool>,
    pub(crate) italic: Option<bool>,
    pub(crate) italic_cs: Option<bool>,
    pub(crate) underline: Option<bool>,
    pub(crate) strike: Option<bool>,
    pub(crate) hidden: Option<bool>,
    pub(crate) font: Option<String>,
    pub(crate) font_cs: Option<String>,
    pub(crate) size_half_pt: Option<u16>,
    pub(crate) size_half_pt_cs: Option<u16>,
    pub(crate) color: Option<Color>,
    pub(crate) highlight: Option<String>,
    pub(crate) vert_align: Option<VertAlign>,
    pub(crate) small_caps: Option<bool>,
    pub(crate) caps: Option<bool>,
    pub(crate) rtl: Option<bool>,
}

pub(crate) fn apply_direct_run_props_child(props: &mut DirectRunPropsValues, e: &BytesStart<'_>) {
    match local(e.name().as_ref()) {
        b"b" => props.bold = Some(attr_toggle(e, b"val")),
        b"bCs" => props.bold_cs = Some(attr_toggle(e, b"val")),
        b"i" => props.italic = Some(attr_toggle(e, b"val")),
        b"iCs" => props.italic_cs = Some(attr_toggle(e, b"val")),
        b"strike" | b"dstrike" => props.strike = Some(attr_toggle(e, b"val")),
        b"vanish" => props.hidden = Some(attr_toggle(e, b"val")),
        b"u" => {
            props.underline = Some(
                attr_local_cow(e, b"val")
                    .map(|v| v.trim() != "none")
                    .unwrap_or(true),
            )
        }
        b"smallCaps" => props.small_caps = Some(attr_toggle(e, b"val")),
        b"caps" => props.caps = Some(attr_toggle(e, b"val")),
        b"rtl" => props.rtl = Some(attr_toggle(e, b"val")),
        b"rFonts" => {
            let mut east_asia_seen = false;
            let mut ascii_seen = false;
            let mut cs_seen = false;
            let mut east_asia = None;
            let mut ascii = None;
            let mut cs = None;
            for attr in e.attributes().with_checks(false).flatten() {
                let key = local(attr.key.as_ref());
                match key {
                    b"eastAsia" if !east_asia_seen => {
                        east_asia_seen = true;
                        if let Ok(v) = attr.decoded_and_normalized_value(
                            quick_xml::XmlVersion::Implicit1_0,
                            e.decoder(),
                        ) {
                            if !v.trim().is_empty() {
                                east_asia = Some(v);
                            }
                        }
                    }
                    b"ascii" if !ascii_seen => {
                        ascii_seen = true;
                        if east_asia.is_none() {
                            if let Ok(v) = attr.decoded_and_normalized_value(
                                quick_xml::XmlVersion::Implicit1_0,
                                e.decoder(),
                            ) {
                                if !v.trim().is_empty() {
                                    ascii = Some(v);
                                }
                            }
                        }
                    }
                    b"cs" if !cs_seen => {
                        cs_seen = true;
                        if let Ok(v) = attr.decoded_and_normalized_value(
                            quick_xml::XmlVersion::Implicit1_0,
                            e.decoder(),
                        ) {
                            if !v.trim().is_empty() {
                                cs = Some(v);
                            }
                        }
                    }
                    _ => {}
                }
            }
            props.font = east_asia.or(ascii).map(|v| v.trim().to_owned());
            props.font_cs = cs.map(|v| v.trim().to_owned());
        }
        b"sz" => props.size_half_pt = attr_u16(e, b"val"),
        b"szCs" => props.size_half_pt_cs = attr_u16(e, b"val"),
        b"color" => {
            props.color = attr_local_cow(e, b"val")
                .as_deref()
                .and_then(parse_rgb_hex_color);
        }
        b"highlight" => {
            props.highlight = attr_local_cow(e, b"val").and_then(|v| {
                let trimmed = v.trim();
                (!trimmed.is_empty()).then(|| trimmed.to_owned())
            });
        }
        b"vertAlign" => {
            props.vert_align = Some(
                match attr_local_cow(e, b"val")
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some("superscript") => VertAlign::Super,
                    Some("subscript") => VertAlign::Sub,
                    _ => VertAlign::Baseline,
                },
            );
        }
        _ => {}
    }
}

pub(crate) fn apply_run_props_child(props: &mut RunProps, e: &BytesStart<'_>) {
    match local(e.name().as_ref()) {
        b"b" => props.bold = Some(attr_toggle(e, b"val")),
        b"bCs" => props.bold_cs = Some(attr_toggle(e, b"val")),
        b"i" => props.italic = Some(attr_toggle(e, b"val")),
        b"iCs" => props.italic_cs = Some(attr_toggle(e, b"val")),
        b"strike" | b"dstrike" => props.strike = Some(attr_toggle(e, b"val")),
        b"vanish" => props.hidden = Some(attr_toggle(e, b"val")),
        b"u" => {
            props.underline = Some(
                attr_local_cow(e, b"val")
                    .map(|v| v.trim() != "none")
                    .unwrap_or(true),
            )
        }
        b"smallCaps" => props.small_caps = Some(attr_toggle(e, b"val")),
        b"caps" => props.caps = Some(attr_toggle(e, b"val")),
        b"rtl" => props.rtl = Some(attr_toggle(e, b"val")),
        b"rFonts" => {
            let mut east_asia_seen = false;
            let mut ascii_seen = false;
            let mut cs_seen = false;
            let mut east_asia = None;
            let mut ascii = None;
            let mut cs = None;
            for attr in e.attributes().with_checks(false).flatten() {
                let key = local(attr.key.as_ref());
                match key {
                    b"eastAsia" if !east_asia_seen => {
                        east_asia_seen = true;
                        if let Ok(v) = attr.decoded_and_normalized_value(
                            quick_xml::XmlVersion::Implicit1_0,
                            e.decoder(),
                        ) {
                            if !v.trim().is_empty() {
                                east_asia = Some(v);
                            }
                        }
                    }
                    b"ascii" if !ascii_seen => {
                        ascii_seen = true;
                        if east_asia.is_none() {
                            if let Ok(v) = attr.decoded_and_normalized_value(
                                quick_xml::XmlVersion::Implicit1_0,
                                e.decoder(),
                            ) {
                                if !v.trim().is_empty() {
                                    ascii = Some(v);
                                }
                            }
                        }
                    }
                    b"cs" if !cs_seen => {
                        cs_seen = true;
                        if let Ok(v) = attr.decoded_and_normalized_value(
                            quick_xml::XmlVersion::Implicit1_0,
                            e.decoder(),
                        ) {
                            if !v.trim().is_empty() {
                                cs = Some(v);
                            }
                        }
                    }
                    _ => {}
                }
            }
            props.font = east_asia.or(ascii).map(|v| Arc::from(v.trim()));
            props.font_cs = cs.map(|v| Arc::from(v.trim()));
        }
        b"sz" => props.size_half_pt = attr_u16(e, b"val"),
        b"szCs" => props.size_half_pt_cs = attr_u16(e, b"val"),
        b"color" => {
            props.color = attr_local_cow(e, b"val")
                .as_deref()
                .and_then(parse_rgb_hex_color);
        }
        b"highlight" => {
            props.highlight = attr_local_cow(e, b"val").and_then(|v| {
                let trimmed = v.trim();
                (!trimmed.is_empty()).then(|| Arc::from(trimmed))
            });
        }
        b"vertAlign" => {
            props.vert_align = Some(
                match attr_local_cow(e, b"val")
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some("superscript") => VertAlign::Super,
                    Some("subscript") => VertAlign::Sub,
                    _ => VertAlign::Baseline,
                },
            );
        }
        _ => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParagraphPropertyTarget {
    DocumentDefaults,
    Style,
}

/// Single-pass streaming XML reader for `word/styles.xml` that enforces full XML 1.0
/// well-formedness (and optional [`MAX_WML_XML_DEPTH`]) inline as events are consumed,
/// eliminating the separate pre-validation pass over the entire stylesheet.
struct StylesXmlReader<'a> {
    xml: &'a str,
    reader: Reader<&'a [u8]>,
    last_event_start: usize,
    depth: usize,
    enforce_depth_limit: bool,
    depth_exceeded: bool,
    root_seen: bool,
    root_closed: bool,
    declaration_seen: bool,
    doctype_seen: bool,
    prolog_content_seen: bool,
    valid: bool,
}

impl<'a> StylesXmlReader<'a> {
    fn new(xml: &'a str, enforce_depth_limit: bool) -> Self {
        // `quick-xml` strips a leading UTF-8 BOM from its internal slice without
        // advancing `buffer_position()`, so align `self.xml` to the same origin.
        let xml = xml.strip_prefix('\u{FEFF}').unwrap_or(xml);
        let mut reader = Reader::from_str(xml);
        reader.config_mut().check_comments = true;
        Self {
            xml,
            reader,
            last_event_start: 0,
            depth: 0,
            enforce_depth_limit,
            depth_exceeded: false,
            root_seen: false,
            root_closed: false,
            declaration_seen: false,
            doctype_seen: false,
            prolog_content_seen: false,
            valid: true,
        }
    }

    fn buffer_position(&self) -> usize {
        usize::try_from(self.reader.buffer_position()).unwrap_or(usize::MAX)
    }

    fn read_event(&mut self) -> std::result::Result<Event<'a>, quick_xml::Error> {
        if !self.valid {
            return Ok(Event::Eof);
        }
        self.last_event_start = self.buffer_position();
        let event = self.reader.read_event();
        self.validate_event(&event);
        if !self.valid {
            return Ok(Event::Eof);
        }
        event
    }

    fn validate_event(&mut self, event: &std::result::Result<Event<'a>, quick_xml::Error>) {
        match event {
            Ok(Event::Start(e)) => {
                if self.enforce_depth_limit && self.depth >= MAX_WML_XML_DEPTH {
                    self.depth_exceeded = true;
                    self.valid = false;
                    return;
                }
                if !valid_xml_attributes(e) || (self.depth == 0 && self.root_seen) {
                    self.valid = false;
                    return;
                }
                if self.depth == 0 {
                    self.root_seen = true;
                }
                let Some(next) = self.depth.checked_add(1) else {
                    self.valid = false;
                    return;
                };
                self.depth = next;
            }
            Ok(Event::Empty(e)) => {
                if self.enforce_depth_limit && self.depth >= MAX_WML_XML_DEPTH {
                    self.depth_exceeded = true;
                    self.valid = false;
                    return;
                }
                if !valid_xml_attributes(e) || (self.depth == 0 && self.root_seen) {
                    self.valid = false;
                    return;
                }
                if self.depth == 0 {
                    self.root_seen = true;
                    self.root_closed = true;
                }
            }
            Ok(Event::End(_)) => {
                let Some(next) = self.depth.checked_sub(1) else {
                    self.valid = false;
                    return;
                };
                self.depth = next;
                if self.depth == 0 {
                    self.root_closed = true;
                }
            }
            Ok(Event::Text(e)) => {
                let raw: &[u8] = e.as_ref();
                if !raw
                    .iter()
                    .all(|&b| (0x20..0x7F).contains(&b) || matches!(b, b'\t' | b'\n' | b'\r'))
                {
                    let Ok(value) = e.decode() else {
                        self.valid = false;
                        return;
                    };
                    if !valid_xml_chars(&value) {
                        self.valid = false;
                        return;
                    }
                }
                if self.depth == 0 {
                    if !raw.iter().all(u8::is_ascii_whitespace) {
                        self.valid = false;
                        return;
                    }
                    if !self.root_seen {
                        self.prolog_content_seen = true;
                    }
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                let Some(value) = resolve_reference(reference) else {
                    self.valid = false;
                    return;
                };
                if self.depth == 0 || !valid_xml_chars(&value) {
                    self.valid = false;
                }
            }
            Ok(Event::CData(e)) => {
                let Ok(value) = std::str::from_utf8(e.as_ref()) else {
                    self.valid = false;
                    return;
                };
                if self.depth == 0 || !valid_xml_chars(value) {
                    self.valid = false;
                }
            }
            Ok(Event::Decl(e)) => {
                if self.declaration_seen
                    || self.root_seen
                    || self.depth != 0
                    || self.doctype_seen
                    || self.prolog_content_seen
                    || !valid_xml_declaration(e)
                {
                    self.valid = false;
                    return;
                }
                self.declaration_seen = true;
            }
            Ok(Event::DocType(_)) => {
                if self.doctype_seen || self.root_seen || self.depth != 0 {
                    self.valid = false;
                    return;
                }
                self.doctype_seen = true;
                self.prolog_content_seen = true;
            }
            Ok(Event::Comment(_) | Event::PI(_)) if self.depth == 0 && !self.root_seen => {
                self.prolog_content_seen = true;
            }
            Ok(Event::Eof) if !(self.root_seen && self.root_closed && self.depth == 0) => {
                self.valid = false;
            }
            Err(_) => {
                self.valid = false;
            }
            _ => {}
        }
    }

    fn skip_subtree(&mut self) {
        let mut depth = 1usize;
        loop {
            match self.read_event() {
                Ok(Event::Start(_)) => depth += 1,
                Ok(Event::End(_)) => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        break;
                    }
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
    }

    /// Validate a small subtree that was consumed directly from `self.reader` by a
    /// shared `body.rs` helper (`numPr`, `tblCellMar`, `tcMar`, `tblBorders`), keeping
    /// `self.depth` and full XML 1.0 well-formedness in lock-step.
    ///
    /// `elem_start` is the byte offset of the opening `<...>` tag (before it was
    /// read), and `elem_end` is the byte offset right after its closing `</...>` tag,
    /// so `&self.xml[elem_start..elem_end]` is a complete, balanced XML element.
    fn validate_consumed_subtree(&mut self, elem_start: usize, elem_end: usize) {
        if !self.valid {
            return;
        }
        let Some(base_depth) = self.depth.checked_sub(1) else {
            self.valid = false;
            return;
        };
        let Some(slice) = self.xml.get(elem_start..elem_end) else {
            self.valid = false;
            return;
        };
        let mut sub = Reader::from_str(slice);
        sub.config_mut().check_comments = true;
        let mut sub_depth = base_depth;
        let mut elem_seen = false;
        let mut elem_closed = false;
        loop {
            match sub.read_event() {
                Ok(Event::Start(e)) => {
                    if elem_closed {
                        self.valid = false;
                        return;
                    }
                    if self.enforce_depth_limit && sub_depth >= MAX_WML_XML_DEPTH {
                        self.depth_exceeded = true;
                        self.valid = false;
                        return;
                    }
                    if !valid_xml_attributes(&e) {
                        self.valid = false;
                        return;
                    }
                    let Some(next) = sub_depth.checked_add(1) else {
                        self.valid = false;
                        return;
                    };
                    elem_seen = true;
                    sub_depth = next;
                }
                Ok(Event::Empty(e)) => {
                    if elem_closed {
                        self.valid = false;
                        return;
                    }
                    if self.enforce_depth_limit && sub_depth >= MAX_WML_XML_DEPTH {
                        self.depth_exceeded = true;
                        self.valid = false;
                        return;
                    }
                    if !valid_xml_attributes(&e) {
                        self.valid = false;
                        return;
                    }
                    if !elem_seen {
                        elem_seen = true;
                        elem_closed = true;
                    }
                }
                Ok(Event::End(_)) => {
                    if elem_closed {
                        self.valid = false;
                        return;
                    }
                    let Some(next) = sub_depth.checked_sub(1) else {
                        self.valid = false;
                        return;
                    };
                    sub_depth = next;
                    if sub_depth == base_depth {
                        elem_closed = true;
                    }
                }
                Ok(Event::Text(e)) => {
                    if elem_closed {
                        self.valid = false;
                        return;
                    }
                    let raw: &[u8] = e.as_ref();
                    if !raw
                        .iter()
                        .all(|&b| (0x20..0x7F).contains(&b) || matches!(b, b'\t' | b'\n' | b'\r'))
                        && e.decode().ok().is_none_or(|v| !valid_xml_chars(&v))
                    {
                        self.valid = false;
                        return;
                    }
                }
                Ok(Event::GeneralRef(reference)) => {
                    if elem_closed
                        || resolve_reference(&reference).is_none_or(|v| !valid_xml_chars(&v))
                    {
                        self.valid = false;
                        return;
                    }
                }
                Ok(Event::CData(e)) => {
                    if elem_closed
                        || std::str::from_utf8(e.as_ref())
                            .ok()
                            .is_none_or(|v| !valid_xml_chars(v))
                    {
                        self.valid = false;
                        return;
                    }
                }
                Ok(Event::Decl(_) | Event::DocType(_)) | Err(_) => {
                    self.valid = false;
                    return;
                }
                Ok(Event::Eof) => break,
                Ok(_) => {}
            }
        }
        if !elem_seen || !elem_closed || sub_depth != base_depth {
            self.valid = false;
            return;
        }
        self.depth = base_depth;
    }

    fn is_well_formed(&self) -> bool {
        self.valid && self.root_seen && self.root_closed && self.depth == 0
    }
}

fn valid_xml_attributes(e: &BytesStart<'_>) -> bool {
    if e.attributes_raw().is_empty() {
        return true;
    }
    let mut inline_keys: [&[u8]; 8] = [&[]; 8];
    let mut inline_len = 0usize;
    let mut overflow_keys: Vec<&[u8]> = Vec::new();
    for attribute in e.attributes().with_checks(false) {
        let Ok(attribute) = attribute else {
            return false;
        };
        let key = attribute.key.into_inner();
        if inline_keys[..inline_len].contains(&key) || overflow_keys.contains(&key) {
            return false;
        }
        if inline_len < inline_keys.len() {
            inline_keys[inline_len] = key;
            inline_len += 1;
        } else {
            overflow_keys.push(key);
        }
        // Fast path: printable ASCII without `&` is guaranteed valid XML 1.0 text
        // with no entity references or invalid control scalars.
        let raw_val = attribute.value.as_ref();
        if raw_val
            .iter()
            .all(|&b| (0x20..0x7F).contains(&b) && b != b'&')
        {
            continue;
        }
        if !attribute
            .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
            .ok()
            .is_some_and(|value| valid_xml_chars(&value))
        {
            return false;
        }
    }
    true
}

fn valid_xml_chars(value: &str) -> bool {
    value.chars().all(|character| {
        matches!(character, '\u{9}' | '\u{A}' | '\u{D}')
            || ('\u{20}'..='\u{D7FF}').contains(&character)
            || ('\u{E000}'..='\u{FFFD}').contains(&character)
            || ('\u{10000}'..='\u{10FFFF}').contains(&character)
    })
}

fn valid_xml_declaration(declaration: &BytesDecl<'_>) -> bool {
    let Ok(content) = std::str::from_utf8(declaration.as_ref()) else {
        return false;
    };
    let start = BytesStart::from_content(content, 3);
    let mut attributes = start.attributes();
    let Some(Ok(version)) = attributes.next() else {
        return false;
    };
    if version.key.as_ref() != b"version" {
        return false;
    }
    if !matches!(version.value.as_ref(), b"1.0" | b"1.1") {
        return false;
    }

    let mut encoding_seen = false;
    let mut standalone_seen = false;
    for attribute in attributes {
        let Ok(attribute) = attribute else {
            return false;
        };
        let value = attribute.value.as_ref();
        match attribute.key.as_ref() {
            b"encoding"
                if !encoding_seen && !standalone_seen && value.eq_ignore_ascii_case(b"UTF-8") =>
            {
                encoding_seen = true;
            }
            b"standalone" if !standalone_seen && matches!(value, b"yes" | b"no") => {
                standalone_seen = true;
            }
            _ => return false,
        }
    }
    true
}

fn paragraph_property_scope_start(name: &[u8]) -> bool {
    matches!(
        name,
        b"Choice"
            | b"Fallback"
            | b"bidi"
            | b"keepNext"
            | b"keepLines"
            | b"widowControl"
            | b"jc"
            | b"ind"
            | b"spacing"
            | b"shd"
            | b"pageBreakBefore"
            | b"outlineLvl"
    )
}

fn read_paragraph_tabs(r: &mut StylesXmlReader<'_>, props: &mut ParagraphProps) {
    let mut alternate_content_stack = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) =>
            {
                r.skip_subtree();
            }
            Ok(Event::Empty(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) => {}
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if alternate_content_stack.len() >= STYLE_CHAIN_LIMIT {
                    r.skip_subtree();
                } else {
                    alternate_content_stack.push(AlternateContentBranchState::default());
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tab" => {
                if props.tab_stops.len() < MAX_TAB_STOPS {
                    if let Some(tab) = tab_stop(&e) {
                        props.tab_stops.push(tab);
                    }
                }
                r.skip_subtree();
            }
            Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"tab" && props.tab_stops.len() < MAX_TAB_STOPS =>
            {
                if let Some(tab) = tab_stop(&e) {
                    props.tab_stops.push(tab);
                }
            }
            Ok(Event::Start(e)) if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") => {}
            Ok(Event::Start(_)) => r.skip_subtree(),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                alternate_content_stack.pop();
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"tabs" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

/// Parse `word/styles.xml` in a single pass while enforcing [`MAX_WML_XML_DEPTH`].
///
/// Returns `Err(reason)` when nesting exceeds [`MAX_WML_XML_DEPTH`], and
/// `Ok(Styles::default())` on malformed XML (preserving the exact semantics of
/// `check_xml_depth` followed by `styles::parse`).
#[cfg(test)]
pub(crate) fn parse_with_depth_limit(xml: &str) -> std::result::Result<Styles, String> {
    parse_with_depth_limit_and_status(xml).map(|(styles, _)| styles)
}

/// Parse `word/styles.xml`, enforcing [`MAX_WML_XML_DEPTH`] and reporting the
/// byte offset of the first XML validation failure when malformation forced an
/// empty fallback sheet.
pub(crate) fn parse_with_depth_limit_and_status(
    xml: &str,
) -> std::result::Result<(Styles, Option<usize>), String> {
    match parse_inner(xml, true) {
        Ok(styles) => Ok((styles, None)),
        Err(ParseFail::DepthExceeded) => {
            Err(format!("XML nesting exceeds {MAX_WML_XML_DEPTH} elements"))
        }
        Err(ParseFail::Malformed(offset)) => {
            // Match `check_xml_depth` even on malformed XML (e.g. deep + mismatched end tags).
            check_xml_depth(xml)?;
            Ok((Styles::default(), Some(offset)))
        }
    }
}

/// Parse `word/styles.xml`. Returns an empty sheet on absence/malformation —
/// headings then simply aren't detected (lists/body text are unaffected).
pub(crate) fn parse(xml: &str) -> Styles {
    parse_inner(xml, false).unwrap_or_default()
}

enum ParseFail {
    DepthExceeded,
    Malformed(usize),
}

fn parse_inner(xml: &str, enforce_depth_limit: bool) -> std::result::Result<Styles, ParseFail> {
    let mut r = StylesXmlReader::new(xml, enforce_depth_limit);
    let mut styles = Styles::default();
    let mut raw_styles: HashMap<String, RawStyle> = HashMap::new();
    // State for the style currently being parsed.
    let mut cur_style: Option<RawStyle> = None;
    let mut in_doc_defaults = false;
    let mut in_rpr_default = false;
    let mut in_ppr_default = false;
    let mut paragraph_property_target = None;
    let mut alternate_content_stack = Vec::new();
    loop {
        if !r.valid {
            return Err(if r.depth_exceeded {
                ParseFail::DepthExceeded
            } else {
                ParseFail::Malformed(r.last_event_start)
            });
        }
        match r.read_event() {
            Ok(Event::Start(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) =>
            {
                r.skip_subtree();
            }
            Ok(Event::Empty(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) => {}
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                alternate_content_stack.push(AlternateContentBranchState::default());
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"docDefaults" => {
                in_doc_defaults = true;
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"rPrDefault" => {
                in_rpr_default = true;
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"pPrDefault" => {
                in_ppr_default = true;
            }
            // A new <w:style> opens; capture its id and reset per-style state.
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"style" => {
                paragraph_property_target = None;
                let kind = StyleKind::from_attr(
                    attr_local_cow(&e, b"type")
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                );
                cur_style = attr_local_trimmed(&e, b"styleId").map(|id| {
                    if kind == Some(StyleKind::Paragraph)
                        && attr_local_cow(&e, b"default")
                            .as_deref()
                            .and_then(strict_on_off)
                            == Some(true)
                    {
                        styles.default_paragraph_style = Some(id.clone());
                    }
                    RawStyle {
                        id,
                        kind,
                        ..RawStyle::default()
                    }
                });
            }
            Ok(Event::Empty(e)) if local(e.name().as_ref()) == b"style" => {
                if let Some(id) = attr_local_trimmed(&e, b"styleId") {
                    let kind = StyleKind::from_attr(
                        attr_local_cow(&e, b"type")
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty()),
                    );
                    if kind == Some(StyleKind::Paragraph)
                        && attr_local_cow(&e, b"default")
                            .as_deref()
                            .and_then(strict_on_off)
                            == Some(true)
                    {
                        styles.default_paragraph_style = Some(id.clone());
                    }
                    raw_styles.insert(
                        id.clone(),
                        RawStyle {
                            id,
                            kind,
                            ..RawStyle::default()
                        },
                    );
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"pPrChange" => {
                r.skip_subtree();
            }
            Ok(Event::Start(e))
                if local(e.name().as_ref()) == b"pPr" && paragraph_property_target.is_some() =>
            {
                r.skip_subtree();
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"pPr" => {
                paragraph_property_target = if in_doc_defaults && in_ppr_default {
                    Some(ParagraphPropertyTarget::DocumentDefaults)
                } else if cur_style
                    .as_ref()
                    .is_some_and(|style| style.kind == Some(StyleKind::Paragraph))
                {
                    Some(ParagraphPropertyTarget::Style)
                } else {
                    None
                };
            }
            Ok(Event::Start(e))
                if paragraph_property_target.is_some() && local(e.name().as_ref()) == b"numPr" =>
            {
                let elem_start = r.last_event_start;
                let mut num_id = None;
                let mut ilvl = 0u8;
                super::body::read_num_pr_content(
                    &mut r.reader,
                    &mut num_id,
                    &mut ilvl,
                    b"numPr",
                    0,
                );
                let elem_end = r.buffer_position();
                r.validate_consumed_subtree(elem_start, elem_end);
                let value = num_id.map(|id| (id, ilvl));
                match paragraph_property_target {
                    Some(ParagraphPropertyTarget::DocumentDefaults) => {
                        styles.doc_defaults_paragraph.num = value;
                    }
                    Some(ParagraphPropertyTarget::Style) => {
                        if let Some(style) = &mut cur_style {
                            style.paragraph_props.num = value;
                        }
                    }
                    None => {}
                }
            }
            Ok(Event::Start(e))
                if paragraph_property_target.is_some() && local(e.name().as_ref()) == b"tabs" =>
            {
                match paragraph_property_target {
                    Some(ParagraphPropertyTarget::DocumentDefaults) => {
                        read_paragraph_tabs(&mut r, &mut styles.doc_defaults_paragraph);
                    }
                    Some(ParagraphPropertyTarget::Style) => {
                        if let Some(style) = &mut cur_style {
                            read_paragraph_tabs(&mut r, &mut style.paragraph_props);
                        } else {
                            r.skip_subtree();
                        }
                    }
                    None => {}
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblPr" => {
                if let Some(style) = &mut cur_style {
                    if style.kind == Some(StyleKind::Table) {
                        let values = read_style_table_properties(&mut r, b"tblPr", 0);
                        if !values.margins.is_empty() || values.col_band_size.is_some() {
                            let tcp = style
                                .table_cell_props
                                .get_or_insert_with(|| Box::new(TableStyleCellProps::default()));
                            tcp.direct.margins.overlay(values.margins);
                            if values.col_band_size.is_some() {
                                tcp.col_band_size = values.col_band_size;
                            }
                        }
                        if values.borders.is_some() {
                            style.table_borders = values.borders;
                        }
                        style.table_geometry.overlay(values.geometry);
                        if values.row_band_size.is_some() {
                            let trp = style
                                .table_row_props
                                .get_or_insert_with(|| Box::new(TableRowStyleProps::default()));
                            trp.row_band_size = values.row_band_size;
                        }
                    } else {
                        r.skip_subtree();
                    }
                } else {
                    r.skip_subtree();
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblStylePr" => {
                let region = TableStyleRegion::from_attr(
                    attr_local_cow(&e, b"type")
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty()),
                );
                if let (Some(style), Some(region)) = (&mut cur_style, region) {
                    if style.kind == Some(StyleKind::Table) {
                        let values = read_conditional_table_region(&mut r, b"tblStylePr", 0);
                        if values.row.has_any() {
                            let trp = style
                                .table_row_props
                                .get_or_insert_with(|| Box::new(TableRowStyleProps::default()));
                            if let Some(row) = trp.region_mut(region) {
                                row.overlay(values.row);
                            }
                        }
                        if !values.presentation.is_empty() {
                            let tcp = style
                                .table_cell_props
                                .get_or_insert_with(|| Box::new(TableStyleCellProps::default()));
                            tcp.region_mut(region).overlay(values.presentation);
                        }
                        if matches!(region, TableStyleRegion::WholeTable) {
                            if values.borders.is_some() {
                                style.whole_table_borders = values.borders;
                            }
                            style.whole_table_geometry.overlay(values.geometry);
                        }
                    } else {
                        r.skip_subtree();
                    }
                } else {
                    r.skip_subtree();
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"trPr" => {
                if let Some(style) = &mut cur_style {
                    if style.kind == Some(StyleKind::Table) {
                        let row = read_table_row_props(&mut r, b"trPr");
                        if row.has_any() {
                            let trp = style
                                .table_row_props
                                .get_or_insert_with(|| Box::new(TableRowStyleProps::default()));
                            trp.direct.overlay(row);
                        }
                    } else {
                        r.skip_subtree();
                    }
                } else {
                    r.skip_subtree();
                }
            }
            Ok(Event::Start(e))
                if paragraph_property_target.is_some()
                    && !paragraph_property_scope_start(local(e.name().as_ref())) =>
            {
                r.skip_subtree();
            }
            Ok(event @ (Event::Start(_) | Event::Empty(_))) => {
                let (e, is_start) = match event {
                    Event::Start(e) => (e, true),
                    Event::Empty(e) => (e, false),
                    _ => continue,
                };
                let qname = e.name();
                let name = local(qname.as_ref());
                if paragraph_property_target.is_some() {
                    match name {
                        b"bidi" | b"keepNext" | b"keepLines" | b"widowControl" | b"jc" | b"ind"
                        | b"spacing" | b"shd" | b"pageBreakBefore" => {
                            if paragraph_property_target
                                == Some(ParagraphPropertyTarget::DocumentDefaults)
                            {
                                apply_paragraph_props_child(&mut styles.doc_defaults_paragraph, &e);
                            } else if paragraph_property_target
                                == Some(ParagraphPropertyTarget::Style)
                            {
                                if let Some(style) = &mut cur_style {
                                    apply_paragraph_props_child(&mut style.paragraph_props, &e);
                                }
                            }
                            if is_start {
                                r.skip_subtree();
                            }
                        }
                        b"outlineLvl"
                            if paragraph_property_target
                                == Some(ParagraphPropertyTarget::Style) =>
                        {
                            if let Some(style) = &mut cur_style {
                                style.outline = attr_u8(&e, b"val");
                            }
                            if is_start {
                                r.skip_subtree();
                            }
                        }
                        b"Choice" | b"Fallback" => {}
                        _ => {}
                    }
                    continue;
                }

                match name {
                    // An empty `<w:rPr/>` carries no run properties, so both rPr targets
                    // (doc defaults, current style) only act on a non-empty element.
                    b"rPr" if is_start => {
                        if in_doc_defaults && in_rpr_default {
                            styles.doc_defaults_run = read_run_props(&mut r, b"rPr");
                        } else if let Some(style) = &mut cur_style {
                            style.run_props = read_run_props(&mut r, b"rPr");
                        } else {
                            r.skip_subtree();
                        }
                    }
                    b"name" => {
                        if let Some(v) = attr_local_trimmed(&e, b"val") {
                            if let Some(style) = &mut cur_style {
                                style.name = v;
                            }
                        }
                        if is_start {
                            r.skip_subtree();
                        }
                    }
                    b"basedOn" => {
                        if let Some(v) = attr_local_trimmed(&e, b"val") {
                            if let Some(style) = &mut cur_style {
                                style.based_on = Some(v);
                            }
                        }
                        if is_start {
                            r.skip_subtree();
                        }
                    }
                    b"Choice" | b"Fallback" => {}
                    _ if is_start && cur_style.is_some() => r.skip_subtree(),
                    _ => {}
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"pPr" => {
                paragraph_property_target = None;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"style" => {
                paragraph_property_target = None;
                if let Some(style) = cur_style.take() {
                    raw_styles.insert(style.id.clone(), style);
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"rPrDefault" => {
                in_rpr_default = false;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"pPrDefault" => {
                in_ppr_default = false;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"docDefaults" => {
                in_doc_defaults = false;
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                alternate_content_stack.pop();
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if !r.is_well_formed() {
        return Err(if r.depth_exceeded {
            ParseFail::DepthExceeded
        } else {
            ParseFail::Malformed(r.last_event_start)
        });
    }
    styles.name.reserve(raw_styles.len());
    for style in raw_styles.values_mut() {
        let level = heading_from_name(&style.id)
            .or_else(|| heading_from_name(&style.name))
            .or_else(|| style.outline.filter(|&o| o <= 8).map(|o| o + 1));
        if let Some(level) = level {
            styles.heading.insert(style.id.clone(), level);
        }
        if !style.name.is_empty() {
            styles
                .name
                .insert(style.id.clone(), std::mem::take(&mut style.name));
        }
    }
    let mut paragraph_run_cache: HashMap<&str, (RunProps, usize)> = HashMap::new();
    let mut paragraph_props_cache: HashMap<&str, (ParagraphProps, usize)> = HashMap::new();
    let mut character_run_cache: HashMap<&str, (RunProps, usize)> = HashMap::new();
    let mut table_row_cache: HashMap<&str, (TableRowStyleProps, usize)> = HashMap::new();
    let mut table_cell_cache: HashMap<&str, (TableStyleCellProps, usize)> = HashMap::new();
    let mut table_borders_cache: HashMap<&str, (Option<super::body::TableBorderTuple>, usize)> =
        HashMap::new();
    let mut table_geometry_cache: HashMap<&str, (super::body::TableStyleGeometry, usize)> =
        HashMap::new();
    let mut stack = Vec::new();
    for (id, style) in &raw_styles {
        match style.kind {
            Some(StyleKind::Paragraph) => {
                let mut hit_limit = false;
                let (style_run, _) = resolve_style_run_props(
                    id.as_str(),
                    StyleKind::Paragraph,
                    &raw_styles,
                    &mut paragraph_run_cache,
                    &mut stack,
                    0,
                    &mut hit_limit,
                );
                let mut merged_run = styles.doc_defaults_run.clone();
                merged_run.overlay(&style_run);
                if merged_run != styles.doc_defaults_run {
                    styles.paragraph_run.insert(id.clone(), merged_run);
                }

                let mut hit_limit = false;
                let (style_para, _) = resolve_style_paragraph_props(
                    id.as_str(),
                    &raw_styles,
                    &mut paragraph_props_cache,
                    &mut stack,
                    0,
                    &mut hit_limit,
                );
                let mut merged_para = styles.doc_defaults_paragraph.clone();
                merged_para.overlay(&style_para);
                if merged_para != styles.doc_defaults_paragraph {
                    styles.paragraph.insert(id.clone(), merged_para);
                }
            }
            Some(StyleKind::Character) => {
                let mut hit_limit = false;
                let (props, _) = resolve_style_run_props(
                    id.as_str(),
                    StyleKind::Character,
                    &raw_styles,
                    &mut character_run_cache,
                    &mut stack,
                    0,
                    &mut hit_limit,
                );
                if props != RunProps::default() {
                    styles.character_run.insert(id.clone(), props);
                }
            }
            Some(StyleKind::Table) => {
                let mut hit_limit = false;
                let (props, _) = resolve_style_table_row_props(
                    id.as_str(),
                    &raw_styles,
                    &mut table_row_cache,
                    &mut stack,
                    0,
                    &mut hit_limit,
                );
                if props.has_any() {
                    styles.table_row.insert(id.clone(), props);
                }
                let mut hit_limit = false;
                let (cell_props, _) = resolve_style_table_cell_props(
                    id.as_str(),
                    &raw_styles,
                    &mut table_cell_cache,
                    &mut stack,
                    0,
                    &mut hit_limit,
                );
                if !cell_props.is_empty() {
                    styles.table_cell.insert(id.clone(), cell_props);
                }
                let mut hit_limit = false;
                if let (Some(borders), _) = resolve_style_table_borders(
                    id.as_str(),
                    &raw_styles,
                    &mut table_borders_cache,
                    &mut stack,
                    0,
                    &mut hit_limit,
                ) {
                    styles.table_borders.insert(id.clone(), borders);
                }
                let mut hit_limit = false;
                let (geometry, _) = resolve_style_table_geometry(
                    id.as_str(),
                    &raw_styles,
                    &mut table_geometry_cache,
                    &mut stack,
                    0,
                    &mut hit_limit,
                );
                if !geometry.is_empty() {
                    styles.table_geometry.insert(id.clone(), geometry);
                }
            }
            None => {}
        }
    }
    Ok(styles)
}

#[derive(Debug, Default)]
struct RawStyle {
    id: String,
    kind: Option<StyleKind>,
    name: String,
    based_on: Option<String>,
    table_cell_props: Option<Box<TableStyleCellProps>>,
    table_borders: Option<super::body::TableBorderTuple>,
    whole_table_borders: Option<super::body::TableBorderTuple>,
    table_geometry: super::body::TableStyleGeometry,
    whole_table_geometry: super::body::TableStyleGeometry,
    outline: Option<u8>,
    run_props: RunProps,
    paragraph_props: ParagraphProps,
    table_row_props: Option<Box<TableRowStyleProps>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StyleKind {
    Paragraph,
    Character,
    Table,
}

impl StyleKind {
    fn from_attr(value: Option<&str>) -> Option<Self> {
        match value {
            None | Some("paragraph") => Some(Self::Paragraph),
            Some("character") => Some(Self::Character),
            Some("table") => Some(Self::Table),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct TableRowProps {
    cant_split: Option<bool>,
    height: Option<Option<TableRowHeightHint>>,
}

impl TableRowProps {
    fn has_any(self) -> bool {
        self.cant_split.is_some() || self.height.is_some()
    }

    fn overlay(&mut self, other: Self) {
        if other.cant_split.is_some() {
            self.cant_split = other.cant_split;
        }
        if other.height.is_some() {
            self.height = other.height;
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct TableRowStyleProps {
    direct: TableRowProps,
    whole_table: TableRowProps,
    band1_horizontal: TableRowProps,
    band2_horizontal: TableRowProps,
    band1_vertical: TableRowProps,
    band2_vertical: TableRowProps,
    first_column: TableRowProps,
    last_column: TableRowProps,
    first_row: TableRowProps,
    last_row: TableRowProps,
    north_west: TableRowProps,
    north_east: TableRowProps,
    south_west: TableRowProps,
    south_east: TableRowProps,
    row_band_size: Option<u8>,
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct TableStyleCellProps {
    direct: TableStyleCellPresentation,
    whole_table: TableStyleCellPresentation,
    band1_horizontal: TableStyleCellPresentation,
    band2_horizontal: TableStyleCellPresentation,
    band1_vertical: TableStyleCellPresentation,
    band2_vertical: TableStyleCellPresentation,
    first_column: TableStyleCellPresentation,
    last_column: TableStyleCellPresentation,
    first_row: TableStyleCellPresentation,
    last_row: TableStyleCellPresentation,
    north_west: TableStyleCellPresentation,
    north_east: TableStyleCellPresentation,
    south_west: TableStyleCellPresentation,
    south_east: TableStyleCellPresentation,
    col_band_size: Option<u8>,
}

impl TableStyleCellProps {
    fn overlay(&mut self, other: Self) {
        self.direct.overlay(other.direct);
        self.whole_table.overlay(other.whole_table);
        self.band1_horizontal.overlay(other.band1_horizontal);
        self.band2_horizontal.overlay(other.band2_horizontal);
        self.band1_vertical.overlay(other.band1_vertical);
        self.band2_vertical.overlay(other.band2_vertical);
        self.first_column.overlay(other.first_column);
        self.last_column.overlay(other.last_column);
        self.first_row.overlay(other.first_row);
        self.last_row.overlay(other.last_row);
        self.north_west.overlay(other.north_west);
        self.north_east.overlay(other.north_east);
        self.south_west.overlay(other.south_west);
        self.south_east.overlay(other.south_east);
        if other.col_band_size.is_some() {
            self.col_band_size = other.col_band_size;
        }
    }

    fn region_mut(&mut self, region: TableStyleRegion) -> &mut TableStyleCellPresentation {
        match region {
            TableStyleRegion::WholeTable => &mut self.whole_table,
            TableStyleRegion::Band1Horizontal => &mut self.band1_horizontal,
            TableStyleRegion::Band2Horizontal => &mut self.band2_horizontal,
            TableStyleRegion::Band1Vertical => &mut self.band1_vertical,
            TableStyleRegion::Band2Vertical => &mut self.band2_vertical,
            TableStyleRegion::FirstColumn => &mut self.first_column,
            TableStyleRegion::LastColumn => &mut self.last_column,
            TableStyleRegion::FirstRow => &mut self.first_row,
            TableStyleRegion::LastRow => &mut self.last_row,
            TableStyleRegion::NorthWest => &mut self.north_west,
            TableStyleRegion::NorthEast => &mut self.north_east,
            TableStyleRegion::SouthWest => &mut self.south_west,
            TableStyleRegion::SouthEast => &mut self.south_east,
        }
    }

    pub(crate) fn presentation_for_regions(
        self,
        regions: TableCellStyleRegions,
    ) -> TableStyleCellPresentation {
        let mut presentation = TableStyleCellPresentation::default();
        presentation.overlay(self.direct);
        presentation.overlay(self.whole_table);
        // MS-OI29500 2.1.252: later matching regions override earlier ones.
        if regions.band1_horizontal {
            presentation.overlay(self.band1_horizontal);
        }
        if regions.band2_horizontal {
            presentation.overlay(self.band2_horizontal);
        }
        if regions.band1_vertical {
            presentation.overlay(self.band1_vertical);
        }
        if regions.band2_vertical {
            presentation.overlay(self.band2_vertical);
        }
        if regions.first_column {
            presentation.overlay(self.first_column);
        }
        if regions.last_column {
            presentation.overlay(self.last_column);
        }
        if regions.first_row {
            presentation.overlay(self.first_row);
        }
        if regions.last_row {
            presentation.overlay(self.last_row);
        }
        if regions.north_west {
            presentation.overlay(self.north_west);
        }
        if regions.north_east {
            presentation.overlay(self.north_east);
        }
        if regions.south_west {
            presentation.overlay(self.south_west);
        }
        if regions.south_east {
            presentation.overlay(self.south_east);
        }
        presentation
    }

    fn is_empty(self) -> bool {
        self.direct.is_empty()
            && self.whole_table.is_empty()
            && self.band1_horizontal.is_empty()
            && self.band2_horizontal.is_empty()
            && self.band1_vertical.is_empty()
            && self.band2_vertical.is_empty()
            && self.first_column.is_empty()
            && self.last_column.is_empty()
            && self.first_row.is_empty()
            && self.last_row.is_empty()
            && self.north_west.is_empty()
            && self.north_east.is_empty()
            && self.south_west.is_empty()
            && self.south_east.is_empty()
            && self.col_band_size.is_none()
    }
}

impl TableRowStyleProps {
    fn has_any(self) -> bool {
        self.direct.has_any()
            || self.whole_table.has_any()
            || self.band1_horizontal.has_any()
            || self.band2_horizontal.has_any()
            || self.band1_vertical.has_any()
            || self.band2_vertical.has_any()
            || self.first_column.has_any()
            || self.last_column.has_any()
            || self.first_row.has_any()
            || self.last_row.has_any()
            || self.north_west.has_any()
            || self.north_east.has_any()
            || self.south_west.has_any()
            || self.south_east.has_any()
            || self.row_band_size.is_some()
    }

    fn overlay(&mut self, other: Self) {
        self.direct.overlay(other.direct);
        self.whole_table.overlay(other.whole_table);
        self.band1_horizontal.overlay(other.band1_horizontal);
        self.band2_horizontal.overlay(other.band2_horizontal);
        self.band1_vertical.overlay(other.band1_vertical);
        self.band2_vertical.overlay(other.band2_vertical);
        self.first_column.overlay(other.first_column);
        self.last_column.overlay(other.last_column);
        self.first_row.overlay(other.first_row);
        self.last_row.overlay(other.last_row);
        self.north_west.overlay(other.north_west);
        self.north_east.overlay(other.north_east);
        self.south_west.overlay(other.south_west);
        self.south_east.overlay(other.south_east);
        if other.row_band_size.is_some() {
            self.row_band_size = other.row_band_size;
        }
    }

    fn region_mut(&mut self, region: TableStyleRegion) -> Option<&mut TableRowProps> {
        match region {
            TableStyleRegion::WholeTable => Some(&mut self.whole_table),
            TableStyleRegion::Band1Horizontal => Some(&mut self.band1_horizontal),
            TableStyleRegion::Band2Horizontal => Some(&mut self.band2_horizontal),
            TableStyleRegion::Band1Vertical => Some(&mut self.band1_vertical),
            TableStyleRegion::Band2Vertical => Some(&mut self.band2_vertical),
            TableStyleRegion::FirstColumn => Some(&mut self.first_column),
            TableStyleRegion::LastColumn => Some(&mut self.last_column),
            TableStyleRegion::FirstRow => Some(&mut self.first_row),
            TableStyleRegion::LastRow => Some(&mut self.last_row),
            TableStyleRegion::NorthWest => Some(&mut self.north_west),
            TableStyleRegion::NorthEast => Some(&mut self.north_east),
            TableStyleRegion::SouthWest => Some(&mut self.south_west),
            TableStyleRegion::SouthEast => Some(&mut self.south_east),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum TableStyleRegion {
    WholeTable,
    Band1Horizontal,
    Band2Horizontal,
    Band1Vertical,
    Band2Vertical,
    FirstColumn,
    LastColumn,
    FirstRow,
    LastRow,
    NorthWest,
    NorthEast,
    SouthWest,
    SouthEast,
}

impl TableStyleRegion {
    fn from_attr(value: Option<&str>) -> Option<Self> {
        match value {
            Some("wholeTable") => Some(Self::WholeTable),
            Some("band1Horz") => Some(Self::Band1Horizontal),
            Some("band2Horz") => Some(Self::Band2Horizontal),
            Some("band1Vert") => Some(Self::Band1Vertical),
            Some("band2Vert") => Some(Self::Band2Vertical),
            Some("firstCol") => Some(Self::FirstColumn),
            Some("lastCol") => Some(Self::LastColumn),
            Some("firstRow") => Some(Self::FirstRow),
            Some("lastRow") => Some(Self::LastRow),
            Some("nwCell") => Some(Self::NorthWest),
            Some("neCell") => Some(Self::NorthEast),
            Some("swCell") => Some(Self::SouthWest),
            Some("seCell") => Some(Self::SouthEast),
            _ => None,
        }
    }
}

fn overlay_cant_split(value: &mut Option<bool>, props: TableRowProps) {
    if props.cant_split.is_some() {
        *value = props.cant_split;
    }
}

fn overlay_row_height(value: &mut Option<Option<TableRowHeightHint>>, props: TableRowProps) {
    if props.height.is_some() {
        *value = props.height;
    }
}

#[inline(never)]
pub(crate) fn parse_tr_height(e: &BytesStart<'_>) -> Option<Option<TableRowHeightHint>> {
    let h_rule = attr_local_trimmed(e, b"hRule");
    let val = attr_u32(e, b"val");
    match h_rule.as_deref() {
        Some("auto") => Some(None),
        Some("exact") => Some(val.filter(|v| *v > 0).map(|twips| TableRowHeightHint {
            twips,
            rule: TableRowHeightRule::Exact,
        })),
        Some("atLeast") => Some(val.filter(|v| *v > 0).map(|twips| TableRowHeightHint {
            twips,
            rule: TableRowHeightRule::AtLeast,
        })),
        None => val.map(|twips| {
            (twips > 0).then_some(TableRowHeightHint {
                twips,
                rule: TableRowHeightRule::AtLeast,
            })
        }),
        Some(_) => None,
    }
}

fn resolve_style_run_props<'a>(
    id: &'a str,
    kind: StyleKind,
    raw_styles: &'a HashMap<String, RawStyle>,
    cache: &mut HashMap<&'a str, (RunProps, usize)>,
    stack: &mut Vec<&'a str>,
    depth: usize,
    hit_limit: &mut bool,
) -> (RunProps, usize) {
    if let Some((props, chain_len)) = cache.get(id) {
        if depth + *chain_len <= STYLE_CHAIN_LIMIT {
            return (props.clone(), *chain_len);
        }
    }
    if depth >= STYLE_CHAIN_LIMIT || stack.contains(&id) {
        *hit_limit = true;
        return (RunProps::default(), 0);
    }
    let Some(style) = raw_styles.get(id).filter(|style| style.kind == Some(kind)) else {
        return (RunProps::default(), 0);
    };

    stack.push(id);
    let mut sub_hit_limit = false;
    let (mut props, base_len) = style
        .based_on
        .as_deref()
        .map(|base| {
            resolve_style_run_props(
                base,
                kind,
                raw_styles,
                cache,
                stack,
                depth + 1,
                &mut sub_hit_limit,
            )
        })
        .unwrap_or_else(|| (RunProps::default(), 0));
    props.overlay(&style.run_props);
    stack.pop();

    let chain_len = base_len + 1;
    if sub_hit_limit {
        *hit_limit = true;
    } else {
        cache.insert(style.id.as_str(), (props.clone(), chain_len));
    }
    (props, chain_len)
}

fn resolve_style_paragraph_props<'a>(
    id: &'a str,
    raw_styles: &'a HashMap<String, RawStyle>,
    cache: &mut HashMap<&'a str, (ParagraphProps, usize)>,
    stack: &mut Vec<&'a str>,
    depth: usize,
    hit_limit: &mut bool,
) -> (ParagraphProps, usize) {
    if let Some((props, chain_len)) = cache.get(id) {
        if depth + *chain_len <= STYLE_CHAIN_LIMIT {
            return (props.clone(), *chain_len);
        }
    }
    if depth >= STYLE_CHAIN_LIMIT || stack.contains(&id) {
        *hit_limit = true;
        return (ParagraphProps::default(), 0);
    }
    let Some(style) = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Paragraph))
    else {
        return (ParagraphProps::default(), 0);
    };

    stack.push(id);
    let mut sub_hit_limit = false;
    let (mut props, base_len) = style
        .based_on
        .as_deref()
        .map(|base| {
            resolve_style_paragraph_props(
                base,
                raw_styles,
                cache,
                stack,
                depth + 1,
                &mut sub_hit_limit,
            )
        })
        .unwrap_or_else(|| (ParagraphProps::default(), 0));
    props.overlay(&style.paragraph_props);
    stack.pop();

    let chain_len = base_len + 1;
    if sub_hit_limit {
        *hit_limit = true;
    } else {
        cache.insert(style.id.as_str(), (props.clone(), chain_len));
    }
    (props, chain_len)
}

fn resolve_style_table_row_props<'a>(
    id: &'a str,
    raw_styles: &'a HashMap<String, RawStyle>,
    cache: &mut HashMap<&'a str, (TableRowStyleProps, usize)>,
    stack: &mut Vec<&'a str>,
    depth: usize,
    hit_limit: &mut bool,
) -> (TableRowStyleProps, usize) {
    if let Some(&(props, chain_len)) = cache.get(id) {
        if depth + chain_len <= STYLE_CHAIN_LIMIT {
            return (props, chain_len);
        }
    }
    if depth >= STYLE_CHAIN_LIMIT || stack.contains(&id) {
        *hit_limit = true;
        return (TableRowStyleProps::default(), 0);
    }
    let Some(style) = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Table))
    else {
        return (TableRowStyleProps::default(), 0);
    };

    stack.push(id);
    let mut sub_hit_limit = false;
    let (mut props, base_len) = style
        .based_on
        .as_deref()
        .map(|base| {
            resolve_style_table_row_props(
                base,
                raw_styles,
                cache,
                stack,
                depth + 1,
                &mut sub_hit_limit,
            )
        })
        .unwrap_or_else(|| (TableRowStyleProps::default(), 0));
    if let Some(trp) = style.table_row_props.as_deref() {
        props.overlay(*trp);
    }
    stack.pop();

    let chain_len = base_len + 1;
    if sub_hit_limit {
        *hit_limit = true;
    } else {
        cache.insert(style.id.as_str(), (props, chain_len));
    }
    (props, chain_len)
}

fn resolve_style_table_cell_props<'a>(
    id: &'a str,
    raw_styles: &'a HashMap<String, RawStyle>,
    cache: &mut HashMap<&'a str, (TableStyleCellProps, usize)>,
    stack: &mut Vec<&'a str>,
    depth: usize,
    hit_limit: &mut bool,
) -> (TableStyleCellProps, usize) {
    if let Some(&(props, chain_len)) = cache.get(id) {
        if depth + chain_len <= STYLE_CHAIN_LIMIT {
            return (props, chain_len);
        }
    }
    if depth >= STYLE_CHAIN_LIMIT || stack.contains(&id) {
        *hit_limit = true;
        return (TableStyleCellProps::default(), 0);
    }
    let Some(style) = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Table))
    else {
        return (TableStyleCellProps::default(), 0);
    };
    stack.push(id);
    let mut sub_hit_limit = false;
    let (mut props, base_len) = style
        .based_on
        .as_deref()
        .map(|base| {
            resolve_style_table_cell_props(
                base,
                raw_styles,
                cache,
                stack,
                depth + 1,
                &mut sub_hit_limit,
            )
        })
        .unwrap_or_else(|| (TableStyleCellProps::default(), 0));
    if let Some(tcp) = style.table_cell_props.as_deref() {
        props.overlay(*tcp);
    }
    stack.pop();

    let chain_len = base_len + 1;
    if sub_hit_limit {
        *hit_limit = true;
    } else {
        cache.insert(style.id.as_str(), (props, chain_len));
    }
    (props, chain_len)
}

fn resolve_style_table_borders<'a>(
    id: &'a str,
    raw_styles: &'a HashMap<String, RawStyle>,
    cache: &mut HashMap<&'a str, (Option<super::body::TableBorderTuple>, usize)>,
    stack: &mut Vec<&'a str>,
    depth: usize,
    hit_limit: &mut bool,
) -> (Option<super::body::TableBorderTuple>, usize) {
    if let Some(&(borders, chain_len)) = cache.get(id) {
        if depth + chain_len <= STYLE_CHAIN_LIMIT {
            return (borders, chain_len);
        }
    }
    if depth >= STYLE_CHAIN_LIMIT || stack.contains(&id) {
        *hit_limit = true;
        return (None, 0);
    }
    let Some(style) = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Table))
    else {
        return (None, 0);
    };
    stack.push(id);
    let mut sub_hit_limit = false;
    let (mut borders, base_len) = style
        .based_on
        .as_deref()
        .map(|base| {
            resolve_style_table_borders(
                base,
                raw_styles,
                cache,
                stack,
                depth + 1,
                &mut sub_hit_limit,
            )
        })
        .unwrap_or((None, 0));
    if style.table_borders.is_some() {
        borders = style.table_borders;
    }
    if style.whole_table_borders.is_some() {
        borders = style.whole_table_borders;
    }
    stack.pop();

    let chain_len = base_len + 1;
    if sub_hit_limit {
        *hit_limit = true;
    } else {
        cache.insert(style.id.as_str(), (borders, chain_len));
    }
    (borders, chain_len)
}

fn resolve_style_table_geometry<'a>(
    id: &'a str,
    raw_styles: &'a HashMap<String, RawStyle>,
    cache: &mut HashMap<&'a str, (super::body::TableStyleGeometry, usize)>,
    stack: &mut Vec<&'a str>,
    depth: usize,
    hit_limit: &mut bool,
) -> (super::body::TableStyleGeometry, usize) {
    if let Some(&(geometry, chain_len)) = cache.get(id) {
        if depth + chain_len <= STYLE_CHAIN_LIMIT {
            return (geometry, chain_len);
        }
    }
    if depth >= STYLE_CHAIN_LIMIT || stack.contains(&id) {
        *hit_limit = true;
        return (super::body::TableStyleGeometry::default(), 0);
    }
    let Some(style) = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Table))
    else {
        return (super::body::TableStyleGeometry::default(), 0);
    };
    stack.push(id);
    let mut sub_hit_limit = false;
    let (mut geometry, base_len) = style
        .based_on
        .as_deref()
        .map(|base| {
            resolve_style_table_geometry(
                base,
                raw_styles,
                cache,
                stack,
                depth + 1,
                &mut sub_hit_limit,
            )
        })
        .unwrap_or_else(|| (super::body::TableStyleGeometry::default(), 0));
    geometry.overlay(style.table_geometry);
    geometry.overlay(style.whole_table_geometry);
    stack.pop();

    let chain_len = base_len + 1;
    if sub_hit_limit {
        *hit_limit = true;
    } else {
        cache.insert(style.id.as_str(), (geometry, chain_len));
    }
    (geometry, chain_len)
}

#[derive(Default)]
struct StyleTableProperties {
    margins: super::body::CellMarginSpec,
    borders: Option<super::body::TableBorderTuple>,
    geometry: super::body::TableStyleGeometry,
    row_band_size: Option<u8>,
    col_band_size: Option<u8>,
}

impl StyleTableProperties {
    fn overlay(&mut self, other: Self) {
        self.margins.overlay(other.margins);
        if other.borders.is_some() {
            self.borders = other.borders;
        }
        self.geometry.overlay(other.geometry);
        if other.row_band_size.is_some() {
            self.row_band_size = other.row_band_size;
        }
        if other.col_band_size.is_some() {
            self.col_band_size = other.col_band_size;
        }
    }

    fn record_leaf(&mut self, e: &BytesStart<'_>) {
        match local(e.name().as_ref()) {
            b"tblW" | b"tblInd" | b"jc" | b"tblLayout" | b"bidiVisual" => {
                self.geometry.record(e);
            }
            b"tblStyleRowBandSize" => {
                if let Some(size) = attr_u8(e, b"val").filter(|size| *size <= 3) {
                    self.row_band_size = Some(size);
                }
            }
            b"tblStyleColBandSize" => {
                if let Some(size) = attr_u8(e, b"val").filter(|size| *size <= 3) {
                    self.col_band_size = Some(size);
                }
            }
            _ => {}
        }
    }
}

fn read_style_table_properties(
    r: &mut StylesXmlReader<'_>,
    end: &[u8],
    depth: usize,
) -> StyleTableProperties {
    if depth >= STYLE_CHAIN_LIMIT {
        r.skip_subtree();
        return StyleTableProperties::default();
    }
    let mut values = StyleTableProperties::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblPrChange" => {
                r.skip_subtree();
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_style_table_properties_alternate_content(r, depth + 1) {
                    values.overlay(value);
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                let elem_start = r.last_event_start;
                values.margins.overlay(super::body::read_cell_margins(
                    &mut r.reader,
                    b"tblCellMar",
                    depth as u32 + 1,
                ));
                let elem_end = r.buffer_position();
                r.validate_consumed_subtree(elem_start, elem_end);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblBorders" => {
                let elem_start = r.last_event_start;
                values.borders = Some(super::body::read_tbl_borders(
                    &mut r.reader,
                    depth as u32 + 1,
                ));
                let elem_end = r.buffer_position();
                r.validate_consumed_subtree(elem_start, elem_end);
            }
            Ok(Event::Start(e))
                if matches!(
                    local(e.name().as_ref()),
                    b"tblW"
                        | b"tblInd"
                        | b"jc"
                        | b"tblLayout"
                        | b"bidiVisual"
                        | b"tblStyleRowBandSize"
                        | b"tblStyleColBandSize"
                ) =>
            {
                values.record_leaf(&e);
                r.skip_subtree();
            }
            Ok(Event::Empty(e))
                if matches!(
                    local(e.name().as_ref()),
                    b"tblW"
                        | b"tblInd"
                        | b"jc"
                        | b"tblLayout"
                        | b"bidiVisual"
                        | b"tblStyleRowBandSize"
                        | b"tblStyleColBandSize"
                ) =>
            {
                values.record_leaf(&e);
            }
            Ok(Event::Start(_)) => r.skip_subtree(),
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    values
}

fn read_style_table_properties_alternate_content(
    r: &mut StylesXmlReader<'_>,
    depth: usize,
) -> Option<StyleTableProperties> {
    if depth >= STYLE_CHAIN_LIMIT {
        r.skip_subtree();
        return None;
    }
    let mut took = false;
    let mut values = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        values = Some(read_style_table_properties(r, name, depth + 1));
                    }
                    _ => r.skip_subtree(),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
                values = Some(StyleTableProperties::default());
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    values
}

fn read_conditional_cell_presentation(
    r: &mut StylesXmlReader<'_>,
    end: &[u8],
    depth: usize,
) -> TableStyleCellPresentation {
    if depth >= STYLE_CHAIN_LIMIT {
        r.skip_subtree();
        return TableStyleCellPresentation::default();
    }
    let mut presentation = TableStyleCellPresentation::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tcPrChange" => {
                r.skip_subtree();
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tcMar" => {
                let elem_start = r.last_event_start;
                presentation.margins.overlay(super::body::read_cell_margins(
                    &mut r.reader,
                    b"tcMar",
                    depth as u32 + 1,
                ));
                let elem_end = r.buffer_position();
                r.validate_consumed_subtree(elem_start, elem_end);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) =
                    read_conditional_cell_presentation_alternate_content(r, depth + 1)
                {
                    presentation.overlay(value);
                }
            }
            Ok(Event::Start(e))
                if matches!(local(e.name().as_ref()), b"shd" | b"vAlign" | b"tcW") =>
            {
                presentation.defaults.record(&e);
                r.skip_subtree();
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"shd" | b"vAlign" | b"tcW") =>
            {
                presentation.defaults.record(&e);
            }
            Ok(Event::Start(_)) => r.skip_subtree(),
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    presentation
}

fn read_conditional_cell_presentation_alternate_content(
    r: &mut StylesXmlReader<'_>,
    depth: usize,
) -> Option<TableStyleCellPresentation> {
    if depth >= STYLE_CHAIN_LIMIT {
        r.skip_subtree();
        return None;
    }
    let mut took = false;
    let mut presentation = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        presentation = Some(read_conditional_cell_presentation(r, name, depth + 1));
                    }
                    _ => r.skip_subtree(),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
                presentation = Some(TableStyleCellPresentation::default());
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    presentation
}

#[derive(Default)]
struct ConditionalTableRegion {
    row: TableRowProps,
    presentation: TableStyleCellPresentation,
    borders: Option<super::body::TableBorderTuple>,
    geometry: super::body::TableStyleGeometry,
}

impl ConditionalTableRegion {
    fn overlay(&mut self, other: Self) {
        self.row.overlay(other.row);
        self.presentation.overlay(other.presentation);
        if other.borders.is_some() {
            self.borders = other.borders;
        }
        self.geometry.overlay(other.geometry);
    }
}

fn read_conditional_table_region(
    r: &mut StylesXmlReader<'_>,
    end: &[u8],
    depth: usize,
) -> ConditionalTableRegion {
    if depth >= STYLE_CHAIN_LIMIT {
        r.skip_subtree();
        return ConditionalTableRegion::default();
    }
    let mut values = ConditionalTableRegion::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"trPr" => {
                values.row.overlay(read_table_row_props(r, b"trPr"));
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                let elem_start = r.last_event_start;
                values
                    .presentation
                    .margins
                    .overlay(super::body::read_cell_margins(
                        &mut r.reader,
                        b"tblCellMar",
                        depth as u32 + 1,
                    ));
                let elem_end = r.buffer_position();
                r.validate_consumed_subtree(elem_start, elem_end);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblBorders" => {
                let elem_start = r.last_event_start;
                values.borders = Some(super::body::read_tbl_borders(
                    &mut r.reader,
                    depth as u32 + 1,
                ));
                let elem_end = r.buffer_position();
                r.validate_consumed_subtree(elem_start, elem_end);
            }
            Ok(Event::Start(e))
                if matches!(
                    local(e.name().as_ref()),
                    b"tblW" | b"tblInd" | b"jc" | b"tblLayout" | b"bidiVisual"
                ) =>
            {
                values.geometry.record(&e);
                r.skip_subtree();
            }
            Ok(Event::Empty(e))
                if matches!(
                    local(e.name().as_ref()),
                    b"tblW" | b"tblInd" | b"jc" | b"tblLayout" | b"bidiVisual"
                ) =>
            {
                values.geometry.record(&e);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tcPr" => {
                values
                    .presentation
                    .overlay(read_conditional_cell_presentation(r, b"tcPr", depth + 1));
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_conditional_table_region_alternate_content(r, depth + 1) {
                    values.overlay(value);
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblPr" => {
                values.overlay(read_conditional_table_region(r, b"tblPr", depth + 1));
            }
            Ok(Event::Start(_)) => r.skip_subtree(),
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    values
}

fn read_conditional_table_region_alternate_content(
    r: &mut StylesXmlReader<'_>,
    depth: usize,
) -> Option<ConditionalTableRegion> {
    if depth >= STYLE_CHAIN_LIMIT {
        r.skip_subtree();
        return None;
    }
    let mut took = false;
    let mut values = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        values = Some(read_conditional_table_region(r, name, depth + 1));
                    }
                    _ => r.skip_subtree(),
                }
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") && !took =>
            {
                took = true;
                values = Some(ConditionalTableRegion::default());
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    values
}

fn read_table_row_props(r: &mut StylesXmlReader<'_>, end: &[u8]) -> TableRowProps {
    let mut props = TableRowProps::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"trPrChange" => {
                r.skip_subtree();
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_table_row_props_alternate_content(r) {
                    props.overlay(value);
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"cantSplit" =>
            {
                props.cant_split = Some(attr_toggle(&e, b"val"));
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"trHeight" =>
            {
                if let Some(height) = parse_tr_height(&e) {
                    props.height = Some(height);
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

fn read_table_row_props_alternate_content(r: &mut StylesXmlReader<'_>) -> Option<TableRowProps> {
    let mut took = false;
    let mut props = None;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        props = Some(read_table_row_props(r, name));
                    }
                    _ => r.skip_subtree(),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

fn read_run_props(r: &mut StylesXmlReader<'_>, end: &[u8]) -> RunProps {
    let mut props = RunProps::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"rPrChange" => {
                r.skip_subtree();
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_run_props_alternate_content(r, &mut props);
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => apply_run_props_child(&mut props, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

fn read_run_props_alternate_content(r: &mut StylesXmlReader<'_>, props: &mut RunProps) {
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"Choice" | b"Fallback" if !took => {
                        took = true;
                        read_run_props_alternate_content_branch(r, props, name);
                    }
                    _ => r.skip_subtree(),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_run_props_alternate_content_branch(
    r: &mut StylesXmlReader<'_>,
    props: &mut RunProps,
    branch: &[u8],
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"rPrChange" => {
                r.skip_subtree();
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                read_run_props_alternate_content(r, props);
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e)) => apply_run_props_child(props, &e),
            Ok(Event::End(e)) if local(e.name().as_ref()) == branch => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests;
