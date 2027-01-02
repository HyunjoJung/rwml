//! Lightweight single-pass streaming `.docx` plain-text extractor for
//! [`crate::extract_text`] and [`crate::OpenOptions::extract_text`].
//!
//! Instead of building a full [`super::DocxState`] (`styles.xml`,
//! `numbering.xml`, `media/*`, retained [`crate::opc::Package`],
//! [`crate::DocModel`], layout hints, and metadata), this module selectively
//! decompresses only the XML parts that can contribute to `Document::text()`
//! (`_rels/.rels`, the main document part and its `.rels`, optional
//! footnotes/endnotes, and `<w:sectPr>`-referenced headers/footers) and streams
//! plain text directly into a single output buffer.
//!
//! Whenever a construct is encountered whose plain-text output or limit
//! accounting requires full model/field evaluation (fields, `<w:altChunk>`,
//! charts, deletions/moveFrom revisions, malformed/truncated XML, deep
//! structural nesting, tables inside text boxes, etc.), it returns
//! [`FastExtractOutcome::Fallback`] immediately so the caller falls back to
//! [`super::open_with_limits`], guaranteeing 100% byte-identical output and
//! equivalent security/error contracts.

use std::collections::{HashMap, HashSet};
use std::io::Read;

use quick_xml::events::{BytesStart, Event};
use quick_xml::Reader;

use super::fields::computed_run_symbol_char;
use super::xml_text::{push_resolved_reference, MAX_WML_XML_DEPTH};
use super::{
    attr_local_cow, attr_local_trimmed, attr_toggle, attr_u16, field_char_type, is_page_break_type,
    local, normalize_part_from, normalized_header_footer_type, parse_rels, parse_typed_rels,
    part_rels_path, resolve_related_part,
};
use crate::annotation::{normalized_field_instruction, FieldKind};
use crate::error::{Error, Result};
use crate::limits::{
    check_xml_general_refs, count_non_ws_bytes, DecompressionBudget, DocumentLimits, TextBudget,
};
use crate::opc;
use crate::text;

/// Maximum table nesting depth handled directly on the fast path. Matches
/// [`crate::model::MAX_MODEL_TABLE_DEPTH`] (64); deeper nesting falls back so
/// `body.rs`'s `MAX_TABLE_START_DEPTH` skipping behavior stays identical.
const FAST_MAX_TABLE_DEPTH: usize = crate::model::MAX_MODEL_TABLE_DEPTH;

/// Conservative structural recursion cap for the fast path (below `body.rs`'s
/// `MAX_DEPTH = 144`). Deeper markup falls back to `open_with_limits`.
const FAST_MAX_STRUCT_DEPTH: usize = 120;

/// Outcome of attempting the lightweight streaming `.docx` text extractor.
#[cfg(test)]
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FastExtractOutcome {
    /// Fast streaming path produced normalized plain text identical to
    /// `Document::open_with_limits(bytes, limits)?.text()`.
    Fast(String),
    /// Conservative fallback requested; caller should use full
    /// [`super::open_with_limits`].
    Fallback,
}

enum FastExtractInternal {
    Fast(String),
    Fallback(Option<super::PreloadedMainPart>),
}

/// Extract normalized `.docx` plain text under `limits`, matching
/// `Document::open_with_limits(bytes, limits).map(|d| d.text())` byte-for-byte.
pub(crate) fn extract_text_with_limits(bytes: &[u8], limits: &DocumentLimits) -> Result<String> {
    match try_extract_text_fast_inner(bytes, limits)? {
        FastExtractInternal::Fast(text) => Ok(text),
        FastExtractInternal::Fallback(preloaded) => {
            let state = super::open_with_limits_with_preloaded(bytes, limits, preloaded)?;
            Ok(state.text)
        }
    }
}

/// Attempt lightweight streaming `.docx` plain-text extraction.
#[cfg(test)]
pub(crate) fn try_extract_text_fast(
    bytes: &[u8],
    limits: &DocumentLimits,
) -> Result<FastExtractOutcome> {
    match try_extract_text_fast_inner(bytes, limits)? {
        FastExtractInternal::Fast(text) => Ok(FastExtractOutcome::Fast(text)),
        FastExtractInternal::Fallback(_) => Ok(FastExtractOutcome::Fallback),
    }
}

fn try_extract_text_fast_inner(
    bytes: &[u8],
    limits: &DocumentLimits,
) -> Result<FastExtractInternal> {
    opc::check_zip_entry_budget_with_limit(bytes, limits.max_archive_entries)?;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .map_err(|e| Error::Docx(format!("not a valid OPC (zip) package: {e}")))?;
    if zip.len() > limits.max_archive_entries {
        return Err(Error::Docx(format!(
            "package has too many entries ({} > {})",
            zip.len(),
            limits.max_archive_entries
        )));
    }
    opc::validate_zip_compression(&mut zip)?;

    let Some(index) = build_zip_index(&mut zip, limits)? else {
        return Ok(FastExtractInternal::Fallback(None));
    };

    let mut decomp = DecompressionBudget::new(limits.max_part_bytes, limits.max_decompressed_bytes);
    let mut read_indices: HashSet<usize> = HashSet::new();

    // Resolve main document path per ECMA-376 OPC (`_rels/.rels` -> `word/document.xml`).
    let main_document_path = resolve_main_document_path_fast(
        &mut zip,
        &index,
        &mut decomp,
        limits.max_xml_general_refs,
        &mut read_indices,
    )?;

    // Required main document part — read and pre-scan BEFORE reading
    // `word/_rels/document.xml.rels` so fallback documents avoid wasted `.rels`
    // decompression and relationship parsing.
    let Some(main_entry) = index.find_ci(&main_document_path) else {
        return Err(Error::Docx(format!("missing {main_document_path}")));
    };
    read_indices.insert(main_entry.index);
    let doc_xml = match read_content_part_bounded(&mut zip, main_entry.index, &mut decomp) {
        Ok(xml) => xml,
        Err(PartReadError::Limit(reason)) => {
            return Err(Error::Docx(format!(
                "cannot read {main_document_path}: {reason}"
            )));
        }
        Err(PartReadError::StreamOrUtf8) => return Ok(FastExtractInternal::Fallback(None)),
    };
    decomp.ensure_within_limit()?;
    check_xml_general_refs(doc_xml.as_bytes(), limits.max_xml_general_refs)
        .map_err(|reason| Error::Docx(format!("{main_document_path}: {reason}")))?;

    // Fast pure-Rust opening-tag pre-scan: detect constructs that unconditionally
    // require full model/field/revision evaluation (avoiding wasted streaming on
    // fallback documents), and check whether `<w:vanish>` appears at all so
    // `<w:rPr>` can use the fastest skip path when absent.
    let doc_scan = scan_doc_xml_tags(doc_xml.as_bytes());
    if doc_scan.has_fallback_trigger {
        return Ok(FastExtractInternal::Fallback(Some(
            super::PreloadedMainPart {
                path: main_document_path,
                xml: doc_xml,
            },
        )));
    }

    let text_budget = TextBudget::new(limits.max_text_bytes);
    let mut raw = String::with_capacity((doc_xml.len() / 8).min(1 << 20));
    let mut streamer = StoryStreamer::new(&text_budget);

    // 1. Main body.
    match streamer.stream_document(&doc_xml, doc_scan.has_vanish, &mut raw) {
        Ok(()) => {}
        Err(StreamStop::Fallback) => {
            return Ok(FastExtractInternal::Fallback(Some(
                super::PreloadedMainPart {
                    path: main_document_path,
                    xml: doc_xml,
                },
            )));
        }
        Err(StreamStop::DepthLimit) => {
            return Err(Error::Docx(format!(
                "{main_document_path}: XML nesting exceeds {MAX_WML_XML_DEPTH} elements"
            )));
        }
        Err(StreamStop::TextBudgetExceeded) => {
            let main_rels_path = part_rels_path(&main_document_path);
            let main_rels_xml = read_optional_xml_part(
                &mut zip,
                &index,
                &main_rels_path,
                &mut decomp,
                limits.max_xml_general_refs,
                &mut read_indices,
            )?;
            let typed_main_rels = main_rels_xml
                .as_deref()
                .map(parse_typed_rels)
                .unwrap_or_default();
            let styles_path = resolve_related_part(
                &main_document_path,
                &typed_main_rels,
                &[
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles",
                    "http://purl.oclc.org/ooxml/officeDocument/relationships/styles",
                ],
                "word/styles.xml",
            );
            return handle_text_budget_exceeded(
                &mut zip,
                &index,
                &styles_path,
                &mut decomp,
                &text_budget,
                &streamer,
                limits.max_text_bytes,
            );
        }
    }
    text_budget.ensure_within_limit()?;

    // Read main part relationships only after the main body passed streaming.
    let main_rels_path = part_rels_path(&main_document_path);
    let main_rels_xml = read_optional_xml_part(
        &mut zip,
        &index,
        &main_rels_path,
        &mut decomp,
        limits.max_xml_general_refs,
        &mut read_indices,
    )?;
    let typed_main_rels = main_rels_xml
        .as_deref()
        .map(parse_typed_rels)
        .unwrap_or_default();
    let footnotes_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/footnotes",
        ],
        "word/footnotes.xml",
    );
    let endnotes_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/endnotes",
        ],
        "word/endnotes.xml",
    );
    let comments_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/comments",
        ],
        "word/comments.xml",
    );
    let styles_path = resolve_related_part(
        &main_document_path,
        &typed_main_rels,
        &[
            "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles",
            "http://purl.oclc.org/ooxml/officeDocument/relationships/styles",
        ],
        "word/styles.xml",
    );

    let section_break_count = streamer.section_break_count;
    let hf_ref_sections = std::mem::take(&mut streamer.hf_ref_sections);

    // 2. Footnotes and endnotes.
    for (note_path, note_tag) in [
        (footnotes_path.as_str(), b"footnote".as_slice()),
        (endnotes_path.as_str(), b"endnote".as_slice()),
    ] {
        let xml = match read_referenced_xml_part(
            &mut zip,
            &index,
            note_path,
            &mut decomp,
            limits.max_xml_general_refs,
            &mut read_indices,
        )? {
            RefXmlPart::Missing => continue,
            RefXmlPart::Fallback => {
                return Ok(FastExtractInternal::Fallback(Some(
                    super::PreloadedMainPart {
                        path: main_document_path,
                        xml: doc_xml,
                    },
                )));
            }
            RefXmlPart::Xml(xml) => xml,
        };
        let note_start = raw.len();
        match streamer.stream_notes(&xml, note_tag, &mut raw) {
            Ok(()) => {}
            Err(StreamStop::Fallback) => {
                return Ok(FastExtractInternal::Fallback(Some(
                    super::PreloadedMainPart {
                        path: main_document_path,
                        xml: doc_xml,
                    },
                )));
            }
            Err(StreamStop::DepthLimit) => {
                // Referenced note part exceeding 512 nesting is skipped (not fatal),
                // matching `ContentParts::referenced()`.
                raw.truncate(note_start);
            }
            Err(StreamStop::TextBudgetExceeded) => {
                return handle_text_budget_exceeded(
                    &mut zip,
                    &index,
                    &styles_path,
                    &mut decomp,
                    &text_budget,
                    &streamer,
                    limits.max_text_bytes,
                );
            }
        }
        text_budget.ensure_within_limit()?;
    }

    // 3. Referenced headers and footers in section order.
    if !hf_ref_sections.is_empty() {
        let has_any_even_ref = hf_ref_sections.iter().any(|refs| {
            refs.headers
                .iter()
                .chain(&refs.footers)
                .any(|reference| normalized_header_footer_type(&reference.type_name) == "even")
        });
        let even_and_odd_headers = if has_any_even_ref {
            let settings_path = resolve_related_part(
                &main_document_path,
                &typed_main_rels,
                &[
                    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings",
                    "http://purl.oclc.org/ooxml/officeDocument/relationships/settings",
                ],
                "word/settings.xml",
            );
            match read_referenced_xml_part(
                &mut zip,
                &index,
                &settings_path,
                &mut decomp,
                limits.max_xml_general_refs,
                &mut read_indices,
            )? {
                RefXmlPart::Xml(xml) => super::parse_even_and_odd_headers(&xml),
                RefXmlPart::Missing => false,
                RefXmlPart::Fallback => {
                    return Ok(FastExtractInternal::Fallback(Some(
                        super::PreloadedMainPart {
                            path: main_document_path,
                            xml: doc_xml,
                        },
                    )));
                }
            }
        } else {
            false
        };
        let rels = main_rels_xml.as_deref().map(parse_rels).unwrap_or_default();
        let mut hf_cache: HashMap<String, Option<FastHfPart>> = HashMap::new();
        let mut sections_surfaces: Vec<[Vec<String>; 6]> =
            Vec::with_capacity(hf_ref_sections.len());
        let mut inherited_surfaces: [Vec<String>; 2] = Default::default();
        let mut inherited_has_blocks = [false; 2];

        for refs in &hf_ref_sections {
            let mut surfaces: [Vec<String>; 6] = Default::default();
            let mut surface_has_blocks = [false; 6];
            let title_page = refs.title_page;
            for (is_footer, list) in [(false, &refs.headers), (true, &refs.footers)] {
                let mut seen: HashSet<(String, &'static str)> = HashSet::new();
                for reference in list {
                    let Some((target, false)) = rels.get(&reference.rel_id) else {
                        continue;
                    };
                    let path = normalize_part_from(&main_document_path, target);
                    let type_name = normalized_header_footer_type(&reference.type_name);
                    if (type_name == "first" && !title_page)
                        || (type_name == "even" && !even_and_odd_headers)
                    {
                        continue;
                    }
                    if !seen.insert((path.clone(), type_name)) {
                        continue;
                    }
                    if !hf_cache.contains_key(&path) {
                        let parsed = match read_referenced_xml_part(
                            &mut zip,
                            &index,
                            &path,
                            &mut decomp,
                            limits.max_xml_general_refs,
                            &mut read_indices,
                        )? {
                            RefXmlPart::Xml(xml) => {
                                let xml_len = xml.len();
                                let mut part_raw = String::new();
                                match streamer.stream_hdrftr(&xml, &mut part_raw) {
                                    Ok(emitted_any_block) => {
                                        let non_ws_len = count_non_ws_bytes(&part_raw);
                                        Some(FastHfPart {
                                            raw: part_raw,
                                            xml_len,
                                            non_ws_len,
                                            has_blocks: emitted_any_block,
                                        })
                                    }
                                    Err(StreamStop::Fallback) => {
                                        return Ok(FastExtractInternal::Fallback(Some(
                                            super::PreloadedMainPart {
                                                path: main_document_path,
                                                xml: doc_xml,
                                            },
                                        )));
                                    }
                                    Err(StreamStop::DepthLimit) => None,
                                    Err(StreamStop::TextBudgetExceeded) => {
                                        return handle_text_budget_exceeded(
                                            &mut zip,
                                            &index,
                                            &styles_path,
                                            &mut decomp,
                                            &text_budget,
                                            &streamer,
                                            limits.max_text_bytes,
                                        );
                                    }
                                }
                            }
                            RefXmlPart::Missing => None,
                            RefXmlPart::Fallback => {
                                return Ok(FastExtractInternal::Fallback(Some(
                                    super::PreloadedMainPart {
                                        path: main_document_path,
                                        xml: doc_xml,
                                    },
                                )));
                            }
                        };
                        text_budget.ensure_within_limit()?;
                        hf_cache.insert(path.clone(), parsed);
                    }
                    let Some(Some(part)) = hf_cache.get(&path) else {
                        continue;
                    };
                    let pos = match type_name {
                        "first" => 1,
                        "even" => 2,
                        _ => 0,
                    };
                    let slot = pos + 3 * usize::from(is_footer);
                    if part.has_blocks {
                        surface_has_blocks[slot] = true;
                    }
                    surfaces[slot].push(path);
                }
            }

            // Inherit default header/footer from previous section when omitted;
            // an explicit default ref resets inheritance even when empty/unresolved.
            for (slot, inh_idx, list) in [(0usize, 0usize, &refs.headers), (3, 1, &refs.footers)] {
                let has_default = list
                    .iter()
                    .any(|r| normalized_header_footer_type(&r.type_name) == "default");
                if has_default {
                    inherited_surfaces[inh_idx] = surfaces[slot].clone();
                    inherited_has_blocks[inh_idx] = surface_has_blocks[slot];
                } else if inherited_has_blocks[inh_idx] {
                    surfaces[slot] = inherited_surfaces[inh_idx].clone();
                }
            }
            sections_surfaces.push(surfaces);
        }

        // Emit running surfaces aligned to model sections, mirroring
        // `ModelRunningSurfaces::new` + `running_surfaces_text` while enforcing
        // BOTH `max_repeated_header_footer_bytes` (including its 128 MiB default)
        // and incremental `TextBudget` before allocating repeated output.
        let mut previous_by_slot: [Vec<String>; 6] = Default::default();
        let mut copied_once: HashSet<&str> = HashSet::new();
        let mut emitted_once: HashSet<&str> = HashSet::new();
        let mut hf_repeat_est_bytes: usize = 0;
        let mut emitted_non_ws: usize = count_non_ws_bytes(&raw);

        for model_section in 0..=section_break_count {
            let idx = if model_section == section_break_count {
                sections_surfaces.len().saturating_sub(1)
            } else {
                model_section
            };
            let Some(surfaces) = sections_surfaces.get(idx) else {
                continue;
            };
            let mut section_emitted: [&[String]; 6] = [&[]; 6];
            let mut section_emitted_len = 0usize;
            for (slot, parts) in surfaces.iter().enumerate() {
                // `ModelRunningSurfaces::new` copies every section's parts before
                // consecutive-surface deduplication; conservatively bound
                // `HeaderFooterCopies` across all limits (including default).
                for path in parts {
                    if let Some(Some(part)) = hf_cache.get(path) {
                        if !copied_once.insert(path.as_str()) {
                            let est_copy_size = part
                                .xml_len
                                .saturating_mul(128)
                                .max(part.raw.len().saturating_mul(4))
                                .saturating_add(path.len())
                                .saturating_add(4096);
                            hf_repeat_est_bytes = hf_repeat_est_bytes.saturating_add(est_copy_size);
                            if hf_repeat_est_bytes > limits.max_repeated_header_footer_bytes {
                                return Ok(FastExtractInternal::Fallback(Some(
                                    super::PreloadedMainPart {
                                        path: main_document_path,
                                        xml: doc_xml,
                                    },
                                )));
                            }
                        }
                    }
                }
                if parts.is_empty() {
                    previous_by_slot[slot].clear();
                    continue;
                }
                if parts.as_slice() == previous_by_slot[slot].as_slice()
                    || section_emitted[..section_emitted_len].contains(&parts.as_slice())
                {
                    previous_by_slot[slot].clone_from(parts);
                    continue;
                }
                let start = raw.len();
                for path in parts {
                    if let Some(Some(part)) = hf_cache.get(path) {
                        emitted_non_ws = emitted_non_ws.saturating_add(part.non_ws_len);
                        if emitted_non_ws > limits.max_text_bytes {
                            return Err(Error::Docx(format!(
                                "extracted text exceeds limit ({} bytes)",
                                limits.max_text_bytes
                            )));
                        }
                        if !emitted_once.insert(path.as_str()) && !text_budget.charge_str(&part.raw)
                        {
                            // `emitted_non_ws <= limits.max_text_bytes`, so overflow came from
                            // repeated whitespace hitting `raw_ceiling`; fall back before
                            // allocating unbounded repeated whitespace.
                            return Ok(FastExtractInternal::Fallback(Some(
                                super::PreloadedMainPart {
                                    path: main_document_path,
                                    xml: doc_xml,
                                },
                            )));
                        }
                        raw.push_str(&part.raw);
                    }
                }
                previous_by_slot[slot].clone_from(parts);
                if !raw[start..].trim().is_empty() && section_emitted_len < section_emitted.len() {
                    section_emitted[section_emitted_len] = parts.as_slice();
                    section_emitted_len += 1;
                }
            }
        }
    }

    // 4. Final normalization and exact budget/unread-part verification.
    let finalized = text::finalize(&raw);
    if finalized.len() > limits.max_text_bytes {
        return Err(Error::Docx(format!(
            "extracted text exceeds limit ({} bytes)",
            limits.max_text_bytes
        )));
    }

    // Comments are not included in `doc.text()`, but their text length counts
    // toward `limits.max_text_bytes` and fields inside `comments.xml` (such as
    // `<w:fldSimple w:instr="REF BIG"/>`) can amplify comment text beyond the
    // XML byte length. Inspect `comments.xml` whenever it is present.
    if let Some(comments_entry) = index.find_ci(&comments_path) {
        let max_possible = finalized
            .len()
            .saturating_add(usize::try_from(comments_entry.declared_size).unwrap_or(usize::MAX));
        if max_possible > limits.max_text_bytes {
            return Ok(FastExtractInternal::Fallback(Some(
                super::PreloadedMainPart {
                    path: main_document_path,
                    xml: doc_xml,
                },
            )));
        }
        let RefXmlPart::Xml(comments_xml) = read_referenced_xml_part(
            &mut zip,
            &index,
            &comments_path,
            &mut decomp,
            limits.max_xml_general_refs,
            &mut read_indices,
        )?
        else {
            return Ok(FastExtractInternal::Fallback(Some(
                super::PreloadedMainPart {
                    path: main_document_path,
                    xml: doc_xml,
                },
            )));
        };
        let Some(upper_bound) =
            comments_xml_text_upper_bound(&comments_xml, index.xml_declared_bytes)
        else {
            return Ok(FastExtractInternal::Fallback(Some(
                super::PreloadedMainPart {
                    path: main_document_path,
                    xml: doc_xml,
                },
            )));
        };
        if finalized.len().saturating_add(upper_bound) > limits.max_text_bytes
            || !text_budget.charge_raw_bytes(upper_bound)
        {
            return Ok(FastExtractInternal::Fallback(Some(
                super::PreloadedMainPart {
                    path: main_document_path,
                    xml: doc_xml,
                },
            )));
        }
    }

    // Verify `max_xml_general_refs` for ALL unread XML/rels parts whose declared
    // size exceeds the limit (including under the default 1,048,576 limit).
    // Stream through a small stack buffer so clean large auxiliary XML parts
    // (e.g. a 2.5 MB `word/styles.xml`) stay on the fast path with zero extra
    // heap allocation, while over-limit parts fall back for exact error handling.
    for &entry_idx in &index.large_xml_indices {
        if read_indices.contains(&entry_idx) {
            continue;
        }
        if !unread_xml_within_ref_limit(
            &mut zip,
            entry_idx,
            &mut decomp,
            limits.max_xml_general_refs,
        )? {
            return Ok(FastExtractInternal::Fallback(Some(
                super::PreloadedMainPart {
                    path: main_document_path,
                    xml: doc_xml,
                },
            )));
        }
    }

    Ok(FastExtractInternal::Fast(finalized))
}

