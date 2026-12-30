//! DOCX package story parts (headers/footers, notes, fields), revision
//! edits, image media and part skeletons behind the `Document` edit APIs.

use super::*;

/// The WordprocessingML main-document content type — what `word/document.xml` must be
/// typed as for Word to open the package. An element-tree edit ensures this override.
#[cfg(feature = "docx")]
pub(crate) const CT_DOCUMENT_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";

#[cfg(feature = "docx")]
pub(super) const CT_COMMENTS: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.comments+xml";

#[cfg(feature = "docx")]
pub(super) const CT_CORE_PROPERTIES: &str =
    "application/vnd.openxmlformats-package.core-properties+xml";

#[cfg(feature = "docx")]
pub(super) const CT_FOOTNOTES: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footnotes+xml";
#[cfg(feature = "docx")]
pub(super) const CT_ENDNOTES: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.endnotes+xml";

#[cfg(feature = "docx")]
pub(super) const CT_HEADER: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.header+xml";
#[cfg(feature = "docx")]
pub(super) const CT_FOOTER: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.footer+xml";
#[cfg(feature = "docx")]
pub(super) const CT_IMAGE_PNG: &str = "image/png";
#[cfg(feature = "docx")]
pub(super) const CT_IMAGE_JPEG: &str = "image/jpeg";
#[cfg(feature = "docx")]
pub(super) const CT_IMAGE_GIF: &str = "image/gif";
#[cfg(feature = "docx")]
pub(super) const CT_IMAGE_BMP: &str = "image/bmp";
#[cfg(feature = "docx")]
pub(super) const CT_IMAGE_TIFF: &str = "image/tiff";
#[cfg(feature = "docx")]
pub(super) const CT_IMAGE_WEBP: &str = "image/webp";

#[cfg(feature = "docx")]
pub(super) const REL_HEADER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
#[cfg(feature = "docx")]
pub(super) const REL_FOOTER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer";
#[cfg(feature = "docx")]
pub(super) const REL_COMMENTS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";
#[cfg(feature = "docx")]
pub(super) const REL_FOOTNOTES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes";
#[cfg(feature = "docx")]
pub(super) const REL_ENDNOTES: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes";
#[cfg(feature = "docx")]
pub(super) const REL_IMAGE: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
#[cfg(feature = "docx")]
pub(super) const REL_HYPERLINK: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
#[cfg(feature = "docx")]
pub(super) const REL_CORE_PROPERTIES: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties";

#[cfg(feature = "docx")]
pub(super) const CORE_PROPERTIES_NS: &[u8] =
    b"http://schemas.openxmlformats.org/package/2006/metadata/core-properties";
#[cfg(feature = "docx")]
pub(super) const DC_NS: &[u8] = b"http://purl.org/dc/elements/1.1/";
#[cfg(feature = "docx")]
pub(super) const DCTERMS_NS: &[u8] = b"http://purl.org/dc/terms/";
#[cfg(feature = "docx")]
pub(super) const XSI_NS: &str = "http://www.w3.org/2001/XMLSchema-instance";
#[cfg(feature = "docx")]
pub(super) const DCTERMS_W3CDTF_ATTRS: &[(&str, &str)] =
    &[("xmlns:xsi", XSI_NS), ("xsi:type", "dcterms:W3CDTF")];

#[cfg(feature = "docx")]
#[derive(Clone, Debug)]
pub(super) struct HeaderFooterTarget {
    pub(super) part: String,
    pub(super) root_local: &'static [u8],
    pub(super) content_type: &'static str,
}

#[cfg(feature = "docx")]
#[derive(Clone, Copy, Debug)]
pub(super) struct NotePartTarget {
    pub(super) part: &'static str,
    pub(super) root_local: &'static [u8],
    pub(super) note_local: &'static [u8],
    pub(super) content_type: &'static str,
}

#[cfg(feature = "docx")]
#[derive(Clone, Debug)]
pub(super) struct StoryTemplateTarget {
    pub(super) part: String,
    pub(super) root_local: &'static [u8],
    pub(super) note_local: Option<&'static [u8]>,
    pub(super) content_type: &'static str,
}

#[cfg(feature = "docx")]
#[derive(Clone, Debug)]
pub(super) struct FieldStoryTarget {
    pub(super) part: String,
    pub(super) root_local: &'static [u8],
    pub(super) note_local: Option<&'static [u8]>,
    pub(super) content_type: &'static str,
    pub(super) body: bool,
}

#[cfg(feature = "docx")]
impl FieldStoryTarget {
    pub(super) fn body() -> Self {
        Self {
            part: "word/document.xml".to_string(),
            root_local: b"document",
            note_local: None,
            content_type: CT_DOCUMENT_MAIN,
            body: true,
        }
    }
}

#[cfg(feature = "docx")]
#[derive(Clone, Debug)]
pub(super) struct StoryTemplateMatch {
    pub(super) target: StoryTemplateTarget,
    pub(super) content_count: usize,
    pub(super) fields: Vec<(usize, usize)>,
}

#[cfg(feature = "docx")]
impl From<HeaderFooterTarget> for StoryTemplateTarget {
    fn from(target: HeaderFooterTarget) -> Self {
        Self {
            part: target.part,
            root_local: target.root_local,
            note_local: None,
            content_type: target.content_type,
        }
    }
}

#[cfg(feature = "docx")]
impl From<NotePartTarget> for StoryTemplateTarget {
    fn from(target: NotePartTarget) -> Self {
        Self {
            part: target.part.to_string(),
            root_local: target.root_local,
            note_local: Some(target.note_local),
            content_type: target.content_type,
        }
    }
}

#[cfg(feature = "docx")]
pub(super) fn wml_text_needs_run_markers(text: &str) -> bool {
    text.contains('\t') || text.contains('\n')
}

#[cfg(feature = "docx")]
pub(super) fn wml_replacement_needs_space_attr_preflight(text: &str) -> bool {
    !wml_text_needs_run_markers(text) && text != text.trim_matches([' ', '\t', '\n', '\r'])
}

#[cfg(feature = "docx")]
pub(super) fn wml_single_text_run_replacement_new_nodes(
    tree: &xmltree::XmlTree,
    runs: &[xmltree::NodeId],
    text: &str,
) -> Result<usize> {
    if wml_text_needs_run_markers(text) {
        Ok(xmltree::wml_text_run_content_node_count(text)?.saturating_mul(runs.len()))
    } else {
        Ok(runs
            .iter()
            .filter(|&&id| !tree.has_text_carrier(id))
            .count())
    }
}

#[cfg(feature = "docx")]
pub(super) fn wml_grouped_text_run_replacement_new_nodes(
    tree: &xmltree::XmlTree,
    runs: &[xmltree::NodeId],
    text: &str,
) -> Result<usize> {
    if wml_text_needs_run_markers(text) {
        Ok(
            xmltree::wml_text_run_content_node_count(text)?.saturating_add(
                runs.iter()
                    .skip(1)
                    .filter(|&&id| !tree.has_text_carrier(id))
                    .count(),
            ),
        )
    } else {
        Ok(runs
            .iter()
            .filter(|&&id| !tree.has_text_carrier(id))
            .count())
    }
}

