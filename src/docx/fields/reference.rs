use super::*;

/// Maximum cumulative non-whitespace UTF-8 bytes expanded by fields
/// (`DOCVARIABLE`, `DOCPROPERTY`, `REF`, etc.) during `.docx` pre-expansion
/// and budget preflight (16 MiB). Tighter caller-configured
/// [`crate::DocumentLimits::max_text_bytes`] always takes precedence.
pub(crate) const MAX_FIELD_PREEXPANSION_BYTES: usize = 16 << 20;

/// Maximum cumulative raw UTF-8 bytes (including whitespace) expanded by
/// fields or stored across bookmark targets from field expansions during
/// pre-expansion (32 MiB).
const MAX_BOOKMARK_PREEXPANSION_RAW_BYTES: usize = 32 << 20;

/// Maximum cumulative raw UTF-8 bytes stored across all bookmark targets
/// (including overlapping literal bookmark ranges and in-flight complex field
/// results) during pre-expansion (64 MiB).
const MAX_BOOKMARK_LITERAL_STORAGE_BYTES: usize = 64 << 20;

#[derive(Debug)]
struct BookmarkExpansionBudget {
    max_text_bytes: usize,
    raw_text_ceiling: usize,
    max_field_non_ws: usize,
    max_field_raw: usize,
    max_literal_storage: usize,
    field_expanded_non_ws: usize,
    field_expanded_raw: usize,
    field_bookmark_storage: usize,
    total_storage: usize,
    doc_info_size_cache: HashMap<super::document_info::DocumentInfoCacheKey, (usize, usize)>,
    error: Option<crate::error::Error>,
}

impl BookmarkExpansionBudget {
    fn new(max_text_bytes: usize) -> Self {
        let raw_text_ceiling = crate::limits::raw_text_ceiling(max_text_bytes);
        Self {
            max_text_bytes,
            raw_text_ceiling,
            max_field_non_ws: max_text_bytes.min(MAX_FIELD_PREEXPANSION_BYTES),
            max_field_raw: raw_text_ceiling.min(MAX_BOOKMARK_PREEXPANSION_RAW_BYTES),
            max_literal_storage: raw_text_ceiling.min(MAX_BOOKMARK_LITERAL_STORAGE_BYTES),
            field_expanded_non_ws: 0,
            field_expanded_raw: 0,
            field_bookmark_storage: 0,
            total_storage: 0,
            doc_info_size_cache: HashMap::new(),
            error: None,
        }
    }

    fn is_exceeded(&self) -> bool {
        self.error.is_some()
    }

    fn take_error(&mut self) -> Option<crate::error::Error> {
        self.error.take()
    }

    fn set_error_once(&mut self, err: crate::error::Error) {
        if self.error.is_none() {
            self.error = Some(err);
        }
    }

    fn charge_field_sizes(&mut self, non_ws: usize, raw: usize, copies: usize) -> bool {
        if self.is_exceeded() {
            return false;
        }
        self.field_expanded_non_ws = self.field_expanded_non_ws.saturating_add(non_ws);
        self.field_expanded_raw = self.field_expanded_raw.saturating_add(raw);
        let stored = raw.saturating_mul(copies);
        self.field_bookmark_storage = self.field_bookmark_storage.saturating_add(stored);
        self.total_storage = self.total_storage.saturating_add(stored);
        if self.field_expanded_non_ws > self.max_text_bytes
            || self.field_expanded_raw > self.raw_text_ceiling
        {
            self.set_error_once(crate::Error::Docx(format!(
                "extracted text exceeds limit ({} bytes)",
                self.max_text_bytes
            )));
            return false;
        }
        if self.field_expanded_non_ws > self.max_field_non_ws
            || self.field_expanded_raw > self.max_field_raw
        {
            self.set_error_once(crate::Error::Docx(format!(
                "field pre-expansion exceeds limit ({} bytes)",
                self.max_field_non_ws
            )));
            return false;
        }
        if self.field_bookmark_storage > self.max_field_raw {
            self.set_error_once(crate::Error::Docx(format!(
                "bookmark pre-expansion exceeds limit ({} bytes)",
                self.max_field_raw
            )));
            return false;
        }
        if self.total_storage > self.max_literal_storage {
            self.set_error_once(crate::Error::Docx(format!(
                "bookmark pre-expansion exceeds limit ({} bytes)",
                self.max_literal_storage
            )));
            return false;
        }
        true
    }

    fn charge_field_str(&mut self, text: &str, copies: usize) -> bool {
        if self.is_exceeded() {
            return false;
        }
        let raw = text.len();
        let next_raw = self.field_expanded_raw.saturating_add(raw);
        let next_stored = self
            .field_bookmark_storage
            .saturating_add(raw.saturating_mul(copies));
        // Avoid scanning `chars()` over huge buffers when raw length alone trips the limit.
        let non_ws = if next_raw > self.raw_text_ceiling
            || next_raw > self.max_field_raw
            || next_stored > self.max_field_raw
        {
            0
        } else {
            crate::limits::count_non_ws_bytes(text)
        };
        self.charge_field_sizes(non_ws, raw, copies)
    }

    fn charge_doc_info_source(
        &mut self,
        key: super::document_info::DocumentInfoCacheKey,
        value: &str,
        copies: usize,
    ) -> bool {
        if self.is_exceeded() {
            return false;
        }
        let (non_ws, raw) = *self
            .doc_info_size_cache
            .entry(key)
            .or_insert_with(|| (crate::limits::count_non_ws_bytes(value), value.len()));
        self.charge_field_sizes(non_ws, raw, copies)
    }

    fn charge_literal(&mut self, byte_len: usize, copies: usize) -> bool {
        if self.is_exceeded() || byte_len == 0 || copies == 0 {
            return !self.is_exceeded();
        }
        let stored = byte_len.saturating_mul(copies);
        self.total_storage = self.total_storage.saturating_add(stored);
        if self.total_storage > self.max_literal_storage {
            self.set_error_once(crate::Error::Docx(format!(
                "bookmark pre-expansion exceeds limit ({} bytes)",
                self.max_literal_storage
            )));
            return false;
        }
        true
    }
}

pub(crate) fn ref_targets(xml: &str) -> HashMap<String, String> {
    let core_properties = CoreProperties::default();
    let empty_properties = HashMap::new();
    let legacy_forms = legacy_form_context(xml, false);
    ref_targets_with_properties(
        xml,
        FieldDocumentProperties {
            core: &core_properties,
            custom: &empty_properties,
            variables: &empty_properties,
            extended: &empty_properties,
            file_size_bytes: None,
        },
        &legacy_forms,
    )
}

pub(crate) fn ref_targets_with_properties(
    xml: &str,
    properties: FieldDocumentProperties<'_>,
    legacy_forms: &LegacyFormContext,
) -> HashMap<String, String> {
    ref_targets_with_optional_note_context(xml, properties, legacy_forms, None, None)
        .unwrap_or_default()
}

pub(crate) fn ref_targets_with_properties_budgeted(
    xml: &str,
    properties: FieldDocumentProperties<'_>,
    legacy_forms: &LegacyFormContext,
    max_text_bytes: usize,
) -> crate::error::Result<HashMap<String, String>> {
    ref_targets_with_optional_note_context(
        xml,
        properties,
        legacy_forms,
        None,
        Some(BookmarkExpansionBudget::new(max_text_bytes)),
    )
}

pub(crate) fn ref_targets_with_note_context(
    xml: &str,
    properties: FieldDocumentProperties<'_>,
    legacy_forms: &LegacyFormContext,
    note_refs: &NoteRefContext,
) -> HashMap<String, String> {
    ref_targets_with_optional_note_context(xml, properties, legacy_forms, Some(note_refs), None)
        .unwrap_or_default()
}

pub(crate) fn ref_targets_with_note_context_budgeted(
    xml: &str,
    properties: FieldDocumentProperties<'_>,
    legacy_forms: &LegacyFormContext,
    note_refs: &NoteRefContext,
    max_text_bytes: usize,
) -> crate::error::Result<HashMap<String, String>> {
    ref_targets_with_optional_note_context(
        xml,
        properties,
        legacy_forms,
        Some(note_refs),
        Some(BookmarkExpansionBudget::new(max_text_bytes)),
    )
}