struct ZipEntryMeta {
    name: String,
    index: usize,
    declared_size: u64,
}

struct ZipIndex {
    entries: Vec<ZipEntryMeta>,
    large_xml_indices: Vec<usize>,
    xml_declared_bytes: usize,
}

impl ZipIndex {
    /// Exact match first, then first ASCII case-insensitive match in ZIP order
    /// (matching `opc::Package::part_bytes_ref_ci`).
    fn find_ci(&self, name: &str) -> Option<&ZipEntryMeta> {
        self.entries.iter().find(|e| e.name == name).or_else(|| {
            self.entries
                .iter()
                .find(|e| e.name.eq_ignore_ascii_case(name))
        })
    }
}

fn is_xml_or_rels_name(name: &str) -> bool {
    let lower_tail = name.rsplit('.').next().unwrap_or("");
    lower_tail.eq_ignore_ascii_case("xml") || lower_tail.eq_ignore_ascii_case("rels")
}

/// Build an index of central-directory entries while validating part-name length,
/// per-part declared size, and cumulative declared size without decompressing
/// any entry. Returns `Ok(None)` when `skip_image_bytes` requires exact
/// `Package`-level content-type/relationship image classification.
fn build_zip_index(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    limits: &DocumentLimits,
) -> Result<Option<ZipIndex>> {
    let len = zip.len();
    let mut entries = Vec::with_capacity(len);
    let mut seen: HashSet<String> = HashSet::with_capacity(len);
    let mut large_xml_indices = Vec::new();
    let mut total_declared: u64 = 0;
    let mut xml_declared: u64 = 0;
    let mut saw_non_xml = false;

    for i in 0..len {
        let Ok(raw) = zip.by_index_raw(i) else {
            continue;
        };
        let Ok(name_cow) = raw.name() else {
            continue;
        };
        let name = name_cow.into_owned();
        if name.len() > opc::MAX_NAME_LEN {
            return Err(Error::Docx("part name too long".into()));
        }
        if name.ends_with('/') || !raw.is_file() {
            continue;
        }
        let declared_size = raw.size();
        if !seen.insert(name.clone()) {
            continue;
        }

        let is_xml = is_xml_or_rels_name(&name);
        total_declared = total_declared.saturating_add(declared_size);
        if is_xml {
            xml_declared = xml_declared.saturating_add(declared_size);
        }
        if !limits.skip_image_bytes {
            if declared_size > limits.max_part_bytes {
                return Err(Error::Docx(format!(
                    "cannot read {name}: too large: {declared_size} bytes uncompressed, limit {}",
                    limits.max_part_bytes
                )));
            }
            if total_declared > limits.max_decompressed_bytes {
                return Err(Error::Docx(format!(
                    "decompressed package bytes exceed limit ({} bytes)",
                    limits.max_decompressed_bytes
                )));
            }
        } else if is_xml {
            if declared_size > limits.max_part_bytes {
                return Err(Error::Docx(format!(
                    "cannot read {name}: too large: {declared_size} bytes uncompressed, limit {}",
                    limits.max_part_bytes
                )));
            }
            if xml_declared > limits.max_decompressed_bytes {
                return Err(Error::Docx(format!(
                    "decompressed package bytes exceed limit ({} bytes)",
                    limits.max_decompressed_bytes
                )));
            }
        } else {
            saw_non_xml = true;
            // Under `skip_image_bytes = true`, non-XML entries may be skipped
            // by `opc::Package::from_zip_with_limits` only after verifying
            // `[Content_Types].xml` and non-image relationship protections.
            // Fall back whenever any non-XML entry could exceed either limit.
            if declared_size > limits.max_part_bytes
                || total_declared > limits.max_decompressed_bytes
            {
                return Ok(None);
            }
        }

        if is_xml && declared_size > limits.max_xml_general_refs as u64 {
            large_xml_indices.push(i);
        }

        entries.push(ZipEntryMeta {
            name,
            index: i,
            declared_size,
        });
    }

    if limits.skip_image_bytes && saw_non_xml && total_declared > limits.max_decompressed_bytes {
        return Ok(None);
    }

    Ok(Some(ZipIndex {
        entries,
        large_xml_indices,
        xml_declared_bytes: usize::try_from(xml_declared).unwrap_or(usize::MAX),
    }))
}