#[cfg(feature = "docx")]
pub(super) fn wml_grouped_template_text_replacement_new_nodes(
    tree: &xmltree::XmlTree,
    group: &xmltree::WmlTextRunGroup,
    text: &str,
) -> Result<usize> {
    if wml_text_needs_run_markers(text) {
        Ok(
            xmltree::wml_anchored_text_run_content_node_count(text)?.saturating_add(
                group
                    .replacement_text_runs()
                    .skip(1)
                    .filter(|&id| !tree.has_text_carrier(id))
                    .count(),
            ),
        )
    } else {
        Ok(group
            .replacement_text_runs()
            .filter(|&id| !tree.has_text_carrier(id))
            .count())
    }
}

#[cfg(feature = "docx")]
#[derive(Clone, Copy)]
pub(super) enum RevisionEditMode {
    Accept,
    Reject,
}

#[cfg(feature = "docx")]
#[derive(Clone)]
pub(super) struct RevisionEditTarget {
    pub(super) part: String,
    pub(super) root_local: Option<&'static [u8]>,
    pub(super) content_type: &'static str,
}

#[cfg(feature = "docx")]
pub(super) fn edit_docx_revisions(
    d: &mut docx::DocxState,
    mode: RevisionEditMode,
) -> Result<usize> {
    let targets = revision_edit_targets(&d.package, mode)?;
    let mut changed = Vec::new();
    let mut total = 0usize;
    for target in targets {
        let raw = d
            .package
            .part(&target.part)
            .ok_or_else(|| Error::Docx(format!("missing {}", target.part)))?;
        let mut probe = xmltree::XmlTree::parse(&raw)?;
        let root = revision_edit_root(&probe, &target)?;
        let count = apply_revision_edit(&mut probe, root, mode);
        total += count;
        if count > 0 {
            changed.push(target);
        }
    }
    if total == 0 {
        return Ok(0);
    }

    let mut pkg = d.package.clone();
    for target in changed {
        let tree = pkg.part_tree_mut(&target.part)?;
        let root = revision_edit_root(tree, &target)?;
        apply_revision_edit(tree, root, mode);
        pkg.ensure_content_type(target.part.as_str(), target.content_type);
    }
    commit_docx_package(d, pkg)?;
    Ok(total)
}

#[cfg(feature = "docx")]
pub(super) fn revision_edit_targets(
    package: &opc::Package,
    mode: RevisionEditMode,
) -> Result<Vec<RevisionEditTarget>> {
    if !package.has_part("word/document.xml") {
        return Err(Error::Docx("missing word/document.xml".into()));
    }
    let mut targets = vec![RevisionEditTarget {
        part: "word/document.xml".to_string(),
        root_local: None,
        content_type: CT_DOCUMENT_MAIN,
    }];
    for (part, root_local, content_type) in [
        ("word/footnotes.xml", &b"footnotes"[..], CT_FOOTNOTES),
        ("word/endnotes.xml", &b"endnotes"[..], CT_ENDNOTES),
    ] {
        if package.has_part(part) {
            targets.push(RevisionEditTarget {
                part: part.to_string(),
                root_local: Some(root_local),
                content_type,
            });
        }
    }
    for target in header_footer_targets_for_revision_edit(package, mode) {
        targets.push(RevisionEditTarget {
            part: target.part,
            root_local: Some(target.root_local),
            content_type: target.content_type,
        });
    }
    Ok(targets)
}

#[cfg(feature = "docx")]
pub(super) fn revision_edit_root(
    tree: &xmltree::XmlTree,
    target: &RevisionEditTarget,
) -> Result<xmltree::NodeId> {
    match target.root_local {
        Some(root) => tree.wml_part_root_strict(&target.part, root),
        None => tree.wml_body_strict(),
    }
}

#[cfg(feature = "docx")]
pub(super) fn apply_revision_edit(
    tree: &mut xmltree::XmlTree,
    root: xmltree::NodeId,
    mode: RevisionEditMode,
) -> usize {
    match mode {
        RevisionEditMode::Accept => tree.accept_wml_revisions_under(root),
        RevisionEditMode::Reject => tree.reject_wml_revisions_under(root),
    }
}

#[cfg(feature = "docx")]
pub(super) fn exceeds_part_byte_budget(bytes: usize) -> bool {
    u64::try_from(bytes).map_or(true, |n| n > DEFAULT_MAX_PART_BYTES)
}

#[cfg(feature = "docx")]
pub(super) fn wml_encoded_run_text_bytes(text: &str) -> usize {
    let mut total = 0usize;
    for ch in text.chars() {
        let add = match ch {
            '&' => 5,       // &amp;
            '<' | '>' => 4, // &lt; / &gt;
            '\t' => 8,      // <w:tab/>
            '\n' => 7,      // <w:br/>
            '\r' => 0,      // dropped by WML text encoder
            c if (c as u32) < 0x20 || matches!(c, '\u{FFFE}' | '\u{FFFF}') => 0,
            c => c.len_utf8(),
        };
        total = total.saturating_add(add);
    }
    total
}

#[cfg(feature = "docx")]
pub(super) fn set_wml_text_runs<I>(tree: &mut xmltree::XmlTree, runs: I, text: &str) -> Result<()>
where
    I: IntoIterator<Item = xmltree::NodeId>,
{
    let needs_markers = wml_text_needs_run_markers(text);
    for (i, id) in runs.into_iter().enumerate() {
        if i == 0 && needs_markers {
            tree.replace_wml_text_element_with_run_content(id, text)?;
        } else {
            tree.set_element_text(id, if i == 0 { text } else { "" })?;
        }
    }
    Ok(())
}

#[cfg(feature = "docx")]
pub(super) fn set_wml_template_text_runs<I>(
    tree: &mut xmltree::XmlTree,
    runs: I,
    text: &str,
) -> Result<()>
where
    I: IntoIterator<Item = xmltree::NodeId>,
{
    let needs_markers = wml_text_needs_run_markers(text);
    for (index, id) in runs.into_iter().enumerate() {
        if index == 0 && needs_markers {
            tree.replace_wml_text_element_with_anchored_run_content(id, text)?;
        } else {
            tree.set_element_text(id, if index == 0 { text } else { "" })?;
        }
    }
    Ok(())
}

#[cfg(feature = "docx")]
pub(super) fn header_footer_targets(package: &opc::Package) -> Vec<HeaderFooterTarget> {
    let Some(document_xml) = package.part("word/document.xml") else {
        return Vec::new();
    };
    let document_xml = String::from_utf8_lossy(&document_xml);
    let referenced = docx::header_footer_ref_ids(&document_xml);
    header_footer_targets_for_ids(package, &referenced)
}

#[cfg(feature = "docx")]
pub(super) fn header_footer_targets_for_revision_edit(
    package: &opc::Package,
    mode: RevisionEditMode,
) -> Vec<HeaderFooterTarget> {
    let Some(document_xml) = package.part("word/document.xml") else {
        return Vec::new();
    };
    let document_xml = String::from_utf8_lossy(&document_xml);
    let referenced = match mode {
        RevisionEditMode::Accept => docx::header_footer_ref_ids(&document_xml),
        RevisionEditMode::Reject => docx::header_footer_ref_ids_for_revision_reject(&document_xml),
    };
    header_footer_targets_for_ids(package, &referenced)
}

