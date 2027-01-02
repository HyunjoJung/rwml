//! Auxiliary `.docx` part preflighting and content-warning collection.
//!
//! Tracks per-part XML truncation/malformation, depth caps, unreadable/missing
//! content parts, and missing or corrupt referenced media without duplicating
//! warnings when a part is referenced multiple times.

use std::borrow::Cow;
use std::collections::HashSet;

use quick_xml::errors::IllFormedError;
use quick_xml::events::Event;
use quick_xml::Reader;

use super::xml_text::{check_xml_depth, preflight_wml, WmlPreflight, MAX_WML_XML_DEPTH};
use super::{
    body, local, mime_for, normalize_part_from, pictures, DocxSource, HeaderFooterCopies,
    PartBytesLoad, Rels,
};
use crate::error::{Error, Result};
use crate::limits::{check_xml_general_refs, DecompressionBudget};
use crate::report::ContentWarning;

/// Reads the parts that hold document content and collects one set of warnings
/// per damaged part, however many sections refer to it.
pub(super) struct ContentParts<'a> {
    checked: HashSet<String>,
    pub(super) warnings: Vec<ContentWarning>,
    pub(super) decomp: &'a mut DecompressionBudget,
    max_xml_general_refs: usize,
}

impl<'a> ContentParts<'a> {
    pub(super) fn new(decomp: &'a mut DecompressionBudget, max_xml_general_refs: usize) -> Self {
        Self {
            checked: HashSet::new(),
            warnings: Vec::new(),
            decomp,
            max_xml_general_refs,
        }
    }

    fn mark_checked(&mut self, part: &str) -> bool {
        self.checked.insert(part.to_ascii_lowercase())
    }

    pub(super) fn record_unreadable(&mut self, part: &str, reason: impl Into<String>) {
        if self.mark_checked(part) {
            self.warnings.push(ContentWarning::UnreadablePart {
                part: part.to_string(),
                reason: reason.into(),
            });
        }
    }

    pub(super) fn record_warnings_for_part(
        &mut self,
        part: &str,
        mut part_warnings: Vec<ContentWarning>,
    ) {
        if self.mark_checked(part) {
            self.warnings.append(&mut part_warnings);
        }
    }

