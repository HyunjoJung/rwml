//! Core Rich Text Format (`.rtf`) reader feeding [`DocModel`].
//!
//! Built directly into `rwml`'s core without external RTF crates or extra
//! dependencies. Detects both `.rtf` files and `.doc`-named RTF files by their
//! leading `{\rtf` magic bytes and enforces explicit stack depth, table cell,
//! media byte, picture count, and incremental text budgets.

mod encoding;
mod lexer;
mod pict;

use std::collections::HashMap;

use crate::annotation::hyperlink_field_url;
use crate::error::{Error, Result};
use crate::limits::{DocumentLimits, TextBudget};
use crate::model::{
    normalize_field_instruction, Align, Block, Cell, CharProps, Color, DocMeta, DocModel, DocSetup,
    FieldRole, Image, ListInfo, ParaProps, Paragraph, Row, Run, Stats, Table, VCell, VertAlign,
};
use crate::report::{ContentWarning, FeatureInventory};
use crate::symbols::SymbolFont;
use crate::text;
use crate::CoreProperties;

use self::encoding::{
    color_to_highlight_name, FontDef, RtfEncoding, StreamDecoder, MAX_TABLE_ENTRIES,
};
use self::lexer::{Lexer, Token};
use self::pict::{PictBuilder, PictOutcome, MAX_PICTURES};

/// Maximum `{ ... }` group nesting depth (mirrors DOCX `XML_MAX_DEPTH = 512`).
const MAX_GROUP_DEPTH: usize = 512;

/// Maximum leading ASCII whitespace bytes allowed after an optional UTF-8 BOM
/// when sniffing the `{\rtf` magic header.
const MAX_MAGIC_LEADING_WS: usize = 64;

/// Maximum cells accepted in a single RTF table row.
const MAX_ROW_CELLS: usize = 1_024;

/// Maximum cumulative cells accepted across all tables in one RTF document.
const MAX_TOTAL_CELLS: usize = 1_000_000;

/// Maximum `\ucN` ANSI fallback count following `\uN`.
const MAX_UC_SKIP: u8 = 16;

/// Flush threshold for contiguous `pending_bytes` so huge unformatted streams
/// charge [`TextBudget`] incrementally without unbounded buffering.
const PENDING_BYTES_FLUSH_THRESHOLD: usize = 4_096;

/// Auxiliary raw-budget charge per emitted structural block/cell/row.
///
/// Charged only against `TextBudget`'s raw ceiling (not visible text bytes) so
/// hostile streams of empty `\par`, `\<LF>`, `\page`, or empty `\cell\row`
/// abort early with bounded heap usage while keeping normal documents well
/// within budget (allows >2,100 empty blocks even at a 1 KiB text limit and
/// >33 million under the 256 MiB default).
const STRUCTURAL_BLOCK_RAW_BYTES: usize = 32;

/// Maximum bytes retained for a single font family name in `\fonttbl`.
const MAX_FONT_NAME_BYTES: usize = 512;

/// Maximum bytes retained for a single `\fldinst` instruction buffer.
const MAX_FIELD_INST_BYTES: usize = 8_192;

/// Maximum bytes retained for a single `{\listtext ...}` / `{\pntext ...}` label.
const MAX_LIST_LABEL_BYTES: usize = 128;

/// Maximum levels tracked per `\list` definition in `\listtable` (RTF spec max is 9).
const MAX_LIST_LEVELS: usize = 9;

/// Parsed read-only state for an opened RTF document.
#[derive(Debug)]
pub(crate) struct RtfState {
    /// Rich document model assembled from the RTF stream.
    pub(crate) model: DocModel,
    /// Normalized plain text derived from the model.
    pub(crate) text: String,
    /// Core document properties extracted from `\info`.
    pub(crate) core_properties: CoreProperties,
    /// Observed format features (OLE objects, metafiles, footnotes, shapes, nested tables).
    pub(crate) features: FeatureInventory,
    /// Content loss warnings (truncated `\binN`, omitted pictures, unsupported constructs).
    pub(crate) content_warnings: Vec<ContentWarning>,
}

/// Return `true` when `bytes` begins with an RTF header (`{\rtf` followed by
/// an ASCII digit, `\`, `{`, `}`, ASCII whitespace, or EOF) after an optional
/// UTF-8 BOM and at most 64 bytes of leading ASCII whitespace.
pub(crate) fn is_rtf(bytes: &[u8]) -> bool {
    rtf_magic_start(bytes).is_some()
}