#[cfg(feature = "docx")]
pub(super) fn header_footer_targets_for_ids(
    package: &opc::Package,
    referenced: &std::collections::HashSet<String>,
) -> Vec<HeaderFooterTarget> {
    let mut seen = std::collections::HashSet::new();
    let mut targets = Vec::new();
    for rel in package.rels_for("word/document.xml") {
        if rel.external {
            continue;
        }
        if !referenced.contains(&rel.id) {
            continue;
        }
        let (root_local, content_type) = match rel.rel_type.as_str() {
            REL_HEADER => (b"hdr".as_slice(), CT_HEADER),
            REL_FOOTER => (b"ftr".as_slice(), CT_FOOTER),
            _ => continue,
        };
        let part = opc::resolve_rel_target("word/document.xml", &rel.target);
        if seen.insert(part.to_ascii_lowercase()) {
            targets.push(HeaderFooterTarget {
                part,
                root_local,
                content_type,
            });
        }
    }
    targets
}

#[cfg(feature = "docx")]
pub(super) fn note_part_targets() -> [NotePartTarget; 2] {
    [
        NotePartTarget {
            part: "word/footnotes.xml",
            root_local: b"footnotes",
            note_local: b"footnote",
            content_type: CT_FOOTNOTES,
        },
        NotePartTarget {
            part: "word/endnotes.xml",
            root_local: b"endnotes",
            note_local: b"endnote",
            content_type: CT_ENDNOTES,
        },
    ]
}

#[cfg(feature = "docx")]
pub(super) fn story_template_roots(
    tree: &xmltree::XmlTree,
    target: &StoryTemplateTarget,
    root: xmltree::NodeId,
) -> Vec<xmltree::NodeId> {
    target.note_local.map_or_else(
        || vec![root],
        |note_local| tree.wml_real_note_entries_under(root, note_local),
    )
}

#[cfg(feature = "docx")]
pub(super) fn story_field_instructions(
    tree: &xmltree::XmlTree,
    roots: &[xmltree::NodeId],
) -> Vec<String> {
    roots
        .iter()
        .flat_map(|&root| tree.wml_field_instructions_under(root))
        .collect()
}

#[cfg(feature = "docx")]
pub(super) fn story_field_result_runs(
    tree: &xmltree::XmlTree,
    roots: &[xmltree::NodeId],
    field_index: usize,
) -> Option<Vec<xmltree::NodeId>> {
    story_field_result_text_group(tree, roots, field_index)
        .map(xmltree::WmlTextRunGroup::into_text_runs)
}

#[cfg(feature = "docx")]
pub(super) fn story_field_result_text_group(
    tree: &xmltree::XmlTree,
    roots: &[xmltree::NodeId],
    mut field_index: usize,
) -> Option<xmltree::WmlTextRunGroup> {
    for &root in roots {
        let field_count = tree.wml_field_instructions_under(root).len();
        if field_index < field_count {
            return tree.wml_field_result_text_group_under(root, field_index);
        }
        field_index -= field_count;
    }
    None
}

#[cfg(feature = "docx")]
pub(super) fn explicit_field_story_target(
    package: &opc::Package,
    part_name: &str,
    caller: &str,
) -> Result<FieldStoryTarget> {
    wml_xml_part_name(part_name, caller)?;
    if package.part(part_name).is_none() {
        return Err(Error::Docx(format!(
            "{caller}: editable field story part {part_name:?} does not exist"
        )));
    }

    let target = match part_name {
        "word/document.xml" => FieldStoryTarget::body(),
        "word/footnotes.xml" => FieldStoryTarget {
            part: part_name.to_string(),
            root_local: b"footnotes",
            note_local: Some(b"footnote"),
            content_type: CT_FOOTNOTES,
            body: false,
        },
        "word/endnotes.xml" => FieldStoryTarget {
            part: part_name.to_string(),
            root_local: b"endnotes",
            note_local: Some(b"endnote"),
            content_type: CT_ENDNOTES,
            body: false,
        },
        _ if package.part_resolves_as(part_name, CT_HEADER) => FieldStoryTarget {
            part: part_name.to_string(),
            root_local: b"hdr",
            note_local: None,
            content_type: CT_HEADER,
            body: false,
        },
        _ if package.part_resolves_as(part_name, CT_FOOTER) => FieldStoryTarget {
            part: part_name.to_string(),
            root_local: b"ftr",
            note_local: None,
            content_type: CT_FOOTER,
            body: false,
        },
        _ => {
            return Err(Error::Docx(format!(
                "{caller}: {part_name:?} is not an editable field story part"
            )));
        }
    };

    if !package.part_resolves_as(part_name, target.content_type) {
        return Err(Error::Docx(format!(
            "{caller}: {part_name:?} is not an editable field story part with the expected content type"
        )));
    }
    Ok(target)
}

#[cfg(feature = "docx")]
pub(super) fn field_story_roots(
    tree: &xmltree::XmlTree,
    target: &FieldStoryTarget,
) -> Result<(xmltree::NodeId, Vec<xmltree::NodeId>)> {
    if target.body {
        let body = tree.wml_body_strict()?;
        return Ok((body, vec![body]));
    }

    let root = tree.wml_part_root_strict(&target.part, target.root_local)?;
    let roots = target.note_local.map_or_else(
        || vec![root],
        |note_local| tree.wml_real_note_entries_under(root, note_local),
    );
    Ok((root, roots))
}

#[cfg(feature = "docx")]
pub(super) fn field_story_inventory(
    package: &opc::Package,
    target: &FieldStoryTarget,
    caller: &str,
) -> Result<Vec<Field>> {
    let raw = package
        .part(&target.part)
        .ok_or_else(|| Error::Docx(format!("{caller}: missing {}", target.part)))?;
    let tree = xmltree::XmlTree::parse(&raw)?;
    let (policy_root, roots) = field_story_roots(&tree, target)?;
    if !tree.wml_field_alternate_content_policy_matches_reader(policy_root) {
        return Err(Error::Docx(format!(
            "{caller}: editable field inventory for {:?} differs from the accepted-current read view",
            target.part
        )));
    }

    let editable_instructions: Vec<_> = story_field_instructions(&tree, &roots)
        .into_iter()
        .map(|instruction| annotation::normalized_field_instruction(&instruction))
        .collect();
    let mut fields = Vec::new();
    for root in roots {
        let xml = tree.serialize_subtree(root);
        fields.extend(docx::parse_fields(&String::from_utf8_lossy(&xml)));
    }
    for field in &mut fields {
        field.computed_result = None;
    }
    let read_instructions: Vec<_> = fields
        .iter()
        .map(|field| field.instruction.clone())
        .collect();
    if editable_instructions != read_instructions {
        return Err(Error::Docx(format!(
            "{caller}: editable field inventory for {:?} differs from the accepted-current read view",
            target.part
        )));
    }
    Ok(fields)
}