    /// Read an optional auxiliary XML part (`.rels`, `numbering.xml`, etc.):
    /// absence is normal; if present, XML truncation/malformation or read/UTF-8
    /// failures are recorded on `self.warnings`.
    pub(super) fn optional_xml_part<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
        fail_on_depth: bool,
    ) -> Result<Option<Cow<'s, str>>> {
        if !source.has_entry_or_error_ci(name) {
            return Ok(None);
        }
        self.referenced_xml_part(source, name, fail_on_depth)
    }

    /// Read a referenced auxiliary XML part (such as a chart part): absence,
    /// read/UTF-8 failure, truncation, and XML malformation are all recorded on
    /// `self.warnings`. Caller limits always propagate as `Err`.
    pub(super) fn referenced_xml_part<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
        fail_on_depth: bool,
    ) -> Result<Option<Cow<'s, str>>> {
        let raw = source.content_part_str(name, self.decomp);
        self.decomp.ensure_within_limit()?;
        match raw {
            Ok(xml) => {
                check_xml_general_refs(xml.as_bytes(), self.max_xml_general_refs)
                    .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
                match preflight_auxiliary_xml(name, &xml) {
                    Ok(part_warnings) => {
                        self.record_warnings_for_part(name, part_warnings);
                        Ok(Some(xml))
                    }
                    Err(depth_reason) if fail_on_depth => {
                        Err(Error::Docx(format!("{name}: {depth_reason}")))
                    }
                    Err(depth_reason) => {
                        self.record_unreadable(name, depth_reason);
                        Ok(None)
                    }
                }
            }
            Err(reason) => {
                self.record_unreadable(name, reason);
                Ok(None)
            }
        }
    }

    /// Record missing, unreadable, or undecodable warnings for image targets
    /// actually referenced by a story's `<a:blip>` / `<v:imagedata>` elements.
    pub(super) fn record_media_warnings(
        &mut self,
        source: &mut DocxSource<'_>,
        source_part: &str,
        rels: &Rels,
        rels_damaged: bool,
        store: &pictures::PictureStore,
        seen_image_rids: &HashSet<String>,
    ) -> Result<()> {
        if seen_image_rids.is_empty() {
            return Ok(());
        }
        let mut rids: Vec<&str> = seen_image_rids.iter().map(String::as_str).collect();
        rids.sort_unstable();
        for rid in rids {
            let Some((target, external)) = rels.get(rid) else {
                if !rels_damaged {
                    self.warnings.push(ContentWarning::UnreadablePart {
                        part: source_part.to_string(),
                        reason: format!("missing relationship {rid} for image"),
                    });
                }
                continue;
            };
            if *external {
                continue;
            }
            let path = normalize_part_from(source_part, target);
            if let Some(reason) = store.media_error(&path) {
                self.record_unreadable(&path, reason);
            } else if mime_for(&path).is_none() && crate::metafile::format_for_part(&path).is_none()
            {
                if !source.has_entry_ci(&path) {
                    let reason = source
                        .read_error_ci(&path)
                        .unwrap_or("the part is missing from the file");
                    self.record_unreadable(&path, reason);
                } else if !store.skip_image_bytes() {
                    // Force deferred ZIP inflation & CRC-32 verification for referenced
                    // non-raster/non-metafile media (e.g. `.svg`) without retaining bytes.
                    match source.load_part_bytes_checked(&path, self.decomp) {
                        PartBytesLoad::Bytes(_) | PartBytesLoad::LimitExceeded => {}
                        PartBytesLoad::Missing => {
                            self.record_unreadable(&path, "the part is missing from the file");
                        }
                        PartBytesLoad::ReadError(reason) => {
                            self.record_unreadable(&path, reason);
                        }
                    }
                    self.decomp.ensure_within_limit()?;
                }
            }
        }
        Ok(())
    }

    /// The one required part: without it there is no document to return.
    pub(super) fn main<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
    ) -> Result<(Cow<'s, str>, WmlPreflight)> {
        if !source.has_entry_or_error_ci(name) {
            return Err(Error::Docx(format!("missing {name}")));
        }
        if let Some(xml) = source.take_preloaded_main(name) {
            self.decomp.charge(xml.len() as u64);
            self.decomp.ensure_within_limit()?;
            let mut preflight = preflight_wml(name, &xml, true)
                .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
            self.warnings.append(&mut preflight.warnings);
            return Ok((Cow::Owned(xml), preflight));
        }
        let xml = source
            .content_part_str(name, self.decomp)
            .map_err(|reason| Error::Docx(format!("cannot read {name}: {reason}")))?;
        self.decomp.ensure_within_limit()?;
        check_xml_general_refs(xml.as_bytes(), self.max_xml_general_refs)
            .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
        let mut preflight = preflight_wml(name, &xml, true)
            .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
        self.warnings.append(&mut preflight.warnings);
        Ok((xml, preflight))
    }

    /// A part found by its conventional name; its absence is normal.
    pub(super) fn optional<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
    ) -> Result<Option<(Cow<'s, str>, WmlPreflight)>> {
        if !source.has_entry_or_error_ci(name) {
            return Ok(None);
        }
        self.referenced(source, name)
    }

    /// A part the document points to; its absence is reported. So is element nesting
    /// the recursive readers cannot follow: the part is left out, and the body, which
    /// does not depend on it, is still read. Caller-configured decompression and XML
    /// general-reference budgets always propagate as explicit errors.
    pub(super) fn referenced<'s>(
        &mut self,
        source: &mut DocxSource<'s>,
        name: &str,
    ) -> Result<Option<(Cow<'s, str>, WmlPreflight)>> {
        let raw = source.content_part_str(name, self.decomp);
        self.decomp.ensure_within_limit()?;
        let mut read = match raw {
            Ok(xml) => {
                check_xml_general_refs(xml.as_bytes(), self.max_xml_general_refs)
                    .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
                preflight_wml(name, &xml, false).map(|preflight| (xml, preflight))
            }
            Err(reason) => Err(reason),
        };
        if self.mark_checked(name) {
            match &mut read {
                Ok((_, preflight)) => self.warnings.append(&mut preflight.warnings),
                Err(reason) => self.warnings.push(ContentWarning::UnreadablePart {
                    part: name.to_string(),
                    reason: reason.clone(),
                }),
            }
        }
        Ok(read.ok())
    }

    /// Warn when a limit on repeated content left some of it out.
    pub(super) fn record_copies(
        &mut self,
        copies: &HeaderFooterCopies,
        placer: &pictures::PicturePlacer,
    ) {
        let sections = copies.omitted_sections.len();
        if sections > 0 {
            self.warnings
                .push(ContentWarning::OmittedRepeatedHeadersFooters { sections });
        }
        if placer.omitted > 0 {
            self.warnings.push(ContentWarning::OmittedPictures {
                count: placer.omitted,
            });
        }
        if placer.omitted_charts > 0 {
            self.warnings.push(ContentWarning::OmittedCharts {
                count: placer.omitted_charts,
            });
        }
    }

    /// Warn once about `part` when a reader using `ctx` skipped content in it that
    /// nests too deep.
    pub(super) fn record_depth(&mut self, part: &str, ctx: &body::Ctx<'_>) {
        let warning = ContentWarning::TooDeepPart {
            part: part.to_string(),
        };
        if ctx.content_too_deep.get() && !self.warnings.contains(&warning) {
            self.warnings.push(warning);
        }
    }
}

/// Damage in a content part's XML. The readers stop quietly at the end of input
/// and at syntax errors, so later text is absent from the model. They carry on
/// after ill-formed markup such as a mismatched end tag, where text can still be
/// lost depending on the nesting. Damage after `w:body` or the root element
/// closes affects no content.
pub(super) fn markup_warnings(part: &str, xml: &str) -> Vec<ContentWarning> {
    markup_warnings_inner(part, xml, true)
}

