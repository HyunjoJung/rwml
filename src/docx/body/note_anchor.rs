//! Note-anchor complex fields: instruction parsing and anchor content placement.

use super::*;

#[derive(Default)]
pub(super) struct NoteAnchorComplexField {
    pub(super) depth: usize,
    pub(super) instruction: String,
    pub(super) phase: Option<NoteAnchorComplexFieldPhase>,
    pub(super) computed_result: Option<String>,
    pub(super) result_text: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum NoteAnchorComplexFieldPhase {
    Instruction,
    Result,
}

impl NoteAnchorComplexField {
    pub(super) fn apply_field_char(
        &mut self,
        e: &BytesStart<'_>,
        field_state: &mut ContextlessFieldState<'_>,
    ) -> Option<String> {
        match field_char_type(e).as_deref() {
            Some("begin") => {
                if self.depth == 0 {
                    self.instruction.clear();
                    self.result_text.clear();
                    self.phase = Some(NoteAnchorComplexFieldPhase::Instruction);
                    self.computed_result = None;
                }
                self.depth += 1;
                None
            }
            Some("separate")
                if self.depth == 1
                    && self.phase == Some(NoteAnchorComplexFieldPhase::Instruction) =>
            {
                self.phase = Some(NoteAnchorComplexFieldPhase::Result);
                if !is_note_anchor_text_form_field_instruction(&self.instruction) {
                    self.computed_result =
                        computed_note_anchor_field_text(&self.instruction, field_state);
                }
                self.computed_result.clone()
            }
            Some("end") => {
                let computed_text_form = if self.depth == 1
                    && self.phase == Some(NoteAnchorComplexFieldPhase::Result)
                    && self.computed_result.is_none()
                    && is_note_anchor_text_form_field_instruction(&self.instruction)
                {
                    field_state
                        .computed_legacy_text_form_current_result(
                            &self.instruction,
                            &self.result_text,
                        )
                        .or_else(|| {
                            (!self.result_text.is_empty()).then_some(self.result_text.clone())
                        })
                } else {
                    None
                };
                if self.depth > 0 {
                    self.depth -= 1;
                    if self.depth == 0 {
                        self.instruction.clear();
                        self.result_text.clear();
                        self.phase = None;
                        self.computed_result = None;
                    }
                }
                computed_text_form
            }
            _ => None,
        }
    }

    pub(super) fn append_instruction_text(&mut self, text: &str) {
        if self.depth == 1 && self.phase == Some(NoteAnchorComplexFieldPhase::Instruction) {
            self.instruction.push_str(text);
        }
    }

    pub(super) fn suppresses_result(&self) -> bool {
        self.depth > 0
            && self.phase == Some(NoteAnchorComplexFieldPhase::Result)
            && (self.computed_result.is_some()
                || is_note_anchor_text_form_field_instruction(&self.instruction))
    }

    pub(super) fn append_result_text(&mut self, text: &str) {
        if self.collects_result_text() {
            self.result_text.push_str(text);
        }
    }

    pub(super) fn append_result_symbol(&mut self, e: &BytesStart<'_>) {
        if self.collects_result_text() {
            append_run_symbol(&mut self.result_text, e);
        }
    }

    pub(super) fn append_result_empty(&mut self, e: &BytesStart<'_>, name: &[u8]) {
        if self.collects_result_text() {
            append_note_anchor_empty(&mut self.result_text, e, name);
        }
    }