#[cfg(feature = "docx")]
pub(super) fn set_field_result_in_story(
    state: &mut docx::DocxState,
    target: &FieldStoryTarget,
    field_index: usize,
    result: &str,
    caller: &str,
    range: &str,
) -> Result<()> {
    let fields = field_story_inventory(&state.package, target, caller)?;
    if field_index >= fields.len() {
        return Err(Error::Docx(format!(
            "field index {field_index} is outside {range}"
        )));
    }

    let mut package = state.package.clone();
    {
        let tree = package.part_tree_mut(&target.part)?;
        let (_, roots) = field_story_roots(tree, target)?;
        let runs = story_field_result_runs(tree, &roots, field_index)
            .ok_or_else(|| Error::Docx(format!("field index {field_index} out of range")))?;
        if runs.is_empty() {
            return Err(Error::Docx(format!(
                "field index {field_index} has no cached result text"
            )));
        }

        let needs_markers = result.contains('\t') || result.contains('\n');
        let new_nodes = if needs_markers {
            let first_replacement_nodes = xmltree::wml_text_run_content_node_count(result)?;
            first_replacement_nodes.saturating_add(
                runs.iter()
                    .skip(1)
                    .filter(|&&id| !tree.has_text_carrier(id))
                    .count(),
            )
        } else {
            runs.iter()
                .filter(|&&id| !tree.has_text_carrier(id))
                .count()
        };
        if tree.node_count().saturating_add(new_nodes) > xmltree::node_budget() {
            return Err(Error::Docx(format!(
                "{caller}: edit would exceed the node budget"
            )));
        }

        let needs_space = result != result.trim_matches([' ', '\t', '\n', '\r']);
        if !needs_markers && needs_space && !tree.can_set_attr(runs[0], b"xml:space") {
            return Err(Error::Docx(format!(
                "{caller}: edit would exceed an element's attribute budget"
            )));
        }

        for (index, id) in runs.into_iter().enumerate() {
            if index == 0 && needs_markers {
                tree.replace_wml_text_element_with_run_content(id, result)?;
            } else {
                tree.set_element_text(id, if index == 0 { result } else { "" })?;
            }
        }
    }
    package.ensure_content_type(&target.part, target.content_type);
    commit_docx_package(state, package)?;
    Ok(())
}

#[cfg(feature = "docx")]
pub(super) fn collect_story_template_match(
    package: &opc::Package,
    target: StoryTemplateTarget,
    entries: &[(String, String)],
    caller: &str,
) -> Result<Option<StoryTemplateMatch>> {
    let Some(raw) = package.part(&target.part) else {
        return Ok(None);
    };
    let probe = xmltree::XmlTree::parse(&raw)?;
    let root = probe.wml_part_root_strict(&target.part, target.root_local)?;
    let roots = story_template_roots(&probe, &target, root);
    let field_instructions = story_field_instructions(&probe, &roots);
    let mut part_matches = Vec::new();
    let mut part_content_count = 0usize;
    let mut part_fields = Vec::new();

    for (entry_index, (name, _)) in entries.iter().enumerate() {
        for &story_root in &roots {
            for group in probe.wml_content_control_text_groups_by_tag_under(story_root, name) {
                if group.text_runs().is_empty() {
                    return Err(Error::Docx(format!(
                        "{caller}: template field {name:?} has no visible text"
                    )));
                }
                part_content_count += 1;
                part_matches.push((entry_index, group));
            }
        }
    }

    for (field_index, instruction) in field_instructions.iter().enumerate() {
        let Some(name) = merge_field_name(instruction) else {
            continue;
        };
        let Some(entry_index) = entries
            .iter()
            .position(|(entry_name, _)| entry_name == &name)
        else {
            continue;
        };
        let group =
            story_field_result_text_group(&probe, &roots, field_index).ok_or_else(|| {
                Error::Docx(format!(
                    "{caller}: merge field {name:?} has no cached result"
                ))
            })?;
        if group.text_runs().is_empty() {
            return Err(Error::Docx(format!(
                "{caller}: merge field {name:?} has no cached result text"
            )));
        }
        part_fields.push((field_index, entry_index));
        part_matches.push((entry_index, group));
    }

    if part_matches.is_empty() {
        return Ok(None);
    }

    let mut seen_runs = std::collections::HashSet::new();
    for (_, group) in &part_matches {
        for &id in group.text_runs().iter().chain(group.marker_nodes().iter()) {
            if !seen_runs.insert(id) {
                return Err(Error::Docx(format!(
                    "{caller}: requested template fields overlap"
                )));
            }
        }
    }

    let new_nodes = part_matches
        .iter()
        .try_fold(0usize, |total, (entry_index, group)| {
            wml_grouped_template_text_replacement_new_nodes(&probe, group, &entries[*entry_index].1)
                .map(|count| total.saturating_add(count))
        })?;
    let live_count = package
        .part_tree_ref(&target.part)
        .map_or(probe.node_count(), |t| t.node_count());
    if live_count.saturating_add(new_nodes) > xmltree::node_budget() {
        return Err(Error::Docx(format!(
            "{caller}: edit would exceed the node budget"
        )));
    }

    if part_matches.iter().any(|(entry_index, group)| {
        let text = &entries[*entry_index].1;
        wml_replacement_needs_space_attr_preflight(text)
            && group
                .text_runs()
                .first()
                .is_some_and(|&id| !probe.can_set_attr(id, b"xml:space"))
    }) {
        return Err(Error::Docx(format!(
            "{caller}: edit would exceed an element's attribute budget"
        )));
    }

    Ok(Some(StoryTemplateMatch {
        target,
        content_count: part_content_count,
        fields: part_fields,
    }))
}

#[cfg(feature = "docx")]
pub(super) fn body_hyperlink_rids(package: &opc::Package) -> Result<Vec<String>> {
    if let Some(tree) = package.part_tree_ref("word/document.xml") {
        let body = tree.wml_body_strict()?;
        return Ok(tree.wml_hyperlink_rids_under(body));
    }

    let raw = package
        .part("word/document.xml")
        .ok_or_else(|| Error::Docx("missing word/document.xml".into()))?;
    let tree = xmltree::XmlTree::parse(&raw)?;
    let body = tree.wml_body_strict()?;
    Ok(tree.wml_hyperlink_rids_under(body))
}

#[cfg(feature = "docx")]
pub(super) fn wml_xml_part_name(part_name: &str, op: &str) -> Result<()> {
    let valid_chars = part_name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'_' | b'-'));
    let valid_segments = part_name
        .split('/')
        .all(|s| !s.is_empty() && s != "." && s != ".." && !s.eq_ignore_ascii_case("_rels"));
    let valid = part_name.starts_with("word/")
        && part_name.ends_with(".xml")
        && valid_chars
        && valid_segments
        && part_name.len() <= opc::MAX_NAME_LEN;
    if valid {
        Ok(())
    } else {
        Err(Error::Docx(format!(
            "{op}: invalid WordprocessingML part name {part_name:?}: expected an existing word/*.xml part outside relationship directories"
        )))
    }
}

#[cfg(feature = "docx")]
#[derive(Clone, Copy, Debug)]
pub(super) enum ImageMediaKind {
    Png,
    Jpeg,
    Gif,
    Bmp,
    Tiff,
    Webp,
}