fn rtf_magic_start(bytes: &[u8]) -> Option<usize> {
    let mut pos: usize = if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    let ws_limit = pos.saturating_add(MAX_MAGIC_LEADING_WS).min(bytes.len());
    while pos < ws_limit && matches!(bytes[pos], b' ' | b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    let rest = bytes.get(pos..)?;
    if !rest.starts_with(b"{\\rtf") {
        return None;
    }
    match rest.get(5) {
        None | Some(b'0'..=b'9') | Some(b'\\') | Some(b'{') | Some(b'}') | Some(b' ')
        | Some(b'\t') | Some(b'\r') | Some(b'\n') => Some(pos),
        Some(_) => None,
    }
}

/// Open and parse an RTF document under `limits`.
pub(crate) fn open_with_limits(bytes: &[u8], limits: &DocumentLimits) -> Result<RtfState> {
    let start = rtf_magic_start(bytes).ok_or(Error::NotOle2)?;
    let mut parser = Parser::new(limits);
    parser.parse(bytes, start)?;
    parser.finish()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum InfoFieldKind {
    Title,
    Subject,
    Author,
    Keywords,
    DocComm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Destination {
    Body,
    Skip,
    FontTable,
    FontEntry,
    ColorTable,
    Info,
    InfoField(InfoFieldKind),
    ShpPict,
    NonShpPict,
    Pict,
    Field,
    FieldInst,
    ListTable,
    ListEntry,
    ListLevel,
    ListOverrideTable,
    ListOverride,
    ListText,
    Pn,
}

#[derive(Debug, Clone)]
struct GroupState {
    dest: Destination,
    group_just_started: bool,
    ignorable_pending: bool,
    char_props: CharProps,
    field_role: FieldRole,
    font_id: Option<i32>,
    uc: u8,
    ansi_skip: u8,
}

impl GroupState {
    fn root() -> Self {
        Self {
            dest: Destination::Body,
            group_just_started: false,
            ignorable_pending: false,
            char_props: CharProps::default(),
            field_role: FieldRole::None,
            font_id: None,
            uc: 1,
            ansi_skip: 0,
        }
    }

    fn child(&self) -> Self {
        let dest = match self.dest {
            Destination::FontTable => Destination::FontEntry,
            Destination::Pict
            | Destination::ListLevel
            | Destination::ListOverride
            | Destination::Pn => Destination::Skip,
            other => other,
        };
        Self {
            dest,
            group_just_started: true,
            ignorable_pending: false,
            char_props: self.char_props.clone(),
            field_role: self.field_role.clone(),
            font_id: self.font_id,
            uc: self.uc,
            ansi_skip: 0,
        }
    }
}

#[derive(Debug, Default)]
struct FontBuilder {
    active: bool,
    id: i32,
    codepage: Option<u16>,
    name_bytes: Vec<u8>,
}

impl FontBuilder {
    fn reset(&mut self) {
        self.active = false;
        self.id = 0;
        self.codepage = None;
        self.name_bytes.clear();
    }
}

#[derive(Debug, Default)]
struct ColorBuilder {
    has_component: bool,
    r: u8,
    g: u8,
    b: u8,
}

impl ColorBuilder {
    fn reset(&mut self) {
        self.has_component = false;
        self.r = 0;
        self.g = 0;
        self.b = 0;
    }
}

#[derive(Debug, Default)]
struct ListEntryBuilder {
    id: Option<i32>,
    levels: Vec<bool>,
}

impl ListEntryBuilder {
    fn reset(&mut self) {
        self.id = None;
        self.levels.clear();
    }
}

#[derive(Debug, Default)]
struct ListOverrideBuilder {
    ls: Option<i32>,
    list_id: Option<i32>,
}

impl ListOverrideBuilder {
    fn reset(&mut self) {
        self.ls = None;
        self.list_id = None;
    }
}

#[derive(Debug, Default)]
struct PnBuilder {
    ordered: Option<bool>,
    level: u8,
}

impl PnBuilder {
    fn reset(&mut self) {
        self.ordered = None;
        self.level = 0;
    }
}

#[derive(Debug)]
struct FieldContext {
    group_depth: usize,
    inst_buf: String,
    saw_inst: bool,
}

#[derive(Debug, Clone)]
struct CellDef {
    right_twips: i32,
    shading: Option<Color>,
    valign: VCell,
}

#[derive(Debug, Default)]
struct RowDef {
    is_header: bool,
    align: Option<Align>,
    cells: Vec<CellDef>,
    pending_shading: Option<Color>,
    pending_valign: VCell,
}

struct Parser {
    budget: TextBudget,
    skip_image_bytes: bool,
    max_total_media_bytes: u64,
    media_bytes_used: u64,
    media_budget_exhausted: bool,
    picture_count: usize,

    stack: Vec<GroupState>,
    default_codepage: u16,
    default_encoding: RtfEncoding,
    default_font_id: Option<i32>,
    font_table: HashMap<i32, FontDef>,
    color_table: Vec<Option<Color>>,
    list_table: HashMap<i32, Vec<bool>>,
    list_overrides: HashMap<i32, i32>,

    font_builder: FontBuilder,
    color_builder: ColorBuilder,
    list_builder: ListEntryBuilder,
    list_level_nfc: Option<i32>,
    list_override_builder: ListOverrideBuilder,
    pn_builder: PnBuilder,
    pict_builder: Option<PictBuilder>,
    field_stack: Vec<FieldContext>,

    info_buf: String,
    list_text_buf: String,
    pending_list_label: String,
    core_properties: CoreProperties,

    pending_bytes: Vec<u8>,
    stream_decoder: Option<StreamDecoder>,
    decode_scratch: String,
    pending_high_surrogate: Option<u16>,

    // Paragraph state (paragraph-scoped, reset by `\pard`).
    para_props: ParaProps,
    para_ls: Option<i32>,
    para_ilvl: u8,
    raw_sl: Option<i32>,
    sl_mult: bool,
    in_table: bool,
    current_runs: Vec<Run>,
    para_touched: bool,

    // Table state (flat 1-level tables in Phase 1).
    row_def: RowDef,
    current_cell_blocks: Vec<Block>,
    current_row_cells: Vec<Cell>,
    pending_table: Option<Table>,
    total_cells: usize,

    blocks: Vec<Block>,
    features: FeatureInventory,
    content_warnings: Vec<ContentWarning>,
    truncated_recorded: bool,
    omitted_pictures: usize,
    saw_shppict: bool,
    shppict_emitted: bool,
    warned_footnote: bool,
    warned_header_footer: bool,
    warned_nested_table: bool,
    warned_shape: bool,
}

impl Parser {
    fn new(limits: &DocumentLimits) -> Self {
        Self {
            budget: TextBudget::new(limits.max_text_bytes),
            skip_image_bytes: limits.skip_image_bytes,
            max_total_media_bytes: limits.max_total_media_bytes,
            media_bytes_used: 0,
            media_budget_exhausted: false,
            picture_count: 0,
            stack: Vec::new(),
            default_codepage: 1252,
            default_encoding: RtfEncoding::default(),
            default_font_id: None,
            font_table: HashMap::new(),
            color_table: Vec::new(),
            list_table: HashMap::new(),
            list_overrides: HashMap::new(),
            font_builder: FontBuilder::default(),
            color_builder: ColorBuilder::default(),
            list_builder: ListEntryBuilder::default(),
            list_level_nfc: None,
            list_override_builder: ListOverrideBuilder::default(),
            pn_builder: PnBuilder::default(),
            pict_builder: None,
            field_stack: Vec::new(),
            info_buf: String::new(),
            list_text_buf: String::new(),
            pending_list_label: String::new(),
            core_properties: CoreProperties::default(),
            pending_bytes: Vec::new(),
            stream_decoder: None,
            decode_scratch: String::new(),
            pending_high_surrogate: None,
            para_props: ParaProps::default(),
            para_ls: None,
            para_ilvl: 0,
            raw_sl: None,
            sl_mult: false,
            in_table: false,
            current_runs: Vec::new(),
            para_touched: false,
            row_def: RowDef::default(),
            current_cell_blocks: Vec::new(),
            current_row_cells: Vec::new(),
            pending_table: None,
            total_cells: 0,
            blocks: Vec::new(),
            features: FeatureInventory::default(),
            content_warnings: Vec::new(),
            truncated_recorded: false,
            omitted_pictures: 0,
            saw_shppict: false,
            shppict_emitted: false,
            warned_footnote: false,
            warned_header_footer: false,
            warned_nested_table: false,
            warned_shape: false,
        }
    }

    fn parse(&mut self, bytes: &[u8], start: usize) -> Result<()> {
        let mut lexer = Lexer::new(bytes, start);
        let mut root_closed = false;

        while let Some(token) = lexer.next_token() {
            if root_closed {
                break;
            }
            match token {
                Token::GroupStart => {
                    self.flush_pending_bytes()?;
                    self.flush_dangling_surrogate()?;
                    if let Some(top) = self.stack.last_mut() {
                        top.group_just_started = false;
                        top.ignorable_pending = false;
                    }
                    if self.stack.len() >= MAX_GROUP_DEPTH {
                        return Err(Error::Rtf(format!(
                            "RTF group nesting exceeds {MAX_GROUP_DEPTH} levels"
                        )));
                    }
                    let parent_dest = self.stack.last().map(|p| p.dest);
                    let next = match self.stack.last() {
                        Some(parent) => parent.child(),
                        None => GroupState::root(),
                    };
                    if parent_dest == Some(Destination::FontTable)
                        && next.dest == Destination::FontEntry
                    {
                        self.font_builder.reset();
                    }
                    self.stack.push(next);
                }
                Token::GroupEnd => {
                    self.flush_pending_bytes()?;
                    self.flush_dangling_surrogate()?;
                    if let Some(popped) = self.stack.pop() {
                        self.on_group_exit(popped)?;
                    }
                    if self.stack.is_empty() {
                        root_closed = true;
                    }
                }
                Token::Binary { data, truncated_at } => {
                    self.flush_pending_bytes()?;
                    self.flush_dangling_surrogate()?;
                    if let Some(offset) = truncated_at {
                        if !self.truncated_recorded {
                            self.truncated_recorded = true;
                            self.content_warnings.push(ContentWarning::TruncatedPart {
                                part: "rtf".into(),
                                byte_offset: offset,
                            });
                        }
                    }
                    if self.current_dest() == Destination::Pict {
                        let remaining = self
                            .max_total_media_bytes
                            .saturating_sub(self.media_bytes_used);
                        if let Some(builder) = self.pict_builder.as_mut() {
                            builder.push_binary(
                                data,
                                self.skip_image_bytes,
                                self.media_budget_exhausted,
                                remaining,
                            );
                        }
                    }
                    if let Some(top) = self.stack.last_mut() {
                        top.group_just_started = false;
                        top.ignorable_pending = false;
                    }
                }
                Token::ControlSymbol(sym) => {
                    self.handle_control_symbol(sym)?;
                }
                Token::ControlWord { word, param } => {
                    self.handle_control_word(word, param)?;
                }
                Token::HexEscape(byte) => {
                    self.handle_hex_byte(byte)?;
                }
                Token::Text(slice) => {
                    self.handle_text_bytes(slice)?;
                }
            }
        }

        self.flush_pending_bytes()?;
        self.flush_dangling_surrogate()?;
        while let Some(popped) = self.stack.pop() {
            self.on_group_exit(popped)?;
        }
        Ok(())
    }

    fn finish(mut self) -> Result<RtfState> {
        // Flush any trailing paragraph or unfinished table/cell/row at EOF.
        if self.in_table {
            if !self.current_runs.is_empty() || self.para_touched {
                self.finish_paragraph()?;
            }
            self.flush_table()?;
        } else {
            self.flush_table()?;
            if !self.current_runs.is_empty() || self.para_touched {
                self.finish_paragraph()?;
            }
        }

        if self.omitted_pictures > 0 {
            self.content_warnings.push(ContentWarning::OmittedPictures {
                count: self.omitted_pictures,
            });
        }

        let stats = compute_stats(&self.blocks);
        let setup = DocSetup {
            title: self.core_properties.title.clone(),
            subject: self.core_properties.subject.clone(),
            creator: self.core_properties.creator.clone(),
            description: self.core_properties.description.clone(),
            keywords: self.core_properties.keywords.clone(),
            ..DocSetup::default()
        };

        let mut raw_text = String::new();
        flatten_blocks(&self.blocks, &mut raw_text);
        let finalized_text = text::finalize(&raw_text);
        if finalized_text.len() > self.budget.max_bytes() {
            return Err(Error::Rtf(format!(
                "extracted text exceeds limit ({} bytes)",
                self.budget.max_bytes()
            )));
        }

        let model = DocModel {
            blocks: self.blocks,
            regions: Vec::new(),
            meta: DocMeta {
                codepage: self.default_codepage,
                lid: 0,
                stats,
            },
            custom_properties: Default::default(),
            custom_xml_items: Vec::new(),
            setup,
        };

        Ok(RtfState {
            model,
            text: finalized_text,
            core_properties: self.core_properties,
            features: self.features,
            content_warnings: self.content_warnings,
        })
    }

    fn current_dest(&self) -> Destination {
        self.stack
            .last()
            .map_or(Destination::Skip, |state| state.dest)
    }

    fn active_encoding_and_symbol(&self) -> (RtfEncoding, Option<SymbolFont>) {
        let Some(state) = self.stack.last() else {
            return (self.default_encoding, None);
        };
        if let Some(font_id) = state.font_id {
            if let Some(font) = self.font_table.get(&font_id) {
                let enc = font
                    .codepage
                    .map(RtfEncoding::from_codepage)
                    .unwrap_or(self.default_encoding);
                return (enc, font.symbol_font);
            }
        }
        (self.default_encoding, None)
    }

    fn on_group_exit(&mut self, popped: GroupState) -> Result<()> {
        let exited_depth = self.stack.len() + 1;
        while let Some(top_field) = self.field_stack.last() {
            if top_field.group_depth >= exited_depth {
                self.field_stack.pop();
            } else {
                break;
            }
        }

        match popped.dest {
            Destination::FontEntry => {
                if self.current_dest() == Destination::FontTable {
                    self.commit_font_entry();
                }
            }
            Destination::ColorTable => {
                if self.color_builder.has_component {
                    self.commit_color_entry();
                }
            }
            Destination::InfoField(kind) => {
                let value = self.info_buf.trim().to_string();
                self.info_buf.clear();
                if !value.is_empty() {
                    match kind {
                        InfoFieldKind::Title => self.core_properties.title = Some(value),
                        InfoFieldKind::Subject => self.core_properties.subject = Some(value),
                        InfoFieldKind::Author => self.core_properties.creator = Some(value),
                        InfoFieldKind::Keywords => self.core_properties.keywords = Some(value),
                        InfoFieldKind::DocComm => self.core_properties.description = Some(value),
                    }
                }
            }
            Destination::Pict => {
                if let Some(builder) = self.pict_builder.take() {
                    let outcome = builder.finish(self.skip_image_bytes);
                    self.commit_pict_outcome(outcome)?;
                }
            }
            Destination::ShpPict => {
                if self.current_dest() == Destination::Body {
                    self.saw_shppict = self.shppict_emitted;
                    self.shppict_emitted = false;
                }
            }
            Destination::ListLevel => {
                if self.current_dest() == Destination::ListEntry
                    && self.list_builder.levels.len() < MAX_LIST_LEVELS
                {
                    let ordered = !matches!(self.list_level_nfc, Some(23) | Some(255));
                    self.list_builder.levels.push(ordered);
                }
                self.list_level_nfc = None;
            }
            Destination::ListEntry => {
                if self.current_dest() == Destination::ListTable {
                    if let Some(id) = self.list_builder.id {
                        if self.list_table.len() < MAX_TABLE_ENTRIES
                            || self.list_table.contains_key(&id)
                        {
                            let levels = std::mem::take(&mut self.list_builder.levels);
                            self.list_table.insert(id, levels);
                        }
                    }
                    self.list_builder.reset();
                }
            }
            Destination::ListOverride => {
                if self.current_dest() == Destination::ListOverrideTable {
                    if let (Some(ls), Some(list_id)) = (
                        self.list_override_builder.ls,
                        self.list_override_builder.list_id,
                    ) {
                        if self.list_overrides.len() < MAX_TABLE_ENTRIES
                            || self.list_overrides.contains_key(&ls)
                        {
                            self.list_overrides.insert(ls, list_id);
                        }
                    }
                    self.list_override_builder.reset();
                }
            }
            Destination::ListText => {
                let label = self.list_text_buf.trim().to_string();
                self.list_text_buf.clear();
                if let Some(list) = self.para_props.list.as_mut() {
                    if !label.is_empty() {
                        list.label = label;
                    }
                } else {
                    self.pending_list_label = label;
                }
            }
            Destination::Pn => {
                if let Some(ordered) = self.pn_builder.ordered {
                    if self.para_props.list.is_none() {
                        let label = std::mem::take(&mut self.pending_list_label);
                        self.para_props.list = Some(ListInfo {
                            level: self.pn_builder.level,
                            ordered,
                            label,
                        });
                    }
                }
                self.pn_builder.reset();
            }
            Destination::Body
            | Destination::Skip
            | Destination::FontTable
            | Destination::Info
            | Destination::NonShpPict
            | Destination::Field
            | Destination::FieldInst
            | Destination::ListTable
            | Destination::ListOverrideTable => {}
        }
        Ok(())
    }

    fn commit_pict_outcome(&mut self, outcome: PictOutcome) -> Result<()> {
        let in_shppict = self.current_dest() == Destination::ShpPict;
        match outcome {
            PictOutcome::Extracted { image, byte_len } => {
                self.media_bytes_used = self.media_bytes_used.saturating_add(byte_len);
                if in_shppict {
                    self.shppict_emitted = true;
                }
                self.emit_image(image)?;
            }
            PictOutcome::PlaceholderRaster(image) => {
                if in_shppict {
                    self.shppict_emitted = true;
                }
                self.emit_image(image)?;
            }
            PictOutcome::OmittedRaster(image) => {
                self.media_budget_exhausted = true;
                self.omitted_pictures = self.omitted_pictures.saturating_add(1);
                if in_shppict {
                    self.shppict_emitted = true;
                }
                self.emit_image(image)?;
            }
            PictOutcome::UnsupportedMetafile(image) => {
                self.features.unsupported_metafiles =
                    self.features.unsupported_metafiles.saturating_add(1);
                if in_shppict {
                    self.shppict_emitted = true;
                }
                self.emit_image(image)?;
            }
            PictOutcome::OmittedOther => {
                self.omitted_pictures = self.omitted_pictures.saturating_add(1);
            }
        }
        Ok(())
    }

    fn emit_image(&mut self, image: Image) -> Result<()> {
        if !self.budget.charge_raw_bytes(STRUCTURAL_BLOCK_RAW_BYTES) {
            return self.budget.ensure_within_rtf_limit();
        }
        if !self.in_table {
            self.flush_table()?;
        }
        self.para_touched = true;
        let field = self
            .stack
            .last()
            .map(|top| top.field_role.clone())
            .unwrap_or(FieldRole::None);
        self.current_runs.push(Run {
            image: Some(image),
            field,
            ..Run::default()
        });
        Ok(())
    }

    fn handle_control_symbol(&mut self, sym: u8) -> Result<()> {
        let dest = self.current_dest();
        if dest == Destination::Skip {
            return Ok(());
        }

        if sym == b'*' {
            if let Some(top) = self.stack.last_mut() {
                if top.group_just_started {
                    top.ignorable_pending = true;
                }
            }
            return Ok(());
        }

        if let Some(top) = self.stack.last_mut() {
            top.group_just_started = false;
            if top.ignorable_pending {
                top.ignorable_pending = false;
                top.dest = Destination::Skip;
                return Ok(());
            }
        }

        if dest == Destination::Body {
            self.saw_shppict = false;
        }

        if !matches!(
            dest,
            Destination::Body
                | Destination::InfoField(_)
                | Destination::FieldInst
                | Destination::ListText
        ) {
            return Ok(());
        }

        match sym {
            b'\r' | b'\n' => {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                if dest == Destination::Body {
                    self.finish_paragraph()?;
                }
            }
            b'\\' | b'{' | b'}' => {
                if self.consume_ansi_skip_unit() {
                    return Ok(());
                }
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char(char::from(sym))?;
            }
            b'~' => {
                if self.consume_ansi_skip_unit() {
                    return Ok(());
                }
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\u{00A0}')?;
            }
            b'_' => {
                if self.consume_ansi_skip_unit() {
                    return Ok(());
                }
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('-')?;
            }
            b'-' => {
                if self.consume_ansi_skip_unit() {
                    return Ok(());
                }
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\u{00AD}')?;
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_control_word(&mut self, word: &[u8], param: Option<i32>) -> Result<()> {
        let dest = self.current_dest();
        if dest == Destination::Skip {
            return Ok(());
        }

        let (just_started, ignorable) = self.stack.last_mut().map_or((false, false), |top| {
            let state = (top.group_just_started, top.ignorable_pending);
            top.group_just_started = false;
            top.ignorable_pending = false;
            state
        });

        // Handle `\*` ignorable destinations first, preserving known ones we model.
        if ignorable {
            return self.handle_ignorable_destination(dest, word);
        }

        // Handle group-opening destination switches.
        if just_started {
            if let Some(new_dest) = self.classify_destination(dest, word)? {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                if let Some(top) = self.stack.last_mut() {
                    top.dest = new_dest;
                }
                self.on_destination_enter(new_dest);
                return Ok(());
            }
        }

        // Dispatch by current destination.
        match dest {
            Destination::Skip | Destination::ShpPict | Destination::NonShpPict => Ok(()),
            Destination::Pict => {
                if let Some(builder) = self.pict_builder.as_mut() {
                    builder.handle_control_word(word, param);
                }
                Ok(())
            }
            Destination::FontTable | Destination::FontEntry => {
                self.handle_font_table_word(word, param);
                Ok(())
            }
            Destination::ColorTable => {
                self.handle_color_table_word(word, param);
                Ok(())
            }
            Destination::ListTable | Destination::ListOverrideTable => Ok(()),
            Destination::ListEntry => {
                if word == b"listid" {
                    self.list_builder.id = param;
                }
                Ok(())
            }
            Destination::ListLevel => {
                if matches!(word, b"levelnfc" | b"levelnfcn") {
                    self.list_level_nfc = param;
                }
                Ok(())
            }
            Destination::ListOverride => {
                match word {
                    b"ls" => self.list_override_builder.ls = param,
                    b"listid" => self.list_override_builder.list_id = param,
                    _ => {}
                }
                Ok(())
            }
            Destination::Pn => {
                self.handle_pn_word(word, param);
                Ok(())
            }
            Destination::Info | Destination::Field => Ok(()),
            Destination::InfoField(_) | Destination::FieldInst => {
                self.handle_text_escape_word(word, param)
            }
            Destination::ListText => self.handle_list_text_word(word, param),
            Destination::Body => self.handle_body_word(word, param),
        }
    }

    fn handle_ignorable_destination(&mut self, dest: Destination, word: &[u8]) -> Result<()> {
        match dest {
            Destination::Body => match word {
                b"shppict" => {
                    self.flush_pending_bytes()?;
                    self.flush_dangling_surrogate()?;
                    self.shppict_emitted = false;
                    if let Some(top) = self.stack.last_mut() {
                        top.dest = Destination::ShpPict;
                    }
                    return Ok(());
                }
                b"nonshppict" => {
                    self.flush_pending_bytes()?;
                    self.flush_dangling_surrogate()?;
                    let target = if self.saw_shppict {
                        self.saw_shppict = false;
                        Destination::Skip
                    } else {
                        Destination::NonShpPict
                    };
                    if let Some(top) = self.stack.last_mut() {
                        top.dest = target;
                    }
                    return Ok(());
                }
                b"listtable" => {
                    self.saw_shppict = false;
                    if let Some(top) = self.stack.last_mut() {
                        top.dest = Destination::ListTable;
                    }
                    return Ok(());
                }
                b"listoverridetable" => {
                    self.saw_shppict = false;
                    if let Some(top) = self.stack.last_mut() {
                        top.dest = Destination::ListOverrideTable;
                    }
                    return Ok(());
                }
                b"listtext" | b"pntext" => {
                    self.saw_shppict = false;
                    self.list_text_buf.clear();
                    if let Some(top) = self.stack.last_mut() {
                        top.dest = Destination::ListText;
                    }
                    return Ok(());
                }
                b"pn" => {
                    self.saw_shppict = false;
                    self.pn_builder.reset();
                    if let Some(top) = self.stack.last_mut() {
                        top.dest = Destination::Pn;
                    }
                    return Ok(());
                }
                b"nesttableprops" => {
                    self.saw_shppict = false;
                    self.warn_nested_table();
                }
                b"footnote" => {
                    self.saw_shppict = false;
                    self.record_unsupported_footnote();
                }
                b"shp" | b"shpinst" => {
                    self.saw_shppict = false;
                    self.record_unsupported_shape();
                }
                b"object" => {
                    self.saw_shppict = false;
                    self.features.ole_objects = self.features.ole_objects.saturating_add(1);
                }
                _ if is_header_or_footer(word) => {
                    self.saw_shppict = false;
                    self.warn_header_footer();
                }
                _ => {
                    self.saw_shppict = false;
                }
            },
            Destination::Field if word == b"fldinst" => {
                if let Some(ctx) = self.field_stack.last_mut() {
                    ctx.inst_buf.clear();
                    ctx.saw_inst = true;
                }
                if let Some(top) = self.stack.last_mut() {
                    top.dest = Destination::FieldInst;
                }
                return Ok(());
            }
            _ => {}
        }

        if let Some(top) = self.stack.last_mut() {
            top.dest = Destination::Skip;
        }
        Ok(())
    }

    fn on_destination_enter(&mut self, dest: Destination) {
        match dest {
            Destination::FontTable => self.font_builder.reset(),
            Destination::ColorTable => self.color_builder.reset(),
            Destination::InfoField(_) => self.info_buf.clear(),
            Destination::ShpPict => self.shppict_emitted = false,
            Destination::ListEntry => self.list_builder.reset(),
            Destination::ListLevel => self.list_level_nfc = None,
            Destination::ListOverride => self.list_override_builder.reset(),
            Destination::ListText => self.list_text_buf.clear(),
            Destination::Pn => self.pn_builder.reset(),
            Destination::Field => {
                self.field_stack.push(FieldContext {
                    group_depth: self.stack.len(),
                    inst_buf: String::new(),
                    saw_inst: false,
                });
            }
            Destination::FieldInst => {
                if let Some(ctx) = self.field_stack.last_mut() {
                    ctx.inst_buf.clear();
                    ctx.saw_inst = true;
                }
            }
            _ => {}
        }
    }

    fn enter_pict(&mut self) -> Result<Destination> {
        if self.picture_count >= MAX_PICTURES {
            return Err(Error::Rtf(format!(
                "RTF document exceeds {MAX_PICTURES} pictures"
            )));
        }
        self.picture_count = self.picture_count.saturating_add(1);
        self.pict_builder = Some(PictBuilder::new());
        Ok(Destination::Pict)
    }

    fn classify_destination(
        &mut self,
        parent: Destination,
        word: &[u8],
    ) -> Result<Option<Destination>> {
        let next = match parent {
            Destination::Info => match word {
                b"title" => Some(Destination::InfoField(InfoFieldKind::Title)),
                b"subject" => Some(Destination::InfoField(InfoFieldKind::Subject)),
                b"author" => Some(Destination::InfoField(InfoFieldKind::Author)),
                b"keywords" => Some(Destination::InfoField(InfoFieldKind::Keywords)),
                b"doccomm" => Some(Destination::InfoField(InfoFieldKind::DocComm)),
                _ => Some(Destination::Skip),
            },
            Destination::FontTable | Destination::FontEntry => {
                if is_skip_destination(word) {
                    Some(Destination::Skip)
                } else {
                    None
                }
            }
            Destination::ShpPict | Destination::NonShpPict => match word {
                b"pict" => Some(self.enter_pict()?),
                _ if is_skip_destination(word) => Some(Destination::Skip),
                _ => None,
            },
            Destination::Field => match word {
                b"fldinst" => Some(Destination::FieldInst),
                b"fldrslt" => {
                    let role = self
                        .field_stack
                        .last()
                        .map(|ctx| resolve_field_role(&ctx.inst_buf, ctx.saw_inst))
                        .unwrap_or(FieldRole::None);
                    if let Some(top) = self.stack.last_mut() {
                        top.field_role = role;
                    }
                    Some(Destination::Body)
                }
                _ if is_skip_destination(word) => Some(Destination::Skip),
                _ => None,
            },
            Destination::ListTable => match word {
                b"list" => Some(Destination::ListEntry),
                _ => Some(Destination::Skip),
            },
            Destination::ListEntry => match word {
                b"listlevel" => Some(Destination::ListLevel),
                b"list" => None,
                _ => Some(Destination::Skip),
            },
            Destination::ListOverrideTable => match word {
                b"listoverride" => Some(Destination::ListOverride),
                _ => Some(Destination::Skip),
            },
            Destination::Body => match word {
                b"fonttbl" => {
                    self.saw_shppict = false;
                    Some(Destination::FontTable)
                }
                b"colortbl" => {
                    self.saw_shppict = false;
                    Some(Destination::ColorTable)
                }
                b"info" => {
                    self.saw_shppict = false;
                    Some(Destination::Info)
                }
                b"listtable" => {
                    self.saw_shppict = false;
                    Some(Destination::ListTable)
                }
                b"listoverridetable" => {
                    self.saw_shppict = false;
                    Some(Destination::ListOverrideTable)
                }
                b"listtext" | b"pntext" => {
                    self.saw_shppict = false;
                    Some(Destination::ListText)
                }
                b"pn" => {
                    self.saw_shppict = false;
                    Some(Destination::Pn)
                }
                b"field" => {
                    self.saw_shppict = false;
                    Some(Destination::Field)
                }
                b"pict" => {
                    self.saw_shppict = false;
                    Some(self.enter_pict()?)
                }
                b"shppict" => Some(Destination::ShpPict),
                b"nonshppict" => {
                    if self.saw_shppict {
                        self.saw_shppict = false;
                        Some(Destination::Skip)
                    } else {
                        Some(Destination::NonShpPict)
                    }
                }
                b"footnote" => {
                    self.saw_shppict = false;
                    self.record_unsupported_footnote();
                    Some(Destination::Skip)
                }
                b"shp" | b"shpinst" => {
                    self.saw_shppict = false;
                    self.record_unsupported_shape();
                    Some(Destination::Skip)
                }
                b"nesttableprops" => {
                    self.saw_shppict = false;
                    self.warn_nested_table();
                    Some(Destination::Skip)
                }
                _ if is_header_or_footer(word) => {
                    self.saw_shppict = false;
                    self.warn_header_footer();
                    Some(Destination::Skip)
                }
                _ if is_skip_destination(word) => {
                    self.saw_shppict = false;
                    Some(Destination::Skip)
                }
                _ => None,
            },
            Destination::ColorTable
            | Destination::InfoField(_)
            | Destination::Pict
            | Destination::FieldInst
            | Destination::ListLevel
            | Destination::ListOverride
            | Destination::ListText
            | Destination::Pn
            | Destination::Skip => None,
        };
        Ok(next)
    }

    fn record_unsupported_footnote(&mut self) {
        self.features.footnotes = self.features.footnotes.saturating_add(1);
        if !self.warned_footnote {
            self.warned_footnote = true;
            self.content_warnings.push(ContentWarning::UnreadablePart {
                part: "rtf:footnote".into(),
                reason: "RTF footnotes are not modeled yet".into(),
            });
        }
    }

    fn warn_header_footer(&mut self) {
        if !self.warned_header_footer {
            self.warned_header_footer = true;
            self.content_warnings.push(ContentWarning::UnreadablePart {
                part: "rtf:header_footer".into(),
                reason: "RTF headers and footers are not modeled yet".into(),
            });
        }
    }

    fn warn_nested_table(&mut self) {
        if !self.warned_nested_table {
            self.warned_nested_table = true;
            self.content_warnings.push(ContentWarning::UnreadablePart {
                part: "rtf:nested_table".into(),
                reason: "RTF nested tables are not modeled yet".into(),
            });
        }
    }

    fn record_unsupported_shape(&mut self) {
        self.features.floating_shapes = self.features.floating_shapes.saturating_add(1);
        if !self.warned_shape {
            self.warned_shape = true;
            self.content_warnings.push(ContentWarning::UnreadablePart {
                part: "rtf:shape".into(),
                reason: "RTF drawing shapes are not modeled yet".into(),
            });
        }
    }

    fn handle_font_table_word(&mut self, word: &[u8], param: Option<i32>) {
        match word {
            b"f" => {
                if self.font_builder.active && !self.font_builder.name_bytes.is_empty() {
                    self.commit_font_entry();
                }
                self.font_builder.active = true;
                self.font_builder.id = param.unwrap_or(0);
            }
            b"fcharset" => {
                if let Some(cs) = param {
                    if let Some(cp) = RtfEncoding::codepage_from_fcharset(cs) {
                        self.font_builder.codepage = Some(cp);
                    }
                }
            }
            b"cpg" => {
                if let Some(cp) = param.and_then(|v| u16::try_from(v).ok()) {
                    self.font_builder.codepage = Some(cp);
                }
            }
            _ => {}
        }
    }

    fn commit_font_entry(&mut self) {
        if !self.font_builder.active {
            return;
        }
        let id = self.font_builder.id;
        let codepage = self.font_builder.codepage;
        let raw_name = std::mem::take(&mut self.font_builder.name_bytes);
        self.font_builder.reset();

        if self.font_table.len() >= MAX_TABLE_ENTRIES && !self.font_table.contains_key(&id) {
            return;
        }

        let enc = codepage
            .map(RtfEncoding::from_codepage)
            .unwrap_or(self.default_encoding);
        let decoded = enc.decode_bytes(&raw_name, None);
        let name = decoded.trim().trim_end_matches(';').trim().to_string();
        let symbol_font = SymbolFont::named(&name);
        self.font_table.insert(
            id,
            FontDef {
                name,
                codepage,
                symbol_font,
            },
        );
    }

    fn handle_color_table_word(&mut self, word: &[u8], param: Option<i32>) {
        let clamped = param.unwrap_or(0).clamp(0, 255) as u8;
        match word {
            b"red" => {
                self.color_builder.has_component = true;
                self.color_builder.r = clamped;
            }
            b"green" => {
                self.color_builder.has_component = true;
                self.color_builder.g = clamped;
            }
            b"blue" => {
                self.color_builder.has_component = true;
                self.color_builder.b = clamped;
            }
            _ => {}
        }
    }

    fn commit_color_entry(&mut self) {
        if self.color_table.len() < MAX_TABLE_ENTRIES {
            let entry = if self.color_builder.has_component {
                Some(Color::rgb(
                    self.color_builder.r,
                    self.color_builder.g,
                    self.color_builder.b,
                ))
            } else {
                None
            };
            self.color_table.push(entry);
        }
        self.color_builder.reset();
    }

    fn handle_pn_word(&mut self, word: &[u8], param: Option<i32>) {
        match word {
            b"pnlvlblt" => {
                self.pn_builder.ordered = Some(false);
                self.pn_builder.level = 0;
            }
            b"pnlvlbody" | b"pndec" | b"pnlcltr" | b"pnucltr" | b"pnlcrm" | b"pnucrm" => {
                self.pn_builder.ordered = Some(true);
            }
            b"pnlvl" => {
                self.pn_builder.ordered = Some(true);
                if let Some(level) = param {
                    if (1..=9).contains(&level) {
                        self.pn_builder.level = (level - 1) as u8;
                    }
                }
            }
            _ => {}
        }
    }

    fn handle_list_text_word(&mut self, word: &[u8], param: Option<i32>) -> Result<()> {
        self.flush_pending_bytes()?;
        if !matches!(word, b"u" | b"uc") {
            self.flush_dangling_surrogate()?;
        }
        match word {
            b"f" => {
                if let Some(top) = self.stack.last_mut() {
                    top.font_id = param;
                }
                Ok(())
            }
            b"plain" => {
                let default_font_id = self
                    .default_font_id
                    .or_else(|| self.font_table.contains_key(&0).then_some(0));
                if let Some(top) = self.stack.last_mut() {
                    top.font_id = default_font_id;
                }
                Ok(())
            }
            // Ignore `\pard` inside `{\listtext\pard\plain ...}` so it never
            // resets the enclosing paragraph's properties.
            b"pard" => Ok(()),
            _ => self.handle_text_escape_word(word, param),
        }
    }

    fn handle_text_escape_word(&mut self, word: &[u8], param: Option<i32>) -> Result<()> {
        match word {
            b"uc" => {
                let uc = param.unwrap_or(1).clamp(0, i32::from(MAX_UC_SKIP)) as u8;
                if let Some(top) = self.stack.last_mut() {
                    top.uc = uc;
                }
            }
            b"u" => {
                self.flush_pending_bytes()?;
                if let Some(n) = param {
                    self.emit_unicode_escape(n)?;
                }
            }
            b"tab" => {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\t')?;
            }
            b"emdash" => {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\u{2014}')?;
            }
            b"endash" => {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\u{2013}')?;
            }
            b"lquote" => {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\u{2018}')?;
            }
            b"rquote" => {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\u{2019}')?;
            }
            b"ldblquote" => {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\u{201C}')?;
            }
            b"rdblquote" => {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\u{201D}')?;
            }
            b"bullet" => {
                self.flush_pending_bytes()?;
                self.flush_dangling_surrogate()?;
                self.emit_decoded_char('\u{2022}')?;
            }
            _ => {}
        }
        Ok(())
    }

    fn handle_body_word(&mut self, word: &[u8], param: Option<i32>) -> Result<()> {
        self.saw_shppict = false;
        // Any control word in Body ends a pending DBCS byte run so encoding/style
        // switches never merge bytes across boundaries.
        self.flush_pending_bytes()?;

        // Flush a dangling high surrogate unless the word is `\u` itself or `\uc`
        // (or pure formatting that may sit between surrogate halves).
        if !matches!(word, b"u" | b"uc") {
            self.flush_dangling_surrogate()?;
        }

        let flag = param != Some(0);
        match word {
            // Document-level encoding and default font.
            b"ansicpg" => {
                if let Some(cp) = param.and_then(|v| u16::try_from(v).ok()) {
                    self.default_codepage = cp;
                    self.default_encoding = RtfEncoding::from_codepage(cp);
                }
            }
            b"ansi" => {
                self.default_codepage = 1252;
                self.default_encoding = RtfEncoding::from_codepage(1252);
            }
            b"mac" => {
                self.default_codepage = 10000;
                self.default_encoding = RtfEncoding::from_codepage(10000);
            }
            b"pc" => {
                self.default_codepage = 437;
                self.default_encoding = RtfEncoding::Cp437;
            }
            b"pca" => {
                self.default_codepage = 850;
                self.default_encoding = RtfEncoding::Cp850;
            }
            b"deff" => {
                self.default_font_id = param;
                if let Some(top) = self.stack.last_mut() {
                    if top.font_id.is_none() {
                        top.font_id = param;
                    }
                }
            }

            // Unicode and special inline characters.
            b"uc" | b"u" | b"tab" | b"emdash" | b"endash" | b"lquote" | b"rquote"
            | b"ldblquote" | b"rdblquote" | b"bullet" => {
                return self.handle_text_escape_word(word, param);
            }
            b"line" => {
                self.emit_decoded_char('\n')?;
            }
            b"par" => {
                self.finish_paragraph()?;
            }
            b"page" => {
                if self.in_table {
                    self.finish_paragraph()?;
                } else {
                    self.flush_table()?;
                    if !self.current_runs.is_empty() || self.para_touched {
                        self.finish_paragraph()?;
                    }
                    if !self.budget.charge_raw_bytes(STRUCTURAL_BLOCK_RAW_BYTES) {
                        return self.budget.ensure_within_rtf_limit();
                    }
                    self.blocks.push(Block::PageBreak);
                }
            }
            b"object" => {
                self.features.ole_objects = self.features.ole_objects.saturating_add(1);
            }

            // Character run properties.
            b"plain" => {
                let default_font_id = self
                    .default_font_id
                    .or_else(|| self.font_table.contains_key(&0).then_some(0));
                let default_font_name = default_font_id
                    .and_then(|id| self.font_table.get(&id))
                    .map(|f| f.name.clone())
                    .filter(|n| !n.is_empty());
                if let Some(top) = self.stack.last_mut() {
                    top.char_props = CharProps {
                        font: default_font_name,
                        ..CharProps::default()
                    };
                    top.font_id = default_font_id;
                }
            }
            b"b" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.bold = flag;
                }
            }
            b"i" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.italic = flag;
                }
            }
            b"ul" | b"uld" | b"uldb" | b"ulw" | b"ulth" | b"ulwave" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.underline = flag;
                }
            }
            b"ulnone" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.underline = false;
                }
            }
            b"strike" | b"striked" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.strike = flag;
                }
            }
            b"v" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.hidden = flag;
                }
            }
            b"fs" => {
                let size = param.and_then(|v| u16::try_from(v).ok()).filter(|&v| v > 0);
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.size_half_pt = size;
                }
            }
            b"f" => {
                let font_name = param
                    .and_then(|id| self.font_table.get(&id))
                    .map(|f| f.name.clone())
                    .filter(|n| !n.is_empty());
                if let Some(top) = self.stack.last_mut() {
                    top.font_id = param;
                    top.char_props.font = font_name;
                }
            }
            b"cf" => {
                let color = self.lookup_color(param);
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.color = color;
                }
            }
            b"highlight" | b"chcbpat" => {
                let highlight = self
                    .lookup_color(param)
                    .map(|c| color_to_highlight_name(c).to_string());
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.highlight = highlight;
                }
            }
            b"super" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.vert_align = VertAlign::Super;
                }
            }
            b"sub" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.vert_align = VertAlign::Sub;
                }
            }
            b"nosupersub" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.vert_align = VertAlign::Baseline;
                }
            }
            b"caps" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.caps = flag;
                }
            }
            b"scaps" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.small_caps = flag;
                }
            }
            b"rtlch" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.rtl = true;
                }
            }
            b"ltrch" => {
                if let Some(top) = self.stack.last_mut() {
                    top.char_props.rtl = false;
                }
            }

            // Paragraph properties.
            b"pard" => {
                if self.in_table && (!self.current_runs.is_empty() || self.para_touched) {
                    self.finish_paragraph()?;
                }
                self.para_props = ParaProps::default();
                self.para_ls = None;
                self.para_ilvl = 0;
                self.pending_list_label.clear();
                self.raw_sl = None;
                self.sl_mult = false;
                self.in_table = false;
            }
            b"ls" => {
                let ls = param.unwrap_or(0);
                if ls > 0 {
                    self.para_ls = Some(ls);
                    self.refresh_para_list();
                } else {
                    self.para_ls = None;
                    self.para_props.list = None;
                }
            }
            b"ilvl" => {
                let level = param.unwrap_or(0).clamp(0, 8) as u8;
                self.para_ilvl = level;
                if self.para_ls.is_some() {
                    self.refresh_para_list();
                } else if let Some(list) = self.para_props.list.as_mut() {
                    list.level = level;
                }
            }
            b"ql" => self.para_props.align = Align::Left,
            b"qc" => self.para_props.align = Align::Center,
            b"qr" => self.para_props.align = Align::Right,
            b"qj" => self.para_props.align = Align::Justify,
            b"sb" => self.para_props.spacing.before_pt = non_negative_twips_to_pt(param),
            b"sa" => self.para_props.spacing.after_pt = non_negative_twips_to_pt(param),
            b"sl" => {
                self.raw_sl = param;
                self.recompute_line_spacing();
            }
            b"slmult" => {
                self.sl_mult = param == Some(1);
                self.recompute_line_spacing();
            }
            b"li" => self.para_props.indent.left_pt = positive_twips_to_pt(param),
            b"ri" => self.para_props.indent.right_pt = positive_twips_to_pt(param),
            b"fi" => {
                let value = param.unwrap_or(0);
                if value > 0 {
                    self.para_props.indent.first_line_pt = Some(value as f32 / 20.0);
                    self.para_props.indent.hanging_pt = None;
                } else if value < 0 {
                    self.para_props.indent.first_line_pt = None;
                    self.para_props.indent.hanging_pt = Some(f64::from(value).abs() as f32 / 20.0);
                } else {
                    self.para_props.indent.first_line_pt = None;
                    self.para_props.indent.hanging_pt = None;
                }
            }
            b"cbpat" => self.para_props.shading = self.lookup_color(param),
            b"pagebb" => self.para_props.page_break_before = true,
            b"rtlpar" => self.para_props.bidi = true,
            b"ltrpar" => self.para_props.bidi = false,
            b"outlinelevel" => {
                if let Some(level) = param {
                    if (0..=8).contains(&level) {
                        let lvl = level as u8;
                        self.para_props.outline_level = Some(lvl);
                        self.para_props.heading_level = (lvl < 6).then_some(lvl + 1);
                    } else {
                        self.para_props.outline_level = None;
                        self.para_props.heading_level = None;
                    }
                }
            }

            // Flat table properties & delimiters.
            b"trowd" => {
                self.row_def = RowDef::default();
            }
            b"trhdr" => {
                self.row_def.is_header = true;
            }
            b"trql" => self.row_def.align = Some(Align::Left),
            b"trqc" => self.row_def.align = Some(Align::Center),
            b"trqr" => self.row_def.align = Some(Align::Right),
            b"clcbpat" => self.row_def.pending_shading = self.lookup_color(param),
            b"clvertalt" => self.row_def.pending_valign = VCell::Top,
            b"clvertalc" => self.row_def.pending_valign = VCell::Center,
            b"clvertalb" => self.row_def.pending_valign = VCell::Bottom,
            b"cellx" => {
                if self.row_def.cells.len() >= MAX_ROW_CELLS {
                    return Err(Error::Rtf(format!(
                        "RTF table exceeds {MAX_ROW_CELLS} cells per row"
                    )));
                }
                let shading = self.row_def.pending_shading.take();
                let valign = std::mem::take(&mut self.row_def.pending_valign);
                self.row_def.cells.push(CellDef {
                    right_twips: param.unwrap_or(0),
                    shading,
                    valign,
                });
            }
            b"intbl" => {
                self.in_table = true;
            }
            b"cell" => {
                self.finish_cell()?;
            }
            b"row" => {
                self.finish_row()?;
            }
            b"itap" if param.unwrap_or(1) >= 2 => {
                self.warn_nested_table();
            }
            b"nestcell" => {
                self.warn_nested_table();
                if !self.current_runs.is_empty() || self.para_touched {
                    self.finish_paragraph()?;
                }
            }
            b"nestrow" => {
                self.warn_nested_table();
                self.features.nested_tables = self.features.nested_tables.saturating_add(1);
                if !self.current_runs.is_empty() || self.para_touched {
                    self.finish_paragraph()?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn refresh_para_list(&mut self) {
        let Some(ls) = self.para_ls else {
            return;
        };
        let ordered = self
            .list_overrides
            .get(&ls)
            .and_then(|list_id| self.list_table.get(list_id))
            .and_then(|levels| levels.get(usize::from(self.para_ilvl)).copied())
            .unwrap_or(true);
        let existing_label = self
            .para_props
            .list
            .as_mut()
            .map(|l| std::mem::take(&mut l.label))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| std::mem::take(&mut self.pending_list_label));
        self.para_props.list = Some(ListInfo {
            level: self.para_ilvl,
            ordered,
            label: existing_label,
        });
    }

    fn handle_hex_byte(&mut self, byte: u8) -> Result<()> {
        let dest = self.current_dest();
        match dest {
            Destination::Skip
            | Destination::ColorTable
            | Destination::Info
            | Destination::ShpPict
            | Destination::NonShpPict
            | Destination::Pict
            | Destination::Field
            | Destination::ListTable
            | Destination::ListEntry
            | Destination::ListLevel
            | Destination::ListOverrideTable
            | Destination::ListOverride
            | Destination::Pn => return Ok(()),
            Destination::FontTable | Destination::FontEntry => {
                if self.font_builder.active
                    && self.font_builder.name_bytes.len() < MAX_FONT_NAME_BYTES
                {
                    self.font_builder.name_bytes.push(byte);
                }
                return Ok(());
            }
            Destination::Body
            | Destination::InfoField(_)
            | Destination::FieldInst
            | Destination::ListText => {}
        }

        if dest == Destination::Body {
            self.saw_shppict = false;
        }
        if let Some(top) = self.stack.last_mut() {
            top.group_just_started = false;
            top.ignorable_pending = false;
        }
        if self.consume_ansi_skip_unit() {
            return Ok(());
        }
        self.flush_dangling_surrogate()?;
        self.pending_bytes.push(byte);
        if self.pending_bytes.len() >= PENDING_BYTES_FLUSH_THRESHOLD {
            self.flush_pending_bytes_streaming(false)?;
        }
        Ok(())
    }

    fn handle_text_bytes(&mut self, slice: &[u8]) -> Result<()> {
        let dest = self.current_dest();
        match dest {
            Destination::Skip
            | Destination::Info
            | Destination::ShpPict
            | Destination::NonShpPict
            | Destination::Field
            | Destination::ListTable
            | Destination::ListEntry
            | Destination::ListLevel
            | Destination::ListOverrideTable
            | Destination::ListOverride
            | Destination::Pn => return Ok(()),
            Destination::Pict => {
                let remaining = self
                    .max_total_media_bytes
                    .saturating_sub(self.media_bytes_used);
                if let Some(builder) = self.pict_builder.as_mut() {
                    builder.push_hex_text(
                        slice,
                        self.skip_image_bytes,
                        self.media_budget_exhausted,
                        remaining,
                    );
                }
                return Ok(());
            }
            Destination::ColorTable => {
                for &b in slice {
                    if b == b';' {
                        self.commit_color_entry();
                    }
                }
                return Ok(());
            }
            Destination::FontTable | Destination::FontEntry => {
                for &b in slice {
                    if b == b';' {
                        self.commit_font_entry();
                    } else if self.font_builder.active
                        && self.font_builder.name_bytes.len() < MAX_FONT_NAME_BYTES
                    {
                        self.font_builder.name_bytes.push(b);
                    }
                }
                return Ok(());
            }
            Destination::Body
            | Destination::InfoField(_)
            | Destination::FieldInst
            | Destination::ListText => {}
        }

        if dest == Destination::Body {
            self.saw_shppict = false;
        }
        if let Some(top) = self.stack.last_mut() {
            top.group_just_started = false;
            top.ignorable_pending = false;
        }

        let skip = self.stack.last_mut().map_or(0, |top| {
            let take = usize::from(top.ansi_skip).min(slice.len());
            top.ansi_skip = top.ansi_skip.saturating_sub(take as u8);
            take
        });
        let rest = &slice[skip..];
        if rest.is_empty() {
            return Ok(());
        }

        self.flush_dangling_surrogate()?;
        let mut remaining = rest;
        while !remaining.is_empty() {
            let space = PENDING_BYTES_FLUSH_THRESHOLD.saturating_sub(self.pending_bytes.len());
            let take = remaining.len().min(space.max(1));
            self.pending_bytes.extend_from_slice(&remaining[..take]);
            remaining = &remaining[take..];
            if self.pending_bytes.len() >= PENDING_BYTES_FLUSH_THRESHOLD {
                self.flush_pending_bytes_streaming(false)?;
            }
        }
        Ok(())
    }

    fn consume_ansi_skip_unit(&mut self) -> bool {
        if let Some(top) = self.stack.last_mut() {
            if top.ansi_skip > 0 {
                top.ansi_skip -= 1;
                return true;
            }
        }
        false
    }

    fn clear_ansi_skip(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            top.ansi_skip = 0;
        }
    }

    fn flush_pending_bytes_streaming(&mut self, last: bool) -> Result<()> {
        if self.pending_bytes.is_empty() && (!last || self.stream_decoder.is_none()) {
            return Ok(());
        }
        let (enc, symbol) = self.active_encoding_and_symbol();
        if let Some(existing) = self.stream_decoder.as_ref() {
            if !existing.matches(enc, symbol) {
                self.stream_decoder = None;
            }
        }
        let mut decoder = self
            .stream_decoder
            .take()
            .unwrap_or_else(|| StreamDecoder::new(enc, symbol));
        let mut scratch = std::mem::take(&mut self.decode_scratch);
        scratch.clear();
        decoder.decode_chunk(&self.pending_bytes, last, &mut scratch);
        self.pending_bytes.clear();
        if !last {
            self.stream_decoder = Some(decoder);
        }
        let emit_result = self.emit_decoded_str(&scratch);
        scratch.clear();
        self.decode_scratch = scratch;
        emit_result
    }

    fn flush_pending_bytes(&mut self) -> Result<()> {
        self.flush_pending_bytes_streaming(true)
    }

    fn emit_unicode_escape(&mut self, n: i32) -> Result<()> {
        // RTF `\uN` stores signed 16-bit UTF-16 code units: negative values map via `N + 65536`.
        let unit = if n < 0 {
            match u16::try_from(i64::from(n) + 65_536) {
                Ok(u) => u,
                Err(_) => return Ok(()),
            }
        } else if let Ok(u) = u16::try_from(n) {
            u
        } else if let Ok(codepoint) = u32::try_from(n) {
            if let Some(ch) = char::from_u32(codepoint) {
                self.flush_dangling_surrogate()?;
                self.emit_unicode_char(ch)?;
                self.arm_ansi_skip();
            }
            return Ok(());
        } else {
            return Ok(());
        };

        if (0xD800..=0xDBFF).contains(&unit) {
            self.flush_dangling_surrogate()?;
            self.pending_high_surrogate = Some(unit);
            self.arm_ansi_skip();
            return Ok(());
        }

        if (0xDC00..=0xDFFF).contains(&unit) {
            let ch = if let Some(high) = self.pending_high_surrogate.take() {
                let combined =
                    0x10000 + (((u32::from(high) - 0xD800) << 10) | (u32::from(unit) - 0xDC00));
                char::from_u32(combined).unwrap_or('\u{FFFD}')
            } else {
                '\u{FFFD}'
            };
            self.emit_unicode_char(ch)?;
            self.arm_ansi_skip();
            return Ok(());
        }

        self.flush_dangling_surrogate()?;
        let ch = char::from_u32(u32::from(unit)).unwrap_or('\u{FFFD}');
        self.emit_unicode_char(ch)?;
        self.arm_ansi_skip();
        Ok(())
    }

    fn emit_unicode_char(&mut self, ch: char) -> Result<()> {
        let (_, symbol) = self.active_encoding_and_symbol();
        let mapped = symbol.and_then(|sf| sf.to_unicode(ch)).unwrap_or(ch);
        self.emit_decoded_char(mapped)
    }

    fn arm_ansi_skip(&mut self) {
        if let Some(top) = self.stack.last_mut() {
            top.ansi_skip = top.uc;
        }
    }

    fn flush_dangling_surrogate(&mut self) -> Result<()> {
        if self.pending_high_surrogate.take().is_some() {
            self.emit_decoded_char('\u{FFFD}')?;
        }
        Ok(())
    }

    fn emit_decoded_char(&mut self, ch: char) -> Result<()> {
        let mut buf = [0u8; 4];
        let s = ch.encode_utf8(&mut buf);
        self.emit_decoded_str(s)
    }

    fn emit_decoded_str(&mut self, s: &str) -> Result<()> {
        if s.is_empty() {
            return Ok(());
        }
        let dest = self.current_dest();
        match dest {
            Destination::InfoField(_) => {
                if !self.budget.charge_str(s) {
                    return self.budget.ensure_within_rtf_limit();
                }
                self.info_buf.push_str(s);
            }
            Destination::FieldInst => {
                if !self.budget.charge_str(s) {
                    return self.budget.ensure_within_rtf_limit();
                }
                if let Some(ctx) = self.field_stack.last_mut() {
                    push_capped_str(&mut ctx.inst_buf, s, MAX_FIELD_INST_BYTES);
                }
            }
            Destination::ListText => {
                if !self.budget.charge_str(s) {
                    return self.budget.ensure_within_rtf_limit();
                }
                push_capped_str(&mut self.list_text_buf, s, MAX_LIST_LABEL_BYTES);
            }
            Destination::Body => {
                if !self.budget.charge_str(s) {
                    return self.budget.ensure_within_rtf_limit();
                }
                if !self.in_table {
                    self.flush_table()?;
                }
                self.para_touched = true;
                let (mut props, field_role) = self
                    .stack
                    .last()
                    .map(|top| (top.char_props.clone(), top.field_role.clone()))
                    .unwrap_or_else(|| (CharProps::default(), FieldRole::None));
                if props.font.is_none() {
                    if let Some(font_id) = self.stack.last().and_then(|top| top.font_id) {
                        if let Some(font) = self.font_table.get(&font_id) {
                            if !font.name.is_empty() {
                                props.font = Some(font.name.clone());
                            }
                        }
                    }
                }
                if let Some(last) = self.current_runs.last_mut() {
                    if last.props == props && last.field == field_role && last.image.is_none() {
                        last.text.push_str(s);
                        return Ok(());
                    }
                }
                self.current_runs.push(Run {
                    text: s.to_string(),
                    props,
                    field: field_role,
                    ..Run::default()
                });
            }
            _ => {}
        }
        Ok(())
    }

    fn finish_paragraph(&mut self) -> Result<()> {
        self.clear_ansi_skip();
        if !self.budget.charge_raw_bytes(STRUCTURAL_BLOCK_RAW_BYTES) {
            return self.budget.ensure_within_rtf_limit();
        }
        let mut runs = std::mem::take(&mut self.current_runs);
        self.para_touched = false;
        self.pending_list_label.clear();
        let props = self.para_props.clone();
        if let Some(list) = self.para_props.list.as_mut() {
            list.label.clear();
        }

        // Promote a standalone image-only body paragraph to `Block::Image`,
        // matching the `.doc`/`.docx` model convention.
        if !self.in_table
            && props.heading_level.is_none()
            && props.list.is_none()
            && runs.len() == 1
            && runs[0].text.is_empty()
            && runs[0].field == FieldRole::None
            && runs[0].image.is_some()
        {
            if let Some(image) = runs.pop().and_then(|run| run.image) {
                self.flush_table()?;
                self.blocks.push(Block::Image(image));
                return Ok(());
            }
        }

        let paragraph = Paragraph { props, runs };
        if self.in_table {
            self.current_cell_blocks.push(Block::Paragraph(paragraph));
        } else {
            self.flush_table()?;
            self.blocks.push(Block::Paragraph(paragraph));
        }
        Ok(())
    }

    fn finish_cell(&mut self) -> Result<()> {
        self.clear_ansi_skip();
        // Orphan `\cell` outside any table context must not wrap plain text into a 1x1 table.
        if !self.in_table
            && self.current_cell_blocks.is_empty()
            && self.current_row_cells.is_empty()
        {
            if !self.current_runs.is_empty() || self.para_touched {
                self.finish_paragraph()?;
            }
            return Ok(());
        }
        if !self.budget.charge_raw_bytes(STRUCTURAL_BLOCK_RAW_BYTES) {
            return self.budget.ensure_within_rtf_limit();
        }
        if !self.current_runs.is_empty() || self.para_touched {
            let runs = std::mem::take(&mut self.current_runs);
            self.para_touched = false;
            self.pending_list_label.clear();
            let props = self.para_props.clone();
            if let Some(list) = self.para_props.list.as_mut() {
                list.label.clear();
            }
            self.current_cell_blocks
                .push(Block::Paragraph(Paragraph { props, runs }));
        }
        if self.current_row_cells.len() >= MAX_ROW_CELLS {
            return Err(Error::Rtf(format!(
                "RTF table exceeds {MAX_ROW_CELLS} cells per row"
            )));
        }
        self.total_cells = self.total_cells.saturating_add(1);
        if self.total_cells > MAX_TOTAL_CELLS {
            return Err(Error::Rtf(format!(
                "RTF table exceeds {MAX_TOTAL_CELLS} total cells"
            )));
        }
        let cell = Cell {
            blocks: std::mem::take(&mut self.current_cell_blocks),
            ..Cell::default()
        };
        self.current_row_cells.push(cell);
        Ok(())
    }

    fn finish_row(&mut self) -> Result<()> {
        self.clear_ansi_skip();
        // Orphan `\row` outside any table context must not wrap plain text into a 1x1 table.
        if !self.in_table
            && self.current_cell_blocks.is_empty()
            && self.current_row_cells.is_empty()
        {
            if !self.current_runs.is_empty() || self.para_touched {
                self.finish_paragraph()?;
            }
            return Ok(());
        }
        if !self.current_runs.is_empty() || !self.current_cell_blocks.is_empty() {
            self.finish_cell()?;
        }
        let mut cells = std::mem::take(&mut self.current_row_cells);
        if cells.is_empty() {
            return Ok(());
        }
        if !self.budget.charge_raw_bytes(STRUCTURAL_BLOCK_RAW_BYTES) {
            return self.budget.ensure_within_rtf_limit();
        }

        let col_widths = compute_col_widths(&self.row_def.cells);
        for (idx, cell) in cells.iter_mut().enumerate() {
            if let Some(def) = self.row_def.cells.get(idx) {
                cell.shading = def.shading;
                cell.valign = def.valign;
            }
            if let Some(&w) = col_widths.get(idx) {
                cell.width_pct = Some(w);
            }
            if self.row_def.is_header {
                cell.is_header = true;
            }
        }

        let table = self.pending_table.get_or_insert_with(Table::default);
        if table.col_widths_pct.is_empty() && !col_widths.is_empty() {
            table.col_widths_pct = col_widths;
        }
        if table.align.is_none() && self.row_def.align.is_some() {
            table.align = self.row_def.align;
        }
        if self.row_def.is_header && table.header_rows == table.rows.len() {
            table.header_rows = table.header_rows.saturating_add(1);
        }
        table.rows.push(Row { cells });
        Ok(())
    }

    fn flush_table(&mut self) -> Result<()> {
        if !self.current_cell_blocks.is_empty() || !self.current_row_cells.is_empty() {
            self.finish_row()?;
        }
        if let Some(table) = self.pending_table.take() {
            if !table.rows.is_empty() {
                self.blocks.push(Block::Table(table));
            }
        }
        Ok(())
    }

    fn lookup_color(&self, index: Option<i32>) -> Option<Color> {
        let idx = usize::try_from(index?).ok()?;
        self.color_table.get(idx).copied().flatten()
    }

    fn recompute_line_spacing(&mut self) {
        self.para_props.spacing.line_pct = match (self.raw_sl, self.sl_mult) {
            (Some(sl), true) if sl > 0 => Some((sl as f32 / 240.0).max(0.1)),
            _ => None,
        };
    }
}