pub(super) fn markup_warnings_inner(
    part: &str,
    xml: &str,
    stop_at_body: bool,
) -> Vec<ContentWarning> {
    let mut reader = Reader::from_str(xml);
    let mut root: Option<Vec<u8>> = None;
    let mut depth = 0usize;
    let mut warnings = Vec::new();
    loop {
        let event = reader.read_event();
        let (byte_offset, closed) = match &event {
            Ok(Event::Start(start)) => {
                root.get_or_insert_with(|| start.name().as_ref().as_bytes().to_vec());
                depth += 1;
                continue;
            }
            Ok(Event::Empty(_)) if root.is_none() => break,
            Ok(Event::End(end)) => {
                depth = depth.saturating_sub(1);
                if depth == 0
                    || (stop_at_body && depth == 1 && local(end.name().as_ref()) == b"body")
                {
                    break;
                }
                continue;
            }
            Ok(Event::Eof) => (xml.len(), None),
            Ok(_) => continue,
            Err(quick_xml::Error::IllFormed(error)) => {
                let name = match error {
                    IllFormedError::MismatchedEndTag { found, .. } => {
                        depth = depth.saturating_sub(1);
                        found.as_bytes()
                    }
                    IllFormedError::UnmatchedEndTag(found) => found.as_bytes(),
                    _ => b"",
                };
                let closed =
                    (stop_at_body && local(name) == b"body") || root.as_deref() == Some(name);
                (error_offset(&reader), Some(closed))
            }
            Err(_) => (error_offset(&reader), None),
        };
        let part = part.to_string();
        match closed {
            None => {
                warnings.push(ContentWarning::TruncatedPart { part, byte_offset });
                break;
            }
            Some(closed) => {
                if warnings.is_empty() {
                    warnings.push(ContentWarning::MalformedPart { part, byte_offset });
                }
                if closed {
                    break;
                }
            }
        }
    }
    warnings
}

/// Single-pass depth + XML well-formedness check for auxiliary XML parts
/// (`.rels`, `word/numbering.xml`, `word/charts/chart*.xml`).
///
/// Enforces [`MAX_WML_XML_DEPTH`] across the entire stream — including
/// `Event::Empty` leaves at depth 512 and any trailing markup after the root
/// element closes — matching [`check_xml_depth`] strictly.
pub(super) fn preflight_auxiliary_xml(
    part: &str,
    xml: &str,
) -> std::result::Result<Vec<ContentWarning>, String> {
    let mut reader = Reader::from_str(xml);
    let mut root: Option<Vec<u8>> = None;
    let mut root_closed = false;
    let mut depth = 0usize;
    let mut warnings = Vec::new();
    let depth_err = || format!("XML nesting exceeds {MAX_WML_XML_DEPTH} elements");
    loop {
        let event = reader.read_event();
        match &event {
            Ok(Event::Start(start)) => {
                if depth >= MAX_WML_XML_DEPTH {
                    return Err(depth_err());
                }
                if !root_closed {
                    root.get_or_insert_with(|| start.name().as_ref().as_bytes().to_vec());
                }
                depth += 1;
            }
            Ok(Event::Empty(_)) => {
                if depth >= MAX_WML_XML_DEPTH {
                    return Err(depth_err());
                }
                if !root_closed && root.is_none() {
                    root_closed = true;
                }
            }
            Ok(Event::End(_)) => {
                depth = depth.saturating_sub(1);
                if !root_closed && depth == 0 {
                    root_closed = true;
                }
            }
            Ok(Event::Eof) => {
                if !root_closed {
                    warnings.push(ContentWarning::TruncatedPart {
                        part: part.to_string(),
                        byte_offset: xml.len(),
                    });
                }
                break;
            }
            Ok(_) => {}
            Err(quick_xml::Error::IllFormed(error)) => {
                let name = match error {
                    IllFormedError::MismatchedEndTag { found, .. } => {
                        depth = depth.saturating_sub(1);
                        found.as_bytes()
                    }
                    IllFormedError::UnmatchedEndTag(found) => found.as_bytes(),
                    _ => b"",
                };
                if !root_closed {
                    if warnings.is_empty() {
                        warnings.push(ContentWarning::MalformedPart {
                            part: part.to_string(),
                            byte_offset: error_offset(&reader),
                        });
                    }
                    if root.as_deref() == Some(name) {
                        root_closed = true;
                    }
                }
            }
            Err(_) => {
                if !root_closed {
                    warnings.push(ContentWarning::TruncatedPart {
                        part: part.to_string(),
                        byte_offset: error_offset(&reader),
                    });
                }
                check_xml_depth(xml)?;
                break;
            }
        }
    }
    Ok(warnings)
}

fn error_offset(reader: &Reader<&[u8]>) -> usize {
    usize::try_from(reader.error_position()).unwrap_or(usize::MAX)
}