#[cfg(feature = "docx")]
impl ImageMediaKind {
    pub(super) fn label(self) -> &'static str {
        match self {
            ImageMediaKind::Png => "PNG",
            ImageMediaKind::Jpeg => "JPEG",
            ImageMediaKind::Gif => "GIF",
            ImageMediaKind::Bmp => "BMP",
            ImageMediaKind::Tiff => "TIFF",
            ImageMediaKind::Webp => "WebP",
        }
    }

    pub(super) fn content_type(self) -> &'static str {
        match self {
            ImageMediaKind::Png => CT_IMAGE_PNG,
            ImageMediaKind::Jpeg => CT_IMAGE_JPEG,
            ImageMediaKind::Gif => CT_IMAGE_GIF,
            ImageMediaKind::Bmp => CT_IMAGE_BMP,
            ImageMediaKind::Tiff => CT_IMAGE_TIFF,
            ImageMediaKind::Webp => CT_IMAGE_WEBP,
        }
    }

    pub(super) fn extensions(self) -> &'static [&'static str] {
        match self {
            ImageMediaKind::Png => &[".png"],
            ImageMediaKind::Jpeg => &[".jpg", ".jpeg"],
            ImageMediaKind::Gif => &[".gif"],
            ImageMediaKind::Bmp => &[".bmp"],
            ImageMediaKind::Tiff => &[".tif", ".tiff"],
            ImageMediaKind::Webp => &[".webp"],
        }
    }

    pub(super) fn expected_extension(self) -> &'static str {
        match self {
            ImageMediaKind::Png => ".png",
            ImageMediaKind::Jpeg => ".jpg or .jpeg",
            ImageMediaKind::Gif => ".gif",
            ImageMediaKind::Bmp => ".bmp",
            ImageMediaKind::Tiff => ".tif or .tiff",
            ImageMediaKind::Webp => ".webp",
        }
    }

    pub(super) fn is_valid(self, bytes: &[u8]) -> bool {
        match self {
            ImageMediaKind::Png => is_png(bytes),
            ImageMediaKind::Jpeg => jpeg_dimensions(bytes).is_some(),
            ImageMediaKind::Gif => gif_dimensions(bytes).is_some(),
            ImageMediaKind::Bmp => bmp_dimensions(bytes).is_some(),
            ImageMediaKind::Tiff => crate::image::dims(bytes, CT_IMAGE_TIFF).is_some(),
            ImageMediaKind::Webp => crate::image::dims(bytes, CT_IMAGE_WEBP).is_some(),
        }
    }

    pub(super) fn extent_emu(self, bytes: &[u8]) -> (u32, u32) {
        match self {
            ImageMediaKind::Png => png_extent_emu(bytes),
            ImageMediaKind::Jpeg => jpeg_dimensions(bytes)
                .map(|(w, h)| extent_emu_from_pixels(w, h))
                .unwrap_or((FALLBACK_IMAGE_EMU, FALLBACK_IMAGE_EMU)),
            ImageMediaKind::Gif => gif_dimensions(bytes)
                .map(|(w, h)| extent_emu_from_pixels(w, h))
                .unwrap_or((FALLBACK_IMAGE_EMU, FALLBACK_IMAGE_EMU)),
            ImageMediaKind::Bmp => bmp_dimensions(bytes)
                .map(|(w, h)| extent_emu_from_pixels(w, h))
                .unwrap_or((FALLBACK_IMAGE_EMU, FALLBACK_IMAGE_EMU)),
            ImageMediaKind::Tiff => crate::image::dims(bytes, CT_IMAGE_TIFF)
                .map(|(w, h)| extent_emu_from_pixels(w, h))
                .unwrap_or((FALLBACK_IMAGE_EMU, FALLBACK_IMAGE_EMU)),
            ImageMediaKind::Webp => crate::image::dims(bytes, CT_IMAGE_WEBP)
                .map(|(w, h)| extent_emu_from_pixels(w, h))
                .unwrap_or((FALLBACK_IMAGE_EMU, FALLBACK_IMAGE_EMU)),
        }
    }
}

#[cfg(feature = "docx")]
pub(super) fn image_media_part_name(name: &str, kind: ImageMediaKind, op: &str) -> Result<String> {
    // Restrict to a conservative, URI-safe segment so the name can be written
    // verbatim into relationship targets without OPC pack-URI escaping issues:
    // `[A-Za-z0-9._-]+` ending in the expected extension, no `..`.
    let lower = name.to_ascii_lowercase();
    let stem_ok = !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && !name.contains("..")
        && kind.extensions().iter().any(|ext| lower.ends_with(ext));
    if !stem_ok {
        return Err(Error::Docx(format!(
            "{op}: invalid image name {name:?}: expected a plain [A-Za-z0-9._-]+{} file name",
            kind.expected_extension()
        )));
    }
    let part = format!("word/media/{name}");
    if part.len() > opc::MAX_NAME_LEN {
        return Err(Error::Docx(format!("{op}: image part name too long")));
    }
    Ok(part)
}

#[cfg(feature = "docx")]
pub(super) fn comments_part_skeleton() -> &'static [u8] {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:comments xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"></w:comments>"#
}

#[cfg(feature = "docx")]
pub(super) fn footnotes_part_skeleton() -> &'static [u8] {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:footnote><w:footnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:footnote></w:footnotes>"#
}

#[cfg(feature = "docx")]
pub(super) fn endnotes_part_skeleton() -> &'static [u8] {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:endnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:endnote w:type="separator" w:id="-1"><w:p><w:r><w:separator/></w:r></w:p></w:endnote><w:endnote w:type="continuationSeparator" w:id="0"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:endnote></w:endnotes>"#
}

#[cfg(feature = "docx")]
pub(super) fn core_properties_skeleton() -> &'static [u8] {
    br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><cp:coreProperties xmlns:cp="http://schemas.openxmlformats.org/package/2006/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:dcterms="http://purl.org/dc/terms/" xmlns:dcmitype="http://purl.org/dc/dcmitype/" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"></cp:coreProperties>"#
}

#[cfg(feature = "docx")]
pub(super) fn next_comment_id(package: &opc::Package) -> Result<String> {
    let mut max_id = None;
    for part in ["word/document.xml", "word/comments.xml"] {
        if let Some(bytes) = package.part(part) {
            if let Some(found) = max_comment_id_in_xml(&bytes) {
                max_id = Some(max_id.map_or(found, |current: u64| current.max(found)));
            }
        }
    }
    let next = max_id.map_or(0, |id| id.saturating_add(1));
    if next == u64::MAX {
        return Err(Error::Docx(
            "add_comment_on_text: no available comment id".into(),
        ));
    }
    Ok(next.to_string())
}

#[cfg(feature = "docx")]
pub(super) fn next_footnote_id(package: &opc::Package) -> Result<String> {
    let mut max_id = None;
    for part in ["word/document.xml", "word/footnotes.xml"] {
        if let Some(bytes) = package.part(part) {
            if let Some(found) = max_footnote_id_in_xml(&bytes) {
                max_id = Some(max_id.map_or(found, |current: u64| current.max(found)));
            }
        }
    }
    let next = max_id.map_or(1, |id| id.saturating_add(1));
    if next == u64::MAX {
        return Err(Error::Docx(
            "add_footnote_on_text: no available footnote id".into(),
        ));
    }
    Ok(next.to_string())
}

#[cfg(feature = "docx")]
pub(super) fn next_endnote_id(package: &opc::Package) -> Result<String> {
    let mut max_id = None;
    for part in ["word/document.xml", "word/endnotes.xml"] {
        if let Some(bytes) = package.part(part) {
            if let Some(found) = max_endnote_id_in_xml(&bytes) {
                max_id = Some(max_id.map_or(found, |current: u64| current.max(found)));
            }
        }
    }
    let next = max_id.map_or(1, |id| id.saturating_add(1));
    if next == u64::MAX {
        return Err(Error::Docx(
            "add_endnote_on_text: no available endnote id".into(),
        ));
    }
    Ok(next.to_string())
}