fn push_capped_str(buf: &mut String, s: &str, max_bytes: usize) {
    if buf.len() >= max_bytes {
        return;
    }
    let remaining = max_bytes - buf.len();
    if s.len() <= remaining {
        buf.push_str(s);
        return;
    }
    let mut end = remaining;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    buf.push_str(&s[..end]);
}

fn resolve_field_role(instruction: &str, saw_inst: bool) -> FieldRole {
    if !saw_inst {
        return FieldRole::None;
    }
    if let Some(url) = hyperlink_field_url(instruction) {
        return FieldRole::Hyperlink { url };
    }
    let normalized = normalize_field_instruction(instruction);
    if normalized.is_empty() {
        FieldRole::Other
    } else {
        FieldRole::Simple {
            instruction: normalized,
        }
    }
}

fn non_negative_twips_to_pt(param: Option<i32>) -> Option<f32> {
    let v = param?;
    if v >= 0 {
        Some(v as f32 / 20.0)
    } else {
        None
    }
}

fn positive_twips_to_pt(param: Option<i32>) -> Option<f32> {
    let v = param?;
    if v > 0 {
        Some(v as f32 / 20.0)
    } else {
        None
    }
}

fn compute_col_widths(defs: &[CellDef]) -> Vec<f32> {
    if defs.is_empty() {
        return Vec::new();
    }
    let mut raw = Vec::with_capacity(defs.len());
    let mut prev = 0i64;
    let mut total = 0.0f64;
    for def in defs {
        let right = i64::from(def.right_twips);
        let width = (right - prev).max(0) as f64;
        prev = right;
        raw.push(width);
        total += width;
    }
    if total <= 0.0 {
        return Vec::new();
    }
    raw.into_iter().map(|w| (w / total) as f32).collect()
}