    pub(super) fn collects_result_text(&self) -> bool {
        self.depth > 0
            && self.phase == Some(NoteAnchorComplexFieldPhase::Result)
            && self.computed_result.is_none()
            && is_note_anchor_text_form_field_instruction(&self.instruction)
    }
}

pub(super) fn is_note_anchor_body_block(name: &[u8]) -> bool {
    matches!(name, b"p" | b"tbl")
}

pub(super) fn is_note_anchor_transparent_body_container(name: &[u8]) -> bool {
    matches!(
        name,
        b"sdt" | b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo"
    )
}

pub(super) fn is_note_anchor_embedded_body(name: &[u8]) -> bool {
    matches!(name, b"drawing" | b"pict" | b"object")
}

pub(super) fn is_note_anchor_text_form_field_instruction(instruction: &str) -> bool {
    matches!(
        FieldKind::from_instruction(instruction),
        FieldKind::FormField(kind) if kind == "FORMTEXT"
    )
}

pub(super) fn computed_note_anchor_simple_field_text(
    e: &BytesStart<'_>,
    field_state: &mut ContextlessFieldState<'_>,
) -> Option<String> {
    let instruction = attr_local_trimmed(e, b"instr")?;
    computed_note_anchor_field_text(&instruction, field_state)
}

pub(super) fn computed_note_anchor_simple_text_form_field_text(
    r: &mut Xml<'_>,
    instruction: &str,
    field_state: &mut ContextlessFieldState<'_>,
) -> Option<String> {
    let current_result = read_note_anchor_simple_field_current_result(r);
    field_state
        .computed_legacy_text_form_current_result(instruction, &current_result)
        .or_else(|| (!current_result.is_empty()).then_some(current_result))
}

pub(super) fn read_note_anchor_simple_field_current_result(r: &mut Xml<'_>) -> String {
    let mut result = String::new();
    let mut depth = 1usize;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if name == b"t" {
                    result.push_str(&read_text(r));
                } else if name == b"sym" {
                    append_run_symbol(&mut result, &e);
                    skip_subtree(r);
                } else if let Some(marker) = inline_marker_text(&e) {
                    result.push_str(marker);
                    skip_subtree(r);
                } else {
                    depth += 1;
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                append_note_anchor_empty(&mut result, &e, name);
            }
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
    result
}

pub(super) fn computed_note_anchor_field_text(
    instruction: &str,
    field_state: &mut ContextlessFieldState<'_>,
) -> Option<String> {
    computed_contextless_result(instruction, field_state)
}

pub(super) fn append_note_anchor_empty(out: &mut String, e: &BytesStart<'_>, name: &[u8]) {
    if name == b"sym" {
        append_run_symbol(out, e);
    } else if let Some(marker) = inline_marker_text(e) {
        out.push_str(marker);
    }
}

pub(super) fn append_note_anchor_alternate_content(
    r: &mut Xml<'_>,
    tag: &[u8],
    text: &mut String,
    refs: &mut Vec<PendingNoteRef>,
    complex_field: &mut NoteAnchorComplexField,
    field_state: &mut ContextlessFieldState<'_>,
    depth: u32,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    let mut took = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => match local(e.name().as_ref()) {
                b"Choice" | b"Fallback" if !took => {
                    took = true;
                    append_note_anchor_content(
                        r,
                        tag,
                        text,
                        refs,
                        complex_field,
                        field_state,
                        depth + 1,
                    );
                }
                _ => skip_subtree(r),
            },
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn append_note_anchor_content(
    r: &mut Xml<'_>,
    tag: &[u8],
    text: &mut String,
    refs: &mut Vec<PendingNoteRef>,
    complex_field: &mut NoteAnchorComplexField,
    field_state: &mut ContextlessFieldState<'_>,
    depth: u32,
) {
    if depth > MAX_DEPTH {
        skip_subtree(r);
        return;
    }
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if name == tag {
                    if let Some(reference) = pending_note_ref(&e, text) {
                        refs.push(reference);
                    }
                    skip_subtree(r);
                } else if name == b"fldChar" {
                    if let Some(computed) = complex_field.apply_field_char(&e, field_state) {
                        text.push_str(&computed);
                    }
                    skip_subtree(r);
                } else if name == b"instrText" {
                    let instruction = read_text(r);
                    complex_field.append_instruction_text(&instruction);
                } else if name == b"fldSimple" {
                    if complex_field.suppresses_result() {
                        skip_subtree(r);
                    } else if let Some(instruction) = attr_local_trimmed(&e, b"instr") {
                        if is_note_anchor_text_form_field_instruction(&instruction) {
                            if let Some(computed) = computed_note_anchor_simple_text_form_field_text(
                                r,
                                &instruction,
                                field_state,
                            ) {
                                text.push_str(&computed);
                            }
                        } else if let Some(computed) =
                            computed_note_anchor_field_text(&instruction, field_state)
                        {
                            text.push_str(&computed);
                            skip_subtree(r);
                        } else {
                            append_note_anchor_content(
                                r,
                                tag,
                                text,
                                refs,
                                complex_field,
                                field_state,
                                depth + 1,
                            );
                        }
                    } else {
                        append_note_anchor_content(
                            r,
                            tag,
                            text,
                            refs,
                            complex_field,
                            field_state,
                            depth + 1,
                        );
                    }
                } else if name == b"t" {
                    let value = read_text(r);
                    complex_field.append_result_text(&value);
                    if !complex_field.suppresses_result() {
                        text.push_str(&value);
                    }
                } else if let Some(marker) = inline_marker_text(&e) {
                    complex_field.append_result_text(marker);
                    if !complex_field.suppresses_result() {
                        text.push_str(marker);
                    }
                    skip_subtree(r);
                } else if name == b"sym" {
                    complex_field.append_result_symbol(&e);
                    if !complex_field.suppresses_result() {
                        append_run_symbol(text, &e);
                    }
                    skip_subtree(r);
                } else if name == b"AlternateContent" {
                    append_note_anchor_alternate_content(
                        r,
                        tag,
                        text,
                        refs,
                        complex_field,
                        field_state,
                        depth + 1,
                    );
                } else if is_note_anchor_embedded_body(name) {
                    skip_subtree(r);
                } else {
                    append_note_anchor_content(
                        r,
                        tag,
                        text,
                        refs,
                        complex_field,
                        field_state,
                        depth + 1,
                    );
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if name == tag {
                    if let Some(reference) = pending_note_ref(&e, text) {
                        refs.push(reference);
                    }
                } else if name == b"fldChar" {
                    if let Some(computed) = complex_field.apply_field_char(&e, field_state) {
                        text.push_str(&computed);
                    }
                } else if name == b"fldSimple" {
                    if !complex_field.suppresses_result() {
                        if let Some(computed) =
                            computed_note_anchor_simple_field_text(&e, field_state)
                        {
                            text.push_str(&computed);
                        }
                    }
                } else {
                    complex_field.append_result_empty(&e, name);
                    if !complex_field.suppresses_result() {
                        append_note_anchor_empty(text, &e, name);
                    }
                }
            }
            Ok(Event::End(_)) | Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

pub(super) fn pending_note_ref(e: &BytesStart<'_>, text: &str) -> Option<PendingNoteRef> {
    Some(PendingNoteRef {
        id: attr_local_trimmed(e, b"id")?,
        text_offset: text.chars().count(),
        custom_mark: attr_local(e, b"customMarkFollows")
            .is_some_and(|value| toggle_on(Some(value))),
    })
}

pub(super) fn insert_note_anchor_block(
    anchors: &mut Vec<NoteRefPosition>,
    refs: &[PendingNoteRef],
    raw_text: &str,
    block_index: usize,
    paragraph: bool,
) {
    if refs.is_empty() {
        return;
    }
    for reference in refs {
        anchors.push(NoteRefPosition {
            id: reference.id.clone(),
            block_index,
            block_text: raw_text.to_string(),
            text_offset: reference.text_offset,
            paragraph,
            custom_mark: reference.custom_mark,
        });
    }
}