/// Stream-check an unread XML/rels ZIP entry against `max_xml_general_refs`
/// using a fixed stack buffer (zero heap allocation). Returns `Ok(true)` if
/// the entry is strictly within limits, `Ok(false)` if it exceeds the reference
/// limit or cannot be read cleanly (triggering conservative fallback), or `Err`
/// if decompression exceeds `decomp` limits.
fn unread_xml_within_ref_limit(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: usize,
    decomp: &mut DecompressionBudget,
    max_xml_general_refs: usize,
) -> Result<bool> {
    let Ok(mut file) = zip.by_index(index) else {
        return Ok(false);
    };
    let declared = file.size();
    if declared > decomp.max_part() {
        return Ok(false);
    }
    if !decomp.check_declared_total(declared) {
        decomp.ensure_within_limit()?;
        return Ok(false);
    }
    let mut remaining = max_xml_general_refs;
    let mut read_total: u64 = 0;
    let max_part = decomp.max_part();
    let mut buf = [0u8; 8192];
    loop {
        let n = match file.read(&mut buf) {
            Ok(0) => return Ok(true),
            Ok(n) => n,
            Err(_) => return Ok(false),
        };
        read_total = read_total.saturating_add(n as u64);
        if !decomp.charge(n as u64) {
            decomp.ensure_within_limit()?;
            return Ok(false);
        }
        if read_total > max_part {
            return Ok(false);
        }
        for &byte in &buf[..n] {
            if byte == b'&' {
                if remaining == 0 {
                    return Ok(false);
                }
                remaining -= 1;
            }
        }
    }
}

/// When `StreamStop::TextBudgetExceeded` is triggered only by the auxiliary
/// whitespace `raw_ceiling` (while visible non-whitespace text is still below
/// `max_text_bytes`), check whether `styles.xml` defines `<w:vanish>` so
/// style-inherited hidden whitespace falls back to `open_with_limits` for exact
/// `body.rs` parity.
fn handle_text_budget_exceeded(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: &ZipIndex,
    styles_path: &str,
    decomp: &mut DecompressionBudget,
    text_budget: &TextBudget,
    streamer: &StoryStreamer<'_>,
    max_text_bytes: usize,
) -> Result<FastExtractInternal> {
    if streamer.hidden_non_ws <= text_budget.remaining_bytes() && text_budget.remaining_bytes() > 0
    {
        if let Some(styles_entry) = index.find_ci(styles_path) {
            if entry_contains_ascii_bytes(zip, styles_entry.index, decomp, b"vanish") {
                return Ok(FastExtractInternal::Fallback(None));
            }
        }
    }
    Err(Error::Docx(format!(
        "extracted text exceeds limit ({max_text_bytes} bytes)"
    )))
}

fn entry_contains_ascii_bytes(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: usize,
    decomp: &mut DecompressionBudget,
    needle: &[u8],
) -> bool {
    let Ok(mut file) = zip.by_index(index) else {
        return true;
    };
    let declared = file.size();
    if declared > decomp.max_part() || !decomp.check_declared_total(declared) {
        return true;
    }
    let overlap = needle.len().saturating_sub(1);
    let mut buf = [0u8; 8192];
    let mut carry = 0usize;
    loop {
        let n = match file.read(&mut buf[carry..]) {
            Ok(0) => return false,
            Ok(n) => n,
            Err(_) => return true,
        };
        if !decomp.charge(n as u64) {
            return true;
        }
        let valid = carry + n;
        if buf[..valid].windows(needle.len()).any(|w| w == needle) {
            return true;
        }
        if overlap > 0 {
            let keep = valid.min(overlap);
            buf.copy_within(valid - keep..valid, 0);
            carry = keep;
        }
    }
}

struct DocTagScan {
    has_fallback_trigger: bool,
    has_vanish: bool,
}

/// Fast pure-Rust opening-tag pre-scan over `document.xml` bytes to detect
/// constructs that unconditionally trigger conservative fallback (`fldChar`,
/// `fldSimple`, `fldData`, `altChunk`, `moveFrom`, `chart`, `del`) and whether
/// `<w:vanish>` is present anywhere in the part.
fn scan_doc_xml_tags(xml: &[u8]) -> DocTagScan {
    let len = xml.len();
    let mut i = 0usize;
    let mut has_vanish = false;
    while let Some(rel) = xml[i..].iter().position(|&b| b == b'<') {
        let start = i + rel + 1;
        if start >= len {
            break;
        }
        let first = xml[start];
        if first == b'/' || first == b'?' || first == b'!' {
            i = start + 1;
            continue;
        }
        let mut local_start = start;
        let mut j = start;
        while j < len {
            match xml[j] {
                b':' => {
                    local_start = j + 1;
                    break;
                }
                b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/' => break,
                _ => j += 1,
            }
        }
        if local_start < len {
            let tail = &xml[local_start..];
            match tail[0] {
                b'f' if has_xml_tag_prefix(tail, b"fldChar")
                    || has_xml_tag_prefix(tail, b"fldSimple")
                    || has_xml_tag_prefix(tail, b"fldData") =>
                {
                    return DocTagScan {
                        has_fallback_trigger: true,
                        has_vanish,
                    };
                }
                b'a' if has_xml_tag_prefix(tail, b"altChunk") => {
                    return DocTagScan {
                        has_fallback_trigger: true,
                        has_vanish,
                    };
                }
                b'm' if has_xml_tag_prefix(tail, b"moveFrom") => {
                    return DocTagScan {
                        has_fallback_trigger: true,
                        has_vanish,
                    };
                }
                b'c' if has_xml_tag_prefix(tail, b"chart") => {
                    return DocTagScan {
                        has_fallback_trigger: true,
                        has_vanish,
                    };
                }
                b'd' if has_xml_tag_prefix(tail, b"del") => {
                    return DocTagScan {
                        has_fallback_trigger: true,
                        has_vanish,
                    };
                }
                b'v' if !has_vanish && has_xml_tag_prefix(tail, b"vanish") => {
                    has_vanish = true;
                }
                _ => {}
            }
        }
        i = local_start.saturating_add(1);
    }
    DocTagScan {
        has_fallback_trigger: false,
        has_vanish,
    }
}

/// Conservative upper bound on the plain-text byte length that `comments::parse`
/// can produce from `comments_xml` when the main document has no fields.
///
/// Returns `None` (triggering conservative fallback) if `comments_xml` contains
/// nested fields, local `bookmarkStart` definitions, `SET`/`ASK` instructions,
/// or malformed XML. Otherwise each flat field can expand to at most
/// `2 * xml_declared_bytes + 4096` bytes across all XML parts in the archive.
fn comments_xml_text_upper_bound(comments_xml: &str, xml_declared_bytes: usize) -> Option<usize> {
    let mut r = Reader::from_str(comments_xml);
    let mut fld_depth = 0usize;
    let mut field_count = 0usize;
    let mut in_instr = false;
    let mut instr_buf = String::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"bookmarkStart" => return None,
                    b"fldSimple" => {
                        if fld_depth > 0 {
                            return None;
                        }
                        if attr_local_cow(&e, b"instr")
                            .is_some_and(|v| contains_set_or_ask_word(&v))
                        {
                            return None;
                        }
                        fld_depth = 1;
                        field_count = field_count.saturating_add(1);
                    }
                    b"fldChar" => match field_char_type(&e).as_deref() {
                        Some("begin") => {
                            if fld_depth > 0 {
                                return None;
                            }
                            fld_depth = 1;
                            field_count = field_count.saturating_add(1);
                        }
                        Some("separate") => {
                            if fld_depth == 0 {
                                return None;
                            }
                        }
                        Some("end") => {
                            if fld_depth == 0 {
                                return None;
                            }
                            fld_depth = 0;
                        }
                        _ => return None,
                    },
                    b"instrText" => {
                        in_instr = true;
                        instr_buf.clear();
                    }
                    _ => {}
                }
            }
            Ok(Event::Empty(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                match name {
                    b"bookmarkStart" => return None,
                    b"fldSimple" => {
                        if fld_depth > 0 {
                            return None;
                        }
                        if attr_local_cow(&e, b"instr")
                            .is_some_and(|v| contains_set_or_ask_word(&v))
                        {
                            return None;
                        }
                        field_count = field_count.saturating_add(1);
                    }
                    b"fldChar" => match field_char_type(&e).as_deref() {
                        Some("begin") => {
                            if fld_depth > 0 {
                                return None;
                            }
                            fld_depth = 1;
                            field_count = field_count.saturating_add(1);
                        }
                        Some("separate") => {
                            if fld_depth == 0 {
                                return None;
                            }
                        }
                        Some("end") => {
                            if fld_depth == 0 {
                                return None;
                            }
                            fld_depth = 0;
                        }
                        _ => return None,
                    },
                    _ => {}
                }
            }
            Ok(Event::Text(t)) if in_instr => {
                if let Ok(s) = t.decode() {
                    instr_buf.push_str(&s);
                } else {
                    return None;
                }
                if instr_buf.len() > 512 {
                    return None;
                }
            }
            Ok(Event::End(e)) => {
                let qname = e.name();
                let name = local(qname.as_ref());
                if name == b"fldSimple" {
                    fld_depth = fld_depth.saturating_sub(1);
                } else if name == b"instrText" {
                    in_instr = false;
                    if contains_set_or_ask_word(&instr_buf) {
                        return None;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return None,
            Ok(_) => {}
        }
    }
    if fld_depth != 0 {
        return None;
    }
    let per_field = xml_declared_bytes.saturating_mul(2).saturating_add(4096);
    Some(
        comments_xml
            .len()
            .saturating_add(field_count.saturating_mul(per_field)),
    )
}

fn contains_set_or_ask_word(s: &str) -> bool {
    s.split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w.eq_ignore_ascii_case("set") || w.eq_ignore_ascii_case("ask"))
}

fn has_xml_tag_prefix(tail: &[u8], name: &[u8]) -> bool {
    tail.starts_with(name)
        && tail
            .get(name.len())
            .is_some_and(|&next| matches!(next, b' ' | b'\t' | b'\r' | b'\n' | b'>' | b'/'))
}

fn resolve_main_document_path_fast(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: &ZipIndex,
    decomp: &mut DecompressionBudget,
    max_xml_general_refs: usize,
    read_indices: &mut HashSet<usize>,
) -> Result<String> {
    if let Some(root_rels_xml) = read_optional_xml_part(
        zip,
        index,
        "_rels/.rels",
        decomp,
        max_xml_general_refs,
        read_indices,
    )? {
        for (_, rel_type, target, external) in parse_typed_rels(&root_rels_xml) {
            if external {
                continue;
            }
            if rel_type == opc::REL_OFFICE_DOCUMENT || rel_type == opc::REL_OFFICE_DOCUMENT_STRICT {
                if let Some(resolved) = opc::resolve_rel_target_checked("", &target) {
                    return Ok(index
                        .find_ci(&resolved)
                        .map(|e| e.name.clone())
                        .unwrap_or(resolved));
                }
            }
        }
    }
    Ok(index
        .find_ci(opc::DEFAULT_MAIN_DOCUMENT_PATH)
        .map(|e| e.name.clone())
        .unwrap_or_else(|| opc::DEFAULT_MAIN_DOCUMENT_PATH.to_string()))
}

fn read_optional_xml_part(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: &ZipIndex,
    name: &str,
    decomp: &mut DecompressionBudget,
    max_xml_general_refs: usize,
    read_indices: &mut HashSet<usize>,
) -> Result<Option<String>> {
    let Some(entry) = index.find_ci(name) else {
        return Ok(None);
    };
    read_indices.insert(entry.index);
    let xml = read_xml_entry_lenient(zip, entry.index, decomp);
    decomp.ensure_within_limit()?;
    if let Some(s) = &xml {
        check_xml_general_refs(s.as_bytes(), max_xml_general_refs)
            .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
        if super::xml_text::check_xml_depth(s).is_err() {
            return Ok(None);
        }
    }
    Ok(xml)
}

enum RefXmlPart {
    Missing,
    Xml(String),
    Fallback,
}

enum PartReadError {
    /// Definite `max_part_bytes` / `max_decompressed_bytes` limit error.
    Limit(String),
    /// Non-limit ZIP stream or UTF-8 decode error; defer to `open_with_limits`
    /// so `Part::Deferred` yields the exact same error variant and
    /// `is_limit_exceeded()` flag.
    StreamOrUtf8,
}

fn read_referenced_xml_part(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: &ZipIndex,
    name: &str,
    decomp: &mut DecompressionBudget,
    max_xml_general_refs: usize,
    read_indices: &mut HashSet<usize>,
) -> Result<RefXmlPart> {
    let Some(entry) = index.find_ci(name) else {
        return Ok(RefXmlPart::Missing);
    };
    read_indices.insert(entry.index);
    let raw = read_content_part_bounded(zip, entry.index, decomp);
    decomp.ensure_within_limit()?;
    match raw {
        Ok(xml) => {
            check_xml_general_refs(xml.as_bytes(), max_xml_general_refs)
                .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
            Ok(RefXmlPart::Xml(xml))
        }
        Err(PartReadError::Limit(_)) | Err(PartReadError::StreamOrUtf8) => Ok(RefXmlPart::Fallback),
    }
}

fn read_xml_entry_lenient(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: usize,
    budget: &mut DecompressionBudget,
) -> Option<String> {
    let file = zip.by_index(index).ok()?;
    if file.size() > budget.max_part() {
        return None;
    }
    if !budget.check_declared_total(file.size()) {
        return None;
    }
    let take_limit = budget.take_limit();
    let mut bytes = Vec::with_capacity(opc::safe_zip_capacity_hint(
        file.size(),
        file.compressed_size(),
        take_limit,
    ));
    let read_res = file.take(take_limit).read_to_end(&mut bytes);
    if !budget.charge(bytes.len() as u64) {
        return None;
    }
    read_res.ok()?;
    if bytes.len() as u64 > budget.max_part() {
        return None;
    }
    String::from_utf8(bytes)
        .or_else(|error| {
            let utf8 = error.utf8_error();
            if utf8.error_len().is_some() {
                return Err(error);
            }
            let valid = utf8.valid_up_to();
            let mut bytes = error.into_bytes();
            bytes.truncate(valid);
            String::from_utf8(bytes)
        })
        .ok()
}