fn is_header_or_footer(word: &[u8]) -> bool {
    matches!(
        word,
        b"header"
            | b"headerl"
            | b"headerr"
            | b"headerf"
            | b"footer"
            | b"footerl"
            | b"footerr"
            | b"footerf"
    )
}

fn is_skip_destination(word: &[u8]) -> bool {
    matches!(
        word,
        b"stylesheet"
            | b"revtbl"
            | b"rsidtbl"
            | b"mmathPr"
            | b"themedata"
            | b"colorschememapping"
            | b"datastore"
            | b"latentstyles"
            | b"generator"
            | b"xmlnstbl"
            | b"bkmkstart"
            | b"bkmkend"
            | b"xe"
            | b"tc"
            | b"rxe"
            | b"tcn"
            | b"pgdsctbl"
            | b"filetbl"
            | b"datafield"
            | b"objdata"
            | b"objclass"
            | b"objname"
            | b"atnid"
            | b"atnauthor"
            | b"annotation"
            | b"atnref"
            | b"atntime"
            | b"atrfstart"
            | b"atrfend"
            | b"company"
            | b"operator"
            | b"creatim"
            | b"revtim"
            | b"printim"
            | b"buptim"
            | b"userprops"
            | b"private1"
            | b"panose"
            | b"falt"
            | b"fname"
            | b"fbias"
            | b"pgptbl"
            | b"defchp"
            | b"defpap"
            | b"sp"
            | b"sn"
            | b"sv"
            | b"blipuid"
            | b"picprop"
            | b"leveltext"
            | b"levelnumbers"
            | b"listname"
            | b"pntxtb"
            | b"pntxta"
    )
}

