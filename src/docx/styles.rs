//! `.docx` style sheet (`word/styles.xml`) → paragraph-style heading levels,
//! display names, and inherited run defaults, the OOXML analogue of the `.doc`
//! STSH resolver (`stsh.rs`).
//!
//! A heading level is derived from the `w:styleId` (`Heading1`…), the localized
//! `w:name` (`heading 1` / `제목 1`), or the style's own `w:outlineLvl` — reusing
//! [`crate::stsh::heading_from_name`] so both backends recognize the same names.

use std::collections::HashMap;

use quick_xml::events::{BytesDecl, BytesStart, Event};
use quick_xml::Reader;

use super::xml_text::{
    resolve_reference, skip_alternate_content_branch, skip_subtree, AlternateContentBranchState,
};
use super::{
    attr_local, attr_local_trimmed, attr_u16, attr_u8, local, parse_rgb_hex_color, toggle_on,
};
use crate::model::{
    CharProps, Color, Indent, LineSpacingHint, Spacing, TabAlignment, TabLeader, TabStop,
    VertAlign, MAX_TAB_STOPS,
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

    pub(crate) fn resolved_run_props(
        &self,
        paragraph_style_id: Option<&str>,
        character_style_id: Option<&str>,
    ) -> RunProps {
        let mut props = self.doc_defaults_run.clone();
        let paragraph_style_id = paragraph_style_id.or(self.default_paragraph_style.as_deref());
        if let Some(style_id) = paragraph_style_id {
            if let Some(style_props) = self.paragraph_run.get(style_id) {
                props.overlay(style_props);
            }
        }
        if let Some(style_id) = character_style_id {
            if let Some(style_props) = self.character_run.get(style_id) {
                props.overlay(style_props);
            }
        }
        props
    }

    pub(crate) fn paragraph_props(&self, style_id: Option<&str>) -> ParagraphProps {
        let mut props = self.doc_defaults_paragraph.clone();
        let style_id = style_id.or(self.default_paragraph_style.as_deref());
        if let Some(style_id) = style_id {
            if let Some(style_props) = self.paragraph.get(style_id) {
                props.overlay(style_props);
            }
        }
        props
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

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ParagraphProps {
    pub(crate) bidi: Option<bool>,
    pub(crate) keep_next: Option<bool>,
    pub(crate) keep_lines: Option<bool>,
    pub(crate) widow_control: Option<bool>,
    pub(crate) jc: Option<String>,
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
            self.jc = other.jc.clone();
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

fn twips_attr(e: &BytesStart<'_>, name: &[u8]) -> Option<f32> {
    attr_local(e, name)
        .and_then(|value| value.trim().parse::<f32>().ok())
        .filter(|value| value.is_finite())
        .map(|value| value / 20.0)
}

fn nonnegative_twips(value: Option<String>) -> CascadedValue<f32> {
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

fn positive_integer(value: Option<String>) -> CascadedValue<f32> {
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

fn relative_unit(value: Option<String>) -> CascadedValue<RelativeUnitValue> {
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

fn on_off_attribute(value: Option<String>) -> CascadedValue<bool> {
    let Some(value) = value else {
        return CascadedValue::Inherit;
    };
    strict_on_off(&value)
        .map(CascadedValue::Value)
        .unwrap_or(CascadedValue::Suppress)
}

fn on_off_element(e: &BytesStart<'_>) -> CascadedValue<bool> {
    attr_local(e, b"val").map_or(CascadedValue::Value(true), |value| {
        strict_on_off(&value)
            .map(CascadedValue::Value)
            .unwrap_or(CascadedValue::Suppress)
    })
}

fn line_rule(value: Option<String>) -> CascadedValue<ParagraphLineRule> {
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
    props
        .before_pt
        .overlay(nonnegative_twips(attr_local(e, b"before")));
    props
        .before_lines
        .overlay(relative_unit(attr_local(e, b"beforeLines")));
    props
        .before_auto
        .overlay(on_off_attribute(attr_local(e, b"beforeAutospacing")));
    props
        .after_pt
        .overlay(nonnegative_twips(attr_local(e, b"after")));
    props
        .after_lines
        .overlay(relative_unit(attr_local(e, b"afterLines")));
    props
        .after_auto
        .overlay(on_off_attribute(attr_local(e, b"afterAutospacing")));
    let line = attr_local(e, b"line");
    let line_rule_value = attr_local(e, b"lineRule");
    props.line.overlay(positive_integer(line.clone()));
    if line_rule_value.is_some() {
        props.line_rule.overlay(line_rule(line_rule_value));
    } else if line.is_some() {
        props
            .line_rule
            .overlay(CascadedValue::Value(ParagraphLineRule::Auto));
    }
}

fn paragraph_first_line_indent(props: &mut ParagraphLayoutProps, e: &BytesStart<'_>) {
    let hanging_chars = attr_local(e, b"hangingChars");
    let hanging = attr_local(e, b"hanging");
    let first_line_chars = attr_local(e, b"firstLineChars");
    let first_line = attr_local(e, b"firstLine");

    props.hanging_chars.overlay(relative_unit(hanging_chars));
    props
        .first_line_chars
        .overlay(relative_unit(first_line_chars));
    if hanging.is_some() {
        props.first_line_pt = CascadedValue::Suppress;
        props.hanging_pt = nonnegative_twips(hanging);
    } else if first_line.is_some() {
        props.first_line_pt = nonnegative_twips(first_line);
        props.hanging_pt = CascadedValue::Suppress;
    }
}

fn paragraph_shading(e: &BytesStart<'_>) -> CascadedValue<Color> {
    let unsupported_theme = [b"themeFill".as_slice(), b"themeFillTint", b"themeFillShade"]
        .into_iter()
        .any(|name| attr_local(e, name).is_some());
    let supported_pattern = attr_local(e, b"val")
        .as_deref()
        .is_none_or(|value| value.trim() == "clear");
    if unsupported_theme || !supported_pattern {
        return CascadedValue::Suppress;
    }
    attr_local(e, b"fill")
        .and_then(|value| parse_rgb_hex_color(&value))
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
    let position_pt = twips_attr(e, b"pos").filter(|position| *position >= 0.0)?;
    let alignment = match attr_local_trimmed(e, b"val").as_deref() {
        None | Some("left") | Some("start") => TabAlignment::Left,
        Some("center") => TabAlignment::Center,
        Some("right") | Some("end") => TabAlignment::Right,
        Some("decimal") | Some("num") => TabAlignment::Decimal,
        Some("bar") => TabAlignment::Bar,
        Some("clear") => TabAlignment::Clear,
        _ => return None,
    };
    let leader = match attr_local_trimmed(e, b"leader").as_deref() {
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
    apply_paragraph_layout_child(&mut props.layout, e);
    match local(e.name().as_ref()) {
        b"bidi" => props.bidi = Some(toggle_on(attr_local(e, b"val"))),
        b"keepNext" => props.keep_next = Some(toggle_on(attr_local(e, b"val"))),
        b"keepLines" => props.keep_lines = Some(toggle_on(attr_local(e, b"val"))),
        b"widowControl" => props.widow_control = Some(toggle_on(attr_local(e, b"val"))),
        b"jc" => props.jc = attr_local_trimmed(e, b"val"),
        b"ind" => {
            props.indent_left_pt = twips_attr(e, b"left");
            props.indent_right_pt = twips_attr(e, b"right");
            props.indent_start_pt = twips_attr(e, b"start");
            props.indent_end_pt = twips_attr(e, b"end");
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
    font: Option<String>,
    font_cs: Option<String>,
    size_half_pt: Option<u16>,
    size_half_pt_cs: Option<u16>,
    color: Option<Color>,
    highlight: Option<String>,
    vert_align: Option<VertAlign>,
    small_caps: Option<bool>,
    caps: Option<bool>,
    rtl: Option<bool>,
}

impl RunProps {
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
            props.font = Some(value.clone());
        }
        if let Some(value) = self.size_half_pt {
            props.size_half_pt = Some(value);
        }
        if let Some(value) = self.color {
            props.color = Some(value);
        }
        if let Some(value) = &self.highlight {
            props.highlight = Some(value.clone());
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
                props.font = Some(value.clone());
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
        if other.font.is_some() {
            self.font = other.font.clone();
        }
        if other.font_cs.is_some() {
            self.font_cs = other.font_cs.clone();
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
        if other.highlight.is_some() {
            self.highlight = other.highlight.clone();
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

pub(crate) fn apply_run_props_child(props: &mut RunProps, e: &BytesStart<'_>) {
    match local(e.name().as_ref()) {
        b"b" => props.bold = Some(toggle_on(attr_local(e, b"val"))),
        b"bCs" => props.bold_cs = Some(toggle_on(attr_local(e, b"val"))),
        b"i" => props.italic = Some(toggle_on(attr_local(e, b"val"))),
        b"iCs" => props.italic_cs = Some(toggle_on(attr_local(e, b"val"))),
        b"strike" | b"dstrike" => props.strike = Some(toggle_on(attr_local(e, b"val"))),
        b"vanish" => props.hidden = Some(toggle_on(attr_local(e, b"val"))),
        b"u" => {
            props.underline = Some(
                attr_local(e, b"val")
                    .map(|v| v.trim() != "none")
                    .unwrap_or(true),
            )
        }
        b"smallCaps" => props.small_caps = Some(toggle_on(attr_local(e, b"val"))),
        b"caps" => props.caps = Some(toggle_on(attr_local(e, b"val"))),
        b"rtl" => props.rtl = Some(toggle_on(attr_local(e, b"val"))),
        b"rFonts" => {
            props.font =
                attr_local_trimmed(e, b"eastAsia").or_else(|| attr_local_trimmed(e, b"ascii"));
            props.font_cs = attr_local_trimmed(e, b"cs");
        }
        b"sz" => props.size_half_pt = attr_u16(e, b"val"),
        b"szCs" => props.size_half_pt_cs = attr_u16(e, b"val"),
        b"color" => props.color = attr_local(e, b"val").and_then(|v| parse_rgb_hex_color(&v)),
        b"highlight" => props.highlight = attr_local_trimmed(e, b"val"),
        b"vertAlign" => {
            props.vert_align = Some(match attr_local_trimmed(e, b"val").as_deref() {
                Some("superscript") => VertAlign::Super,
                Some("subscript") => VertAlign::Sub,
                _ => VertAlign::Baseline,
            });
        }
        _ => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ParagraphPropertyTarget {
    DocumentDefaults,
    Style,
}

fn well_formed_xml(xml: &str) -> bool {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().check_comments = true;
    let mut depth = 0usize;
    let mut root_seen = false;
    let mut root_closed = false;
    let mut declaration_seen = false;
    let mut doctype_seen = false;
    let mut prolog_content_seen = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(e)) => {
                if !valid_xml_attributes(&e) || (depth == 0 && root_seen) {
                    return false;
                }
                if depth == 0 {
                    root_seen = true;
                }
                let Some(next) = depth.checked_add(1) else {
                    return false;
                };
                depth = next;
            }
            Ok(Event::Empty(e)) => {
                if !valid_xml_attributes(&e) || (depth == 0 && root_seen) {
                    return false;
                }
                if depth == 0 {
                    root_seen = true;
                    root_closed = true;
                }
            }
            Ok(Event::End(_)) => {
                let Some(next) = depth.checked_sub(1) else {
                    return false;
                };
                depth = next;
                if depth == 0 {
                    root_closed = true;
                }
            }
            Ok(Event::Text(e)) => {
                let Ok(value) = e.decode() else {
                    return false;
                };
                if !valid_xml_chars(&value) {
                    return false;
                }
                if depth == 0 {
                    if !e.iter().all(u8::is_ascii_whitespace) {
                        return false;
                    }
                    if !root_seen {
                        prolog_content_seen = true;
                    }
                }
            }
            Ok(Event::GeneralRef(reference)) => {
                let Some(value) = resolve_reference(&reference) else {
                    return false;
                };
                if depth == 0 || !valid_xml_chars(&value) {
                    return false;
                }
            }
            Ok(Event::CData(e)) => {
                let Ok(value) = std::str::from_utf8(e.as_ref()) else {
                    return false;
                };
                if depth == 0 || !valid_xml_chars(value) {
                    return false;
                }
            }
            Ok(Event::Decl(e)) => {
                if declaration_seen
                    || root_seen
                    || depth != 0
                    || doctype_seen
                    || prolog_content_seen
                    || !valid_xml_declaration(&e)
                {
                    return false;
                }
                declaration_seen = true;
            }
            Ok(Event::DocType(_)) => {
                if doctype_seen || root_seen || depth != 0 {
                    return false;
                }
                doctype_seen = true;
                prolog_content_seen = true;
            }
            Ok(Event::Comment(_) | Event::PI(_)) if depth == 0 && !root_seen => {
                prolog_content_seen = true;
            }
            Ok(Event::Eof) => return root_seen && root_closed && depth == 0,
            Err(_) => return false,
            _ => {}
        }
    }
}

fn valid_xml_attributes(e: &BytesStart<'_>) -> bool {
    e.attributes().all(|attribute| {
        let Ok(attribute) = attribute else {
            return false;
        };
        attribute
            .decoded_and_normalized_value(quick_xml::XmlVersion::Implicit1_0, e.decoder())
            .ok()
            .is_some_and(|value| valid_xml_chars(&value))
    })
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

fn read_paragraph_tabs(r: &mut Reader<&[u8]>, props: &mut ParagraphProps) {
    let mut alternate_content_stack = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) =>
            {
                skip_subtree(r);
            }
            Ok(Event::Empty(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) => {}
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if alternate_content_stack.len() >= STYLE_CHAIN_LIMIT {
                    skip_subtree(r);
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
                skip_subtree(r);
            }
            Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"tab" && props.tab_stops.len() < MAX_TAB_STOPS =>
            {
                if let Some(tab) = tab_stop(&e) {
                    props.tab_stops.push(tab);
                }
            }
            Ok(Event::Start(e)) if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") => {}
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                alternate_content_stack.pop();
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"tabs" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

/// Parse `word/styles.xml`. Returns an empty sheet on absence/malformation —
/// headings then simply aren't detected (lists/body text are unaffected).
pub(crate) fn parse(xml: &str) -> Styles {
    if !well_formed_xml(xml) {
        return Styles::default();
    }
    let mut r = Reader::from_str(xml);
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
        match r.read_event() {
            Ok(Event::Start(e))
                if skip_alternate_content_branch(
                    &mut alternate_content_stack,
                    local(e.name().as_ref()),
                ) =>
            {
                skip_subtree(&mut r);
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
                let kind = StyleKind::from_attr(attr_local_trimmed(&e, b"type").as_deref());
                cur_style = attr_local_trimmed(&e, b"styleId").map(|id| {
                    if kind == Some(StyleKind::Paragraph)
                        && attr_local(&e, b"default")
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
                    let kind = StyleKind::from_attr(attr_local_trimmed(&e, b"type").as_deref());
                    if kind == Some(StyleKind::Paragraph)
                        && attr_local(&e, b"default")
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
                skip_subtree(&mut r);
            }
            Ok(Event::Start(e))
                if local(e.name().as_ref()) == b"pPr" && paragraph_property_target.is_some() =>
            {
                skip_subtree(&mut r);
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
                let mut num_id = None;
                let mut ilvl = 0u8;
                super::body::read_num_pr_content(&mut r, &mut num_id, &mut ilvl, b"numPr", 0);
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
                            skip_subtree(&mut r);
                        }
                    }
                    None => {}
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblPr" => {
                if let Some(style) = &mut cur_style {
                    if style.kind == Some(StyleKind::Table) {
                        let values = read_style_table_properties(&mut r, b"tblPr", 0);
                        style
                            .table_cell_props
                            .direct
                            .margins
                            .overlay(values.margins);
                        if values.borders.is_some() {
                            style.table_borders = values.borders;
                        }
                        style.table_geometry.overlay(values.geometry);
                        if values.row_band_size.is_some() {
                            style.table_row_props.row_band_size = values.row_band_size;
                        }
                        if values.col_band_size.is_some() {
                            style.table_cell_props.col_band_size = values.col_band_size;
                        }
                    } else {
                        skip_subtree(&mut r);
                    }
                } else {
                    skip_subtree(&mut r);
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblStylePr" => {
                let region =
                    TableStyleRegion::from_attr(attr_local_trimmed(&e, b"type").as_deref());
                if let (Some(style), Some(region)) = (&mut cur_style, region) {
                    if style.kind == Some(StyleKind::Table) {
                        let values = read_conditional_table_region(&mut r, b"tblStylePr", 0);
                        if let Some(row) = style.table_row_props.region_mut(region) {
                            row.overlay(values.row);
                        }
                        style
                            .table_cell_props
                            .region_mut(region)
                            .overlay(values.presentation);
                        if matches!(region, TableStyleRegion::WholeTable) {
                            if values.borders.is_some() {
                                style.whole_table_borders = values.borders;
                            }
                            style.whole_table_geometry.overlay(values.geometry);
                        }
                    } else {
                        skip_subtree(&mut r);
                    }
                } else {
                    skip_subtree(&mut r);
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"trPr" => {
                if let Some(style) = &mut cur_style {
                    if style.kind == Some(StyleKind::Table) {
                        style
                            .table_row_props
                            .direct
                            .overlay(read_table_row_props(&mut r, b"trPr"));
                    } else {
                        skip_subtree(&mut r);
                    }
                } else {
                    skip_subtree(&mut r);
                }
            }
            Ok(Event::Start(e))
                if paragraph_property_target.is_some()
                    && !paragraph_property_scope_start(local(e.name().as_ref())) =>
            {
                skip_subtree(&mut r);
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
                                skip_subtree(&mut r);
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
                                skip_subtree(&mut r);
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
                            skip_subtree(&mut r);
                        }
                    }
                    b"name" => {
                        if let Some(v) = attr_local_trimmed(&e, b"val") {
                            if let Some(style) = &mut cur_style {
                                style.name = v;
                            }
                        }
                        if is_start {
                            skip_subtree(&mut r);
                        }
                    }
                    b"basedOn" => {
                        if let Some(v) = attr_local_trimmed(&e, b"val") {
                            if let Some(style) = &mut cur_style {
                                style.based_on = Some(v);
                            }
                        }
                        if is_start {
                            skip_subtree(&mut r);
                        }
                    }
                    b"Choice" | b"Fallback" => {}
                    _ if is_start && cur_style.is_some() => skip_subtree(&mut r),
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
    for style in raw_styles.values() {
        let level = heading_from_name(&style.id)
            .or_else(|| heading_from_name(&style.name))
            .or_else(|| style.outline.filter(|&o| o <= 8).map(|o| o + 1));
        if let Some(level) = level {
            styles.heading.insert(style.id.clone(), level);
        }
        if !style.name.is_empty() {
            styles.name.insert(style.id.clone(), style.name.clone());
        }
    }
    let paragraph_ids = raw_styles
        .iter()
        .filter(|(_, style)| style.kind == Some(StyleKind::Paragraph))
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    let character_ids = raw_styles
        .iter()
        .filter(|(_, style)| style.kind == Some(StyleKind::Character))
        .map(|(id, _)| id.clone())
        .collect::<Vec<_>>();
    let mut paragraph_cache = HashMap::new();
    for id in paragraph_ids {
        let props = resolve_style_run_props(
            &id,
            StyleKind::Paragraph,
            &raw_styles,
            &mut paragraph_cache,
            &mut Vec::new(),
            0,
        );
        styles.paragraph_run.insert(id.clone(), props);
        let paragraph_props = resolve_style_paragraph_props(&id, &raw_styles, &mut Vec::new(), 0);
        styles.paragraph.insert(id, paragraph_props);
    }
    let mut character_cache = HashMap::new();
    for id in character_ids {
        let props = resolve_style_run_props(
            &id,
            StyleKind::Character,
            &raw_styles,
            &mut character_cache,
            &mut Vec::new(),
            0,
        );
        styles.character_run.insert(id, props);
    }
    for (id, _) in raw_styles
        .iter()
        .filter(|(_, style)| style.kind == Some(StyleKind::Table))
    {
        let props = resolve_style_table_row_props(id, &raw_styles, &mut Vec::new(), 0);
        if props.has_any() {
            styles.table_row.insert(id.clone(), props);
        }
        let cell_props = resolve_style_table_cell_props(id, &raw_styles, &mut Vec::new(), 0);
        if !cell_props.is_empty() {
            styles.table_cell.insert(id.clone(), cell_props);
        }
        if let Some(borders) = resolve_style_table_borders(id, &raw_styles, &mut Vec::new(), 0) {
            styles.table_borders.insert(id.clone(), borders);
        }
        let geometry = resolve_style_table_geometry(id, &raw_styles, &mut Vec::new(), 0);
        if !geometry.is_empty() {
            styles.table_geometry.insert(id.clone(), geometry);
        }
    }
    styles
}

#[derive(Debug, Default)]
struct RawStyle {
    id: String,
    kind: Option<StyleKind>,
    name: String,
    based_on: Option<String>,
    table_cell_props: TableStyleCellProps,
    table_borders: Option<super::body::TableBorderTuple>,
    whole_table_borders: Option<super::body::TableBorderTuple>,
    table_geometry: super::body::TableStyleGeometry,
    whole_table_geometry: super::body::TableStyleGeometry,
    outline: Option<u8>,
    run_props: RunProps,
    paragraph_props: ParagraphProps,
    table_row_props: TableRowStyleProps,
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
}

impl TableRowProps {
    fn overlay(&mut self, other: Self) {
        if other.cant_split.is_some() {
            self.cant_split = other.cant_split;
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
        self.direct.cant_split.is_some()
            || self.whole_table.cant_split.is_some()
            || self.band1_horizontal.cant_split.is_some()
            || self.band2_horizontal.cant_split.is_some()
            || self.band1_vertical.cant_split.is_some()
            || self.band2_vertical.cant_split.is_some()
            || self.first_column.cant_split.is_some()
            || self.last_column.cant_split.is_some()
            || self.first_row.cant_split.is_some()
            || self.last_row.cant_split.is_some()
            || self.north_west.cant_split.is_some()
            || self.north_east.cant_split.is_some()
            || self.south_west.cant_split.is_some()
            || self.south_east.cant_split.is_some()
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

fn resolve_style_run_props(
    id: &str,
    kind: StyleKind,
    raw_styles: &HashMap<String, RawStyle>,
    cache: &mut HashMap<String, RunProps>,
    stack: &mut Vec<String>,
    depth: usize,
) -> RunProps {
    if let Some(props) = cache.get(id) {
        return props.clone();
    }
    if depth >= STYLE_CHAIN_LIMIT || stack.iter().any(|seen| seen == id) {
        return RunProps::default();
    }
    let Some(style) = raw_styles.get(id).filter(|style| style.kind == Some(kind)) else {
        return RunProps::default();
    };

    stack.push(id.to_string());
    let mut props = style
        .based_on
        .as_deref()
        .map(|base| resolve_style_run_props(base, kind, raw_styles, cache, stack, depth + 1))
        .unwrap_or_default();
    props.overlay(&style.run_props);
    stack.pop();

    cache.insert(id.to_string(), props.clone());
    props
}

fn resolve_style_paragraph_props(
    id: &str,
    raw_styles: &HashMap<String, RawStyle>,
    stack: &mut Vec<String>,
    depth: usize,
) -> ParagraphProps {
    if depth >= STYLE_CHAIN_LIMIT || stack.iter().any(|seen| seen == id) {
        return ParagraphProps::default();
    }
    let Some(style) = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Paragraph))
    else {
        return ParagraphProps::default();
    };

    stack.push(id.to_string());
    let mut props = style
        .based_on
        .as_deref()
        .map(|base| resolve_style_paragraph_props(base, raw_styles, stack, depth + 1))
        .unwrap_or_default();
    props.overlay(&style.paragraph_props);
    stack.pop();
    props
}

fn resolve_style_table_row_props(
    id: &str,
    raw_styles: &HashMap<String, RawStyle>,
    stack: &mut Vec<String>,
    depth: usize,
) -> TableRowStyleProps {
    if depth >= STYLE_CHAIN_LIMIT || stack.iter().any(|seen| seen == id) {
        return TableRowStyleProps::default();
    }
    let Some(style) = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Table))
    else {
        return TableRowStyleProps::default();
    };

    stack.push(id.to_string());
    let mut props = style
        .based_on
        .as_deref()
        .map(|base| resolve_style_table_row_props(base, raw_styles, stack, depth + 1))
        .unwrap_or_default();
    props.overlay(style.table_row_props);
    stack.pop();
    props
}

fn resolve_style_table_cell_props(
    id: &str,
    raw_styles: &HashMap<String, RawStyle>,
    stack: &mut Vec<String>,
    depth: usize,
) -> TableStyleCellProps {
    if depth >= STYLE_CHAIN_LIMIT || stack.iter().any(|seen| seen == id) {
        return TableStyleCellProps::default();
    }
    let Some(style) = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Table))
    else {
        return TableStyleCellProps::default();
    };
    stack.push(id.to_string());
    let mut props = style
        .based_on
        .as_deref()
        .map(|base| resolve_style_table_cell_props(base, raw_styles, stack, depth + 1))
        .unwrap_or_default();
    props.overlay(style.table_cell_props);
    stack.pop();
    props
}

fn resolve_style_table_borders(
    id: &str,
    raw_styles: &HashMap<String, RawStyle>,
    stack: &mut Vec<String>,
    depth: usize,
) -> Option<super::body::TableBorderTuple> {
    if depth >= STYLE_CHAIN_LIMIT || stack.iter().any(|seen| seen == id) {
        return None;
    }
    let style = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Table))?;
    stack.push(id.to_string());
    let mut borders = style
        .based_on
        .as_deref()
        .and_then(|base| resolve_style_table_borders(base, raw_styles, stack, depth + 1));
    if style.table_borders.is_some() {
        borders = style.table_borders;
    }
    if style.whole_table_borders.is_some() {
        borders = style.whole_table_borders;
    }
    stack.pop();
    borders
}

fn resolve_style_table_geometry(
    id: &str,
    raw_styles: &HashMap<String, RawStyle>,
    stack: &mut Vec<String>,
    depth: usize,
) -> super::body::TableStyleGeometry {
    if depth >= STYLE_CHAIN_LIMIT || stack.iter().any(|seen| seen == id) {
        return super::body::TableStyleGeometry::default();
    }
    let Some(style) = raw_styles
        .get(id)
        .filter(|style| style.kind == Some(StyleKind::Table))
    else {
        return super::body::TableStyleGeometry::default();
    };
    stack.push(id.to_string());
    let mut geometry = style
        .based_on
        .as_deref()
        .map(|base| resolve_style_table_geometry(base, raw_styles, stack, depth + 1))
        .unwrap_or_default();
    geometry.overlay(style.table_geometry);
    geometry.overlay(style.whole_table_geometry);
    stack.pop();
    geometry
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
    r: &mut Reader<&[u8]>,
    end: &[u8],
    depth: usize,
) -> StyleTableProperties {
    if depth >= STYLE_CHAIN_LIMIT {
        skip_subtree(r);
        return StyleTableProperties::default();
    }
    let mut values = StyleTableProperties::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_style_table_properties_alternate_content(r, depth + 1) {
                    values.overlay(value);
                }
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                values.margins.overlay(super::body::read_cell_margins(
                    r,
                    b"tblCellMar",
                    depth as u32 + 1,
                ));
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblBorders" => {
                values.borders = Some(super::body::read_tbl_borders(r));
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
                skip_subtree(r);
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
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    values
}

fn read_style_table_properties_alternate_content(
    r: &mut Reader<&[u8]>,
    depth: usize,
) -> Option<StyleTableProperties> {
    if depth >= STYLE_CHAIN_LIMIT {
        skip_subtree(r);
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
                    _ => skip_subtree(r),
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
    r: &mut Reader<&[u8]>,
    end: &[u8],
    depth: usize,
) -> TableStyleCellPresentation {
    if depth >= STYLE_CHAIN_LIMIT {
        skip_subtree(r);
        return TableStyleCellPresentation::default();
    }
    let mut presentation = TableStyleCellPresentation::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tcPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tcMar" => {
                presentation.margins.overlay(super::body::read_cell_margins(
                    r,
                    b"tcMar",
                    depth as u32 + 1,
                ));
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
                skip_subtree(r);
            }
            Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"shd" | b"vAlign" | b"tcW") =>
            {
                presentation.defaults.record(&e);
            }
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    presentation
}

fn read_conditional_cell_presentation_alternate_content(
    r: &mut Reader<&[u8]>,
    depth: usize,
) -> Option<TableStyleCellPresentation> {
    if depth >= STYLE_CHAIN_LIMIT {
        skip_subtree(r);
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
                    _ => skip_subtree(r),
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
    r: &mut Reader<&[u8]>,
    end: &[u8],
    depth: usize,
) -> ConditionalTableRegion {
    if depth >= STYLE_CHAIN_LIMIT {
        skip_subtree(r);
        return ConditionalTableRegion::default();
    }
    let mut values = ConditionalTableRegion::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"trPr" => {
                values.row.overlay(read_table_row_props(r, b"trPr"));
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblCellMar" => {
                values
                    .presentation
                    .margins
                    .overlay(super::body::read_cell_margins(
                        r,
                        b"tblCellMar",
                        depth as u32 + 1,
                    ));
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"tblBorders" => {
                values.borders = Some(super::body::read_tbl_borders(r));
            }
            Ok(Event::Start(e))
                if matches!(
                    local(e.name().as_ref()),
                    b"tblW" | b"tblInd" | b"jc" | b"tblLayout" | b"bidiVisual"
                ) =>
            {
                values.geometry.record(&e);
                skip_subtree(r);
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
            Ok(Event::Start(_)) => skip_subtree(r),
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    values
}

fn read_conditional_table_region_alternate_content(
    r: &mut Reader<&[u8]>,
    depth: usize,
) -> Option<ConditionalTableRegion> {
    if depth >= STYLE_CHAIN_LIMIT {
        skip_subtree(r);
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
                    _ => skip_subtree(r),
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

fn read_table_row_props(r: &mut Reader<&[u8]>, end: &[u8]) -> TableRowProps {
    let mut props = TableRowProps::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"trPrChange" => {
                skip_subtree(r);
            }
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"AlternateContent" => {
                if let Some(value) = read_table_row_props_alternate_content(r) {
                    props.overlay(value);
                }
            }
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if local(e.name().as_ref()) == b"cantSplit" =>
            {
                props.cant_split = Some(toggle_on(attr_local(&e, b"val")));
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == end => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

fn read_table_row_props_alternate_content(r: &mut Reader<&[u8]>) -> Option<TableRowProps> {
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
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    props
}

fn read_run_props(r: &mut Reader<&[u8]>, end: &[u8]) -> RunProps {
    let mut props = RunProps::default();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"rPrChange" => {
                skip_subtree(r);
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

fn read_run_props_alternate_content(r: &mut Reader<&[u8]>, props: &mut RunProps) {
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
                    _ => skip_subtree(r),
                }
            }
            Ok(Event::End(e)) if local(e.name().as_ref()) == b"AlternateContent" => break,
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn read_run_props_alternate_content_branch(
    r: &mut Reader<&[u8]>,
    props: &mut RunProps,
    branch: &[u8],
) {
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if local(e.name().as_ref()) == b"rPrChange" => {
                skip_subtree(r);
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