#[cfg(feature = "docx")]
pub(super) fn max_comment_id_in_xml(xml: &[u8]) -> Option<u64> {
    use quick_xml::events::{BytesStart, Event};
    use quick_xml::Reader;

    pub(super) fn local(name: &[u8]) -> &[u8] {
        name.iter()
            .position(|&b| b == b':')
            .map_or(name, |i| &name[i + 1..])
    }

    pub(super) fn attr_id(e: &BytesStart<'_>) -> Option<u64> {
        e.attributes().flatten().find_map(|attr| {
            (local(attr.key.as_ref()) == b"id")
                .then(|| {
                    std::str::from_utf8(attr.value.as_ref())
                        .ok()?
                        .trim()
                        .parse()
                        .ok()
                })
                .flatten()
        })
    }

    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut max_id = None;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if matches!(
                    local(e.name().as_ref()),
                    b"comment" | b"commentRangeStart" | b"commentRangeEnd" | b"commentReference"
                ) =>
            {
                if let Some(id) = attr_id(&e) {
                    max_id = Some(max_id.map_or(id, |current: u64| current.max(id)));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    max_id
}

#[cfg(feature = "docx")]
pub(super) fn max_footnote_id_in_xml(xml: &[u8]) -> Option<u64> {
    use quick_xml::events::{BytesStart, Event};
    use quick_xml::Reader;

    pub(super) fn local(name: &[u8]) -> &[u8] {
        name.iter()
            .position(|&b| b == b':')
            .map_or(name, |i| &name[i + 1..])
    }

    pub(super) fn attr_id(e: &BytesStart<'_>) -> Option<u64> {
        e.attributes().flatten().find_map(|attr| {
            (local(attr.key.as_ref()) == b"id")
                .then(|| {
                    std::str::from_utf8(attr.value.as_ref())
                        .ok()?
                        .trim()
                        .parse()
                        .ok()
                })
                .flatten()
        })
    }

    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut max_id = None;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"footnote" | b"footnoteReference") =>
            {
                if let Some(id) = attr_id(&e) {
                    max_id = Some(max_id.map_or(id, |current: u64| current.max(id)));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    max_id
}

#[cfg(feature = "docx")]
pub(super) fn max_endnote_id_in_xml(xml: &[u8]) -> Option<u64> {
    use quick_xml::events::{BytesStart, Event};
    use quick_xml::Reader;

    pub(super) fn local(name: &[u8]) -> &[u8] {
        name.iter()
            .position(|&b| b == b':')
            .map_or(name, |i| &name[i + 1..])
    }

    pub(super) fn attr_id(e: &BytesStart<'_>) -> Option<u64> {
        e.attributes().flatten().find_map(|attr| {
            (local(attr.key.as_ref()) == b"id")
                .then(|| {
                    std::str::from_utf8(attr.value.as_ref())
                        .ok()?
                        .trim()
                        .parse()
                        .ok()
                })
                .flatten()
        })
    }

    let mut reader = Reader::from_reader(xml);
    let mut buf = Vec::new();
    let mut max_id = None;
    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) | Ok(Event::Empty(e))
                if matches!(local(e.name().as_ref()), b"endnote" | b"endnoteReference") =>
            {
                if let Some(id) = attr_id(&e) {
                    max_id = Some(max_id.map_or(id, |current: u64| current.max(id)));
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
        buf.clear();
    }
    max_id
}

/// CRC-32 (ISO-HDLC / the variant PNG uses) of `data`, computed bitwise so no lookup
/// table or dependency is needed. Used to verify each PNG chunk's integrity.
#[cfg(feature = "docx")]
pub(crate) fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (!(crc & 1)).wrapping_add(1));
        }
    }
    !crc
}

/// PNG validation by a bounded chunk walk. It enforces: the 8-byte signature; a single
/// leading `IHDR` (length 13, non-zero width/height ≤ 2²⁴, a legal `color_type`/
/// `bit_depth` pair, compression/filter = 0, interlace ≤ 1); well-formed chunk framing
/// (each `length(4) + type(4) + data + crc(4)`, no overrun/truncation) with a **correct
/// CRC-32** on every chunk; correct chunk ordering (`PLTE` required for indexed colour /
/// forbidden for greyscale, before any `IDAT`; `IDAT` chunks consecutive); **non-empty**
/// `IDAT` data carrying a well-formed **zlib header** (deflate method, valid `FCHECK`);
/// and a terminating `IEND` (length 0) with no trailing bytes. A forged or corrupt
/// payload — bad framing, wrong CRC, impossible header fields, misordered/empty/
/// non-zlib image data — is rejected, so the declared `image/png` is a structurally
/// well-formed **PNG container**.
///
/// This is a structural/container check, **not a full image decode**: the IDAT zlib
/// stream is header-validated but not inflated, so a container whose compressed body is
/// itself corrupt can still pass here and fail in a strict PNG decoder. (Full decode is
/// intentionally out of scope to avoid a decompressor dependency on this path.)
/// Panic-free and linear: every iteration advances a full chunk via checked math.
#[cfg(feature = "docx")]
pub(super) fn is_png(bytes: &[u8]) -> bool {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    if bytes.len() < 8 || bytes[..8] != SIG {
        return false;
    }
    // PNG declares dimensions up to 2^31-1, but cap at a sane bound so a hostile header
    // can't claim an absurd size (and downstream EMU math stays comfortable).
    const MAX_DIM: u32 = 1 << 24;
    let mut i = 8usize;
    let mut color_type = 0u8;
    let mut idat_bytes = 0usize;
    let mut zlib_hdr = [0u8; 2]; // first two bytes of the concatenated IDAT stream
    let mut zlib_have = 0usize;
    let (mut seen_ihdr, mut seen_plte, mut seen_idat, mut idat_done) = (false, false, false, false);
    while i + 8 <= bytes.len() {
        let len = u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]) as usize;
        let typ = &bytes[i + 4..i + 8];
        // A PNG chunk type is four ASCII letters; anything else is not a real chunk.
        if !typ.iter().all(u8::is_ascii_alphabetic) {
            return false;
        }
        // Full chunk end = 4 (len) + 4 (type) + len (data) + 4 (crc), checked.
        let end = match i.checked_add(12).and_then(|x| x.checked_add(len)) {
            Some(e) if e <= bytes.len() => e,
            _ => return false,
        };
        // Verify the chunk CRC over type + data (stored in the final 4 bytes).
        let stored = u32::from_be_bytes([
            bytes[end - 4],
            bytes[end - 3],
            bytes[end - 2],
            bytes[end - 1],
        ]);
        if crc32(&bytes[i + 4..end - 4]) != stored {
            return false;
        }
        let data = &bytes[i + 8..end - 4];
        if !seen_ihdr {
            // The first chunk must be a 13-byte IHDR with non-zero, bounded dimensions
            // and valid header fields (an impossible color-type/bit-depth combo means the
            // bytes are not a real image even if every CRC checks out).
            if typ != b"IHDR" || len != 13 {
                return false;
            }
            let w = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
            let h = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
            let (bit_depth, ct) = (data[8], data[9]);
            let (compression, filter, interlace) = (data[10], data[11], data[12]);
            color_type = ct;
            // PNG spec: compression/filter methods are 0, interlace is 0 or 1, and only
            // these (color_type, bit_depth) pairs are legal.
            let depth_ok = match ct {
                0 => matches!(bit_depth, 1 | 2 | 4 | 8 | 16), // grayscale
                3 => matches!(bit_depth, 1 | 2 | 4 | 8),      // indexed
                2 | 4 | 6 => matches!(bit_depth, 8 | 16),     // truecolor / +alpha
                _ => false,
            };
            if w == 0 || h == 0 || w > MAX_DIM || h > MAX_DIM || !depth_ok {
                return false;
            }
            if compression != 0 || filter != 0 || interlace > 1 {
                return false;
            }
            seen_ihdr = true;
        } else if typ == b"IHDR" {
            return false; // duplicate IHDR
        } else if typ == b"PLTE" {
            // A palette is required for indexed images and forbidden for grayscale; it
            // must appear after IHDR and before any IDAT, and its length must be a whole
            // number of 1..=256 RGB triples.
            let entries = len / 3;
            if seen_plte
                || seen_idat
                || matches!(color_type, 0 | 4)
                || !len.is_multiple_of(3)
                || !(1..=256).contains(&entries)
            {
                return false;
            }
            seen_plte = true;
        } else if typ == b"IDAT" {
            if idat_done {
                return false; // IDAT chunks must be consecutive
            }
            // Capture the leading zlib header bytes across the (possibly split) stream.
            for &b in data {
                if zlib_have < 2 {
                    zlib_hdr[zlib_have] = b;
                    zlib_have += 1;
                }
            }
            seen_idat = true;
            idat_bytes += len;
        } else if typ == b"IEND" {
            // IEND ends the file: empty, last (no trailing bytes), with a palette present
            // iff indexed, non-empty IDAT, and a well-formed zlib header on that stream.
            let zlib_ok = zlib_have == 2
                && (zlib_hdr[0] & 0x0F) == 8                       // deflate method
                && (zlib_hdr[0] >> 4) <= 7                          // window size
                && (zlib_hdr[1] & 0x20) == 0                        // no preset dictionary (FDICT)
                && (u16::from(zlib_hdr[0]) * 256 + u16::from(zlib_hdr[1])) % 31 == 0;
            let palette_ok = (color_type != 3) || seen_plte;
            return len == 0 && end == bytes.len() && idat_bytes > 0 && zlib_ok && palette_ok;
        } else if seen_idat {
            idat_done = true; // a non-IDAT chunk after IDAT closes the IDAT run
        }
        i = end;
    }
    false // ran out of bytes without a terminating IEND
}