fn compute_stats(blocks: &[Block]) -> Stats {
    fn walk(blocks: &[Block], stats: &mut Stats, tables: &mut usize, figures: &mut usize) {
        for block in blocks {
            match block {
                Block::Paragraph(p) => {
                    stats.paragraphs = stats.paragraphs.saturating_add(1);
                    for run in &p.runs {
                        stats.text_chars =
                            stats.text_chars.saturating_add(run.text.chars().count());
                        if run.image.is_some() {
                            *figures = figures.saturating_add(1);
                        }
                    }
                }
                Block::Table(t) => {
                    *tables = tables.saturating_add(1);
                    for row in &t.rows {
                        for cell in &row.cells {
                            walk(&cell.blocks, stats, tables, figures);
                        }
                    }
                }
                Block::Image(_) => {
                    *figures = figures.saturating_add(1);
                }
                Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
            }
        }
    }

    let mut stats = Stats::default();
    let mut tables = 0usize;
    let mut figures = 0usize;
    walk(blocks, &mut stats, &mut tables, &mut figures);
    stats.tables = u16::try_from(tables).unwrap_or(u16::MAX);
    stats.figures = u16::try_from(figures).unwrap_or(u16::MAX);
    stats
}

fn flatten_blocks(blocks: &[Block], out: &mut String) {
    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                for run in &p.runs {
                    out.push_str(&run.text);
                }
                out.push('\n');
            }
            Block::Table(t) => {
                for row in &t.rows {
                    for (idx, cell) in row.cells.iter().enumerate() {
                        if idx > 0 {
                            out.push('\t');
                        }
                        let cell_text = cell.text().replace('\n', " ");
                        out.push_str(&cell_text);
                    }
                    out.push('\n');
                }
            }
            Block::Image(_) | Block::Chart(_) | Block::PageBreak | Block::SectionBreak(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_rtf_accepts_bom_whitespace_and_rejects_plain_text() {
        assert!(is_rtf(b"{\\rtf1\\ansi hello}"));
        assert!(is_rtf(b"{\\rtf}"));
        assert!(is_rtf(b"\xEF\xBB\xBF   \r\n\t{\\rtf1\\ansi}"));
        assert!(!is_rtf(b""));
        assert!(!is_rtf(b"{\\rtfx}"));
        assert!(!is_rtf(b"{\"rtf\": 1}"));
        let too_much_ws = [vec![b' '; 65], b"{\\rtf1}".to_vec()].concat();
        assert!(!is_rtf(&too_much_ws));
        let max_ws = [vec![b' '; 64], b"{\\rtf1}".to_vec()].concat();
        assert!(is_rtf(&max_ws));
    }

    #[test]
    fn parses_korean_cp949_and_unicode_surrogates() {
        let rtf = br#"{\rtf1\ansi\ansicpg949{\fonttbl{\f0\fcharset129 Batang;}}\f0 \'c7\'d1\'b1\'db \uc2\u54620\'c7\'d1 \uc1\u-10179?\u-8704?}"#;
        let state = open_with_limits(rtf, &DocumentLimits::default()).ok();
        assert!(state.is_some());
        if let Some(state) = state {
            assert_eq!(state.text, "한글 한 😀");
            assert_eq!(state.model.meta.codepage, 949);
        }
    }

    #[test]
    fn skips_ignorable_and_extracts_png_pict_without_hex_leak() {
        let rtf = br#"{\rtf1\ansi{\*\generator TestGen 1.0}{\stylesheet{\s0 Normal;}}{\pict\pngblip 89504e470d0a1a0a}Visible body}"#;
        let state = open_with_limits(rtf, &DocumentLimits::default()).ok();
        assert!(state.is_some());
        if let Some(state) = state {
            assert_eq!(state.text, "Visible body");
            assert_eq!(state.model.meta.stats.figures, 1);
            assert!(state.content_warnings.is_empty());
        }
    }

    #[test]
    fn enforces_group_depth_limit() {
        let mut rtf = b"{\\rtf1".to_vec();
        rtf.extend(std::iter::repeat_n(b'{', 512));
        rtf.extend_from_slice(b"x");
        rtf.extend(std::iter::repeat_n(b'}', 513));
        let err = open_with_limits(&rtf, &DocumentLimits::default()).err();
        assert!(matches!(err, Some(Error::Rtf(_))));
        if let Some(err) = err {
            assert!(err.is_limit_exceeded(), "unexpected error: {err}");
        }
    }
}