fn read_content_part_bounded(
    zip: &mut zip::ZipArchive<std::io::Cursor<&[u8]>>,
    index: usize,
    budget: &mut DecompressionBudget,
) -> std::result::Result<String, PartReadError> {
    let file = zip
        .by_index(index)
        .map_err(|_| PartReadError::StreamOrUtf8)?;
    let max_part = budget.max_part();
    if file.size() > max_part {
        return Err(PartReadError::Limit(format!(
            "too large: {} bytes uncompressed, limit {max_part}",
            file.size()
        )));
    }
    if !budget.check_declared_total(file.size()) {
        return Err(PartReadError::Limit(
            "decompressed package bytes exceed limit".to_string(),
        ));
    }
    let take_limit = budget.take_limit();
    let mut bytes = Vec::with_capacity(opc::safe_zip_capacity_hint(
        file.size(),
        file.compressed_size(),
        take_limit,
    ));
    let read_res = file.take(take_limit).read_to_end(&mut bytes);
    if !budget.charge(bytes.len() as u64) {
        return Err(PartReadError::Limit(
            "decompressed package bytes exceed limit".to_string(),
        ));
    }
    read_res.map_err(|_| PartReadError::StreamOrUtf8)?;
    if bytes.len() as u64 > max_part {
        return Err(PartReadError::Limit(format!(
            "too large: {} bytes uncompressed, limit {max_part}",
            bytes.len()
        )));
    }
    String::from_utf8(bytes).or_else(|error| {
        let utf8 = error.utf8_error();
        let valid = utf8.valid_up_to();
        if utf8.error_len().is_some() {
            return Err(PartReadError::StreamOrUtf8);
        }
        let mut bytes = error.into_bytes();
        bytes.truncate(valid);
        String::from_utf8(bytes).map_err(|_| PartReadError::StreamOrUtf8)
    })
}

struct FastHfPart {
    raw: String,
    xml_len: usize,
    non_ws_len: usize,
    has_blocks: bool,
}

#[derive(Default)]
struct FastHfRef {
    rel_id: String,
    type_name: String,
}