fn ref_targets_with_optional_note_context(
    xml: &str,
    properties: FieldDocumentProperties<'_>,
    legacy_forms: &LegacyFormContext,
    note_refs: Option<&NoteRefContext>,
    mut budget: Option<BookmarkExpansionBudget>,
) -> crate::error::Result<HashMap<String, String>> {
    let mut r = Reader::from_str(xml);
    let mut active: Vec<(String, String)> = Vec::new();
    let mut out: HashMap<String, String> = HashMap::new();
    let mut xml_depth = 0usize;
    let mut alternate_content_stack = Vec::new();
    let mut current = Vec::new();
    let mut autonum_counter = 0i64;
    let mut listnum_counter = 0i64;
    let mut sequence_counters = HashMap::new();
    let mut field_bookmarks = HashMap::new();
    let mut form_field_index = 0usize;
    let mut ref_field_index = 0usize;
    let mut note_ref_field_index = 0usize;
    loop {
        if let Some(err) = budget
            .as_mut()
            .and_then(BookmarkExpansionBudget::take_error)
        {
            return Err(err);
        }
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_alternate_branch(&mut alternate_content_stack, xml_depth, name) {
                    skip_subtree(&mut r);
                    continue;
                }
                if matches!(name, b"del" | b"moveFrom") {
                    skip_subtree(&mut r);
                    continue;
                }
                match name {
                    b"AlternateContent" => {
                        alternate_content_stack.push(AlternateContentBranchState {
                            branch_depth: xml_depth + 1,
                            took_branch: false,
                        });
                    }
                    b"fldSimple" if !active.is_empty() => {
                        append_ref_simple_field_result(
                            &active,
                            &mut current,
                            &mut out,
                            &mut RefTargetCtx {
                                legacy_forms,
                                properties,
                                note_refs,
                                autonum_counter: &mut autonum_counter,
                                listnum_counter: &mut listnum_counter,
                                sequence_counters: &mut sequence_counters,
                                field_bookmarks: &mut field_bookmarks,
                                form_field_index: &mut form_field_index,
                                ref_field_index: &mut ref_field_index,
                                note_ref_field_index: &mut note_ref_field_index,
                                budget: budget.as_mut(),
                            },
                            &mut r,
                            &e,
                        );
                        continue;
                    }
                    b"fldSimple" if ref_target_complex_in_result(&current) => {
                        append_ref_simple_field_result(
                            &active,
                            &mut current,
                            &mut out,
                            &mut RefTargetCtx {
                                legacy_forms,
                                properties,
                                note_refs,
                                autonum_counter: &mut autonum_counter,
                                listnum_counter: &mut listnum_counter,
                                sequence_counters: &mut sequence_counters,
                                field_bookmarks: &mut field_bookmarks,
                                form_field_index: &mut form_field_index,
                                ref_field_index: &mut ref_field_index,
                                note_ref_field_index: &mut note_ref_field_index,
                                budget: budget.as_mut(),
                            },
                            &mut r,
                            &e,
                        );
                        continue;
                    }
                    b"fldSimple"
                        if is_ref_position_field_instruction(
                            &attr_local(&e, b"instr").unwrap_or_default(),
                        ) =>
                    {
                        let _ = ref_target_note_ref_field_position(
                            attr_local(&e, b"instr").as_deref().unwrap_or_default(),
                            note_refs,
                            &mut ref_field_index,
                        );
                    }
                    b"fldSimple"
                        if is_note_ref_source_position_field_instruction(
                            attr_local(&e, b"instr").as_deref(),
                        ) =>
                    {
                        let _ = ref_target_direct_note_ref_field_position(
                            attr_local(&e, b"instr").as_deref().unwrap_or_default(),
                            note_refs,
                            &mut note_ref_field_index,
                        );
                    }
                    b"fldSimple"
                        if is_ref_target_source_order_field_instruction(
                            attr_local(&e, b"instr").as_deref(),
                        ) =>
                    {
                        let field = read_simple_field(&mut r, &e);
                        let _ = computed_ref_target_field_result(
                            &field.instruction,
                            &out,
                            &[],
                            &mut RefTargetCtx {
                                legacy_forms,
                                properties,
                                note_refs,
                                autonum_counter: &mut autonum_counter,
                                listnum_counter: &mut listnum_counter,
                                sequence_counters: &mut sequence_counters,
                                field_bookmarks: &mut field_bookmarks,
                                form_field_index: &mut form_field_index,
                                ref_field_index: &mut ref_field_index,
                                note_ref_field_index: &mut note_ref_field_index,
                                budget: budget.as_mut(),
                            },
                            None,
                            &field.result,
                            0,
                        )
                        .unwrap_or(field.result);
                        continue;
                    }
                    b"fldSimple"
                        if is_legacy_form_field_instruction(
                            attr_local(&e, b"instr").as_deref(),
                        ) =>
                    {
                        let field = read_simple_field(&mut r, &e);
                        let _ = computed_ref_target_field_result(
                            &field.instruction,
                            &out,
                            &[],
                            &mut RefTargetCtx {
                                legacy_forms,
                                properties,
                                note_refs,
                                autonum_counter: &mut autonum_counter,
                                listnum_counter: &mut listnum_counter,
                                sequence_counters: &mut sequence_counters,
                                field_bookmarks: &mut field_bookmarks,
                                form_field_index: &mut form_field_index,
                                ref_field_index: &mut ref_field_index,
                                note_ref_field_index: &mut note_ref_field_index,
                                budget: budget.as_mut(),
                            },
                            None,
                            &field.result,
                            0,
                        );
                        continue;
                    }
                    b"fldChar" => {
                        apply_ref_target_fld_char(
                            &e,
                            &active,
                            &mut current,
                            &mut out,
                            &mut RefTargetCtx {
                                legacy_forms,
                                properties,
                                note_refs,
                                autonum_counter: &mut autonum_counter,
                                listnum_counter: &mut listnum_counter,
                                sequence_counters: &mut sequence_counters,
                                field_bookmarks: &mut field_bookmarks,
                                form_field_index: &mut form_field_index,
                                ref_field_index: &mut ref_field_index,
                                note_ref_field_index: &mut note_ref_field_index,
                                budget: budget.as_mut(),
                            },
                        );
                    }
                    b"p" => append_ref_target_paragraph_breaks(
                        &active,
                        &mut current,
                        &mut out,
                        budget.as_mut(),
                    ),
                    b"bookmarkStart" => {
                        if let Some((id, name)) = bookmark_start(&e) {
                            out.entry(name.clone()).or_default();
                            active.push((id, name));
                        }
                    }
                    b"bookmarkEnd" => {
                        if let Some(id) = bookmark_end_id(&e) {
                            active.retain(|(active_id, _)| active_id != &id);
                        }
                    }
                    b"t" => {
                        let text = read_text(&mut r);
                        if !text.is_empty() {
                            append_ref_target_text(
                                &active,
                                &mut current,
                                &mut out,
                                &text,
                                budget.as_mut(),
                            );
                        }
                        continue;
                    }
                    b"instrText" => {
                        let text = read_text(&mut r);
                        if let Some(field) = current.last_mut() {
                            if field.phase == FieldPhase::Instruction {
                                field.instruction.push_str(&text);
                            }
                        }
                        continue;
                    }
                    b"tab" => append_ref_target_text(
                        &active,
                        &mut current,
                        &mut out,
                        "\t",
                        budget.as_mut(),
                    ),
                    b"br" => {
                        if is_page_break_type(&e) {
                            append_ref_target_text(
                                &active,
                                &mut current,
                                &mut out,
                                "\u{000C}",
                                budget.as_mut(),
                            );
                        } else {
                            append_ref_target_text(
                                &active,
                                &mut current,
                                &mut out,
                                "\n",
                                budget.as_mut(),
                            );
                        }
                    }
                    b"cr" => append_ref_target_text(
                        &active,
                        &mut current,
                        &mut out,
                        "\n",
                        budget.as_mut(),
                    ),
                    b"noBreakHyphen" => append_ref_target_text(
                        &active,
                        &mut current,
                        &mut out,
                        "-",
                        budget.as_mut(),
                    ),
                    b"softHyphen" => append_ref_target_text(
                        &active,
                        &mut current,
                        &mut out,
                        "\u{00ad}",
                        budget.as_mut(),
                    ),
                    b"sym" => append_ref_target_symbol(
                        &active,
                        &mut current,
                        &mut out,
                        &e,
                        budget.as_mut(),
                    ),
                    _ => {}
                }
                xml_depth = xml_depth.saturating_add(1);
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_alternate_branch(&mut alternate_content_stack, xml_depth, name) {
                    continue;
                }
                match name {
                    b"bookmarkStart" => {
                        if let Some((id, name)) = bookmark_start(&e) {
                            out.entry(name.clone()).or_default();
                            active.push((id, name));
                        }
                    }
                    b"bookmarkEnd" => {
                        if let Some(id) = bookmark_end_id(&e) {
                            active.retain(|(active_id, _)| active_id != &id);
                        }
                    }
                    b"fldSimple"
                        if !active.is_empty() || ref_target_complex_in_result(&current) =>
                    {
                        append_ref_empty_simple_field_result(
                            attr_local(&e, b"instr").as_deref(),
                            &active,
                            &mut current,
                            &mut out,
                            &mut RefTargetCtx {
                                legacy_forms,
                                properties,
                                note_refs,
                                autonum_counter: &mut autonum_counter,
                                listnum_counter: &mut listnum_counter,
                                sequence_counters: &mut sequence_counters,
                                field_bookmarks: &mut field_bookmarks,
                                form_field_index: &mut form_field_index,
                                ref_field_index: &mut ref_field_index,
                                note_ref_field_index: &mut note_ref_field_index,
                                budget: budget.as_mut(),
                            },
                        );
                    }
                    b"fldSimple"
                        if is_ref_position_field_instruction(
                            &attr_local(&e, b"instr").unwrap_or_default(),
                        ) =>
                    {
                        let _ = ref_target_note_ref_field_position(
                            attr_local(&e, b"instr").as_deref().unwrap_or_default(),
                            note_refs,
                            &mut ref_field_index,
                        );
                    }
                    b"fldSimple"
                        if is_note_ref_source_position_field_instruction(
                            attr_local(&e, b"instr").as_deref(),
                        ) =>
                    {
                        let _ = ref_target_direct_note_ref_field_position(
                            attr_local(&e, b"instr").as_deref().unwrap_or_default(),
                            note_refs,
                            &mut note_ref_field_index,
                        );
                    }
                    b"fldSimple"
                        if is_ref_target_source_order_field_instruction(
                            attr_local(&e, b"instr").as_deref(),
                        ) =>
                    {
                        let instruction = attr_local(&e, b"instr").unwrap_or_default();
                        let _ = computed_ref_target_field_result(
                            &instruction,
                            &out,
                            &[],
                            &mut RefTargetCtx {
                                legacy_forms,
                                properties,
                                note_refs,
                                autonum_counter: &mut autonum_counter,
                                listnum_counter: &mut listnum_counter,
                                sequence_counters: &mut sequence_counters,
                                field_bookmarks: &mut field_bookmarks,
                                form_field_index: &mut form_field_index,
                                ref_field_index: &mut ref_field_index,
                                note_ref_field_index: &mut note_ref_field_index,
                                budget: budget.as_mut(),
                            },
                            None,
                            "",
                            0,
                        );
                    }
                    b"fldSimple"
                        if is_legacy_form_field_instruction(
                            attr_local(&e, b"instr").as_deref(),
                        ) =>
                    {
                        let _ = computed_ref_target_field_result(
                            attr_local(&e, b"instr").as_deref().unwrap_or_default(),
                            &out,
                            &[],
                            &mut RefTargetCtx {
                                legacy_forms,
                                properties,
                                note_refs,
                                autonum_counter: &mut autonum_counter,
                                listnum_counter: &mut listnum_counter,
                                sequence_counters: &mut sequence_counters,
                                field_bookmarks: &mut field_bookmarks,
                                form_field_index: &mut form_field_index,
                                ref_field_index: &mut ref_field_index,
                                note_ref_field_index: &mut note_ref_field_index,
                                budget: budget.as_mut(),
                            },
                            None,
                            "",
                            0,
                        );
                    }
                    b"fldChar" => {
                        apply_ref_target_fld_char(
                            &e,
                            &active,
                            &mut current,
                            &mut out,
                            &mut RefTargetCtx {
                                legacy_forms,
                                properties,
                                note_refs,
                                autonum_counter: &mut autonum_counter,
                                listnum_counter: &mut listnum_counter,
                                sequence_counters: &mut sequence_counters,
                                field_bookmarks: &mut field_bookmarks,
                                form_field_index: &mut form_field_index,
                                ref_field_index: &mut ref_field_index,
                                note_ref_field_index: &mut note_ref_field_index,
                                budget: budget.as_mut(),
                            },
                        );
                    }
                    b"tab" => append_ref_target_text(
                        &active,
                        &mut current,
                        &mut out,
                        "\t",
                        budget.as_mut(),
                    ),
                    b"br" => {
                        if is_page_break_type(&e) {
                            append_ref_target_text(
                                &active,
                                &mut current,
                                &mut out,
                                "\u{000C}",
                                budget.as_mut(),
                            );
                        } else {
                            append_ref_target_text(
                                &active,
                                &mut current,
                                &mut out,
                                "\n",
                                budget.as_mut(),
                            );
                        }
                    }
                    b"cr" => append_ref_target_text(
                        &active,
                        &mut current,
                        &mut out,
                        "\n",
                        budget.as_mut(),
                    ),
                    b"noBreakHyphen" => append_ref_target_text(
                        &active,
                        &mut current,
                        &mut out,
                        "-",
                        budget.as_mut(),
                    ),
                    b"softHyphen" => append_ref_target_text(
                        &active,
                        &mut current,
                        &mut out,
                        "\u{00ad}",
                        budget.as_mut(),
                    ),
                    b"sym" => append_ref_target_symbol(
                        &active,
                        &mut current,
                        &mut out,
                        &e,
                        budget.as_mut(),
                    ),
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                if local(e.name().as_ref()) == b"AlternateContent" {
                    alternate_content_stack.pop();
                }
                xml_depth = xml_depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    if let Some(err) = budget
        .as_mut()
        .and_then(BookmarkExpansionBudget::take_error)
    {
        return Err(err);
    }
    Ok(out)
}

#[derive(Debug, Clone)]
struct RefTargetComplexField {
    active: Vec<(String, String)>,
    instruction: String,
    result: String,
    phase: FieldPhase,
    note_ref_field_position: Option<NoteRefFieldPosition>,
}

/// Threaded REF-target evaluation state: read-only document context plus the
/// mutable sequence/index accumulators that travel together through the scan.
struct RefTargetCtx<'a> {
    legacy_forms: &'a LegacyFormContext,
    properties: FieldDocumentProperties<'a>,
    note_refs: Option<&'a NoteRefContext>,
    autonum_counter: &'a mut i64,
    listnum_counter: &'a mut i64,
    sequence_counters: &'a mut HashMap<String, i64>,
    field_bookmarks: &'a mut HashMap<String, String>,
    form_field_index: &'a mut usize,
    ref_field_index: &'a mut usize,
    note_ref_field_index: &'a mut usize,
    budget: Option<&'a mut BookmarkExpansionBudget>,
}

fn apply_ref_target_fld_char(
    e: &BytesStart<'_>,
    active: &[(String, String)],
    current: &mut Vec<RefTargetComplexField>,
    out: &mut HashMap<String, String>,
    ctx: &mut RefTargetCtx<'_>,
) {
    match field_char_type(e).as_deref() {
        Some("begin") => {
            current.push(RefTargetComplexField {
                active: active.to_vec(),
                instruction: String::new(),
                result: String::new(),
                phase: FieldPhase::Instruction,
                note_ref_field_position: None,
            });
        }
        Some("separate") => {
            let mut consumed_ref_position = false;
            if current.len() == 1 {
                let field = &mut current[0];
                field.note_ref_field_position = ref_target_note_ref_field_position(
                    &field.instruction,
                    ctx.note_refs,
                    ctx.ref_field_index,
                );
                consumed_ref_position = true;
                if field.active.is_empty()
                    && !is_ref_target_source_order_field_instruction(Some(&field.instruction))
                    && !is_legacy_form_field_instruction(Some(&field.instruction))
                {
                    current.pop();
                    return;
                }
            }
            if let Some(field) = current.last_mut() {
                if !consumed_ref_position {
                    field.note_ref_field_position = ref_target_note_ref_field_position(
                        &field.instruction,
                        ctx.note_refs,
                        ctx.ref_field_index,
                    );
                }
                field.phase = FieldPhase::Result;
            }
        }
        Some("end") => {
            let Some(field) = current.pop() else {
                return;
            };
            let copies = if current.is_empty() {
                field.active.len()
            } else {
                1
            };
            let computed = computed_ref_target_field_result(
                &field.instruction,
                out,
                &field.active,
                ctx,
                field.note_ref_field_position,
                &field.result,
                copies,
            );
            if ctx
                .budget
                .as_deref()
                .is_some_and(BookmarkExpansionBudget::is_exceeded)
            {
                return;
            }
            let (text, from_computed) = match computed {
                Some(text) => (text, true),
                None => (field.result, false),
            };
            if let Some(parent) = current.last_mut() {
                if parent.phase == FieldPhase::Result {
                    if !from_computed {
                        if let Some(budget) = ctx.budget.as_deref_mut() {
                            if !budget.charge_literal(text.len(), 1) {
                                return;
                            }
                        }
                    }
                    parent.result.push_str(&text);
                }
            } else {
                if !from_computed {
                    if let Some(budget) = ctx.budget.as_deref_mut() {
                        if !budget.charge_literal(text.len(), field.active.len()) {
                            return;
                        }
                    }
                }
                append_ref_text(&field.active, out, &text);
            }
        }
        _ => {}
    }
}

fn append_ref_target_paragraph_breaks(
    active: &[(String, String)],
    current: &mut [RefTargetComplexField],
    out: &mut HashMap<String, String>,
    budget: Option<&mut BookmarkExpansionBudget>,
) {
    if let Some(field) = current.last_mut() {
        if field.phase == FieldPhase::Result && !field.result.is_empty() {
            if let Some(budget) = budget {
                if !budget.charge_literal(1, 1) {
                    return;
                }
            }
            field.result.push('\n');
        }
        return;
    }
    if let Some(budget) = budget {
        if !budget.charge_literal(1, active.len()) {
            return;
        }
    }
    append_ref_paragraph_breaks(active, out);
}

fn append_ref_target_text(
    active: &[(String, String)],
    current: &mut [RefTargetComplexField],
    out: &mut HashMap<String, String>,
    text: &str,
    budget: Option<&mut BookmarkExpansionBudget>,
) {
    if let Some(field) = current.last_mut() {
        if field.phase == FieldPhase::Result {
            if let Some(budget) = budget {
                if !budget.charge_literal(text.len(), 1) {
                    return;
                }
            }
            field.result.push_str(text);
        }
        return;
    }
    if let Some(budget) = budget {
        if !budget.charge_literal(text.len(), active.len()) {
            return;
        }
    }
    append_ref_text(active, out, text);
}

fn append_ref_target_symbol(
    active: &[(String, String)],
    current: &mut [RefTargetComplexField],
    out: &mut HashMap<String, String>,
    e: &BytesStart<'_>,
    budget: Option<&mut BookmarkExpansionBudget>,
) {
    let font = attr_local_trimmed(e, b"font");
    let Some(value) = attr_local_trimmed(e, b"char") else {
        return;
    };
    let Some(ch) = super::display::computed_run_symbol_char(font.as_deref(), &value) else {
        return;
    };
    append_ref_target_text(active, current, out, &ch.to_string(), budget);
}

fn append_ref_simple_field_result(
    active: &[(String, String)],
    current: &mut [RefTargetComplexField],
    out: &mut HashMap<String, String>,
    ctx: &mut RefTargetCtx<'_>,
    r: &mut Xml<'_>,
    e: &BytesStart<'_>,
) {
    let excluded = ref_target_excluded_bookmarks(active, current);
    let copies = if current.is_empty() { active.len() } else { 1 };
    let (instruction, result) = read_simple_field_result(r, e, |instruction, result| {
        if ctx
            .budget
            .as_deref()
            .is_some_and(BookmarkExpansionBudget::is_exceeded)
        {
            return Some(String::new());
        }
        let note_ref_field_position =
            ref_target_note_ref_field_position(instruction, ctx.note_refs, ctx.ref_field_index);
        computed_ref_target_field_result(
            instruction,
            out,
            excluded,
            ctx,
            note_ref_field_position,
            result,
            1,
        )
    });
    if ctx
        .budget
        .as_deref()
        .is_some_and(BookmarkExpansionBudget::is_exceeded)
    {
        return;
    }
    let note_ref_field_position =
        ref_target_note_ref_field_position(&instruction, ctx.note_refs, ctx.ref_field_index);
    let computed = computed_ref_target_field_result(
        &instruction,
        out,
        excluded,
        ctx,
        note_ref_field_position,
        &result,
        copies,
    );
    if ctx
        .budget
        .as_deref()
        .is_some_and(BookmarkExpansionBudget::is_exceeded)
    {
        return;
    }
    match computed {
        Some(text) => append_ref_target_text(active, current, out, &text, None),
        None => append_ref_target_text(active, current, out, &result, ctx.budget.as_deref_mut()),
    }
}

fn append_ref_empty_simple_field_result(
    instruction: Option<&str>,
    active: &[(String, String)],
    current: &mut [RefTargetComplexField],
    out: &mut HashMap<String, String>,
    ctx: &mut RefTargetCtx<'_>,
) {
    if ctx
        .budget
        .as_deref()
        .is_some_and(BookmarkExpansionBudget::is_exceeded)
    {
        return;
    }
    let instruction = instruction.unwrap_or_default();
    let excluded = ref_target_excluded_bookmarks(active, current);
    let copies = if current.is_empty() { active.len() } else { 1 };
    let note_ref_field_position =
        ref_target_note_ref_field_position(instruction, ctx.note_refs, ctx.ref_field_index);
    let text = computed_ref_target_field_result(
        instruction,
        out,
        excluded,
        ctx,
        note_ref_field_position,
        "",
        copies,
    )
    .unwrap_or_default();
    if ctx
        .budget
        .as_deref()
        .is_some_and(BookmarkExpansionBudget::is_exceeded)
    {
        return;
    }
    append_ref_target_text(active, current, out, &text, None);
}

fn computed_ref_target_field_result(
    instruction: &str,
    bookmarks: &HashMap<String, String>,
    excluded: &[(String, String)],
    ctx: &mut RefTargetCtx<'_>,
    note_ref_field_position: Option<NoteRefFieldPosition>,
    current_result: &str,
    target_copies: usize,
) -> Option<String> {
    if ctx
        .budget
        .as_deref()
        .is_some_and(BookmarkExpansionBudget::is_exceeded)
    {
        return None;
    }
    let legacy_forms = ctx.legacy_forms;
    let properties = ctx.properties;
    let note_refs = ctx.note_refs;
    let autonum_counter = &mut *ctx.autonum_counter;
    let listnum_counter = &mut *ctx.listnum_counter;
    let sequence_counters = &mut *ctx.sequence_counters;
    let field_bookmarks = &mut *ctx.field_bookmarks;
    let form_field_index = &mut *ctx.form_field_index;
    let note_ref_field_index = &mut *ctx.note_ref_field_index;
    let instruction = normalize_instruction(instruction);
    let kind = FieldKind::from_instruction(&instruction);
    match &kind {
        FieldKind::Dynamic(dyn_kind) if dyn_kind == "ASK" => {
            let res = computed_ask_result(&instruction, field_bookmarks);
            if res.is_some() {
                if let Some(budget) = ctx.budget.as_deref_mut() {
                    if let Some(spec) = ask_instruction(&instruction) {
                        if let Some(val) = spec.default {
                            let _ = budget.charge_literal(val.len(), 1);
                        }
                    }
                }
            }
            return res;
        }
        FieldKind::Dynamic(dyn_kind) if dyn_kind == "SET" => {
            let res = computed_set_result(&instruction, field_bookmarks);
            if res.is_some() {
                if let Some(budget) = ctx.budget.as_deref_mut() {
                    if let Some(spec) = set_instruction(&instruction) {
                        let _ = budget.charge_literal(spec.value.len(), 1);
                    }
                }
            }
            return res;
        }
        FieldKind::FormField(_) => {
            let index = *form_field_index;
            *form_field_index += 1;
            let result =
                computed_legacy_form_result(&instruction, current_result, legacy_forms, index);
            if let (Some(text), Some(budget)) = (result.as_deref(), ctx.budget.as_deref_mut()) {
                if !budget.charge_field_str(text, target_copies) {
                    return None;
                }
            }
            return result;
        }
        _ => {}
    }
    let direct_note_ref_field_position =
        ref_target_direct_note_ref_field_position(&instruction, note_refs, note_ref_field_index);

    // Pre-check `REF` / direct bookmark refs without cloning the bookmark map.
    if let Some(result) = computed_ref_target_ref_result(
        &instruction,
        bookmarks,
        excluded,
        field_bookmarks,
        ctx.budget.as_deref_mut(),
        target_copies,
    ) {
        return Some(result);
    }
    if ctx
        .budget
        .as_deref()
        .is_some_and(BookmarkExpansionBudget::is_exceeded)
    {
        return None;
    }

    // Pre-check `DOCVARIABLE` / `DOCPROPERTY` / core+extended properties before
    // cloning potentially megabyte-sized property values.
    if matches!(kind, FieldKind::DocumentInfo(_)) {
        let precharged = if let Some(budget) = ctx.budget.as_deref_mut() {
            if let Some((key, raw_value)) =
                super::document_info::document_info_budget_source(&instruction, properties)
            {
                if !budget.charge_doc_info_source(key, raw_value, target_copies) {
                    return None;
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        let result = computed_document_info_result(
            &instruction,
            properties.core,
            properties.custom,
            properties.variables,
            properties.extended,
            properties.file_size_bytes,
        );
        if !precharged {
            if let (Some(text), Some(budget)) = (result.as_deref(), ctx.budget.as_deref_mut()) {
                if !budget.charge_field_str(text, target_copies) {
                    return None;
                }
            }
        }
        return result;
    }

    let result = computed_ref_target_ref_note_reference_result(
        &instruction,
        note_refs,
        note_ref_field_position,
    )
    .or_else(|| {
        note_refs.and_then(|note_refs| {
            computed_note_ref_result(&instruction, note_refs, direct_note_ref_field_position)
        })
    })
    .or_else(|| computed_numbering_result(&instruction, autonum_counter))
    .or_else(|| computed_listnum_result(&instruction, listnum_counter))
    .or_else(|| computed_sequence_result(&instruction, sequence_counters))
    .or_else(|| computed_toc_entry_result(&instruction))
    .or_else(|| {
        computed_ref_target_dynamic_result(
            &instruction,
            &kind,
            bookmarks,
            excluded,
            field_bookmarks,
        )
    })
    .or_else(|| computed_revision_number_result(&instruction, properties.core))
    .or_else(|| {
        computed_document_info_result(
            &instruction,
            properties.core,
            properties.custom,
            properties.variables,
            properties.extended,
            properties.file_size_bytes,
        )
    })
    .or_else(|| computed_display_result(&instruction))
    .or_else(|| computed_action_result(&instruction))
    .or_else(|| computed_reference_index_result(&instruction));

    if let (Some(text), Some(budget)) = (result.as_deref(), ctx.budget.as_deref_mut()) {
        if !budget.charge_field_str(text, target_copies) {
            return None;
        }
    }
    result
}

fn ref_target_lookup<'a>(
    name: &str,
    bookmarks: &'a HashMap<String, String>,
    excluded: &[(String, String)],
    field_bookmarks: &'a HashMap<String, String>,
) -> Option<&'a str> {
    if let Some(value) = field_bookmarks.get(name) {
        return Some(value.as_str());
    }
    if excluded.iter().any(|(_, active_name)| active_name == name) {
        return None;
    }
    bookmarks.get(name).map(String::as_str)
}

fn computed_ref_target_dynamic_result(
    instruction: &str,
    kind: &FieldKind,
    bookmarks: &HashMap<String, String>,
    excluded: &[(String, String)],
    field_bookmarks: &HashMap<String, String>,
) -> Option<String> {
    match kind {
        FieldKind::Dynamic(dyn_kind) if dyn_kind == "QUOTE" => computed_quote_result(instruction),
        FieldKind::Dynamic(dyn_kind) if dyn_kind == "FILLIN" => {
            computed_fill_in_result(instruction)
        }
        FieldKind::Dynamic(dyn_kind) if dyn_kind == "NEXT" => {
            computed_merge_control_result_with_bookmarks(instruction, field_bookmarks)
        }
        FieldKind::Dynamic(dyn_kind)
            if matches!(
                dyn_kind.as_str(),
                "=" | "IF" | "COMPARE" | "NEXTIF" | "SKIPIF"
            ) =>
        {
            if excluded.is_empty() && field_bookmarks.is_empty() {
                computed_dynamic_result_with_bookmarks(instruction, bookmarks)
            } else if bookmarks.is_empty() {
                computed_dynamic_result_with_bookmarks(instruction, field_bookmarks)
            } else {
                let available = ref_target_available_bookmarks(bookmarks, excluded);
                let merged = ref_target_merged_bookmarks(&available, field_bookmarks);
                computed_dynamic_result_with_bookmarks(instruction, &merged)
            }
        }
        FieldKind::Unknown(token) if token.starts_with('=') => {
            if excluded.is_empty() && field_bookmarks.is_empty() {
                computed_formula_result_with_bookmarks(instruction, Some(bookmarks))
            } else if bookmarks.is_empty() {
                computed_formula_result_with_bookmarks(instruction, Some(field_bookmarks))
            } else {
                let available = ref_target_available_bookmarks(bookmarks, excluded);
                let merged = ref_target_merged_bookmarks(&available, field_bookmarks);
                computed_formula_result_with_bookmarks(instruction, Some(&merged))
            }
        }
        _ => None,
    }
}

fn computed_ref_target_ref_result(
    instruction: &str,
    bookmarks: &HashMap<String, String>,
    excluded: &[(String, String)],
    field_bookmarks: &HashMap<String, String>,
    budget: Option<&mut BookmarkExpansionBudget>,
    target_copies: usize,
) -> Option<String> {
    let spec = ref_or_unknown_direct_bookmark_instruction(instruction)?;
    if spec.note_reference
        || spec.relative
        || spec.paragraph_number
        || spec.full_context_number
        || spec.relative_context_number
    {
        return None;
    }
    if spec.sequence_separator {
        spec.sequence_separator_value.as_deref()?;
    }
    let text = ref_target_lookup(&spec.target, bookmarks, excluded, field_bookmarks)?;
    if spec.number_format.is_none() && spec.number_picture.is_none() {
        if let Some(budget) = budget {
            if !budget.charge_field_str(text, target_copies) {
                return None;
            }
        }
    }
    let result = computed_ref_bookmark_text_result(
        text,
        spec.number_format,
        spec.number_picture.as_deref(),
    )?;
    Some(apply_field_text_format(result, spec.text_format))
}

fn computed_ref_target_ref_note_reference_result(
    instruction: &str,
    note_refs: Option<&NoteRefContext>,
    note_ref_field_position: Option<NoteRefFieldPosition>,
) -> Option<String> {
    let note_refs = note_refs?;
    let spec =
        ref_instruction(instruction).or_else(|| direct_bookmark_ref_instruction(instruction))?;
    if !spec.note_reference
        || spec.sequence_separator
        || spec.relative
        || spec.paragraph_number
        || spec.full_context_number
        || spec.relative_context_number
    {
        return None;
    }
    let number = note_refs.ref_note_number(&spec.target, note_ref_field_position)?;
    let text = format_page_number(number, spec.number_format)?;
    Some(apply_field_text_format(text, spec.text_format))
}

fn ref_target_note_ref_field_position(
    instruction: &str,
    note_refs: Option<&NoteRefContext>,
    ref_field_index: &mut usize,
) -> Option<NoteRefFieldPosition> {
    let instruction = normalize_instruction(instruction);
    if !is_ref_position_field_instruction(&instruction) {
        return None;
    }
    let position = note_refs.and_then(|note_refs| note_refs.ref_field_position(*ref_field_index));
    *ref_field_index += 1;
    position
}

fn ref_target_direct_note_ref_field_position(
    instruction: &str,
    note_refs: Option<&NoteRefContext>,
    note_ref_field_index: &mut usize,
) -> Option<NoteRefFieldPosition> {
    note_refs.and_then(|note_refs| {
        note_ref_source_field_position(instruction, note_refs, note_ref_field_index)
    })
}

fn is_note_ref_source_position_field_instruction(instruction: Option<&str>) -> bool {
    instruction
        .map(normalize_instruction)
        .as_deref()
        .is_some_and(|instruction| field_kind(instruction) == FieldKind::NoteRef)
}

fn is_ref_target_source_order_field_instruction(instruction: Option<&str>) -> bool {
    instruction
        .map(normalize_instruction)
        .as_deref()
        .is_some_and(
            |instruction| match FieldKind::from_instruction(instruction) {
                FieldKind::Dynamic(kind) => matches!(kind.as_str(), "ASK" | "SET"),
                FieldKind::Numbering(kind) => matches!(
                    kind.as_str(),
                    "AUTONUM" | "AUTONUMLGL" | "AUTONUMOUT" | "BIDIOUTLINE" | "LISTNUM"
                ),
                FieldKind::Sequence => true,
                _ => false,
            },
        )
}

fn is_legacy_form_field_instruction(instruction: Option<&str>) -> bool {
    instruction
        .map(normalize_instruction)
        .as_deref()
        .is_some_and(|instruction| {
            matches!(
                FieldKind::from_instruction(instruction),
                FieldKind::FormField(_)
            )
        })
}

fn ref_target_merged_bookmarks(
    document_bookmarks: &HashMap<String, String>,
    field_bookmarks: &HashMap<String, String>,
) -> HashMap<String, String> {
    let mut bookmarks = document_bookmarks.clone();
    bookmarks.extend(
        field_bookmarks
            .iter()
            .map(|(name, value)| (name.clone(), value.clone())),
    );
    bookmarks
}

fn ref_target_excluded_bookmarks<'a>(
    active: &'a [(String, String)],
    current: &'a [RefTargetComplexField],
) -> &'a [(String, String)] {
    current
        .last()
        .map(|field| field.active.as_slice())
        .unwrap_or(active)
}