#[cfg(feature = "docx")]
pub(super) const EMU_PER_PX: u64 = 9525;
#[cfg(feature = "docx")]
pub(super) const MAX_IMAGE_W_EMU: u64 = 5_486_400; // 6 in
#[cfg(feature = "docx")]
pub(super) const FALLBACK_IMAGE_EMU: u32 = 1_828_800; // 2 in

#[cfg(feature = "docx")]
pub(super) fn extent_emu_from_pixels(width_px: u32, height_px: u32) -> (u32, u32) {
    let (w, h) = (u64::from(width_px), u64::from(height_px));
    if w == 0 || h == 0 {
        return (FALLBACK_IMAGE_EMU, FALLBACK_IMAGE_EMU);
    }
    // u128 intermediates: a huge header can make `h * EMU_PER_PX * MAX_IMAGE_W_EMU`
    // overflow u64 even though the final clamped dimensions fit comfortably.
    let (mut cx, mut cy) = (w * EMU_PER_PX, h * EMU_PER_PX);
    if cx > MAX_IMAGE_W_EMU {
        cy = ((cy as u128 * MAX_IMAGE_W_EMU as u128) / cx as u128).max(1) as u64;
        cx = MAX_IMAGE_W_EMU;
    }
    (
        cx.min(u32::MAX as u64) as u32,
        cy.min(u32::MAX as u64) as u32,
    )
}

/// Inline-image extent in EMU from a PNG's `IHDR` dimensions (96 dpi → 9525
/// EMU/px), width clamped to ~6 in with aspect preserved; 2 in² fallback if the
/// PNG header can't be read.
#[cfg(feature = "docx")]
pub(super) fn png_extent_emu(png: &[u8]) -> (u32, u32) {
    if png.len() >= 24
        && png[..8] == [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]
        && &png[12..16] == b"IHDR"
    {
        let w = u32::from_be_bytes([png[16], png[17], png[18], png[19]]) as u64;
        let h = u32::from_be_bytes([png[20], png[21], png[22], png[23]]) as u64;
        if w > 0 && h > 0 {
            return extent_emu_from_pixels(w as u32, h as u32);
        }
    }
    (FALLBACK_IMAGE_EMU, FALLBACK_IMAGE_EMU)
}

#[cfg(feature = "docx")]
pub(super) fn gif_dimensions(gif: &[u8]) -> Option<(u32, u32)> {
    if gif.len() < 14
        || (&gif[..6] != b"GIF87a" && &gif[..6] != b"GIF89a")
        || gif.last().copied() != Some(0x3B)
        || !gif[13..gif.len() - 1].contains(&0x2C)
    {
        return None;
    }
    let w = u16::from_le_bytes([gif[6], gif[7]]) as u32;
    let h = u16::from_le_bytes([gif[8], gif[9]]) as u32;
    (w > 0 && h > 0).then_some((w, h))
}

#[cfg(feature = "docx")]
pub(super) fn bmp_dimensions(bmp: &[u8]) -> Option<(u32, u32)> {
    if bmp.len() < 54 || &bmp[..2] != b"BM" {
        return None;
    }
    let file_size = u32::from_le_bytes([bmp[2], bmp[3], bmp[4], bmp[5]]) as usize;
    let pixel_offset = u32::from_le_bytes([bmp[10], bmp[11], bmp[12], bmp[13]]) as usize;
    let dib_size = u32::from_le_bytes([bmp[14], bmp[15], bmp[16], bmp[17]]) as usize;
    if file_size < pixel_offset
        || file_size > bmp.len()
        || dib_size < 40
        || 14 + dib_size > bmp.len()
        || pixel_offset < 14 + dib_size
        || pixel_offset > bmp.len()
    {
        return None;
    }
    let w = i32::from_le_bytes([bmp[18], bmp[19], bmp[20], bmp[21]]).unsigned_abs();
    let h = i32::from_le_bytes([bmp[22], bmp[23], bmp[24], bmp[25]]).unsigned_abs();
    let planes = u16::from_le_bytes([bmp[26], bmp[27]]);
    let bit_depth = u16::from_le_bytes([bmp[28], bmp[29]]);
    let compression = u32::from_le_bytes([bmp[30], bmp[31], bmp[32], bmp[33]]);
    if w == 0
        || h == 0
        || planes != 1
        || !matches!(bit_depth, 1 | 4 | 8 | 16 | 24 | 32)
        || compression != 0
    {
        return None;
    }
    Some((w, h))
}

/// JPEG validation and intrinsic dimensions from a bounded marker walk. It enforces:
/// SOI, well-framed pre-scan segments, one SOF marker with non-zero dimensions and
/// coherent component table, one SOS marker with coherent selector table, and a final
/// EOI with no trailing bytes. It intentionally does not decode entropy-coded scan
/// data.
#[cfg(feature = "docx")]
pub(super) fn jpeg_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    let mut dims = None;
    while i < bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            return None;
        }
        let marker = bytes[i];
        i += 1;
        match marker {
            0xD8 => return None,            // nested SOI
            0xD9 => return None,            // EOI before a scan
            0x01 | 0xD0..=0xD7 => continue, // standalone markers
            _ => {}
        }

        if i + 2 > bytes.len() {
            return None;
        }
        let seg_len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if seg_len < 2 {
            return None;
        }
        let data_start = i + 2;
        let data_end = i.checked_add(seg_len)?;
        if data_end > bytes.len() {
            return None;
        }
        let data = &bytes[data_start..data_end];

        if is_jpeg_sof(marker) {
            dims = Some(jpeg_sof_dimensions(data)?);
        } else if marker == 0xDA {
            jpeg_sos_is_well_formed(data)?;
            let (w, h) = dims?;
            return jpeg_scan_has_final_eoi(&bytes[data_end..]).then_some((w, h));
        }
        i = data_end;
    }
    None
}