#[derive(Default)]
struct FastHfSection {
    headers: Vec<FastHfRef>,
    footers: Vec<FastHfRef>,
    title_page: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FastVMerge {
    None,
    Restart,
    Continue,
}

enum BlockSink<'a> {
    TopLevel { emitted_any: &'a mut bool },
    TableCell { first: &'a mut bool },
    TextBox { has_any: &'a mut bool },
}

enum StreamStop {
    Fallback,
    DepthLimit,
    TextBudgetExceeded,
}

type StreamResult<T = ()> = std::result::Result<T, StreamStop>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum HfPageFieldPhase {
    None,
    Instr,
    Result,
}

struct StoryStreamer<'a> {
    text_budget: &'a TextBudget,
    xml_depth: usize,
    collect_sect_pr: bool,
    allow_hf_cached_page_field: bool,
    hf_field_phase: HfPageFieldPhase,
    hf_field_instr: String,
    part_may_have_vanish: bool,
    run_hidden: bool,
    hidden_non_ws: usize,
    section_break_count: usize,
    hf_ref_sections: Vec<FastHfSection>,
    para_buf: String,
    run_buf: String,
    drawing_buf: String,
}

impl<'a> StoryStreamer<'a> {
    fn new(text_budget: &'a TextBudget) -> Self {
        Self {
            text_budget,
            xml_depth: 0,
            collect_sect_pr: false,
            allow_hf_cached_page_field: false,
            hf_field_phase: HfPageFieldPhase::None,
            hf_field_instr: String::new(),
            part_may_have_vanish: false,
            run_hidden: false,
            hidden_non_ws: 0,
            section_break_count: 0,
            hf_ref_sections: Vec::new(),
            para_buf: String::with_capacity(256),
            run_buf: String::with_capacity(128),
            drawing_buf: String::new(),
        }
    }

    fn reset_part(
        &mut self,
        collect_sect_pr: bool,
        allow_hf_cached_page_field: bool,
        part_may_have_vanish: bool,
    ) {
        self.xml_depth = 0;
        self.collect_sect_pr = collect_sect_pr;
        self.allow_hf_cached_page_field = allow_hf_cached_page_field;
        self.hf_field_phase = HfPageFieldPhase::None;
        self.hf_field_instr.clear();
        self.part_may_have_vanish = part_may_have_vanish;
        self.run_hidden = false;
        if collect_sect_pr {
            self.section_break_count = 0;
            self.hf_ref_sections.clear();
        }
    }

    fn on_start(&mut self) -> StreamResult {
        if self.xml_depth >= MAX_WML_XML_DEPTH {
            return Err(StreamStop::DepthLimit);
        }
        self.xml_depth += 1;
        Ok(())
    }

    fn on_empty(&self) -> StreamResult {
        if self.xml_depth >= MAX_WML_XML_DEPTH {
            return Err(StreamStop::DepthLimit);
        }
        Ok(())
    }

    fn on_end(&mut self) {
        self.xml_depth = self.xml_depth.saturating_sub(1);
    }

    fn stream_document(&mut self, xml: &str, has_vanish: bool, out: &mut String) -> StreamResult {
        self.reset_part(true, false, has_vanish);
        let mut r = Reader::from_str(xml);
        let mut emitted_any = false;
        let mut saw_body = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if !saw_body && name == b"body" {
                        saw_body = true;
                        let mut sink = BlockSink::TopLevel {
                            emitted_any: &mut emitted_any,
                        };
                        self.read_blocks(&mut r, out, &mut sink, 0, 0, true)?;
                    } else if name == b"sectPr" {
                        let section = self.read_sect_pr_refs(&mut r)?;
                        self.hf_ref_sections.push(section);
                    } else if matches!(name, b"del" | b"moveFrom") {
                        return Err(StreamStop::Fallback);
                    } else if is_hf_rev_skip(name) {
                        self.skip_subtree_plain(&mut r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if name == b"sectPr" {
                        self.hf_ref_sections.push(FastHfSection::default());
                    }
                }
                Ok(Event::End(_)) => self.on_end(),
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => return Err(StreamStop::Fallback),
            }
        }
        if self.xml_depth != 0 {
            return Err(StreamStop::Fallback);
        }
        Ok(())
    }

    fn stream_hdrftr(&mut self, xml: &str, out: &mut String) -> StreamResult<bool> {
        // In headers/footers, `PageRefContext` is empty, so a flat `PAGE` complex
        // field can never compute a replacement unless a bookmark named `PAGE`
        // exists in the same part. Checking `!xml.contains("bookmarkStart")` makes
        // the cached-PAGE fast path 100% sound.
        self.reset_part(
            false,
            !xml.contains("bookmarkStart"),
            xml.contains("vanish"),
        );
        let mut r = Reader::from_str(xml);
        let mut emitted_any = false;
        let mut saw_root = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if !saw_root && matches!(name, b"hdr" | b"ftr") {
                        saw_root = true;
                        let mut sink = BlockSink::TopLevel {
                            emitted_any: &mut emitted_any,
                        };
                        self.read_blocks(&mut r, out, &mut sink, 0, 0, false)?;
                    }
                }
                Ok(Event::Empty(_)) => self.on_empty()?,
                Ok(Event::End(_)) => self.on_end(),
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => return Err(StreamStop::Fallback),
            }
        }
        if self.xml_depth != 0 || self.hf_field_phase != HfPageFieldPhase::None {
            return Err(StreamStop::Fallback);
        }
        Ok(emitted_any)
    }

    fn stream_notes(&mut self, xml: &str, tag: &[u8], out: &mut String) -> StreamResult {
        self.reset_part(false, false, xml.contains("vanish"));
        let mut r = Reader::from_str(xml);
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if name == tag {
                        self.read_note_entry(&mut r, &e, out)?;
                    } else if name == b"AlternateContent" {
                        self.read_notes_alternate_content(&mut r, tag, out, 1)?;
                    }
                }
                Ok(Event::Empty(_)) => self.on_empty()?,
                Ok(Event::End(_)) => self.on_end(),
                Ok(Event::Eof) => break,
                Ok(_) => {}
                Err(_) => return Err(StreamStop::Fallback),
            }
        }
        if self.xml_depth != 0 {
            return Err(StreamStop::Fallback);
        }
        Ok(())
    }

    fn read_notes_alternate_content(
        &mut self,
        r: &mut Reader<&[u8]>,
        tag: &[u8],
        out: &mut String,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_notes_alt_branch(r, tag, out, struct_depth + 1)?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_notes_alt_branch(
        &mut self,
        r: &mut Reader<&[u8]>,
        tag: &[u8],
        out: &mut String,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if name == tag {
                        self.read_note_entry(r, &e, out)?;
                    } else if name == b"AlternateContent" {
                        self.read_notes_alternate_content(r, tag, out, struct_depth + 1)?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(_)) => self.on_empty()?,
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_note_entry(
        &mut self,
        r: &mut Reader<&[u8]>,
        e: &BytesStart<'_>,
        out: &mut String,
    ) -> StreamResult {
        let boilerplate = matches!(
            attr_local_cow(e, b"type").as_deref().map(str::trim),
            Some("separator") | Some("continuationSeparator") | Some("continuationNotice")
        );
        if boilerplate || attr_local_trimmed(e, b"id").is_none() {
            return self.skip_subtree_plain(r);
        }
        let mut emitted_any = false;
        let mut sink = BlockSink::TopLevel {
            emitted_any: &mut emitted_any,
        };
        self.read_blocks(r, out, &mut sink, 0, 0, false)
    }

    fn read_blocks(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        struct_depth: usize,
        table_depth: usize,
        in_top_level_body: bool,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"p" => {
                            self.read_paragraph(r, out, sink, struct_depth + 1, in_top_level_body)?;
                        }
                        b"tbl" => {
                            if matches!(sink, BlockSink::TextBox { .. }) && table_depth >= 1 {
                                // Nested table inside a text-box table is ignored by `Cell::text()`;
                                // fall back to guarantee exact parity.
                                return Err(StreamStop::Fallback);
                            }
                            self.read_table(r, out, sink, struct_depth + 1, table_depth + 1)?;
                        }
                        b"sdt" => {
                            self.read_sdt_blocks(
                                r,
                                out,
                                sink,
                                struct_depth + 1,
                                table_depth,
                                in_top_level_body,
                            )?;
                        }
                        b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo" => {
                            self.read_blocks(
                                r,
                                out,
                                sink,
                                struct_depth + 1,
                                table_depth,
                                in_top_level_body,
                            )?;
                        }
                        b"AlternateContent" => {
                            self.read_alt_content_blocks(
                                r,
                                out,
                                sink,
                                struct_depth + 1,
                                table_depth,
                                in_top_level_body,
                            )?;
                        }
                        b"sectPr" if self.collect_sect_pr => {
                            let section = self.read_sect_pr_refs(r)?;
                            self.hf_ref_sections.push(section);
                        }
                        b"altChunk" | b"del" | b"moveFrom" => return Err(StreamStop::Fallback),
                        _ => self.skip_subtree_watching_sect_pr(r, is_hf_rev_skip(name))?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"altChunk" => return Err(StreamStop::Fallback),
                        b"sectPr" if self.collect_sect_pr => {
                            self.hf_ref_sections.push(FastHfSection::default());
                        }
                        _ => {}
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_sdt_blocks(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        struct_depth: usize,
        table_depth: usize,
        in_top_level_body: bool,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"sdtPr" => self.skip_subtree_plain(r)?,
                        b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo" => {
                            self.read_blocks(
                                r,
                                out,
                                sink,
                                struct_depth + 1,
                                table_depth,
                                in_top_level_body,
                            )?;
                        }
                        b"p" => {
                            self.read_paragraph(r, out, sink, struct_depth + 1, in_top_level_body)?;
                        }
                        b"tbl" => {
                            if matches!(sink, BlockSink::TextBox { .. }) && table_depth >= 1 {
                                return Err(StreamStop::Fallback);
                            }
                            self.read_table(r, out, sink, struct_depth + 1, table_depth + 1)?;
                        }
                        b"sdt" => {
                            self.read_sdt_blocks(
                                r,
                                out,
                                sink,
                                struct_depth + 1,
                                table_depth,
                                in_top_level_body,
                            )?;
                        }
                        b"AlternateContent" => {
                            self.read_sdt_alt_blocks(
                                r,
                                out,
                                sink,
                                struct_depth + 1,
                                table_depth,
                                in_top_level_body,
                            )?;
                        }
                        b"altChunk" | b"del" | b"moveFrom" => return Err(StreamStop::Fallback),
                        _ => self.skip_subtree_watching_sect_pr(r, is_hf_rev_skip(name))?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if local(e.name().as_ref()) == b"altChunk" {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_sdt_alt_blocks(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        struct_depth: usize,
        table_depth: usize,
        in_top_level_body: bool,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_sdt_blocks(
                            r,
                            out,
                            sink,
                            struct_depth + 1,
                            table_depth,
                            in_top_level_body,
                        )?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_alt_content_blocks(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        struct_depth: usize,
        table_depth: usize,
        in_top_level_body: bool,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_blocks(
                            r,
                            out,
                            sink,
                            struct_depth + 1,
                            table_depth,
                            in_top_level_body,
                        )?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_paragraph(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        struct_depth: usize,
        in_top_level_body: bool,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        // Take `para_buf` temporarily so nested `<w:txbxContent>` can safely
        // reuse its own local buffers without aliasing `self.para_buf`.
        let mut para_buf = std::mem::take(&mut self.para_buf);
        para_buf.clear();
        let mut has_drawing = false;
        let mut has_section_break = false;

        let res = self.read_paragraph_children(
            r,
            &mut para_buf,
            &mut has_drawing,
            &mut has_section_break,
            struct_depth,
            in_top_level_body,
        );
        if let Err(stop) = res {
            self.para_buf = para_buf;
            return Err(stop);
        }
        if self.hf_field_phase != HfPageFieldPhase::None {
            self.para_buf = para_buf;
            return Err(StreamStop::Fallback);
        }

        if has_section_break {
            self.section_break_count += 1;
            if let BlockSink::TopLevel { emitted_any } = sink {
                **emitted_any = true;
            }
        }

        if has_drawing {
            if let BlockSink::TopLevel { emitted_any } = sink {
                **emitted_any = true;
            }
        }

        if para_buf.contains('\u{000C}') {
            for seg in para_buf.split('\u{000C}') {
                emit_paragraph_segment(seg, out, sink);
            }
            if let BlockSink::TopLevel { emitted_any } = sink {
                **emitted_any = true;
            }
        } else {
            emit_paragraph_segment(&para_buf, out, sink);
        }

        self.para_buf = para_buf;
        Ok(())
    }

    fn read_paragraph_children(
        &mut self,
        r: &mut Reader<&[u8]>,
        para_buf: &mut String,
        has_drawing: &mut bool,
        has_section_break: &mut bool,
        struct_depth: usize,
        in_top_level_body: bool,
    ) -> StreamResult {
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"pPr" => {
                            if self.collect_sect_pr {
                                if self.read_ppr_for_sect_pr(r, struct_depth + 1)?
                                    && in_top_level_body
                                {
                                    *has_section_break = true;
                                }
                            } else {
                                self.skip_subtree_plain(r)?;
                            }
                        }
                        b"r" => {
                            self.read_run(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"hyperlink" | b"customXml" | b"ins" | b"moveTo" | b"smartTag"
                        | b"sdtContent" | b"bdo" | b"dir" => {
                            self.read_run_container(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"sdt" => {
                            self.read_sdt_runs(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"AlternateContent" => {
                            self.read_alt_content_runs(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"fldSimple" | b"del" | b"moveFrom" => return Err(StreamStop::Fallback),
                        _ => self.skip_subtree_watching_sect_pr(r, is_hf_rev_skip(name))?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if local(e.name().as_ref()) == b"fldSimple" {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_run_container(
        &mut self,
        r: &mut Reader<&[u8]>,
        para_buf: &mut String,
        has_drawing: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"r" => self.read_run(r, para_buf, has_drawing, struct_depth + 1)?,
                        b"hyperlink" | b"customXml" | b"ins" | b"moveTo" | b"smartTag"
                        | b"sdtContent" | b"bdo" | b"dir" => {
                            self.read_run_container(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"sdt" => {
                            self.read_sdt_runs(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"AlternateContent" => {
                            self.read_alt_content_runs(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"fldSimple" | b"del" | b"moveFrom" => return Err(StreamStop::Fallback),
                        _ => self.skip_subtree_watching_sect_pr(r, is_hf_rev_skip(name))?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if local(e.name().as_ref()) == b"fldSimple" {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_sdt_runs(
        &mut self,
        r: &mut Reader<&[u8]>,
        para_buf: &mut String,
        has_drawing: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"sdtPr" => self.skip_subtree_plain(r)?,
                        b"r" => self.read_run(r, para_buf, has_drawing, struct_depth + 1)?,
                        b"hyperlink" | b"customXml" | b"ins" | b"moveTo" | b"smartTag"
                        | b"sdtContent" | b"bdo" | b"dir" => {
                            self.read_run_container(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"sdt" => {
                            self.read_sdt_runs(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"AlternateContent" => {
                            self.read_sdt_alt_runs(r, para_buf, has_drawing, struct_depth + 1)?;
                        }
                        b"fldSimple" | b"del" | b"moveFrom" => return Err(StreamStop::Fallback),
                        _ => self.skip_subtree_watching_sect_pr(r, is_hf_rev_skip(name))?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if local(e.name().as_ref()) == b"fldSimple" {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_sdt_alt_runs(
        &mut self,
        r: &mut Reader<&[u8]>,
        para_buf: &mut String,
        has_drawing: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_sdt_runs(r, para_buf, has_drawing, struct_depth + 1)?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_alt_content_runs(
        &mut self,
        r: &mut Reader<&[u8]>,
        para_buf: &mut String,
        has_drawing: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_run_container(r, para_buf, has_drawing, struct_depth + 1)?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_run(
        &mut self,
        r: &mut Reader<&[u8]>,
        para_buf: &mut String,
        has_drawing: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut run_buf = std::mem::take(&mut self.run_buf);
        let mut drawing_buf = std::mem::take(&mut self.drawing_buf);
        run_buf.clear();
        drawing_buf.clear();
        let prev_hidden = self.run_hidden;
        self.run_hidden = false;

        let res =
            self.read_run_children(r, &mut run_buf, &mut drawing_buf, has_drawing, struct_depth);
        self.run_hidden = prev_hidden;
        if let Err(stop) = res {
            self.run_buf = run_buf;
            self.drawing_buf = drawing_buf;
            return Err(stop);
        }

        // `body.rs` emits run text first, then any drawing/textbox runs.
        para_buf.push_str(&run_buf);
        para_buf.push_str(&drawing_buf);
        self.run_buf = run_buf;
        self.drawing_buf = drawing_buf;
        Ok(())
    }

    fn read_run_children(
        &mut self,
        r: &mut Reader<&[u8]>,
        run_buf: &mut String,
        drawing_buf: &mut String,
        has_drawing: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"rPr" => {
                            if self.part_may_have_vanish {
                                let mut hidden = false;
                                self.read_rpr_hidden(r, &mut hidden, 0)?;
                                if hidden && !run_buf.is_empty() {
                                    // Non-schema `<w:rPr>` after `<w:t>` that toggles hidden:
                                    // fall back so already-charged text stays exact.
                                    return Err(StreamStop::Fallback);
                                }
                                self.run_hidden = hidden;
                            } else {
                                self.skip_subtree_plain(r)?;
                            }
                        }
                        b"t" => self.read_t_element(r, run_buf)?,
                        b"sym" => {
                            self.append_sym_char(run_buf, &e)?;
                            self.skip_subtree_plain(r)?;
                        }
                        b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" => {
                            self.append_inline_marker(run_buf, &e, name)?;
                            self.skip_subtree_plain(r)?;
                        }
                        b"drawing" | b"pict" | b"object" => {
                            *has_drawing = true;
                            self.read_drawing(r, drawing_buf, struct_depth + 1)?;
                        }
                        b"AlternateContent" => {
                            self.read_run_alt_content(
                                r,
                                run_buf,
                                drawing_buf,
                                has_drawing,
                                struct_depth + 1,
                            )?;
                        }
                        b"fldChar" => {
                            self.handle_hf_fld_char(&e)?;
                            self.skip_subtree_plain(r)?;
                        }
                        b"instrText" => {
                            self.handle_hf_instr_text(r)?;
                        }
                        b"fldData" | b"del" | b"moveFrom" => {
                            return Err(StreamStop::Fallback);
                        }
                        _ => self.skip_subtree_plain(r)?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"fldChar" => self.handle_hf_fld_char(&e)?,
                        b"fldData" => return Err(StreamStop::Fallback),
                        b"sym" => self.append_sym_char(run_buf, &e)?,
                        b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" => {
                            self.append_inline_marker(run_buf, &e, name)?;
                        }
                        _ => {}
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_run_alt_content(
        &mut self,
        r: &mut Reader<&[u8]>,
        run_buf: &mut String,
        drawing_buf: &mut String,
        has_drawing: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_run_alt_branch(
                            r,
                            run_buf,
                            drawing_buf,
                            has_drawing,
                            struct_depth + 1,
                        )?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_run_alt_branch(
        &mut self,
        r: &mut Reader<&[u8]>,
        run_buf: &mut String,
        drawing_buf: &mut String,
        has_drawing: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"t" => self.read_t_element(r, run_buf)?,
                        b"sym" => {
                            self.append_sym_char(run_buf, &e)?;
                            self.skip_subtree_plain(r)?;
                        }
                        b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" => {
                            self.append_inline_marker(run_buf, &e, name)?;
                            self.skip_subtree_plain(r)?;
                        }
                        b"drawing" | b"pict" | b"object" => {
                            *has_drawing = true;
                            self.read_drawing(r, drawing_buf, struct_depth + 1)?;
                        }
                        b"AlternateContent" => {
                            self.read_run_alt_content(
                                r,
                                run_buf,
                                drawing_buf,
                                has_drawing,
                                struct_depth + 1,
                            )?;
                        }
                        b"r" | b"fldChar" | b"instrText" | b"fldData" | b"fldSimple" | b"del"
                        | b"moveFrom" => {
                            return Err(StreamStop::Fallback);
                        }
                        _ => self.skip_subtree_plain(r)?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"fldChar" | b"fldData" | b"fldSimple" => {
                            return Err(StreamStop::Fallback);
                        }
                        b"sym" => self.append_sym_char(run_buf, &e)?,
                        b"tab" | b"br" | b"cr" | b"noBreakHyphen" | b"softHyphen" => {
                            self.append_inline_marker(run_buf, &e, name)?;
                        }
                        _ => {}
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_drawing(
        &mut self,
        r: &mut Reader<&[u8]>,
        drawing_buf: &mut String,
        struct_depth: usize,
    ) -> StreamResult {
        let mut txbx = String::new();
        let mut has_any = false;
        let prev_hidden = self.run_hidden;
        self.run_hidden = false;
        let res = self.walk_drawing(r, &mut txbx, &mut has_any, struct_depth);
        self.run_hidden = prev_hidden;
        res?;
        if !txbx.trim().is_empty() {
            drawing_buf.push_str(&txbx);
        }
        Ok(())
    }

    fn read_rpr_hidden(
        &mut self,
        r: &mut Reader<&[u8]>,
        hidden: &mut bool,
        depth: usize,
    ) -> StreamResult {
        if depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"rPrChange" => self.skip_subtree_plain(r)?,
                        b"AlternateContent" => {
                            self.read_rpr_alt_hidden(r, hidden, depth + 1)?;
                        }
                        b"vanish" => {
                            *hidden = attr_toggle(&e, b"val");
                            self.skip_subtree_plain(r)?;
                        }
                        _ => self.skip_subtree_plain(r)?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if local(e.name().as_ref()) == b"vanish" {
                        *hidden = attr_toggle(&e, b"val");
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_rpr_alt_hidden(
        &mut self,
        r: &mut Reader<&[u8]>,
        hidden: &mut bool,
        depth: usize,
    ) -> StreamResult {
        if depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_rpr_hidden(r, hidden, depth + 1)?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn walk_drawing(
        &mut self,
        r: &mut Reader<&[u8]>,
        txbx: &mut String,
        has_any: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"chart" => return Err(StreamStop::Fallback),
                        b"txbxContent" => {
                            let mut sink = BlockSink::TextBox { has_any };
                            self.read_blocks(r, txbx, &mut sink, struct_depth + 1, 0, false)?;
                        }
                        b"AlternateContent" => {
                            self.walk_drawing_alt_content(r, txbx, has_any, struct_depth + 1)?;
                        }
                        _ => self.walk_drawing(r, txbx, has_any, struct_depth + 1)?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if local(e.name().as_ref()) == b"chart" {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn walk_drawing_alt_content(
        &mut self,
        r: &mut Reader<&[u8]>,
        txbx: &mut String,
        has_any: &mut bool,
        struct_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.walk_drawing(r, txbx, has_any, struct_depth + 1)?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn handle_hf_fld_char(&mut self, e: &BytesStart<'_>) -> StreamResult {
        if !self.allow_hf_cached_page_field {
            return Err(StreamStop::Fallback);
        }
        match field_char_type(e).as_deref() {
            Some("begin") if self.hf_field_phase == HfPageFieldPhase::None => {
                self.hf_field_phase = HfPageFieldPhase::Instr;
                self.hf_field_instr.clear();
                Ok(())
            }
            Some("separate") if self.hf_field_phase == HfPageFieldPhase::Instr => {
                let normalized = normalized_field_instruction(&self.hf_field_instr);
                if FieldKind::from_instruction(&normalized) == FieldKind::Page {
                    self.hf_field_phase = HfPageFieldPhase::Result;
                    Ok(())
                } else {
                    Err(StreamStop::Fallback)
                }
            }
            Some("end") if self.hf_field_phase == HfPageFieldPhase::Result => {
                self.hf_field_phase = HfPageFieldPhase::None;
                self.hf_field_instr.clear();
                Ok(())
            }
            _ => Err(StreamStop::Fallback),
        }
    }

    fn handle_hf_instr_text(&mut self, r: &mut Reader<&[u8]>) -> StreamResult {
        if !self.allow_hf_cached_page_field || self.hf_field_phase != HfPageFieldPhase::Instr {
            return Err(StreamStop::Fallback);
        }
        // Read instruction text without charging TextBudget (instruction text is never visible).
        loop {
            match r.read_event() {
                Ok(Event::Text(t)) => match t.decode() {
                    Ok(c) => self.hf_field_instr.push_str(&c),
                    Err(_) => self
                        .hf_field_instr
                        .push_str(&String::from_utf8_lossy(t.into_inner().as_ref())),
                },
                Ok(Event::GeneralRef(reference))
                    if !push_resolved_reference(&reference, &mut self.hf_field_instr) =>
                {
                    self.hf_field_instr.push('&');
                    self.hf_field_instr
                        .push_str(&String::from_utf8_lossy(reference.as_ref()));
                    self.hf_field_instr.push(';');
                }
                Ok(Event::CData(t)) => self
                    .hf_field_instr
                    .push_str(&String::from_utf8_lossy(t.into_inner().as_ref())),
                Ok(Event::Start(_)) => return Err(StreamStop::Fallback),
                Ok(Event::Empty(_)) => self.on_empty()?,
                Ok(Event::End(_)) => {
                    self.on_end();
                    break;
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
        if self.hf_field_instr.len() > 256 {
            return Err(StreamStop::Fallback);
        }
        Ok(())
    }

    fn charge_run_str(&mut self, s: &str) -> StreamResult {
        if self.hf_field_phase == HfPageFieldPhase::Result || s.is_empty() {
            return Ok(());
        }
        // Charge in bounded 4 KiB slices BEFORE copying into `run_buf` so a
        // single giant or unclosed `<w:t>` is rejected immediately with zero
        // extra buffer allocation.
        const CHUNK: usize = 4096;
        if self.run_hidden {
            // `body.rs` skips `TextBudget::charge_str` (and its whitespace
            // `raw_ceiling`) when `props.hidden` is true, while visible
            // non-whitespace bytes still count toward `max_text_bytes`.
            let remaining = self.text_budget.remaining_bytes();
            let mut rest = s;
            while !rest.is_empty() {
                let end = floor_char_boundary_step(rest, CHUNK);
                let (head, tail) = rest.split_at(end);
                self.hidden_non_ws = self.hidden_non_ws.saturating_add(count_non_ws_bytes(head));
                if self.hidden_non_ws > remaining {
                    return Err(StreamStop::TextBudgetExceeded);
                }
                rest = tail;
            }
            return Ok(());
        }
        if s.len() <= CHUNK {
            if !self.text_budget.charge_str(s) {
                return Err(StreamStop::TextBudgetExceeded);
            }
            return Ok(());
        }
        let mut rest = s;
        while !rest.is_empty() {
            let end = floor_char_boundary_step(rest, CHUNK);
            let (head, tail) = rest.split_at(end);
            if !self.text_budget.charge_str(head) {
                return Err(StreamStop::TextBudgetExceeded);
            }
            rest = tail;
        }
        Ok(())
    }

    fn read_t_element(&mut self, r: &mut Reader<&[u8]>, dst: &mut String) -> StreamResult {
        if self.hf_field_phase == HfPageFieldPhase::Instr {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Text(t)) => match t.decode() {
                    Ok(c) => {
                        self.charge_run_str(&c)?;
                        dst.push_str(&c);
                    }
                    Err(_) => {
                        let raw = t.into_inner();
                        let s = String::from_utf8_lossy(raw.as_ref());
                        self.charge_run_str(&s)?;
                        dst.push_str(&s);
                    }
                },
                Ok(Event::GeneralRef(reference)) => {
                    let mut resolved = String::new();
                    if push_resolved_reference(&reference, &mut resolved) {
                        self.charge_run_str(&resolved)?;
                        dst.push_str(&resolved);
                    } else {
                        let raw_ref = String::from_utf8_lossy(reference.as_ref());
                        self.charge_run_str("&")?;
                        self.charge_run_str(&raw_ref)?;
                        self.charge_run_str(";")?;
                        dst.push('&');
                        dst.push_str(&raw_ref);
                        dst.push(';');
                    }
                }
                Ok(Event::CData(t)) => {
                    let raw = t.into_inner();
                    let s = String::from_utf8_lossy(raw.as_ref());
                    self.charge_run_str(&s)?;
                    dst.push_str(&s);
                }
                Ok(Event::Start(_)) => return Err(StreamStop::Fallback),
                Ok(Event::Empty(_)) => self.on_empty()?,
                Ok(Event::End(_)) => {
                    self.on_end();
                    break;
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
        Ok(())
    }

    fn append_sym_char(&mut self, dst: &mut String, e: &BytesStart<'_>) -> StreamResult {
        let Some(value) = attr_local_trimmed(e, b"char") else {
            return Ok(());
        };
        let font = attr_local_trimmed(e, b"font");
        if let Some(ch) = computed_run_symbol_char(font.as_deref(), &value) {
            let mut enc = [0u8; 4];
            let s = ch.encode_utf8(&mut enc);
            self.charge_run_str(s)?;
            dst.push_str(s);
        }
        Ok(())
    }

    fn append_inline_marker(
        &mut self,
        dst: &mut String,
        e: &BytesStart<'_>,
        name: &[u8],
    ) -> StreamResult {
        let s = match name {
            b"tab" => "\t",
            b"br" => {
                if is_page_break_type(e) {
                    "\u{000C}"
                } else {
                    "\n"
                }
            }
            b"cr" => "\n",
            b"noBreakHyphen" => "-",
            b"softHyphen" => "\u{00ad}",
            _ => return Ok(()),
        };
        self.charge_run_str(s)?;
        dst.push_str(s);
        Ok(())
    }

    fn read_table(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        struct_depth: usize,
        table_depth: usize,
    ) -> StreamResult {
        if table_depth > FAST_MAX_TABLE_DEPTH || struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut table = TableState {
            open_vmerge: HashSet::new(),
            has_any_row: false,
            struct_depth,
            table_depth,
        };
        self.read_table_rows(r, out, sink, &mut table, b"tbl")?;
        if table.has_any_row {
            if let BlockSink::TopLevel { emitted_any } = sink {
                **emitted_any = true;
            }
        }
        Ok(())
    }

    fn read_table_rows(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        table: &mut TableState,
        end_tag: &[u8],
    ) -> StreamResult {
        let mut wrapper_depth = 0usize;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"tr" => {
                            table.has_any_row = true;
                            self.read_row(r, out, sink, table)?;
                        }
                        b"AlternateContent" => {
                            self.read_table_alt_rows(r, out, sink, table)?;
                        }
                        b"del" | b"moveFrom" => return Err(StreamStop::Fallback),
                        _ if is_table_wrapper(name) => {
                            wrapper_depth += 1;
                        }
                        _ => self.skip_subtree_watching_sect_pr(r, is_hf_rev_skip(name))?,
                    }
                }
                Ok(Event::Empty(_)) => self.on_empty()?,
                Ok(Event::End(e)) => {
                    self.on_end();
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if wrapper_depth > 0 && is_table_wrapper(name) {
                        wrapper_depth -= 1;
                    } else if wrapper_depth == 0 && name == end_tag {
                        return Ok(());
                    }
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_table_alt_rows(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        table: &mut TableState,
    ) -> StreamResult {
        if table.struct_depth + 1 > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        table.struct_depth += 1;
        let mut took = false;
        let res = loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    if let Err(stop) = self.on_start() {
                        break Err(stop);
                    }
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        if let Err(stop) = self.read_table_rows(r, out, sink, table, name) {
                            break Err(stop);
                        }
                    } else if let Err(stop) = self.skip_subtree_plain(r) {
                        break Err(stop);
                    }
                }
                Ok(Event::Empty(e)) => {
                    if let Err(stop) = self.on_empty() {
                        break Err(stop);
                    }
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        break Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    break Ok(());
                }
                Ok(Event::Eof) | Err(_) => break Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        };
        table.struct_depth -= 1;
        res
    }

    fn read_row(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        table: &mut TableState,
    ) -> StreamResult {
        let mut row = RowState::default();
        self.read_row_cells(r, out, sink, table, &mut row, b"tr")?;
        if table.table_depth == 1 && !matches!(sink, BlockSink::TextBox { .. }) {
            out.push('\n');
        }
        Ok(())
    }

    fn read_row_cells(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        table: &mut TableState,
        row: &mut RowState,
        end_tag: &[u8],
    ) -> StreamResult {
        let mut wrapper_depth = 0usize;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"tc" => {
                            self.read_cell(r, out, sink, table, row)?;
                        }
                        b"AlternateContent" => {
                            self.read_row_alt_cells(r, out, sink, table, row)?;
                        }
                        b"del" | b"moveFrom" => return Err(StreamStop::Fallback),
                        _ if is_table_wrapper(name) => {
                            wrapper_depth += 1;
                        }
                        _ => self.skip_subtree_watching_sect_pr(r, is_hf_rev_skip(name))?,
                    }
                }
                Ok(Event::Empty(_)) => self.on_empty()?,
                Ok(Event::End(e)) => {
                    self.on_end();
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if wrapper_depth > 0 && is_table_wrapper(name) {
                        wrapper_depth -= 1;
                    } else if wrapper_depth == 0 && name == end_tag {
                        return Ok(());
                    }
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_row_alt_cells(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        table: &mut TableState,
        row: &mut RowState,
    ) -> StreamResult {
        if table.struct_depth + 1 > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        table.struct_depth += 1;
        let mut took = false;
        let res = loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    if let Err(stop) = self.on_start() {
                        break Err(stop);
                    }
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        if let Err(stop) = self.read_row_cells(r, out, sink, table, row, name) {
                            break Err(stop);
                        }
                    } else if let Err(stop) = self.skip_subtree_plain(r) {
                        break Err(stop);
                    }
                }
                Ok(Event::Empty(e)) => {
                    if let Err(stop) = self.on_empty() {
                        break Err(stop);
                    }
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        break Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    break Ok(());
                }
                Ok(Event::Eof) | Err(_) => break Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        };
        table.struct_depth -= 1;
        res
    }

    fn read_cell(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        sink: &mut BlockSink<'_>,
        table: &mut TableState,
        row: &mut RowState,
    ) -> StreamResult {
        if table.struct_depth + 1 > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let before_sep = out.len();
        let is_textbox_table = matches!(sink, BlockSink::TextBox { .. });
        let prev_textbox_has_any = match sink {
            BlockSink::TextBox { has_any } => **has_any,
            _ => false,
        };
        if !is_textbox_table {
            if table.table_depth == 1 {
                if row.emitted_cells > 0 {
                    out.push('\t');
                }
            } else if let BlockSink::TableCell { first } = sink {
                if !**first {
                    out.push(' ');
                }
            }
        }

        let mut tc_pr = FastTcPr {
            col_span: 1,
            vmerge: FastVMerge::None,
        };
        let cell_struct_depth = table.struct_depth + 1;
        let cell_table_depth = table.table_depth;

        if is_textbox_table {
            self.read_cell_children(
                r,
                out,
                sink,
                &mut tc_pr,
                cell_struct_depth,
                cell_table_depth,
            )?;
        } else {
            let mut cell_first = true;
            let mut cell_sink = BlockSink::TableCell {
                first: &mut cell_first,
            };
            self.read_cell_children(
                r,
                out,
                &mut cell_sink,
                &mut tc_pr,
                cell_struct_depth,
                cell_table_depth,
            )?;
        }

        let col = row.col;
        row.col = row.col.saturating_add(usize::from(tc_pr.col_span.max(1)));
        let dropped = match tc_pr.vmerge {
            FastVMerge::Restart => {
                table.open_vmerge.insert(col);
                false
            }
            FastVMerge::Continue => {
                if table.open_vmerge.contains(&col) {
                    true
                } else {
                    table.open_vmerge.insert(col);
                    false
                }
            }
            FastVMerge::None => {
                table.open_vmerge.remove(&col);
                false
            }
        };

        if dropped {
            out.truncate(before_sep);
            if let BlockSink::TextBox { has_any } = sink {
                **has_any = prev_textbox_has_any;
            }
        } else if !is_textbox_table {
            if table.table_depth == 1 {
                row.emitted_cells += 1;
            } else if let BlockSink::TableCell { first } = sink {
                **first = false;
            }
        }
        Ok(())
    }

    fn read_cell_children(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        cell_sink: &mut BlockSink<'_>,
        tc_pr: &mut FastTcPr,
        struct_depth: usize,
        table_depth: usize,
    ) -> StreamResult {
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"tcPr" => self.read_tcpr(r, tc_pr)?,
                        b"p" => {
                            self.read_paragraph(r, out, cell_sink, struct_depth + 1, false)?;
                        }
                        b"tbl" => {
                            if matches!(cell_sink, BlockSink::TextBox { .. }) {
                                return Err(StreamStop::Fallback);
                            }
                            self.read_table(r, out, cell_sink, struct_depth + 1, table_depth + 1)?;
                        }
                        b"sdt" => {
                            self.read_sdt_blocks(
                                r,
                                out,
                                cell_sink,
                                struct_depth + 1,
                                table_depth,
                                false,
                            )?;
                        }
                        b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo" => {
                            self.read_blocks(
                                r,
                                out,
                                cell_sink,
                                struct_depth + 1,
                                table_depth,
                                false,
                            )?;
                        }
                        b"AlternateContent" => {
                            self.read_cell_alt_content(
                                r,
                                out,
                                cell_sink,
                                tc_pr,
                                struct_depth + 1,
                                table_depth,
                            )?;
                        }
                        b"altChunk" | b"del" | b"moveFrom" => return Err(StreamStop::Fallback),
                        _ => self.skip_subtree_watching_sect_pr(r, is_hf_rev_skip(name))?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if local(e.name().as_ref()) == b"altChunk" {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_cell_alt_content(
        &mut self,
        r: &mut Reader<&[u8]>,
        out: &mut String,
        cell_sink: &mut BlockSink<'_>,
        tc_pr: &mut FastTcPr,
        struct_depth: usize,
        table_depth: usize,
    ) -> StreamResult {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_cell_children(
                            r,
                            out,
                            cell_sink,
                            tc_pr,
                            struct_depth + 1,
                            table_depth,
                        )?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_tcpr(&mut self, r: &mut Reader<&[u8]>, tc_pr: &mut FastTcPr) -> StreamResult {
        *tc_pr = FastTcPr {
            col_span: 1,
            vmerge: FastVMerge::None,
        };
        self.read_tcpr_children(r, tc_pr, 0)
    }

    fn read_tcpr_children(
        &mut self,
        r: &mut Reader<&[u8]>,
        tc_pr: &mut FastTcPr,
        depth: usize,
    ) -> StreamResult {
        if depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"tcPrChange" => self.skip_subtree_plain(r)?,
                        b"AlternateContent" => self.read_tcpr_alt_content(r, tc_pr, depth + 1)?,
                        _ => {
                            apply_tcpr_fast(tc_pr, &e, name);
                            self.skip_subtree_plain(r)?;
                        }
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    apply_tcpr_fast(tc_pr, &e, name);
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_tcpr_alt_content(
        &mut self,
        r: &mut Reader<&[u8]>,
        tc_pr: &mut FastTcPr,
        depth: usize,
    ) -> StreamResult {
        if depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_tcpr_children(r, tc_pr, depth + 1)?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_ppr_for_sect_pr(
        &mut self,
        r: &mut Reader<&[u8]>,
        struct_depth: usize,
    ) -> StreamResult<bool> {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut has_sect_pr = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"pPrChange" => self.skip_subtree_plain(r)?,
                        b"sectPr" => {
                            let section = self.read_sect_pr_refs(r)?;
                            self.hf_ref_sections.push(section);
                            has_sect_pr = true;
                        }
                        b"AlternateContent" => {
                            if self.read_ppr_alt_sect_pr(r, struct_depth + 1)? {
                                has_sect_pr = true;
                            }
                        }
                        _ => self.skip_subtree_plain(r)?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if local(e.name().as_ref()) == b"sectPr" {
                        self.hf_ref_sections.push(FastHfSection::default());
                        has_sect_pr = true;
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(has_sect_pr);
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_ppr_alt_sect_pr(
        &mut self,
        r: &mut Reader<&[u8]>,
        struct_depth: usize,
    ) -> StreamResult<bool> {
        if struct_depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        let mut has_sect_pr = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        if self.read_ppr_for_sect_pr(r, struct_depth + 1)? {
                            has_sect_pr = true;
                        }
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(has_sect_pr);
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_sect_pr_refs(&mut self, r: &mut Reader<&[u8]>) -> StreamResult<FastHfSection> {
        let mut section = FastHfSection::default();
        self.read_sect_pr_children(r, &mut section, 0)?;
        Ok(section)
    }

    fn read_sect_pr_children(
        &mut self,
        r: &mut Reader<&[u8]>,
        section: &mut FastHfSection,
        depth: usize,
    ) -> StreamResult {
        if depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    match name {
                        b"AlternateContent" => {
                            self.read_sect_pr_alt_content(r, section, depth + 1)?;
                        }
                        b"headerReference" | b"footerReference" => {
                            record_fast_hf_ref(section, &e, name);
                            self.skip_subtree_plain(r)?;
                        }
                        b"titlePg" => {
                            section.title_page = attr_toggle(&e, b"val");
                            self.skip_subtree_plain(r)?;
                        }
                        _ => self.skip_subtree_plain(r)?,
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"headerReference" | b"footerReference") {
                        record_fast_hf_ref(section, &e, name);
                    } else if name == b"titlePg" {
                        section.title_page = attr_toggle(&e, b"val");
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    fn read_sect_pr_alt_content(
        &mut self,
        r: &mut Reader<&[u8]>,
        section: &mut FastHfSection,
        depth: usize,
    ) -> StreamResult {
        if depth > FAST_MAX_STRUCT_DEPTH {
            return Err(StreamStop::Fallback);
        }
        let mut took = false;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if matches!(name, b"Choice" | b"Fallback") && !took {
                        took = true;
                        self.read_sect_pr_children(r, section, depth + 1)?;
                    } else {
                        self.skip_subtree_plain(r)?;
                    }
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if matches!(local(e.name().as_ref()), b"Choice" | b"Fallback") {
                        return Err(StreamStop::Fallback);
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    return Ok(());
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    /// Skip an ignored subtree while strictly enforcing [`MAX_WML_XML_DEPTH`].
    fn skip_subtree_plain(&mut self, r: &mut Reader<&[u8]>) -> StreamResult {
        let mut rel_depth = 1usize;
        loop {
            match r.read_event() {
                Ok(Event::Start(_)) => {
                    self.on_start()?;
                    rel_depth += 1;
                }
                Ok(Event::Empty(_)) => self.on_empty()?,
                Ok(Event::End(_)) => {
                    self.on_end();
                    rel_depth -= 1;
                    if rel_depth == 0 {
                        return Ok(());
                    }
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }

    /// Skip an ignored subtree while still watching for `<w:sectPr>` when
    /// `collect_sect_pr` is enabled and we are not inside a revision-skip tag.
    fn skip_subtree_watching_sect_pr(
        &mut self,
        r: &mut Reader<&[u8]>,
        in_rev_skip: bool,
    ) -> StreamResult {
        if !self.collect_sect_pr || in_rev_skip {
            return self.skip_subtree_plain(r);
        }
        let mut rel_depth = 1usize;
        let mut rev_skip_rel_depth: Option<usize> = None;
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) => {
                    self.on_start()?;
                    let qname = e.name();
                    let name = local(qname.as_ref());
                    if rev_skip_rel_depth.is_none() {
                        if matches!(name, b"del" | b"moveFrom") {
                            return Err(StreamStop::Fallback);
                        }
                        if name == b"sectPr" {
                            let section = self.read_sect_pr_refs(r)?;
                            self.hf_ref_sections.push(section);
                            continue;
                        }
                        if is_hf_rev_skip(name) {
                            rev_skip_rel_depth = Some(rel_depth + 1);
                        }
                    }
                    rel_depth += 1;
                }
                Ok(Event::Empty(e)) => {
                    self.on_empty()?;
                    if rev_skip_rel_depth.is_none() && local(e.name().as_ref()) == b"sectPr" {
                        self.hf_ref_sections.push(FastHfSection::default());
                    }
                }
                Ok(Event::End(_)) => {
                    self.on_end();
                    if rev_skip_rel_depth == Some(rel_depth) {
                        rev_skip_rel_depth = None;
                    }
                    rel_depth -= 1;
                    if rel_depth == 0 {
                        return Ok(());
                    }
                }
                Ok(Event::Eof) | Err(_) => return Err(StreamStop::Fallback),
                Ok(_) => {}
            }
        }
    }
}

struct TableState {
    open_vmerge: HashSet<usize>,
    has_any_row: bool,
    struct_depth: usize,
    table_depth: usize,
}

#[derive(Default)]
struct RowState {
    col: usize,
    emitted_cells: usize,
}

struct FastTcPr {
    col_span: u16,
    vmerge: FastVMerge,
}

fn apply_tcpr_fast(tc_pr: &mut FastTcPr, e: &BytesStart<'_>, name: &[u8]) {
    match name {
        b"gridSpan" => {
            if let Some(v) = attr_u16(e, b"val") {
                tc_pr.col_span = v.max(1);
            }
        }
        b"vMerge" => {
            tc_pr.vmerge = match attr_local_cow(e, b"val").as_deref().map(str::trim) {
                Some("restart") => FastVMerge::Restart,
                _ => FastVMerge::Continue,
            };
        }
        _ => {}
    }
}

fn record_fast_hf_ref(section: &mut FastHfSection, e: &BytesStart<'_>, name: &[u8]) {
    let Some(rel_id) = attr_local_trimmed(e, b"id") else {
        return;
    };
    let type_name = attr_local_trimmed(e, b"type").unwrap_or_else(|| "default".to_string());
    let hf_ref = FastHfRef { rel_id, type_name };
    match name {
        b"headerReference" => section.headers.push(hf_ref),
        b"footerReference" => section.footers.push(hf_ref),
        _ => {}
    }
}

fn emit_paragraph_segment(seg: &str, out: &mut String, sink: &mut BlockSink<'_>) {
    if seg.is_empty() {
        return;
    }
    match sink {
        BlockSink::TopLevel { emitted_any } => {
            out.push_str(seg);
            out.push('\n');
            **emitted_any = true;
        }
        BlockSink::TableCell { first } => {
            if !**first {
                out.push(' ');
            }
            out.push_str(seg);
            **first = false;
        }
        BlockSink::TextBox { has_any } => {
            if **has_any {
                out.push('\n');
            }
            out.push_str(seg);
            **has_any = true;
        }
    }
}

fn floor_char_boundary_step(s: &str, max_len: usize) -> usize {
    if s.len() <= max_len {
        return s.len();
    }
    let mut end = max_len;
    while end < s.len() && !s.is_char_boundary(end) {
        end += 1;
    }
    end
}

fn is_table_wrapper(name: &[u8]) -> bool {
    matches!(
        name,
        b"sdt" | b"sdtContent" | b"customXml" | b"smartTag" | b"ins" | b"moveTo"
    )
}

fn is_hf_rev_skip(name: &[u8]) -> bool {
    matches!(
        name,
        b"del"
            | b"moveFrom"
            | b"pPrChange"
            | b"rPrChange"
            | b"tblPrChange"
            | b"trPrChange"
            | b"tcPrChange"
            | b"sectPrChange"
    )
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::{extract_text_with_limits, try_extract_text_fast, FastExtractOutcome};
    use crate::{Document, DocumentLimits, OpenOptions};

    const W_NS: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;
    const R_NS: &str =
        r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
    const MC_NS: &str = r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;

    fn zip_parts(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut out));
            let opt = zip::write::SimpleFileOptions::default();
            for (name, data) in parts {
                zw.start_file(*name, opt).expect("start zip entry");
                zw.write_all(data).expect("write zip entry");
            }
            zw.finish().expect("finish zip");
        }
        out
    }

    fn minimal_docx(doc_xml: &str, extra: &[(&str, &[u8])]) -> Vec<u8> {
        let ct = br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
        let root_rels = br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
        let mut parts: Vec<(&str, &[u8])> = vec![
            ("[Content_Types].xml", ct),
            ("_rels/.rels", root_rels),
            ("word/document.xml", doc_xml.as_bytes()),
        ];
        parts.extend_from_slice(extra);
        zip_parts(&parts)
    }

    fn assert_fast_matches_open(bytes: &[u8]) -> String {
        let limits = DocumentLimits::default();
        let expected = Document::open_with_limits(bytes, &limits)
            .expect("oracle Document::open")
            .text();
        let outcome = try_extract_text_fast(bytes, &limits).expect("try_extract_text_fast");
        assert_eq!(
            outcome,
            FastExtractOutcome::Fast(expected.clone()),
            "expected fast path with byte-identical output"
        );
        assert_eq!(
            extract_text_with_limits(bytes, &limits).expect("extract_text_with_limits"),
            expected
        );
        expected
    }

    fn assert_fallback_matches_open(bytes: &[u8]) -> String {
        let limits = DocumentLimits::default();
        let expected = Document::open_with_limits(bytes, &limits)
            .expect("oracle Document::open")
            .text();
        let outcome = try_extract_text_fast(bytes, &limits).expect("try_extract_text_fast");
        assert_eq!(
            outcome,
            FastExtractOutcome::Fallback,
            "expected conservative fallback"
        );
        assert_eq!(
            extract_text_with_limits(bytes, &limits).expect("extract_text_with_limits"),
            expected
        );
        expected
    }

    #[test]
    fn fast_path_plain_utf8_entities_and_inline_markers() {
        let doc = format!(
            r#"<w:document {W_NS}><w:body>
                <w:p><w:r><w:t>Hello &amp; 안녕 &#x1F600; <![CDATA[<raw>]]> &custom;</w:t></w:r></w:p>
                <w:p><w:r><w:t>a</w:t><w:tab/><w:t>b</w:t><w:noBreakHyphen/><w:t>c</w:t><w:softHyphen/><w:t>d</w:t><w:br/><w:t>e</w:t><w:cr/><w:t>f</w:t><w:br w:type="page"/><w:t>g</w:t><w:br w:type="column"/><w:t>h</w:t></w:r></w:p>
                <w:p><w:r><w:sym w:font="Symbol" w:char="F0B7"/><w:t> bullet</w:t></w:r></w:p>
                <w:p><w:r><w:tab/></w:r></w:p>
            </w:body></w:document>"#
        );
        let bytes = minimal_docx(&doc, &[]);
        let text = assert_fast_matches_open(&bytes);
        assert!(text.contains("Hello & 안녕 😀 <raw> &custom;"));
        assert!(text.contains("a\tb-c\u{00ad}d"));
    }

    #[test]
    fn fast_path_tables_vmerge_gridspan_and_nested_tables() {
        let doc = format!(
            r#"<w:document {W_NS}><w:body>
                <w:tbl>
                    <w:tr>
                        <w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge w:val="restart"/></w:tcPr><w:p><w:r><w:t>SpanA</w:t></w:r></w:p></w:tc>
                        <w:tc><w:p><w:r><w:t>Col3</w:t></w:r></w:p><w:p><w:r><w:t>Line2</w:t></w:r></w:p></w:tc>
                    </w:tr>
                    <w:tr>
                        <w:tc><w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr><w:p><w:r><w:t>Dropped</w:t></w:r></w:p></w:tc>
                        <w:tc>
                            <w:p><w:r><w:t>Outer</w:t></w:r></w:p>
                            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>N1</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>N2</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
                        </w:tc>
                    </w:tr>
                    <w:tr>
                        <w:tc><w:p><w:r><w:t> </w:t></w:r></w:p></w:tc>
                        <w:tc><w:p/></w:tc>
                        <w:tc><w:p/></w:tc>
                    </w:tr>
                </w:tbl>
            </w:body></w:document>"#
        );
        let bytes = minimal_docx(&doc, &[]);
        let text = assert_fast_matches_open(&bytes);
        assert_eq!(text, "SpanA\tCol3 Line2\nOuter N1 N2");
    }

    #[test]
    fn fast_path_headers_footers_notes_and_cached_footer_page() {
        let doc = format!(
            r#"<w:document {W_NS} {R_NS}><w:body>
                <w:p><w:pPr><w:sectPr><w:headerReference w:type="default" r:id="rIdH1"/><w:footerReference w:type="default" r:id="rIdF1"/></w:sectPr></w:pPr><w:r><w:t>Sec1</w:t></w:r></w:p>
                <w:p><w:r><w:t>Sec2</w:t></w:r></w:p>
                <w:sectPr><w:titlePg/><w:footerReference w:type="first" r:id="rIdF2"/></w:sectPr>
            </w:body></w:document>"#
        );
        let rels = br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
            <Relationship Id="rIdH1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/header" Target="header1.xml"/>
            <Relationship Id="rIdF1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/>
            <Relationship Id="rIdF2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer2.xml"/>
            <Relationship Id="rIdFn" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="custom_fn.xml"/>
            <Relationship Id="rIdEn" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/endnotes" Target="custom_en.xml"/>
        </Relationships>"#;
        let hdr1 = format!(r#"<w:hdr {W_NS}><w:p><w:r><w:t>TopHeader</w:t></w:r></w:p></w:hdr>"#);
        let ftr1 = format!(
            r#"<w:ftr {W_NS}><w:p><w:r><w:t>Page </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE \* MERGEFORMAT </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>7</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:ftr>"#
        );
        let ftr2 = format!(r#"<w:ftr {W_NS}><w:p><w:r><w:t>FirstFooter</w:t></w:r></w:p></w:ftr>"#);
        let fn_xml = format!(
            r#"<w:footnotes {W_NS}><w:footnote w:type="separator" w:id="-1"><w:p><w:r><w:t>SkipSep</w:t></w:r></w:p></w:footnote><w:footnote w:id="1"><w:p><w:r><w:t>RealFoot</w:t></w:r></w:p></w:footnote></w:footnotes>"#
        );
        let en_xml = format!(
            r#"<w:endnotes {W_NS}><w:endnote w:id="1"><w:p><w:r><w:t>RealEnd</w:t></w:r></w:p></w:endnote></w:endnotes>"#
        );
        let bytes = minimal_docx(
            &doc,
            &[
                ("word/_rels/document.xml.rels", rels),
                ("word/header1.xml", hdr1.as_bytes()),
                ("word/footer1.xml", ftr1.as_bytes()),
                ("word/footer2.xml", ftr2.as_bytes()),
                ("word/custom_fn.xml", fn_xml.as_bytes()),
                ("word/custom_en.xml", en_xml.as_bytes()),
            ],
        );
        let text = assert_fast_matches_open(&bytes);
        assert!(text.contains("Sec1\nSec2\nRealFoot\nRealEnd\nTopHeader\nPage 7"));
        assert!(text.contains("FirstFooter"));
        assert!(!text.contains("SkipSep"));
    }

    #[test]
    fn fast_path_nonstandard_strict_main_path_and_alternate_content_and_txbx() {
        let ct = br#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#;
        let root_rels = br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument" Target="custom/main.xml"/></Relationships>"#;
        let doc = format!(
            r#"<w:document {W_NS} {MC_NS}><w:body>
                <mc:AlternateContent>
                    <mc:Choice Requires="w14"><w:p><w:r><w:drawing><w:txbxContent><w:p><w:r><w:t>BoxText</w:t></w:r></w:p></w:txbxContent></w:drawing><w:t>RunFirst</w:t></w:r></w:p></mc:Choice>
                    <mc:Fallback><w:p><w:r><w:t>DuplicateIgnored</w:t></w:r></w:p></mc:Fallback>
                </mc:AlternateContent>
                <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:ins w:id="1"><w:r><w:t>ListItem</w:t></w:r></w:ins></w:p>
            </w:body></w:document>"#
        );
        let numbering = format!(
            r#"<w:numbering {W_NS}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
        );
        let bytes = zip_parts(&[
            ("[Content_Types].xml", ct),
            ("_rels/.rels", root_rels),
            ("custom/main.xml", doc.as_bytes()),
            ("word/numbering.xml", numbering.as_bytes()),
        ]);
        let text = assert_fast_matches_open(&bytes);
        assert_eq!(text, "RunFirstBoxText\nListItem");
    }

    #[test]
    fn conservative_fallbacks_preserve_exact_document_open_output() {
        // 1. Complex field (<w:fldChar>)
        let complex_fld = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>QUOTE "Computed"</w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>Stale</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:body></w:document>"#
            ),
            &[],
        );
        assert_eq!(assert_fallback_matches_open(&complex_fld), "Computed");

        // 2. Simple field (<w:fldSimple>)
        let simple_fld = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body><w:p><w:fldSimple w:instr="QUOTE &quot;SimpleVal&quot;"><w:r><w:t>Old</w:t></w:r></w:fldSimple></w:p></w:body></w:document>"#
            ),
            &[],
        );
        assert_eq!(assert_fallback_matches_open(&simple_fld), "SimpleVal");

        // 3. List numbering referenced by REF field
        let list_ref = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body>
                    <w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr></w:pPr><w:bookmarkStart w:id="1" w:name="ItemOne"/><w:r><w:t>First</w:t></w:r><w:bookmarkEnd w:id="1"/></w:p>
                    <w:p><w:fldSimple w:instr="REF ItemOne \r"><w:r><w:t>?</w:t></w:r></w:fldSimple></w:p>
                </w:body></w:document>"#
            ),
            &[(
                "word/numbering.xml",
                format!(
                    r#"<w:numbering {W_NS}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%1."/></w:lvl></w:abstractNum><w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num></w:numbering>"#
                )
                .as_bytes(),
            )],
        );
        assert_fallback_matches_open(&list_ref);

        // 4. <w:altChunk>
        let altchunk = minimal_docx(
            &format!(
                r#"<w:document {W_NS} {R_NS}><w:body><w:p><w:r><w:t>Before</w:t></w:r></w:p><w:altChunk r:id="rIdChunk"/></w:body></w:document>"#
            ),
            &[
                (
                    "word/_rels/document.xml.rels",
                    br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdChunk" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/aFChunk" Target="chunk.txt"/></Relationships>"#,
                ),
                ("word/chunk.txt", b"ChunkBody"),
            ],
        );
        assert_eq!(assert_fallback_matches_open(&altchunk), "Before\nChunkBody");

        // 5. Chart (<c:chart>)
        let chart = minimal_docx(
            &format!(
                r#"<w:document {W_NS} {R_NS} xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart"><w:body><w:p><w:r><w:drawing><c:chart r:id="rIdC1"/></w:drawing><w:t>Body</w:t></w:r></w:p></w:body></w:document>"#
            ),
            &[
                (
                    "word/_rels/document.xml.rels",
                    br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdC1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="charts/chart1.xml"/></Relationships>"#,
                ),
                (
                    "word/charts/chart1.xml",
                    br#"<c:chartSpace xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><c:chart><c:title><c:tx><c:rich><a:p><a:r><a:t>ChartTitle</a:t></a:r></a:p></c:rich></c:tx></c:title></c:chart></c:chartSpace>"#,
                ),
            ],
        );
        assert_eq!(assert_fallback_matches_open(&chart), "Body\nChartTitle");

        // 6. Tracked deletion (<w:del>)
        let deletion = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Keep</w:t></w:r><w:del w:id="1"><w:r><w:delText>Gone</w:delText></w:r></w:del></w:p></w:body></w:document>"#
            ),
            &[],
        );
        assert_eq!(assert_fallback_matches_open(&deletion), "Keep");

        // 7. Textbox containing a field
        let txbx_fld = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body><w:p><w:r><w:drawing><w:txbxContent><w:p><w:fldSimple w:instr="QUOTE &quot;InBox&quot;"><w:r><w:t>x</w:t></w:r></w:fldSimple></w:p></w:txbxContent></w:drawing></w:r></w:p></w:body></w:document>"#
            ),
            &[],
        );
        assert_eq!(assert_fallback_matches_open(&txbx_fld), "InBox");

        // 8. Malformed / truncated XML
        let truncated = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Kept</w:t></w:r></w:p><w:p><w:r><w:t>Cut"#
            ),
            &[],
        );
        assert_eq!(assert_fallback_matches_open(&truncated), "Kept\nCut");

        // 9. Footer PAGE field when a bookmarkStart named PAGE exists in the same footer
        let bm_page_footer = minimal_docx(
            &format!(
                r#"<w:document {W_NS} {R_NS}><w:body><w:p><w:r><w:t>Body</w:t></w:r></w:p><w:sectPr><w:footerReference w:type="default" r:id="rIdF1"/></w:sectPr></w:body></w:document>"#
            ),
            &[
                (
                    "word/_rels/document.xml.rels",
                    br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rIdF1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footer" Target="footer1.xml"/></Relationships>"#,
                ),
                (
                    "word/footer1.xml",
                    format!(
                        r#"<w:ftr {W_NS}><w:p><w:bookmarkStart w:id="1" w:name="PAGE"/><w:r><w:t>BmVal</w:t></w:r><w:bookmarkEnd w:id="1"/><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>99</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:ftr>"#
                    )
                    .as_bytes(),
                ),
            ],
        );
        assert_fallback_matches_open(&bm_page_footer);
    }

    #[test]
    fn fast_path_enforces_security_limits_and_fake_declared_size_guard() {
        let payload = "A".repeat(4096);
        let bytes = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>{payload}</w:t></w:r></w:p></w:body></w:document>"#
            ),
            &[],
        );

        // max_text_bytes boundary
        assert_eq!(
            OpenOptions::new()
                .with_max_text_bytes(4096)
                .extract_text(&bytes)
                .expect("exact text limit")
                .len(),
            4096
        );
        let err = OpenOptions::new()
            .with_max_text_bytes(4095)
            .extract_text(&bytes)
            .expect_err("over text limit");
        assert!(err.is_limit_exceeded(), "unexpected err: {err}");

        // max_decompressed_bytes
        let err = OpenOptions::new()
            .with_max_decompressed_bytes(1024)
            .extract_text(&bytes)
            .expect_err("over decompressed limit");
        assert!(err.is_limit_exceeded(), "unexpected err: {err}");

        // max_part_bytes
        let err = OpenOptions::new()
            .with_max_part_bytes(1024)
            .extract_text(&bytes)
            .expect_err("over part limit");
        assert!(err.is_limit_exceeded(), "unexpected err: {err}");

        // MAX_WML_XML_DEPTH = 512 in main document
        let deep_open = "<w:rPr>".repeat(520);
        let deep_close = "</w:rPr>".repeat(520);
        let deep_doc = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body><w:p><w:r>{deep_open}{deep_close}<w:t>x</w:t></w:r></w:p></w:body></w:document>"#
            ),
            &[],
        );
        let err = crate::extract_text(&deep_doc).expect_err("depth > 512 must fail");
        assert!(err.is_limit_exceeded(), "unexpected err: {err}");
        assert!(
            err.to_string().contains("XML nesting exceeds 512 elements"),
            "unexpected err: {err}"
        );

        // Fake ZIP declared_size bomb (forged 4 GiB - 1 uncompressed size in local + central headers)
        let mut forged = bytes.clone();
        let needle = b"word/document.xml";
        let central_sig = b"PK\x01\x02";
        let mut patched = false;
        for pos in 0..forged.len().saturating_sub(46 + needle.len()) {
            if &forged[pos..pos + 4] == central_sig {
                let name_len = u16::from_le_bytes([forged[pos + 28], forged[pos + 29]]) as usize;
                let name_end = pos + 46 + name_len;
                if name_end <= forged.len() && &forged[pos + 46..name_end] == needle {
                    // Patch uncompressed size in central directory header (offset +24)
                    forged[pos + 24..pos + 28].copy_from_slice(&0xFFFF_FFFEu32.to_le_bytes());
                    patched = true;
                }
            }
        }
        assert!(patched, "failed to locate word/document.xml central header");
        let err = crate::extract_text(&forged).expect_err("forged huge declared_size must fail");
        assert!(err.is_limit_exceeded(), "unexpected err: {err}");
    }

    #[test]
    fn fast_path_preserves_fast_streaming_for_clean_large_styles_vanish_and_prescan() {
        // 1. Clean 1.2 MiB styles.xml (> DEFAULT_MAX_XML_GENERAL_REFS) stays on Fast path.
        let doc = format!(
            r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>"#
        );
        let mut clean_styles = String::with_capacity(1_200_100);
        clean_styles.push_str(&format!("<w:styles {W_NS}><!--"));
        clean_styles.push_str(&"x".repeat(1_200_000));
        clean_styles.push_str("--></w:styles>");
        let bytes = minimal_docx(&doc, &[("word/styles.xml", clean_styles.as_bytes())]);
        assert_eq!(assert_fast_matches_open(&bytes), "Hello");

        // 2. Direct <w:vanish/> with 70k spaces stays on Fast path under max_text_bytes = 1024.
        let hidden = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>Keep</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>{}</w:t></w:r></w:p></w:body></w:document>"#,
                " ".repeat(70_000)
            ),
            &[],
        );
        let tight = DocumentLimits::new().with_max_text_bytes(1024);
        assert_eq!(
            try_extract_text_fast(&hidden, &tight).expect("fast hidden vanish"),
            FastExtractOutcome::Fast("Keep".to_string())
        );

        // 3. Unclosed giant <w:t> fails directly on try_extract_text_fast (no Fallback).
        let unclosed = minimal_docx(
            &format!(
                r#"<w:document {W_NS}><w:body><w:p><w:r><w:t>{}"#,
                "A".repeat(256 * 1024)
            ),
            &[],
        );
        let err = try_extract_text_fast(&unclosed, &tight)
            .expect_err("unclosed giant <w:t> must reject directly without fallback");
        assert!(err.is_limit_exceeded(), "unexpected err: {err}");

        // 4. Pre-scan triggers on fallback tags and ignores lookalikes/prose.
        assert!(super::scan_doc_xml_tags(
            br#"<w:document><w:body><w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p></w:body></w:document>"#
        )
        .has_fallback_trigger);
        assert!(
            super::scan_doc_xml_tags(
                br#"<w:document><w:body><c:chart r:id="rId1"/></w:body></w:document>"#
            )
            .has_fallback_trigger
        );
        assert!(
            super::scan_doc_xml_tags(
                br#"<w:document><w:body><w:del w:id="1"/></w:body></w:document>"#
            )
            .has_fallback_trigger
        );
        let clean_scan = super::scan_doc_xml_tags(
            br#"<w:document><w:body><w:p><w:r><w:t>fldChar del chart altChunk</w:t></w:r></w:p><w:default/><w:delText/></w:body></w:document>"#,
        );
        assert!(!clean_scan.has_fallback_trigger);
        assert!(!clean_scan.has_vanish);
        assert!(super::scan_doc_xml_tags(br#"<w:rPr><w:vanish/></w:rPr>"#).has_vanish);
    }
}