fn ref_target_available_bookmarks(
    bookmarks: &HashMap<String, String>,
    excluded: &[(String, String)],
) -> HashMap<String, String> {
    if excluded.is_empty() {
        return bookmarks.clone();
    }
    bookmarks
        .iter()
        .filter(|(name, _)| !excluded.iter().any(|(_, active_name)| active_name == *name))
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

fn ref_target_complex_in_result(current: &[RefTargetComplexField]) -> bool {
    current
        .last()
        .is_some_and(|field| field.phase == FieldPhase::Result)
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RefPositionContext {
    target_positions: HashMap<String, RefTargetPosition>,
    field_positions: Vec<RefFieldPosition>,
}

impl RefPositionContext {
    pub(crate) fn target_position(&self, name: &str) -> Option<RefTargetPosition> {
        self.target_positions.get(name).copied()
    }

    pub(crate) fn field_position(&self, index: usize) -> Option<RefFieldPosition> {
        self.field_positions.get(index).cloned()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RefTargetPosition {
    start: usize,
    end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RefFieldPosition {
    order: usize,
    number_context: Option<String>,
}

#[derive(Debug, Clone)]
struct RefScanField {
    instruction: String,
    phase: FieldPhase,
}

#[derive(Debug, Clone, Default)]
struct RefPositionParagraph {
    depth: usize,
    properties_depth: usize,
    num_id: Option<String>,
    ilvl: u8,
    field_position_indices: Vec<usize>,
}

impl RefPositionParagraph {
    fn active(&self) -> bool {
        self.depth > 0
    }

    fn reset(&mut self) {
        *self = Self {
            depth: 1,
            ..Self::default()
        };
    }
}

pub(crate) fn ref_position_context(xml: &str, numbering: &Numbering) -> RefPositionContext {
    let mut r = Reader::from_str(xml);
    let mut target_positions = HashMap::new();
    let mut field_positions = Vec::new();
    let mut active_bookmarks: Vec<(String, String, usize)> = Vec::new();
    let mut paragraph = RefPositionParagraph::default();
    let mut counters: HashMap<String, [u32; 9]> = HashMap::new();
    let mut source_order = 0usize;
    let mut current: Option<RefScanField> = None;
    let mut xml_depth = 0usize;
    let mut alternate_content_stack = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_alternate_branch(&mut alternate_content_stack, xml_depth, name) {
                    skip_subtree(&mut r);
                    continue;
                }
                if matches!(name, b"del" | b"moveFrom" | b"pPrChange") {
                    skip_subtree(&mut r);
                    continue;
                }
                let mut consumed_element = false;
                match name {
                    b"AlternateContent" => {
                        alternate_content_stack.push(AlternateContentBranchState {
                            branch_depth: xml_depth + 1,
                            took_branch: false,
                        });
                    }
                    b"p" => {
                        if paragraph.active() {
                            paragraph.depth += 1;
                        } else {
                            paragraph.reset();
                        }
                    }
                    b"pPr" if paragraph.active() => paragraph.properties_depth += 1,
                    b"ilvl" if paragraph.properties_depth > 0 => {
                        if let Some(value) = attr_u8(&e, b"val") {
                            paragraph.ilvl = value;
                        }
                    }
                    b"numId" if paragraph.properties_depth > 0 => {
                        paragraph.num_id = attr_local_trimmed(&e, b"val");
                    }
                    b"fldSimple" => record_ref_field_position(
                        attr_local(&e, b"instr").as_deref(),
                        &mut source_order,
                        &mut field_positions,
                        &mut paragraph,
                    ),
                    b"fldChar" => apply_ref_scan_fld_char(
                        &e,
                        &mut source_order,
                        &mut current,
                        &mut field_positions,
                        &mut paragraph,
                    ),
                    b"instrText" => {
                        let text = read_text(&mut r);
                        consumed_element = true;
                        if let Some(field) = current.as_mut() {
                            if field.phase == FieldPhase::Instruction {
                                field.instruction.push_str(&text);
                            }
                        }
                    }
                    b"bookmarkStart" => {
                        if let Some((id, name)) = bookmark_start(&e) {
                            active_bookmarks.push((id, name, source_order));
                            source_order += 1;
                        }
                    }
                    b"bookmarkEnd" => {
                        close_ref_position_bookmark(
                            bookmark_end_id(&e).as_deref(),
                            source_order,
                            &mut active_bookmarks,
                            &mut target_positions,
                        );
                        source_order += 1;
                    }
                    b"t" => {
                        if !read_text(&mut r).is_empty() {
                            source_order += 1;
                        }
                        consumed_element = true;
                    }
                    b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" | b"drawing"
                    | b"pict" | b"object" => {
                        source_order += 1;
                    }
                    _ => {}
                }
                if !consumed_element {
                    xml_depth = xml_depth.saturating_add(1);
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_alternate_branch(&mut alternate_content_stack, xml_depth, name) {
                    continue;
                }
                match name {
                    b"p" => {
                        paragraph.reset();
                        finish_ref_position_paragraph(
                            &mut paragraph,
                            numbering,
                            &mut counters,
                            &mut field_positions,
                        );
                    }
                    b"pPr" if paragraph.active() => {}
                    b"ilvl" if paragraph.properties_depth > 0 => {
                        if let Some(value) = attr_u8(&e, b"val") {
                            paragraph.ilvl = value;
                        }
                    }
                    b"numId" if paragraph.properties_depth > 0 => {
                        paragraph.num_id = attr_local_trimmed(&e, b"val");
                    }
                    b"fldSimple" => record_ref_field_position(
                        attr_local(&e, b"instr").as_deref(),
                        &mut source_order,
                        &mut field_positions,
                        &mut paragraph,
                    ),
                    b"fldChar" => apply_ref_scan_fld_char(
                        &e,
                        &mut source_order,
                        &mut current,
                        &mut field_positions,
                        &mut paragraph,
                    ),
                    b"bookmarkStart" => {
                        if let Some((id, name)) = bookmark_start(&e) {
                            active_bookmarks.push((id, name, source_order));
                            source_order += 1;
                        }
                    }
                    b"bookmarkEnd" => {
                        close_ref_position_bookmark(
                            bookmark_end_id(&e).as_deref(),
                            source_order,
                            &mut active_bookmarks,
                            &mut target_positions,
                        );
                        source_order += 1;
                    }
                    b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" | b"drawing"
                    | b"pict" | b"object" => {
                        source_order += 1;
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if name == b"AlternateContent" {
                    alternate_content_stack.pop();
                } else {
                    match name {
                        b"p" if paragraph.active() => {
                            if paragraph.depth == 1 {
                                finish_ref_position_paragraph(
                                    &mut paragraph,
                                    numbering,
                                    &mut counters,
                                    &mut field_positions,
                                );
                            } else {
                                paragraph.depth -= 1;
                            }
                        }
                        b"pPr" if paragraph.properties_depth > 0 => {
                            paragraph.properties_depth -= 1;
                        }
                        _ => {}
                    }
                }
                xml_depth = xml_depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    RefPositionContext {
        target_positions,
        field_positions,
    }
}

fn close_ref_position_bookmark(
    id: Option<&str>,
    end: usize,
    active_bookmarks: &mut Vec<(String, String, usize)>,
    target_positions: &mut HashMap<String, RefTargetPosition>,
) {
    let Some(id) = id else {
        return;
    };
    if let Some(index) = active_bookmarks
        .iter()
        .position(|(active_id, _, _)| active_id == id)
    {
        let (_, name, start) = active_bookmarks.remove(index);
        target_positions
            .entry(name)
            .or_insert(RefTargetPosition { start, end });
    }
}

fn record_ref_field_position(
    instruction: Option<&str>,
    source_order: &mut usize,
    field_positions: &mut Vec<RefFieldPosition>,
    paragraph: &mut RefPositionParagraph,
) {
    if instruction
        .map(normalize_instruction)
        .as_deref()
        .is_some_and(is_ref_position_field_instruction)
    {
        let index = field_positions.len();
        field_positions.push(RefFieldPosition {
            order: *source_order,
            number_context: None,
        });
        if paragraph.active() {
            paragraph.field_position_indices.push(index);
        }
        *source_order += 1;
    }
}

fn apply_ref_scan_fld_char(
    e: &BytesStart<'_>,
    source_order: &mut usize,
    current: &mut Option<RefScanField>,
    field_positions: &mut Vec<RefFieldPosition>,
    paragraph: &mut RefPositionParagraph,
) {
    match field_char_type(e).as_deref() {
        Some("begin") => {
            *current = Some(RefScanField {
                instruction: String::new(),
                phase: FieldPhase::Instruction,
            });
        }
        Some("separate") => {
            if let Some(field) = current.as_mut() {
                field.phase = FieldPhase::Result;
            }
        }
        Some("end") => {
            if let Some(field) = current.take() {
                record_ref_field_position(
                    Some(&field.instruction),
                    source_order,
                    field_positions,
                    paragraph,
                );
            }
        }
        _ => {}
    }
}

fn finish_ref_position_paragraph(
    paragraph: &mut RefPositionParagraph,
    numbering: &Numbering,
    counters: &mut HashMap<String, [u32; 9]>,
    field_positions: &mut [RefFieldPosition],
) {
    if let Some(num_id) = paragraph.num_id.as_deref().filter(|num_id| *num_id != "0") {
        let counter = counters.entry(num_id.to_string()).or_insert([0; 9]);
        let number_context = numbering
            .label(num_id, paragraph.ilvl, counter)
            .and_then(|_| numbering.full_context_label(num_id, paragraph.ilvl, counter))
            .and_then(|label| ref_paragraph_number(&label));
        if let Some(number_context) = number_context {
            for index in &paragraph.field_position_indices {
                if let Some(field) = field_positions.get_mut(*index) {
                    field.number_context = Some(number_context.clone());
                }
            }
        }
    }
    *paragraph = RefPositionParagraph::default();
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RefNumberContext {
    target_numbers: HashMap<String, RefTargetNumber>,
}

impl RefNumberContext {
    pub(crate) fn empty() -> Self {
        Self::default()
    }

    fn target_number(&self, name: &str, suppress_non_numeric: bool) -> Option<&str> {
        let number = self.target_numbers.get(name)?;
        if suppress_non_numeric {
            number.numeric.as_deref()
        } else {
            Some(number.text.as_str())
        }
    }

    fn target_full_context_number(&self, name: &str) -> Option<&str> {
        self.target_numbers.get(name)?.full_context.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct RefTargetNumber {
    text: String,
    numeric: Option<String>,
    full_context: Option<String>,
}

#[derive(Debug, Clone, Default)]
struct RefNumberParagraph {
    depth: usize,
    properties_depth: usize,
    num_id: Option<String>,
    ilvl: u8,
    bookmarks: Vec<String>,
}

impl RefNumberParagraph {
    fn active(&self) -> bool {
        self.depth > 0
    }

    fn reset(&mut self) {
        *self = Self {
            depth: 1,
            ..Self::default()
        };
    }
}

pub(crate) fn ref_number_context(xml: &str, numbering: &Numbering) -> RefNumberContext {
    let mut r = Reader::from_str(xml);
    let mut paragraph = RefNumberParagraph::default();
    let mut counters: HashMap<String, [u32; 9]> = HashMap::new();
    let mut target_numbers = HashMap::new();
    let mut xml_depth = 0usize;
    let mut alternate_content_stack = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_alternate_branch(&mut alternate_content_stack, xml_depth, name) {
                    skip_subtree(&mut r);
                    continue;
                }
                if matches!(name, b"del" | b"moveFrom" | b"pPrChange") {
                    skip_subtree(&mut r);
                    continue;
                }
                match name {
                    b"AlternateContent" => {
                        alternate_content_stack.push(AlternateContentBranchState {
                            branch_depth: xml_depth + 1,
                            took_branch: false,
                        });
                    }
                    b"p" => {
                        if paragraph.active() {
                            paragraph.depth += 1;
                        } else {
                            paragraph.reset();
                        }
                    }
                    b"pPr" if paragraph.active() => paragraph.properties_depth += 1,
                    b"ilvl" if paragraph.properties_depth > 0 => {
                        if let Some(value) = attr_u8(&e, b"val") {
                            paragraph.ilvl = value;
                        }
                    }
                    b"numId" if paragraph.properties_depth > 0 => {
                        paragraph.num_id = attr_local_trimmed(&e, b"val");
                    }
                    b"bookmarkStart" if paragraph.active() => {
                        if let Some(name) = bookmark_name(&e) {
                            push_unique(&mut paragraph.bookmarks, name);
                        }
                    }
                    _ => {}
                }
                xml_depth = xml_depth.saturating_add(1);
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_alternate_branch(&mut alternate_content_stack, xml_depth, name) {
                    continue;
                }
                match name {
                    b"p" => {
                        paragraph.reset();
                        finish_ref_number_paragraph(
                            &mut paragraph,
                            numbering,
                            &mut counters,
                            &mut target_numbers,
                        );
                    }
                    b"pPr" if paragraph.active() => {}
                    b"ilvl" if paragraph.properties_depth > 0 => {
                        if let Some(value) = attr_u8(&e, b"val") {
                            paragraph.ilvl = value;
                        }
                    }
                    b"numId" if paragraph.properties_depth > 0 => {
                        paragraph.num_id = attr_local_trimmed(&e, b"val");
                    }
                    b"bookmarkStart" if paragraph.active() => {
                        if let Some(name) = bookmark_name(&e) {
                            push_unique(&mut paragraph.bookmarks, name);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"AlternateContent" => {
                        alternate_content_stack.pop();
                    }
                    b"p" if paragraph.active() => {
                        if paragraph.depth == 1 {
                            finish_ref_number_paragraph(
                                &mut paragraph,
                                numbering,
                                &mut counters,
                                &mut target_numbers,
                            );
                        } else {
                            paragraph.depth -= 1;
                        }
                    }
                    b"pPr" if paragraph.properties_depth > 0 => {
                        paragraph.properties_depth -= 1;
                    }
                    _ => {}
                }
                xml_depth = xml_depth.saturating_sub(1);
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    RefNumberContext { target_numbers }
}

fn finish_ref_number_paragraph(
    paragraph: &mut RefNumberParagraph,
    numbering: &Numbering,
    counters: &mut HashMap<String, [u32; 9]>,
    target_numbers: &mut HashMap<String, RefTargetNumber>,
) {
    if let Some(num_id) = paragraph.num_id.as_deref().filter(|num_id| *num_id != "0") {
        let counter = counters.entry(num_id.to_string()).or_insert([0; 9]);
        if let Some(label) = numbering.label(num_id, paragraph.ilvl, counter) {
            if let Some(number) = ref_paragraph_number(&label) {
                let full_context = numbering
                    .full_context_label(num_id, paragraph.ilvl, counter)
                    .and_then(|label| ref_paragraph_number(&label));
                let target_number = RefTargetNumber {
                    full_context,
                    numeric: ref_numeric_paragraph_number(&number),
                    text: number,
                };
                for bookmark in &paragraph.bookmarks {
                    target_numbers
                        .entry(bookmark.clone())
                        .or_insert_with(|| target_number.clone());
                }
            }
        }
    }
    *paragraph = RefNumberParagraph::default();
}

pub(super) fn ref_paragraph_number(label: &str) -> Option<String> {
    let without_periods = label.trim().trim_end_matches('.').trim_end();
    (!without_periods.is_empty()).then(|| without_periods.to_string())
}

pub(super) fn ref_numeric_paragraph_number(label: &str) -> Option<String> {
    let retained: String = label
        .chars()
        .filter(|ch| ch.is_ascii_digit() || matches!(ch, '.' | ',' | ':' | '-' | '/'))
        .collect();
    let numeric = retained.trim_matches(|ch: char| !ch.is_ascii_digit());
    (!numeric.is_empty()).then(|| numeric.to_string())
}

fn preserved_note_local_ref_instruction(instruction: &str) -> Option<RefInstruction> {
    let spec = ref_instruction(instruction)?;
    (!spec.note_reference
        && !spec.sequence_separator
        && !spec.relative
        && !spec.paragraph_number
        && !spec.full_context_number
        && !spec.relative_context_number
        && !spec.suppress_non_numeric)
        .then_some(spec)
}

pub(crate) fn preserved_note_local_ref_target(instruction: &str) -> Option<String> {
    Some(preserved_note_local_ref_instruction(instruction)?.target)
}

pub(crate) fn computed_preserved_note_local_ref_result(
    instruction: &str,
    bookmarks: &HashMap<String, String>,
) -> Option<String> {
    let spec = preserved_note_local_ref_instruction(instruction)?;
    let text = bookmarks.get(&spec.target)?;
    let result = computed_ref_bookmark_text_result(
        text,
        spec.number_format,
        spec.number_picture.as_deref(),
    )?;
    Some(apply_field_text_format(result, spec.text_format))
}

pub(crate) struct RefResultContext<'a> {
    pub(crate) bookmarks: &'a HashMap<String, String>,
    pub(crate) ref_positions: &'a RefPositionContext,
    pub(crate) ref_numbers: &'a RefNumberContext,
    pub(crate) note_refs: &'a NoteRefContext,
    pub(crate) field_bookmarks: &'a HashMap<String, String>,
}

pub(crate) fn computed_direct_bookmark_ref_result(
    instruction: &str,
    ctx: &RefResultContext<'_>,
    field_position: Option<RefFieldPosition>,
    note_ref_field_position: Option<NoteRefFieldPosition>,
) -> Option<String> {
    let spec = unknown_direct_bookmark_ref_instruction(instruction)?;
    let text =
        computed_ref_instruction_result(&spec, ctx, field_position, note_ref_field_position)?;
    Some(apply_field_text_format(text, spec.text_format))
}

pub(crate) fn computed_ref_result(
    instruction: &str,
    ctx: &RefResultContext<'_>,
    field_position: Option<RefFieldPosition>,
    note_ref_field_position: Option<NoteRefFieldPosition>,
) -> Option<String> {
    let spec = ref_instruction(instruction)?;
    let text =
        computed_ref_instruction_result(&spec, ctx, field_position, note_ref_field_position)?;
    Some(apply_field_text_format(text, spec.text_format))
}

pub(super) fn computed_ref_instruction_result(
    spec: &RefInstruction,
    ctx: &RefResultContext<'_>,
    field_position: Option<RefFieldPosition>,
    note_ref_field_position: Option<NoteRefFieldPosition>,
) -> Option<String> {
    if spec.sequence_separator {
        let _separator = spec.sequence_separator_value.as_deref()?;
        if spec.note_reference
            || spec.relative
            || spec.paragraph_number
            || spec.full_context_number
            || spec.relative_context_number
        {
            return None;
        }
    }
    if spec.note_reference {
        let number = ctx
            .note_refs
            .ref_note_number(&spec.target, note_ref_field_position)?;
        return format_page_number(number, spec.number_format);
    }
    if spec.relative_context_number {
        let number =
            computed_relative_context_ref_number(spec, ctx.ref_numbers, field_position.clone())?;
        return if spec.relative {
            let relative = computed_relative_ref_result(spec, ctx.ref_positions, field_position)?;
            Some(format!("{number} {relative}"))
        } else {
            Some(number)
        };
    }
    if spec.full_context_number {
        let number = ctx.ref_numbers.target_full_context_number(&spec.target)?;
        return if spec.relative {
            let relative = computed_relative_ref_result(spec, ctx.ref_positions, field_position)?;
            Some(format!("{number} {relative}"))
        } else {
            Some(number.to_string())
        };
    }
    if spec.paragraph_number {
        let number = ctx
            .ref_numbers
            .target_number(&spec.target, spec.suppress_non_numeric)?;
        return if spec.relative {
            let relative = computed_relative_ref_result(spec, ctx.ref_positions, field_position)?;
            Some(format!("{number} {relative}"))
        } else {
            Some(number.to_string())
        };
    }
    if spec.relative {
        computed_relative_ref_result(spec, ctx.ref_positions, field_position)
    } else if let Some(text) = ctx.field_bookmarks.get(&spec.target) {
        computed_ref_bookmark_text_result(text, spec.number_format, spec.number_picture.as_deref())
    } else {
        ctx.bookmarks.get(&spec.target).and_then(|text| {
            computed_ref_bookmark_text_result(
                text,
                spec.number_format,
                spec.number_picture.as_deref(),
            )
        })
    }
}

pub(super) fn computed_ref_bookmark_text_result(
    text: &str,
    number_format: Option<PageNumberFormat>,
    number_picture: Option<&str>,
) -> Option<String> {
    if let Some(picture) = number_picture {
        let value = text.trim().parse::<f64>().ok()?;
        return super::formula::format_formula_number(value, picture);
    }
    if let Some(format) = number_format {
        let number = text.trim().parse::<usize>().ok()?;
        return format_page_number(number, Some(format));
    }
    Some(text.to_string())
}

/// Fast zero-clone preflight over `xml` that detects when `DOCVARIABLE`,
/// `DOCPROPERTY`, or core/extended document-info fields would exceed
/// `max_text_bytes` or the built-in field pre-expansion ceiling before any
/// bookmark or field pre-pass clones those property strings.
pub(crate) fn check_doc_info_field_expansion_budget(
    xml: &str,
    properties: FieldDocumentProperties<'_>,
    max_text_bytes: usize,
) -> crate::error::Result<()> {
    if !properties.has_value_exceeding(256) && max_text_bytes >= 65_536 {
        return Ok(());
    }
    if !properties.has_value_exceeding(0) {
        return Ok(());
    }
    let raw_ceiling = crate::limits::raw_text_ceiling(max_text_bytes);
    let max_field_non_ws = max_text_bytes.min(MAX_FIELD_PREEXPANSION_BYTES);
    let max_field_raw = raw_ceiling.min(MAX_BOOKMARK_PREEXPANSION_RAW_BYTES);
    let mut size_cache: HashMap<super::document_info::DocumentInfoCacheKey, (usize, usize)> =
        HashMap::new();
    let mut expanded_non_ws = 0usize;
    let mut expanded_raw = 0usize;
    let mut check_instruction = |instruction: &str| -> crate::error::Result<()> {
        let normalized = normalize_instruction(instruction);
        let Some((key, value)) =
            super::document_info::document_info_budget_source(&normalized, properties)
        else {
            return Ok(());
        };
        let (non_ws, raw) = *size_cache
            .entry(key)
            .or_insert_with(|| (crate::limits::count_non_ws_bytes(value), value.len()));
        expanded_non_ws = expanded_non_ws.saturating_add(non_ws);
        expanded_raw = expanded_raw.saturating_add(raw);
        if expanded_non_ws > max_text_bytes || expanded_raw > raw_ceiling {
            return Err(crate::Error::Docx(format!(
                "extracted text exceeds limit ({max_text_bytes} bytes)"
            )));
        }
        if expanded_non_ws > max_field_non_ws || expanded_raw > max_field_raw {
            return Err(crate::Error::Docx(format!(
                "field pre-expansion exceeds limit ({max_field_non_ws} bytes)"
            )));
        }
        Ok(())
    };

    let mut r = Reader::from_str(xml);
    let mut xml_depth = 0usize;
    let mut del_depth = 0usize;
    let mut alternate_content_stack: Vec<AlternateContentBranchState> = Vec::new();
    let mut field_stack: Vec<(bool, String)> = Vec::new();
    let mut del_field_stack: Vec<(bool, String)> = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_alternate_branch(&mut alternate_content_stack, xml_depth, name) {
                    skip_subtree(&mut r);
                    continue;
                }
                match name {
                    b"del" | b"moveFrom" => {
                        del_depth += 1;
                    }
                    b"AlternateContent" => {
                        alternate_content_stack.push(AlternateContentBranchState {
                            branch_depth: xml_depth + 1,
                            took_branch: false,
                        });
                    }
                    b"fldSimple" => {
                        if let Some(instr) = attr_local_trimmed(&e, b"instr") {
                            check_instruction(&instr)?;
                        }
                    }
                    b"fldChar" => {
                        let stack = if del_depth > 0 {
                            &mut del_field_stack
                        } else {
                            &mut field_stack
                        };
                        if let Some(kind) = field_char_type(&e) {
                            match kind.as_ref() {
                                "begin" => stack.push((true, String::new())),
                                "separate" => {
                                    if let Some((in_instr, _)) = stack.last_mut() {
                                        *in_instr = false;
                                    }
                                }
                                "end" => {
                                    if let Some((_, instr)) = stack.pop() {
                                        check_instruction(&instr)?;
                                    }
                                }
                                _ => {}
                            }
                        }
                        skip_subtree(&mut r);
                        continue;
                    }
                    b"instrText" => {
                        let text = read_text(&mut r);
                        let stack = if del_depth > 0 {
                            &mut del_field_stack
                        } else {
                            &mut field_stack
                        };
                        if let Some((true, instr)) = stack.last_mut() {
                            instr.push_str(&text);
                        }
                        continue;
                    }
                    b"delInstrText" if del_depth > 0 => {
                        let text = read_text(&mut r);
                        if let Some((true, instr)) = del_field_stack.last_mut() {
                            instr.push_str(&text);
                        }
                        continue;
                    }
                    _ => {}
                }
                xml_depth += 1;
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_alternate_branch(&mut alternate_content_stack, xml_depth, name) {
                    continue;
                }
                match name {
                    b"fldSimple" => {
                        if let Some(instr) = attr_local_trimmed(&e, b"instr") {
                            check_instruction(&instr)?;
                        }
                    }
                    b"fldChar" => {
                        let stack = if del_depth > 0 {
                            &mut del_field_stack
                        } else {
                            &mut field_stack
                        };
                        if let Some(kind) = field_char_type(&e) {
                            match kind.as_ref() {
                                "begin" => stack.push((true, String::new())),
                                "separate" => {
                                    if let Some((in_instr, _)) = stack.last_mut() {
                                        *in_instr = false;
                                    }
                                }
                                "end" => {
                                    if let Some((_, instr)) = stack.pop() {
                                        check_instruction(&instr)?;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if matches!(name, b"del" | b"moveFrom") {
                    del_depth = del_depth.saturating_sub(1);
                }
                xml_depth = xml_depth.saturating_sub(1);
                if alternate_content_stack
                    .last()
                    .is_some_and(|state| xml_depth < state.branch_depth)
                {
                    alternate_content_stack.pop();
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    Ok(())
}

/// Fast linear preflight over `xml` that detects when `REF` / direct bookmark
/// fields (combined with any `DOCVARIABLE` / `DOCPROPERTY` / core+extended
/// document-info fields) would exceed `max_text_bytes` or the field
/// pre-expansion ceiling before any field pre-pass or body parser clones those
/// strings.
pub(crate) fn check_ref_expansion_budget(
    xml: &str,
    bookmarks: &HashMap<String, String>,
    properties: FieldDocumentProperties<'_>,
    max_text_bytes: usize,
) -> crate::error::Result<()> {
    if bookmarks.is_empty() {
        return Ok(());
    }
    let raw_ceiling = crate::limits::raw_text_ceiling(max_text_bytes);
    let max_field_non_ws = max_text_bytes.min(MAX_FIELD_PREEXPANSION_BYTES);
    let max_field_raw = raw_ceiling.min(MAX_BOOKMARK_PREEXPANSION_RAW_BYTES);
    let bookmark_sizes: HashMap<&str, (usize, usize)> = bookmarks
        .iter()
        .map(|(k, v)| (k.as_str(), (crate::limits::count_non_ws_bytes(v), v.len())))
        .collect();
    let mut doc_info_sizes: HashMap<super::document_info::DocumentInfoCacheKey, (usize, usize)> =
        HashMap::new();
    let check_doc_info = properties.has_value_exceeding(256) || max_text_bytes < 65_536;
    let mut expanded_non_ws = 0usize;
    let mut expanded_raw = 0usize;
    let mut check_instruction = |instruction: &str| -> crate::error::Result<()> {
        let normalized = normalize_instruction(instruction);
        if let Some(spec) =
            ref_instruction(&normalized).or_else(|| direct_bookmark_ref_instruction(&normalized))
        {
            if !(spec.note_reference
                || spec.relative
                || spec.paragraph_number
                || spec.full_context_number
                || spec.relative_context_number
                || spec.sequence_separator
                || spec.number_format.is_some()
                || spec.number_picture.is_some())
            {
                if let Some(&(non_ws, raw)) = bookmark_sizes.get(spec.target.as_str()) {
                    expanded_non_ws = expanded_non_ws.saturating_add(non_ws);
                    expanded_raw = expanded_raw.saturating_add(raw);
                    if expanded_non_ws > max_text_bytes || expanded_raw > raw_ceiling {
                        return Err(crate::Error::Docx(format!(
                            "extracted text exceeds limit ({max_text_bytes} bytes)"
                        )));
                    }
                    if expanded_non_ws > max_field_non_ws || expanded_raw > max_field_raw {
                        return Err(crate::Error::Docx(format!(
                            "field pre-expansion exceeds limit ({max_field_non_ws} bytes)"
                        )));
                    }
                }
                return Ok(());
            }
        }
        if check_doc_info {
            if let Some((key, value)) =
                super::document_info::document_info_budget_source(&normalized, properties)
            {
                let (non_ws, raw) = *doc_info_sizes
                    .entry(key)
                    .or_insert_with(|| (crate::limits::count_non_ws_bytes(value), value.len()));
                expanded_non_ws = expanded_non_ws.saturating_add(non_ws);
                expanded_raw = expanded_raw.saturating_add(raw);
                if expanded_non_ws > max_text_bytes || expanded_raw > raw_ceiling {
                    return Err(crate::Error::Docx(format!(
                        "extracted text exceeds limit ({max_text_bytes} bytes)"
                    )));
                }
                if expanded_non_ws > max_field_non_ws || expanded_raw > max_field_raw {
                    return Err(crate::Error::Docx(format!(
                        "field pre-expansion exceeds limit ({max_field_non_ws} bytes)"
                    )));
                }
            }
        }
        Ok(())
    };

    let mut r = Reader::from_str(xml);
    let mut xml_depth = 0usize;
    let mut alternate_content_stack: Vec<AlternateContentBranchState> = Vec::new();
    let mut field_stack: Vec<(bool, String)> = Vec::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if should_skip_alternate_branch(&mut alternate_content_stack, xml_depth, name) {
                    skip_subtree(&mut r);
                    continue;
                }
                if matches!(name, b"del" | b"moveFrom") {
                    skip_subtree(&mut r);
                    continue;
                }
                match name {
                    b"AlternateContent" => {
                        alternate_content_stack.push(AlternateContentBranchState {
                            branch_depth: xml_depth + 1,
                            took_branch: false,
                        });
                    }
                    b"fldSimple" => {
                        if let Some(instr) = attr_local_trimmed(&e, b"instr") {
                            check_instruction(&instr)?;
                        }
                    }
                    b"fldChar" => {
                        if let Some(kind) = field_char_type(&e) {
                            match kind.as_ref() {
                                "begin" => field_stack.push((true, String::new())),
                                "separate" => {
                                    if let Some((in_instr, _)) = field_stack.last_mut() {
                                        *in_instr = false;
                                    }
                                }
                                "end" => {
                                    if let Some((_, instr)) = field_stack.pop() {
                                        check_instruction(&instr)?;
                                    }
                                }
                                _ => {}
                            }
                        }
                        skip_subtree(&mut r);
                        continue;
                    }
                    b"instrText" => {
                        let text = read_text(&mut r);
                        if let Some((true, instr)) = field_stack.last_mut() {
                            instr.push_str(&text);
                        }
                        continue;
                    }
                    _ => {}
                }
                xml_depth += 1;
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"fldSimple" => {
                        if let Some(instr) = attr_local_trimmed(&e, b"instr") {
                            check_instruction(&instr)?;
                        }
                    }
                    b"fldChar" => {
                        if let Some(kind) = field_char_type(&e) {
                            match kind.as_ref() {
                                "begin" => field_stack.push((true, String::new())),
                                "separate" => {
                                    if let Some((in_instr, _)) = field_stack.last_mut() {
                                        *in_instr = false;
                                    }
                                }
                                "end" => {
                                    if let Some((_, instr)) = field_stack.pop() {
                                        check_instruction(&instr)?;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(_)) => {
                xml_depth = xml_depth.saturating_sub(1);
                if alternate_content_stack
                    .last()
                    .is_some_and(|state| xml_depth < state.branch_depth)
                {
                    alternate_content_stack.pop();
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    Ok(())
}

pub(super) fn ref_instruction_target_known(
    spec: &RefInstruction,
    ctx: &RefResultContext<'_>,
) -> bool {
    ctx.bookmarks.contains_key(&spec.target)
        || ctx.field_bookmarks.contains_key(&spec.target)
        || ctx.ref_positions.target_position(&spec.target).is_some()
        || ctx.ref_numbers.target_numbers.contains_key(&spec.target)
        || ctx.note_refs.target(&spec.target).is_some()
}

fn computed_relative_context_ref_number(
    spec: &RefInstruction,
    ref_numbers: &RefNumberContext,
    field_position: Option<RefFieldPosition>,
) -> Option<String> {
    let target = ref_numbers.target_full_context_number(&spec.target)?;
    let field = field_position?.number_context?;
    Some(relative_context_ref_number(target, &field))
}

pub(super) fn relative_context_ref_number(target: &str, field: &str) -> String {
    let target_parts = target.split('.').collect::<Vec<_>>();
    let field_parts = field.split('.').collect::<Vec<_>>();
    let common = target_parts
        .iter()
        .zip(field_parts.iter())
        .take_while(|(target, field)| target == field)
        .count();
    let relative = target_parts
        .get(common..)
        .filter(|parts| !parts.is_empty())
        .unwrap_or(&target_parts);
    relative.join(".")
}

pub(crate) fn is_ref_position_field_instruction(instruction: &str) -> bool {
    ref_or_unknown_direct_bookmark_instruction(instruction).is_some()
}

pub(crate) fn is_direct_bookmark_ref_field_instruction(instruction: &str) -> bool {
    unknown_direct_bookmark_ref_instruction(instruction).is_some()
}

fn computed_relative_ref_result(
    spec: &RefInstruction,
    ref_positions: &RefPositionContext,
    field_position: Option<RefFieldPosition>,
) -> Option<String> {
    let target = ref_positions.target_position(&spec.target)?;
    let field = field_position?;
    if field.order < target.start {
        return Some("below".to_string());
    }
    (field.order > target.end).then(|| "above".to_string())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RefInstruction {
    pub(super) target: String,
    pub(super) number_format: Option<PageNumberFormat>,
    pub(super) number_picture: Option<String>,
    pub(super) text_format: Option<FieldTextFormat>,
    pub(super) note_reference: bool,
    pub(super) sequence_separator: bool,
    pub(super) sequence_separator_value: Option<String>,
    pub(super) relative: bool,
    pub(super) paragraph_number: bool,
    pub(super) full_context_number: bool,
    pub(super) relative_context_number: bool,
    pub(super) suppress_non_numeric: bool,
}

pub(super) fn ref_instruction(instruction: &str) -> Option<RefInstruction> {
    ref_instruction_from_syntax(ref_field_syntax(instruction)?)
}

pub(super) fn direct_bookmark_ref_instruction(instruction: &str) -> Option<RefInstruction> {
    ref_instruction_from_syntax(direct_ref_field_syntax(instruction)?)
}

fn unknown_direct_bookmark_ref_instruction(instruction: &str) -> Option<RefInstruction> {
    matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::Unknown(_)
    )
    .then(|| direct_bookmark_ref_instruction(instruction))
    .flatten()
}

pub(super) fn ref_or_unknown_direct_bookmark_instruction(
    instruction: &str,
) -> Option<RefInstruction> {
    ref_instruction(instruction).or_else(|| unknown_direct_bookmark_ref_instruction(instruction))
}

fn ref_instruction_from_syntax(
    syntax: crate::annotation::RefFieldSyntax,
) -> Option<RefInstruction> {
    Some(RefInstruction {
        target: syntax.target,
        number_format: syntax
            .number_format
            .map(page_number_format_from_field_format),
        number_picture: syntax.number_picture,
        text_format: syntax.text_format,
        note_reference: syntax.note_reference,
        sequence_separator: syntax.sequence_separator,
        sequence_separator_value: syntax.sequence_separator_value,
        relative: syntax.relative,
        paragraph_number: syntax.paragraph_number,
        full_context_number: syntax.full_context_number,
        relative_context_number: syntax.relative_context_number,
        suppress_non_numeric: syntax.suppress_non_numeric,
    })
}

pub(super) fn ref_note_field_target(instruction: &str) -> Option<String> {
    let spec = ref_or_unknown_direct_bookmark_instruction(instruction)?;
    (spec.note_reference && !spec.sequence_separator).then_some(spec.target)
}