#[cfg(feature = "docx")]
pub(super) fn is_jpeg_sof(marker: u8) -> bool {
    (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC)
}

#[cfg(feature = "docx")]
pub(super) fn jpeg_sof_dimensions(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 6 {
        return None;
    }
    let precision = data[0];
    let h = u16::from_be_bytes([data[1], data[2]]) as u32;
    let w = u16::from_be_bytes([data[3], data[4]]) as u32;
    let components = data[5] as usize;
    let precision_ok = matches!(precision, 8 | 12 | 16);
    let component_len = 6usize.checked_add(components.checked_mul(3)?)?;
    (precision_ok && w > 0 && h > 0 && (1..=4).contains(&components) && data.len() == component_len)
        .then_some((w, h))
}

#[cfg(feature = "docx")]
pub(super) fn jpeg_sos_is_well_formed(data: &[u8]) -> Option<()> {
    let (&components, rest) = data.split_first()?;
    let components = components as usize;
    let expected = 1usize
        .checked_add(components.checked_mul(2)?)?
        .checked_add(3)?;
    ((1..=4).contains(&components) && rest.len() + 1 == expected).then_some(())
}

#[cfg(feature = "docx")]
pub(super) fn jpeg_scan_has_final_eoi(scan: &[u8]) -> bool {
    scan.len() >= 3 && scan[scan.len() - 2..] == [0xFF, 0xD9]
}

/// A self-contained inline-image paragraph fragment referencing relationship `rid`,
/// with drawing/picture id `did`. It declares **all** prefixes it uses — including
/// `w` — on the root `w:p`, so it grafts correctly into any host `document.xml`
/// regardless of which prefix (or default namespace) the host bound for
/// WordprocessingML.
#[cfg(feature = "docx")]
pub(super) fn image_paragraph_xml(rid: &str, cx: u32, cy: u32, did: u32) -> String {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
    const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
    const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
    const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
    format!(
        r#"<w:p xmlns:w="{W}"><w:r><w:drawing xmlns:wp="{WP}" xmlns:a="{A}" xmlns:pic="{PIC}" xmlns:r="{R}"><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{did}" name="image{did}"/><a:graphic><a:graphicData uri="{PIC}"><pic:pic><pic:nvPicPr><pic:cNvPr id="{did}" name="image{did}"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>"#
    )
}

impl DocState {
    /// Open and decode a legacy `.doc` from its raw OLE2 bytes under caller limits.
    pub(super) fn open_with_limits(bytes: &[u8], limits: &DocumentLimits) -> Result<Self> {
        let mut container = ole::Container::open(bytes)?;
        let word = container.required("WordDocument")?;
        let fib = Fib::parse(&word)?;

        // Refuse encrypted/obfuscated docs (catdoc/POI behaviour) rather than
        // indexing scrambled bytes.
        if fib.encrypted {
            return Err(Error::Encrypted {
                obfuscated: fib.obfuscated,
            });
        }
        // Pre-Word-97 (Word 6/95) has an all-8-bit text model and a different
        // FIB/piece-table layout; route those to a fallback extractor.
        if fib.nfib < 0x00C1 {
            return Err(Error::UnsupportedVersion(fib.nfib));
        }

        // Prefer the table stream the FIB selects; fall back to the other since
        // some writers emit only one.
        let table = container
            .stream(fib.table_stream())?
            .or(container.stream(if fib.which_table_stream_one {
                "0Table"
            } else {
                "1Table"
            })?)
            .ok_or(Error::MissingStream("0Table/1Table"))?;

        let end = fib.fc_clx.saturating_add(fib.lcb_clx).min(table.len());
        let clx = table
            .get(fib.fc_clx..end)
            .ok_or_else(|| Error::PieceTable("CLX out of table bounds".into()))?;

        let clx::ParsedClx { pieces, prcs } = clx::parse(clx)?;
        if pieces.is_empty() {
            return Err(Error::PieceTable("empty piece table".into()));
        }
        let prm1_patches = chpx::compile_pcd_prm1_patches(&prcs);

        // Paragraph properties (best-effort) for table reconstruction; an empty
        // table degrades gracefully to plain-paragraph rendering.
        let papx = papx::parse(&word, &table, fib.fc_plcf_bte_papx, fib.lcb_plcf_bte_papx);
        // Character properties (bold/italic/…) for the rich model; unused by text().
        let chpx = chpx::parse(&word, &table, fib.fc_plcf_bte_chpx, fib.lcb_plcf_bte_chpx);
        // Style sheet (heading levels, style names) for the rich model.
        let stylesheet = stsh::StyleSheet::parse(&table, fib.fc_stshf, fib.lcb_stshf);
        // Font-name table, for resolving CHPX font indices to family names.
        let fonts = ffn::parse(&table, fib.fc_sttbf_ffn, fib.lcb_sttbf_ffn);
        let annotation_owners = annotation::legacy_doc_comment_owners(&fib, &table);
        let annotation_metadata = annotation::legacy_doc_comment_metadata(&fib, &table);
        // The Data stream holds inline pictures and binary field operands.
        let data = container.stream("Data")?.unwrap_or_default();
        let damaged_stream = container.damaged_stream();
        // List tables for autonumber reconstruction.
        let mut lists = list::parse(
            &table,
            fib.fc_plf_lst,
            fib.lcb_plf_lst,
            fib.fc_plf_lfo,
            fib.lcb_plf_lfo,
        );
        lists.decode_bullets(&fonts);

        let enc = text::encoding_for_codepage(fib.ansi_codepage());
        let (decoded, exceeded) = {
            let mut numberer = list::Numberer::new(&lists);
            text::decode_pieces_with_limit(
                &word,
                &pieces,
                enc,
                &papx,
                &mut numberer,
                &assemble::LegacySymbols {
                    chpx: &chpx,
                    prm1_patches: &prm1_patches,
                    fonts: &fonts,
                },
                limits.max_text_bytes,
            )
        };
        if exceeded || text::finalize(&decoded.labeled).len() > limits.max_text_bytes {
            return Err(Error::PieceTable(format!(
                "extracted text exceeds limit ({} bytes)",
                limits.max_text_bytes
            )));
        }
        Ok(DocState {
            labeled: decoded.labeled,
            fib,
            word,
            table,
            pieces,
            papx,
            chpx,
            prm1_patches,
            stylesheet,
            lists,
            fonts,
            annotation_owners,
            annotation_metadata,
            data,
            enc,
            unmapped_symbols: std::sync::OnceLock::new(),
            omitted_header_sections: std::sync::OnceLock::new(),
            omitted_pictures: std::sync::OnceLock::new(),
            damaged_stream,
            limits: limits.clone(),
        })
    }
}

#[cfg(feature = "docx")]
pub(super) fn merge_field_name(instruction: &str) -> Option<String> {
    annotation::merge_field_name(instruction)
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Document")
            .field("char_count", &self.char_count())
            .field("is_complex", &self.is_complex())
            .finish_non_exhaustive()
    }
}
