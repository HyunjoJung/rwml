//! Open Packaging Conventions (OPC) **round-trip** layer — the foundation for
//! package-preserving `.docx` editing.
//!
//! Unlike the from-scratch package builder in [`crate::write`], this retains the
//! *whole* package on open: every ZIP entry's payload is kept as raw bytes in its
//! original order, so a no-op `from_zip → to_zip` re-emits every part's **payload**
//! byte-for-byte and nothing the editor doesn't understand is ever dropped (themes,
//! settings, fonts, comments, custom XML, charts, embeddings, future parts).
//! `[Content_Types].xml` and the `_rels/*.rels` graph are *also* kept verbatim, with
//! parsed views layered on top for querying and (when a part is added/replaced)
//! regeneration.
//!
//! **Scope of the round-trip guarantee:** part *payloads* are byte-stable, not the
//! ZIP container. `to_zip` writes through a fresh writer with default options, so
//! container metadata (compression method, timestamps, extra fields, file comments,
//! external attributes, directory entries) is normalized. Duplicate part names —
//! invalid OPC, which a few corpus files contain — are collapsed to the **single entry
//! the ZIP reader exposes** for that name (the `zip` crate keeps the last value),
//! deterministically, and re-emitted once. The output opens identically in any OPC
//! consumer; it is not a bit-exact copy of the input archive.
//!
//! This is the OPC half; the body producers (regenerate `document.xml`, or edit a
//! preserved element tree) sit above it. Reused conceptually by a future `.xlsx`
//! editor — the packaging rules live here, format-agnostic.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use quick_xml::events::Event;
use quick_xml::name::{Namespace, ResolveResult};
use quick_xml::NsReader;
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

use crate::error::{Error, Result};
use crate::limits::{
    check_xml_general_refs, DocumentLimits, DEFAULT_MAX_ARCHIVE_ENTRIES,
    DEFAULT_MAX_DECOMPRESSED_BYTES, DEFAULT_MAX_PART_BYTES,
};
use crate::xmltree::XmlTree;

type CtRecordIdentity = (String, String);

const CT_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const CT_RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";
const CT_WML_DOCUMENT_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const WML_MAIN_CONTENT_TYPES: &[&str] = &[
    CT_WML_DOCUMENT_MAIN,
    "application/vnd.ms-word.document.macroEnabled.main+xml",
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml",
    "application/vnd.ms-word.template.macroEnabledTemplate.main+xml",
    "application/vnd.ms-word.template.macroEnabled.main+xml",
];
const REL_IMAGE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
pub(crate) const REL_OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
pub(crate) const REL_OFFICE_DOCUMENT_STRICT: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
pub(crate) const DEFAULT_MAIN_DOCUMENT_PATH: &str = "word/document.xml";
const XML_DECL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#;
const CONTENT_TYPES: &str = "[Content_Types].xml";

/// Largest accepted decompressed size for a single part (zip-bomb guard).
const MAX_PART: u64 = DEFAULT_MAX_PART_BYTES;
/// Namespace bindings accepted on one OPC metadata element. This mirrors quick-xml's
/// conservative default explicitly so the untrusted-input memory bound cannot drift.
const MAX_NAMESPACE_DECLARATIONS_PER_ELEMENT: usize = 256;
/// Maximum number of simultaneously open elements in an OPC metadata XML part.
/// Keep this explicit while using quick-xml 0.41, whose reader does not enforce a
/// nesting limit, so hostile metadata cannot grow its namespace stack without bound.
const MAX_OPC_XML_DEPTH: usize = 128;

// Test-lowerable copy of the per-part budget for the WRITE-side checks (to_zip /
// add_image_png), so oversize handling is testable without a 64 MiB fixture. `from_zip`
// always uses the const, so opening a normal doc is never affected by the seam.
#[cfg(test)]
thread_local! {
    static TEST_MAX_PART: std::cell::Cell<u64> = const { std::cell::Cell::new(MAX_PART) };
}
/// Lower the write-side per-part budget for the current test thread.
#[cfg(test)]
pub(crate) fn set_test_max_part(n: u64) {
    TEST_MAX_PART.with(|c| c.set(n));
}
/// Restore the write-side per-part budget to the production value.
#[cfg(test)]
pub(crate) fn reset_test_max_part() {
    TEST_MAX_PART.with(|c| c.set(MAX_PART));
}
/// The effective write-side per-part budget (`MAX_PART`, or the test override).
pub(crate) fn max_part() -> u64 {
    #[cfg(test)]
    {
        TEST_MAX_PART.with(|c| c.get())
    }
    #[cfg(not(test))]
    {
        MAX_PART
    }
}
/// Whole-archive decompressed budget across all parts.
const MAX_TOTAL: u64 = DEFAULT_MAX_DECOMPRESSED_BYTES;
/// Max ZIP entries (files + directories) — bounds memory/CPU on a many-tiny-entry
/// archive that stays under the byte budgets.
const MAX_ENTRIES: usize = DEFAULT_MAX_ARCHIVE_ENTRIES;

// Test-lowerable copy of the entry cap, so the open/save entry-count boundary is testable
// without a 65k-entry fixture. Production always uses the const.
#[cfg(test)]
thread_local! {
    static TEST_MAX_ENTRIES: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_ENTRIES) };
}
/// Set the entry cap for the current test thread.
#[cfg(test)]
pub(crate) fn set_test_max_entries(n: usize) {
    TEST_MAX_ENTRIES.with(|c| c.set(n));
}
/// Restore the entry cap to the production value.
#[cfg(test)]
pub(crate) fn reset_test_max_entries() {
    TEST_MAX_ENTRIES.with(|c| c.set(MAX_ENTRIES));
}
pub(crate) fn max_entries() -> usize {
    #[cfg(test)]
    {
        TEST_MAX_ENTRIES.with(|c| c.get())
    }
    #[cfg(not(test))]
    {
        MAX_ENTRIES
    }
}
/// Max part-name length.
pub(crate) const MAX_NAME_LEN: usize = 4096;
/// Max parsed records from one OPC metadata part — a single size-capped
/// `[Content_Types].xml` / `.rels` could otherwise pack millions of tiny
/// `Default`/`Override`/`Relationship` elements, amplifying into large heap use.
const MAX_META_RECORDS: usize = 1 << 16;

// Test-lowerable copy of the metadata-record cap, so the over-cap path is exercised on
// a tiny fixture rather than a 65k-element one. Production always uses the const.
#[cfg(test)]
thread_local! {
    static TEST_MAX_META: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_META_RECORDS) };
}

/// Set the metadata-record cap for the current test thread.
#[cfg(test)]
pub(crate) fn set_test_max_meta(n: usize) {
    TEST_MAX_META.with(|c| c.set(n));
}

fn max_meta_records() -> usize {
    #[cfg(test)]
    {
        TEST_MAX_META.with(|c| c.get())
    }
    #[cfg(not(test))]
    {
        MAX_META_RECORDS
    }
}

/// One relationship entry of a `_rels/*.rels` part.
#[derive(Debug, Clone)]
pub(crate) struct Rel {
    /// Relationship id, referenced from a part body (`r:id`, `r:embed`).
    pub id: String,
    /// Relationship type URI.
    pub rel_type: String,
    /// Target part path (relative to the source part) or external URL.
    pub target: String,
    /// `true` ⇒ `TargetMode="External"` (hyperlinks); `false` ⇒ internal part.
    pub external: bool,
}

#[derive(Debug, Clone)]
struct CtDefault {
    extension: String,
    content_type: String,
}

impl CtDefault {
    fn new(extension: impl Into<String>, content_type: impl Into<String>) -> Self {
        Self {
            extension: extension.into(),
            content_type: content_type.into(),
        }
    }
}

#[derive(Debug, Clone)]
struct CtOverride {
    part_name: String,
    content_type: String,
}

impl CtOverride {
    fn new(part_name: impl Into<String>, content_type: impl Into<String>) -> Self {
        Self {
            part_name: part_name.into(),
            content_type: content_type.into(),
        }
    }
}

/// Parsed `[Content_Types].xml`: extension defaults + per-part overrides.
#[derive(Debug, Default, Clone)]
struct ContentTypes {
    defaults: Vec<CtDefault>,
    overrides: Vec<CtOverride>,
    /// `true` when the mandatory `rels` Default was absent from the serialized
    /// `[Content_Types].xml` and injected into this view. Such a package must regenerate
    /// `[Content_Types].xml` whenever an edit (re)writes a `.rels` part, so the injected
    /// default reaches disk and the relationship part is typed (see [`Package::regen_rels`]).
    rels_default_injected: bool,
}

impl ContentTypes {
    /// Whether a part (path without leading `/`) has a resolvable content type — a
    /// per-part `<Override>` or an extension `<Default>`.
    fn resolves(&self, part: &str) -> bool {
        let pn = format!("/{part}");
        if self
            .overrides
            .iter()
            .any(|o| o.part_name.eq_ignore_ascii_case(&pn))
        {
            return true;
        }
        match part.rsplit_once('.') {
            Some((_, ext)) => self
                .defaults
                .iter()
                .any(|d| d.extension.eq_ignore_ascii_case(ext)),
            None => false,
        }
    }

    fn resolved_content_type(&self, part: &str) -> Option<&str> {
        let pn = format!("/{part}");
        if let Some(o) = self
            .overrides
            .iter()
            .find(|o| o.part_name.eq_ignore_ascii_case(&pn))
        {
            return Some(o.content_type.as_str());
        }
        match part.rsplit_once('.') {
            Some((_, ext)) => self
                .defaults
                .iter()
                .find(|d| d.extension.eq_ignore_ascii_case(ext))
                .map(|d| d.content_type.as_str()),
            None => None,
        }
    }

    fn resolves_as(&self, part: &str, content_type: &str) -> bool {
        self.resolved_content_type(part) == Some(content_type)
    }

    fn is_image_part(&self, part: &str) -> bool {
        let is_image_ct = |ct: &str| {
            ct.trim()
                .get(..6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case("image/"))
        };
        let pn = format!("/{part}");
        if let Some(o) = self
            .overrides
            .iter()
            .find(|o| o.part_name.eq_ignore_ascii_case(&pn))
        {
            return is_image_ct(&o.content_type);
        }
        match part.rsplit_once('.') {
            Some((_, ext)) => self
                .defaults
                .iter()
                .any(|d| d.extension.eq_ignore_ascii_case(ext) && is_image_ct(&d.content_type)),
            None => false,
        }
    }
}

/// Outcome of loading a part's raw bytes from a [`Package`].
pub(crate) enum PartLoad<'a> {
    Bytes(&'a [u8]),
    Missing,
    ReadError(&'a str),
    LimitError(&'a str),
}

#[derive(Clone)]
enum DeferredLoadError {
    Read(String),
    Limit(String),
}

#[derive(Clone)]
enum DeferredLoaded {
    StoredOk,
    Inflated(Vec<u8>),
    Err(DeferredLoadError),
}

#[derive(Clone)]
struct DeferredZipPart {
    archive: Arc<[u8]>,
    name: String,
    data_start: usize,
    compressed_size: usize,
    uncompressed_size: u64,
    expected_crc32: u32,
    deflated: bool,
    max_part_limit: u64,
    max_total_limit: u64,
    decompressed_total: Arc<AtomicU64>,
    had_load_error: Arc<AtomicBool>,
    loaded: Arc<OnceLock<DeferredLoaded>>,
}

impl DeferredZipPart {
    fn load(&self) -> &DeferredLoaded {
        self.loaded.get_or_init(|| self.load_uncached())
    }

    fn load_uncached(&self) -> DeferredLoaded {
        let Some(end) = self.data_start.checked_add(self.compressed_size) else {
            self.had_load_error.store(true, Ordering::Relaxed);
            return DeferredLoaded::Err(DeferredLoadError::Read("truncated zip entry".into()));
        };
        let Some(raw_slice) = self.archive.get(self.data_start..end) else {
            self.had_load_error.store(true, Ordering::Relaxed);
            return DeferredLoaded::Err(DeferredLoadError::Read("truncated zip entry".into()));
        };
        if self.uncompressed_size > self.max_part_limit {
            return DeferredLoaded::Err(DeferredLoadError::Limit(format!(
                "cannot read {}: too large: {} bytes uncompressed, limit {}",
                self.name, self.uncompressed_size, self.max_part_limit
            )));
        }
        let used_before = self.decompressed_total.load(Ordering::Relaxed);
        let remaining = self.max_total_limit.saturating_sub(used_before);
        if !self.deflated {
            let len = raw_slice.len() as u64;
            let next_total = self
                .decompressed_total
                .fetch_add(len, Ordering::Relaxed)
                .saturating_add(len);
            if len > self.max_part_limit {
                return DeferredLoaded::Err(DeferredLoadError::Limit(format!(
                    "cannot read {}: too large: {} bytes uncompressed, limit {}",
                    self.name, len, self.max_part_limit
                )));
            }
            if next_total > self.max_total_limit {
                return DeferredLoaded::Err(DeferredLoadError::Limit(format!(
                    "decompressed package bytes exceed limit ({} bytes)",
                    self.max_total_limit
                )));
            }
            if len != self.uncompressed_size {
                self.had_load_error.store(true, Ordering::Relaxed);
                return DeferredLoaded::Err(DeferredLoadError::Read(
                    "declared uncompressed size mismatch".into(),
                ));
            }
            let mut crc = flate2::Crc::new();
            crc.update(raw_slice);
            if crc.sum() != self.expected_crc32 {
                self.had_load_error.store(true, Ordering::Relaxed);
                return DeferredLoaded::Err(DeferredLoadError::Read("invalid checksum".into()));
            }
            return DeferredLoaded::StoredOk;
        }

        let read_cap = self.max_part_limit.min(remaining).saturating_add(1);
        let mut buf = Vec::with_capacity(safe_zip_capacity_hint(
            self.uncompressed_size,
            self.compressed_size as u64,
            read_cap,
        ));
        let mut decoder = flate2::read::DeflateDecoder::new(raw_slice);
        let read_result = decoder.by_ref().take(read_cap).read_to_end(&mut buf);
        let inflated_len = buf.len() as u64;
        let next_total = self
            .decompressed_total
            .fetch_add(inflated_len, Ordering::Relaxed)
            .saturating_add(inflated_len);
        if inflated_len > self.max_part_limit {
            return DeferredLoaded::Err(DeferredLoadError::Limit(format!(
                "cannot read {}: too large: {} bytes uncompressed, limit {}",
                self.name, inflated_len, self.max_part_limit
            )));
        }
        if next_total > self.max_total_limit {
            return DeferredLoaded::Err(DeferredLoadError::Limit(format!(
                "decompressed package bytes exceed limit ({} bytes)",
                self.max_total_limit
            )));
        }
        if let Err(err) = read_result {
            self.had_load_error.store(true, Ordering::Relaxed);
            return DeferredLoaded::Err(DeferredLoadError::Read(err.to_string()));
        }
        if inflated_len != self.uncompressed_size {
            self.had_load_error.store(true, Ordering::Relaxed);
            return DeferredLoaded::Err(DeferredLoadError::Read(
                "declared uncompressed size mismatch".into(),
            ));
        }
        let mut crc = flate2::Crc::new();
        crc.update(&buf);
        if crc.sum() != self.expected_crc32 {
            self.had_load_error.store(true, Ordering::Relaxed);
            return DeferredLoaded::Err(DeferredLoadError::Read("invalid checksum".into()));
        }
        DeferredLoaded::Inflated(buf)
    }

    fn bytes_result(&self) -> std::result::Result<&[u8], &DeferredLoadError> {
        match self.load() {
            DeferredLoaded::StoredOk => {
                let end = self.data_start.saturating_add(self.compressed_size);
                Ok(&self.archive[self.data_start..end])
            }
            DeferredLoaded::Inflated(b) => Ok(b.as_slice()),
            DeferredLoaded::Err(e) => Err(e),
        }
    }
}

/// A part's content: raw bytes by default, deferred ZIP payload until first read,
/// or a parsed [`XmlTree`] once it has been promoted for editing. **Lazy promotion**
/// is the byte-stability win — only a part actually edited is parsed and re-serialized;
/// every untouched part stays raw/deferred and round-trips byte-for-byte.
#[derive(Clone)]
enum Part {
    Raw(Vec<u8>),
    Deferred(DeferredZipPart),
    Xml(XmlTree),
}

impl Part {
    /// The part's serialized bytes — borrowed for `Raw`, lazily loaded for `Deferred`,
    /// re-serialized for `Xml`.
    fn try_bytes(&self) -> Result<Cow<'_, [u8]>> {
        match self {
            Part::Raw(b) => Ok(Cow::Borrowed(b)),
            Part::Deferred(d) => match d.bytes_result() {
                Ok(b) => Ok(Cow::Borrowed(b)),
                Err(DeferredLoadError::Limit(msg)) => Err(Error::Docx(msg.clone())),
                Err(DeferredLoadError::Read(msg)) => {
                    Err(Error::Docx(format!("cannot read {}: {msg}", d.name)))
                }
            },
            Part::Xml(t) => Ok(Cow::Owned(t.serialize())),
        }
    }
}

/// A retained OPC package: every part as raw bytes (source of truth) plus parsed
/// content-type and relationship views.
#[derive(Clone)]
pub(crate) struct Package {
    /// Part names in original ZIP order, for deterministic re-emit. Includes
    /// `[Content_Types].xml` and `_rels/*.rels`.
    order: Vec<String>,
    /// part name (no leading `/`) → content (raw bytes, or a parsed tree once
    /// promoted for editing). The authoritative store.
    parts: HashMap<String, Part>,
    /// Parsed view of `[Content_Types].xml` (regenerated into `parts` when edited).
    ctypes: ContentTypes,
    /// Parsed view of every `_rels/*.rels` part, keyed by the rels-part path.
    rels: HashMap<String, Vec<Rel>>,
    /// Next relationship-id ordinal, seeded above all existing `rId`s. `u64` so that
    /// seeding past a hostile `rId4294967295` still yields a fresh, non-colliding id.
    rid_next: u64,
    /// Content parts we added/replaced this session. Only these are content-type
    /// validated on `to_zip` — an original (passthrough) part keeps its own typing,
    /// even if the source package is itself non-conformant (e.g. an extensionless
    /// extra entry), so editing never *rejects* a file it could otherwise preserve.
    touched: HashSet<String>,
    /// `false` if `from_zip` skipped any unreadable/unopenable central-directory entry
    /// or omitted image parts via `skip_image_bytes`, i.e. not every advertised part was
    /// retained. The package then can't honor the preservation guarantee, so
    /// `Document::save` refuses it (read still works).
    complete: bool,
    /// `true` when `complete` is `false` because [`DocumentLimits::skip_image_bytes`]
    /// intentionally skipped image parts on open.
    skipped_media: bool,
    /// `true` if a metadata part (`[Content_Types].xml` / a `.rels`) failed to parse
    /// cleanly. Read + no-op save still work (raw bytes preserved), but the editor refuses
    /// to *regenerate* metadata from the resulting partial view — so an edit can never
    /// silently rewrite malformed metadata lossily.
    meta_lossy: bool,
    /// `true` when the serialized `[Content_Types].xml` lacked the mandatory `rels` Default
    /// and it was injected into [`Package::ctypes`]. An edit that (re)writes a `.rels` part
    /// then forces `[Content_Types].xml` regeneration so the injected default is serialized
    /// (otherwise the new `.rels` would be untyped). No effect on read or no-op save.
    ct_rels_injected: bool,
    /// Lowercased part name → decompression/open error message for central-directory
    /// entries that failed to read during `from_zip_with_limits` (within byte budgets).
    /// Preserved so the `.docx` reader emits the exact same error/`UnreadablePart`
    /// diagnostic without opening the ZIP a second time.
    read_errors: HashMap<String, String>,
    /// Lowercased part names intentionally skipped because `skip_image_bytes` was set.
    skipped_parts_ci: HashSet<String>,
    /// Total decompressed bytes read across all entries (eager + lazily loaded).
    decompressed_total: Arc<AtomicU64>,
    /// Set if any lazily loaded deferred entry failed decompression or CRC verification.
    had_load_error: Arc<AtomicBool>,
}

impl Package {
    /// An empty package used only as a non-panicking fallback if the bundled
    /// blank template cannot be opened.
    pub(crate) fn empty() -> Self {
        Self {
            order: Vec::new(),
            parts: HashMap::new(),
            ctypes: ContentTypes::default(),
            rels: HashMap::new(),
            rid_next: 1,
            touched: HashSet::new(),
            complete: false,
            skipped_media: false,
            meta_lossy: false,
            ct_rels_injected: false,
            read_errors: HashMap::new(),
            skipped_parts_ci: HashSet::new(),
            decompressed_total: Arc::new(AtomicU64::new(0)),
            had_load_error: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Whether every advertised part was retained on open (see [`Package::complete`]).
    pub(crate) fn is_complete(&self) -> bool {
        self.complete && !self.had_load_error.load(Ordering::Relaxed)
    }

    /// Verify that every retained deferred ZIP entry inflates cleanly with valid
    /// size, CRC32, and byte budgets. Called by edit capability checks and edit
    /// preflights so corrupt deferred entries are reported as incomplete before
    /// staging an edit, while [`crate::Document::open`] stays lazy.
    pub(crate) fn verify_deferred_parts_complete(&self) -> bool {
        if !self.is_complete() {
            return false;
        }
        for part in self.parts.values() {
            if let Part::Deferred(d) = part {
                if d.bytes_result().is_err() {
                    return false;
                }
            }
        }
        self.is_complete()
    }

    /// Whether image parts were intentionally skipped via `skip_image_bytes`.
    pub(crate) fn skipped_image_bytes(&self) -> bool {
        self.skipped_media
    }

    /// Whether any OPC metadata part parsed lossily (see [`Package::meta_lossy`]).
    pub(crate) fn is_meta_lossy(&self) -> bool {
        self.meta_lossy
    }
}

impl Package {
    /// Parse a `.docx`/OPC ZIP into a retained package using crate defaults.
    #[cfg(test)]
    pub(crate) fn from_zip(bytes: &[u8]) -> Result<Package> {
        Self::from_zip_with_limits(bytes, &DocumentLimits::for_default_open())
    }

    /// Parse a `.docx`/OPC ZIP into a retained package under caller-specified limits.
    /// Every entry is kept as raw bytes (unless [`DocumentLimits::skip_image_bytes`]
    /// skips `word/media/*`); `[Content_Types].xml` and `*.rels` are additionally parsed
    /// into views.
    pub(crate) fn from_zip_with_limits(bytes: &[u8], limits: &DocumentLimits) -> Result<Package> {
        let entry_cap = limits.max_archive_entries;
        let max_part_limit = limits.max_part_bytes;
        let max_total_limit = limits.max_decompressed_bytes;
        check_zip_entry_budget_with_limit(bytes, entry_cap)?;
        let mut zip = ZipArchive::new(std::io::Cursor::new(bytes))
            .map_err(|e| Error::Docx(format!("not a valid OPC (zip) package: {e}")))?;
        if zip.len() > entry_cap {
            return Err(Error::Docx(format!(
                "package has too many entries ({} > {entry_cap})",
                zip.len()
            )));
        }
        validate_zip_compression(&mut zip)?;
        let mut order = Vec::new();
        let mut seen: HashSet<String> = HashSet::new(); // O(1) dedup (vs order.contains)
        let mut seen_ci: HashSet<String> = HashSet::new();
        let mut parts: HashMap<String, Part> = HashMap::new();
        let mut total: u64 = 0;
        let mut meta_lossy = false;
        // Cleared if any central-directory entry can't be opened/read (or was skipped
        // by `skip_image_bytes`). The OPEN path stays lenient, but a package missing a
        // part it advertised is NOT fully retained — `Document::save` refuses it so it
        // can never silently drop the part.
        let mut complete = true;
        let mut skipped_media = false;
        let mut read_errors: HashMap<String, String> = HashMap::new();
        let mut skipped_parts_ci: HashSet<String> = HashSet::new();
        let mut failed_preloaded: HashSet<usize> = HashSet::new();

        // When `skip_image_bytes` is enabled, pre-read only `[Content_Types].xml` and
        // `*.rels` so image parts at arbitrary OPC paths (identified by relationship
        // type or image/* content type, not only `word/media/`) are skipped before
        // decompression. Each pre-read entry is reused below so it is never read twice.
        let mut preloaded: HashMap<usize, (String, Vec<u8>)> = HashMap::new();
        let mut pre_ctypes: Option<ContentTypes> = None;
        let mut image_targets_ci: HashSet<String> = HashSet::new();
        let mut protected_targets_ci: HashSet<String> = HashSet::new();
        if limits.skip_image_bytes {
            protected_targets_ci.insert(DEFAULT_MAIN_DOCUMENT_PATH.to_string());
            for i in 0..zip.len() {
                let is_meta = matches!(
                    zip.name_for_index(i),
                    Some(Ok(raw_name)) if raw_name == CONTENT_TYPES || is_rels(&raw_name)
                );
                if !is_meta {
                    continue;
                }
                let mut open_err: Option<String> = None;
                let preload_entry = match zip.by_index(i) {
                    Ok(mut f) => {
                        let name = match f.name() {
                            Ok(name) => name.into_owned(),
                            Err(_) => {
                                complete = false;
                                failed_preloaded.insert(i);
                                continue;
                            }
                        };
                        if name.len() > MAX_NAME_LEN {
                            return Err(Error::Docx("part name too long".into()));
                        }
                        if !f.is_file() {
                            continue;
                        }
                        match read_zip_entry_bounded(
                            &mut f,
                            &name,
                            max_part_limit,
                            max_total_limit,
                            &mut total,
                        )? {
                            Ok(buf) => Some((name, buf)),
                            Err(reason) => {
                                complete = false;
                                failed_preloaded.insert(i);
                                read_errors
                                    .entry(name.to_ascii_lowercase())
                                    .or_insert(reason);
                                None
                            }
                        }
                    }
                    Err(err) => {
                        open_err = Some(err.to_string());
                        None
                    }
                };
                if let Some(reason) = open_err {
                    complete = false;
                    failed_preloaded.insert(i);
                    if let Some(Ok(raw_name)) = zip.name_for_index(i) {
                        read_errors
                            .entry(raw_name.to_ascii_lowercase())
                            .or_insert(reason);
                    }
                    continue;
                }
                let Some((name, buf)) = preload_entry else {
                    continue;
                };
                if name == CONTENT_TYPES {
                    check_xml_general_refs(&buf, limits.max_xml_general_refs)
                        .map_err(|reason| Error::Docx(format!("{CONTENT_TYPES}: {reason}")))?;
                    if let Ok(ct) =
                        parse_content_types_with_ref_limit(&buf, limits.max_xml_general_refs)
                    {
                        pre_ctypes = Some(ct);
                    }
                } else if is_rels(&name) {
                    check_xml_general_refs(&buf, limits.max_xml_general_refs)
                        .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
                    if let (Some(source_part), Ok(entries)) = (
                        source_part_of_rels_path(&name),
                        parse_rels_with_ref_limit(&buf, limits.max_xml_general_refs),
                    ) {
                        for rel in entries {
                            if !rel.external {
                                let target = resolve_rel_target(
                                    &source_part,
                                    rel_target_part_path(&rel.target),
                                );
                                let target_ci = target.to_ascii_lowercase();
                                if rel.rel_type == REL_IMAGE {
                                    image_targets_ci.insert(target_ci);
                                } else {
                                    protected_targets_ci.insert(target_ci);
                                }
                            }
                        }
                    }
                }
                preloaded.insert(i, (name, buf));
            }
        }

        let should_skip_image = |name: &str| {
            if !limits.skip_image_bytes || name.ends_with('/') {
                return false;
            }
            let lower = name.to_ascii_lowercase();
            // Never skip XML/relationship parts or any non-image OOXML relationship target
            // (including the main document part) even if a non-standard REL_IMAGE points at it.
            if lower.ends_with(".xml")
                || lower.ends_with(".rels")
                || protected_targets_ci.contains(&lower)
            {
                return false;
            }
            image_targets_ci.contains(&lower)
                || pre_ctypes.as_ref().is_some_and(|ct| ct.is_image_part(name))
                || is_media_part_path(name)
        };

        let decompressed_total = Arc::new(AtomicU64::new(0));
        let had_load_error = Arc::new(AtomicBool::new(false));
        let mut archive_arc: Option<Arc<[u8]>> = None;
        let mut declared_total: u64 = total;
        let mut eager_mode = false;
        let mut deferred_keys: Vec<String> = Vec::new();

        for i in 0..zip.len() {
            if failed_preloaded.contains(&i) {
                continue;
            }
            if let Some((name, buf)) = preloaded.remove(&i) {
                if !seen.insert(name.clone()) {
                    continue;
                }
                if !seen_ci.insert(name.to_ascii_lowercase()) {
                    meta_lossy = true;
                }
                order.push(name.clone());
                parts.insert(name, Part::Raw(buf));
                continue;
            }
            if limits.skip_image_bytes {
                if let Some(Ok(raw_name)) = zip.name_for_index(i) {
                    if should_skip_image(&raw_name) {
                        skipped_media = true;
                        complete = false;
                        skipped_parts_ci.insert(raw_name.to_ascii_lowercase());
                        continue;
                    }
                }
            }

            // Fast path: defer decompression of non-metadata entries when their
            // cumulative declared uncompressed size fits within `max_total_limit`.
            // Metadata (`[Content_Types].xml`, `*.rels`) is always read eagerly because
            // it is parsed immediately below. If cumulative declared sizes ever exceed
            // `max_total_limit`, materialize deferred entries and switch to eager mode
            // so forged-size and bad-CRC budget limits behave identically.
            let mut deferred_part: Option<(String, Part)> = None;
            let mut handled = false;
            if !eager_mode {
                if let Ok(raw) = zip.by_index_raw(i) {
                    if !raw.encrypted() {
                        let name = match raw.name() {
                            Ok(name) => name.into_owned(),
                            Err(_) => {
                                complete = false;
                                continue;
                            }
                        };
                        if name.len() > MAX_NAME_LEN {
                            return Err(Error::Docx("part name too long".into()));
                        }
                        if name.ends_with('/') {
                            if seen.insert(name.clone()) {
                                order.push(name);
                            }
                            continue;
                        }
                        if !raw.is_file() {
                            continue;
                        }
                        if should_skip_image(&name) {
                            skipped_media = true;
                            complete = false;
                            skipped_parts_ci.insert(name.to_ascii_lowercase());
                            continue;
                        }
                        let is_meta = name == CONTENT_TYPES || is_rels(&name);
                        let uncompressed_size = raw.size();
                        if uncompressed_size > max_part_limit {
                            return Err(Error::Docx(format!(
                                "cannot read {name}: too large: {uncompressed_size} bytes uncompressed, limit {max_part_limit}"
                            )));
                        }
                        let data_start = raw.data_start().and_then(|s| usize::try_from(s).ok());
                        let compressed_size = usize::try_from(raw.compressed_size()).ok();
                        let in_bounds = match (data_start, compressed_size) {
                            (Some(s), Some(c)) => {
                                s.checked_add(c).is_some_and(|e| e <= bytes.len())
                            }
                            _ => false,
                        };
                        if !is_meta && in_bounds {
                            if declared_total.saturating_add(uncompressed_size) <= max_total_limit {
                                declared_total = declared_total.saturating_add(uncompressed_size);
                                let Some(s) = data_start else {
                                    continue;
                                };
                                let Some(c) = compressed_size else {
                                    continue;
                                };
                                let expected_crc32 = raw.crc32();
                                let deflated =
                                    matches!(raw.compression(), zip::CompressionMethod::Deflated);
                                drop(raw);
                                if !seen.insert(name.clone()) {
                                    continue;
                                }
                                if !seen_ci.insert(name.to_ascii_lowercase()) {
                                    meta_lossy = true;
                                }
                                let archive =
                                    Arc::clone(archive_arc.get_or_insert_with(|| Arc::from(bytes)));
                                deferred_keys.push(name.clone());
                                deferred_part = Some((
                                    name.clone(),
                                    Part::Deferred(DeferredZipPart {
                                        archive,
                                        name,
                                        data_start: s,
                                        compressed_size: c,
                                        uncompressed_size,
                                        expected_crc32,
                                        deflated,
                                        max_part_limit,
                                        max_total_limit,
                                        decompressed_total: Arc::clone(&decompressed_total),
                                        had_load_error: Arc::clone(&had_load_error),
                                        loaded: Arc::new(OnceLock::new()),
                                    }),
                                ));
                                handled = true;
                            } else {
                                // Cumulative declared size exceeds `max_total_limit`: switch
                                // to eager decompression and charge all deferred parts first
                                // so actual decompressed bytes (including bad-CRC reads and
                                // forged headers) are enforced identically.
                                drop(raw);
                                eager_mode = true;
                                decompressed_total.store(total, Ordering::Relaxed);
                                for key in deferred_keys.drain(..) {
                                    let Some(part) = parts.remove(&key) else {
                                        continue;
                                    };
                                    match part {
                                        Part::Deferred(d) => match d.load() {
                                            DeferredLoaded::StoredOk => {
                                                let end =
                                                    d.data_start.saturating_add(d.compressed_size);
                                                let raw_vec = d.archive[d.data_start..end].to_vec();
                                                parts.insert(key, Part::Raw(raw_vec));
                                            }
                                            DeferredLoaded::Inflated(buf) => {
                                                parts.insert(key, Part::Raw(buf.clone()));
                                            }
                                            DeferredLoaded::Err(DeferredLoadError::Limit(msg)) => {
                                                return Err(Error::Docx(msg.clone()));
                                            }
                                            DeferredLoaded::Err(DeferredLoadError::Read(
                                                reason,
                                            )) => {
                                                complete = false;
                                                read_errors
                                                    .entry(key.to_ascii_lowercase())
                                                    .or_insert_with(|| reason.clone());
                                            }
                                        },
                                        other => {
                                            parts.insert(key, other);
                                        }
                                    }
                                }
                                total = decompressed_total.load(Ordering::Relaxed);
                            }
                        }
                    }
                }
            }
            if handled {
                if let Some((name, part)) = deferred_part {
                    order.push(name.clone());
                    parts.insert(name, part);
                }
                continue;
            }

            let mut open_err: Option<String> = None;
            let entry_read = match zip.by_index(i) {
                Ok(mut f) => {
                    // zip 9 decodes entry names lazily and can fail; an unreadable name
                    // means the part cannot be retained, so the package is not complete.
                    let name = match f.name() {
                        Ok(name) => name.into_owned(),
                        Err(_) => {
                            complete = false;
                            continue;
                        }
                    };
                    if name.len() > MAX_NAME_LEN {
                        return Err(Error::Docx("part name too long".into()));
                    }
                    // Preserve directory entries (names only; they carry no content) so the
                    // round-trip keeps them. Deduped via the seen-set, not an O(n^2) scan.
                    if name.ends_with('/') {
                        if seen.insert(name.clone()) {
                            order.push(name);
                        }
                        continue;
                    }
                    if !f.is_file() {
                        continue;
                    }
                    if should_skip_image(&name) {
                        skipped_media = true;
                        complete = false;
                        skipped_parts_ci.insert(name.to_ascii_lowercase());
                        continue;
                    }
                    let before_total = total;
                    match read_zip_entry_bounded(
                        &mut f,
                        &name,
                        max_part_limit,
                        max_total_limit,
                        &mut total,
                    )? {
                        Ok(buf) => {
                            declared_total =
                                declared_total.saturating_add(total.saturating_sub(before_total));
                            Some((name, buf))
                        }
                        Err(reason) => {
                            declared_total =
                                declared_total.saturating_add(total.saturating_sub(before_total));
                            complete = false; // unreadable entry: skip (lenient read; save() refuses)
                            read_errors
                                .entry(name.to_ascii_lowercase())
                                .or_insert(reason);
                            None
                        }
                    }
                }
                Err(err) => {
                    open_err = Some(err.to_string());
                    None
                }
            };
            if let Some(reason) = open_err {
                complete = false;
                if let Some(Ok(raw_name)) = zip.name_for_index(i) {
                    read_errors
                        .entry(raw_name.to_ascii_lowercase())
                        .or_insert(reason);
                }
                continue;
            }
            let Some((name, buf)) = entry_read else {
                continue;
            };
            // Duplicate part names are invalid OPC. The ZIP reader already collapses them
            // to one entry per name; this `seen` guard keeps our `order`/`parts` in lock
            // step (one slot per name) so re-emit is deterministic and single.
            if !seen.insert(name.clone()) {
                continue;
            }
            if !seen_ci.insert(name.to_ascii_lowercase()) {
                meta_lossy = true;
            }
            order.push(name.clone());
            parts.insert(name, Part::Raw(buf));
        }
        decompressed_total.store(total, Ordering::Relaxed);

        // Parse the metadata VIEWS leniently: `Document::open` is also the reader, so a
        // malformed `[Content_Types].xml` / unrelated `.rels` must NOT fail open — the raw
        // bytes are still retained and a no-op save preserves them. Exceeding
        // `max_xml_general_refs` IS a caller policy limit and propagates as an error.
        let ctypes = match parts.get(CONTENT_TYPES) {
            Some(p) => {
                let raw = p.try_bytes()?;
                check_xml_general_refs(raw.as_ref(), limits.max_xml_general_refs)
                    .map_err(|reason| Error::Docx(format!("{CONTENT_TYPES}: {reason}")))?;
                match parse_content_types_with_ref_limit(raw.as_ref(), limits.max_xml_general_refs)
                {
                    Ok(c) => c,
                    Err(_) => {
                        meta_lossy = true;
                        ContentTypes {
                            defaults: vec![CtDefault::new("rels", CT_RELS)],
                            overrides: Vec::new(),
                            rels_default_injected: false,
                        }
                    }
                }
            }
            // No `[Content_Types].xml` at all — the package is non-conformant. Read +
            // no-op save still work, but mark it `meta_lossy` so the editor refuses: a
            // regenerated `[Content_Types].xml` built from this empty view would type only
            // the parts the edit touched and leave referenced parts (styles, numbering, …)
            // untyped, producing a file Word rejects. Seed the `rels` Default regardless.
            None => {
                meta_lossy = true;
                ContentTypes {
                    defaults: vec![CtDefault::new("rels", CT_RELS)],
                    overrides: Vec::new(),
                    rels_default_injected: false,
                }
            }
        };
        let ct_rels_injected = ctypes.rels_default_injected;
        let mut rels: HashMap<String, Vec<Rel>> = HashMap::new();
        for name in &order {
            if is_rels(name) {
                if let Some(p) = parts.get(name) {
                    let raw = p.try_bytes()?;
                    check_xml_general_refs(raw.as_ref(), limits.max_xml_general_refs)
                        .map_err(|reason| Error::Docx(format!("{name}: {reason}")))?;
                    match parse_rels_with_ref_limit(raw.as_ref(), limits.max_xml_general_refs) {
                        Ok(r) => {
                            rels.insert(name.clone(), r);
                        }
                        Err(_) => meta_lossy = true, // raw bytes still preserved
                    }
                }
            }
        }
        let rid_next = rels
            .values()
            .flat_map(|v| v.iter())
            .filter_map(|r| r.id.strip_prefix("rId").and_then(|n| n.parse::<u64>().ok()))
            .max()
            .map(|m| m.saturating_add(1)) // alloc_rid scans for a free id, so a
            .unwrap_or(1); // saturated seed never yields a duplicate.

        Ok(Package {
            order,
            parts,
            ctypes,
            rels,
            rid_next,
            touched: HashSet::new(),
            complete,
            skipped_media,
            meta_lossy,
            ct_rels_injected,
            read_errors,
            skipped_parts_ci,
            decompressed_total,
            had_load_error,
        })
    }

    /// Re-emit the package to ZIP bytes, parts in original order. Untouched parts'
    /// **payloads** are written byte-for-byte; only parts replaced via
    /// [`Package::set_part`] (or regenerated `[Content_Types]`/`*.rels`) differ. The
    /// ZIP *container* metadata is normalized (fresh writer, default options), so the
    /// result is part-payload-stable, not a bit-exact copy of the input archive.
    pub(crate) fn to_zip(&self) -> Result<Vec<u8>> {
        let in_order = self.validate_write_metadata()?;
        let mut zw = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        // zip 9 records the build platform as the creating host (MS-DOS on Windows);
        // pin Unix so saved bytes match on every platform, as zip 2 always wrote.
        let opt = SimpleFileOptions::default().system(zip::System::Unix);
        let mut total = 0u64;
        self.visit_write_entries(&in_order, |name, bytes| match bytes {
            Some(bytes) => {
                validate_write_payload(name, bytes, &mut total)?;
                zw.start_file(name, opt)
                    .map_err(|e| Error::Docx(format!("zip start {name}: {e}")))?;
                zw.write_all(bytes)
                    .map_err(|e| Error::Docx(format!("zip write {name}: {e}")))
            }
            None => zw
                .add_directory(name, opt)
                .map_err(|e| Error::Docx(format!("zip dir {name}: {e}"))),
        })?;
        let cur = zw
            .finish()
            .map_err(|e| Error::Docx(format!("zip finish: {e}")))?;
        Ok(cur.into_inner())
    }

    /// Validate every deterministic condition required by [`Self::to_zip`] without
    /// allocating a ZIP archive. Preservation edits call this on their staged clone
    /// before making it authoritative.
    pub(crate) fn validate_for_save(&self) -> Result<()> {
        let in_order = self.validate_write_metadata()?;
        let mut total = 0u64;
        self.visit_write_entries(&in_order, |name, bytes| {
            if let Some(bytes) = bytes {
                validate_write_payload(name, bytes, &mut total)?;
            }
            Ok(())
        })
    }

    fn validate_write_metadata(&self) -> Result<HashSet<&String>> {
        // Every part WE added/replaced must be typed (an `<Override>` or matching
        // `<Default>`), or Word rejects the file — this catches an internal/caller
        // mistake before writing a broken package. Original passthrough parts are
        // trusted as-is, so editing never *rejects* a (possibly non-conformant) file
        // it could otherwise preserve byte-for-byte.
        // `[Content_Types].xml` types itself implicitly (OPC doesn't list it); directory
        // entries carry no content. Everything else WE touched — including regenerated
        // `.rels` parts (which must resolve via the `rels` Default) — must be typed.
        for name in &self.touched {
            if name.ends_with('/') || name == CONTENT_TYPES {
                continue;
            }
            if !self.has_part(name) {
                continue;
            }
            if !self.ctypes.resolves(name) {
                return Err(Error::Docx(format!(
                    "part {name} has no resolvable content type"
                )));
            }
        }
        let meta_cap = max_meta_records();
        if self.touched.contains(CONTENT_TYPES)
            && self
                .ctypes
                .defaults
                .len()
                .saturating_add(self.ctypes.overrides.len())
                > meta_cap
        {
            return Err(Error::Docx(
                "[Content_Types].xml has too many entries on save".into(),
            ));
        }
        for (rels_path, entries) in &self.rels {
            if self.touched.contains(rels_path) && entries.len() > meta_cap {
                return Err(Error::Docx(format!(
                    "{rels_path} has too many relationships on save"
                )));
            }
        }
        for (rels_path, entries) in &self.rels {
            if !self.touched.contains(rels_path) {
                continue;
            }
            let source_part = source_part_of_rels_path(rels_path).ok_or_else(|| {
                Error::Docx(format!(
                    "{rels_path} is not a valid relationships part path"
                ))
            })?;
            for rel in entries {
                if rel.external {
                    continue;
                }
                let target = resolve_rel_target(&source_part, rel_target_part_path(&rel.target));
                if !self.has_part(&target) {
                    return Err(Error::Docx(format!(
                        "{rels_path} relationship {} targets missing part {target}",
                        rel.id
                    )));
                }
            }
        }
        // Re-apply the same entry-count budget `from_zip` enforces, so an edit can't
        // produce a package with more entries than the crate will reopen. Count the parts
        // ACTUALLY emitted: every `order` entry (dirs + parts) plus only the parts added
        // after open (not already in `order`) — `order` and `parts` overlap, so a naive
        // `order.len() + parts.len()` would double-count existing parts.
        let in_order: HashSet<&String> = self.order.iter().collect();
        let added_after_open = self.parts.keys().filter(|k| !in_order.contains(k)).count();
        if self.order.len().saturating_add(added_after_open) > max_entries() {
            return Err(Error::Docx("package has too many entries on save".into()));
        }
        Ok(in_order)
    }

    fn visit_write_entries(
        &self,
        in_order: &HashSet<&String>,
        mut visit: impl FnMut(&str, Option<&[u8]>) -> Result<()>,
    ) -> Result<()> {
        for name in &self.order {
            if name.ends_with('/') {
                visit(name, None)?;
            } else if let Some(p) = self.parts.get(name) {
                let bytes = p.try_bytes()?;
                visit(name, Some(bytes.as_ref()))?;
            }
        }
        // Any part added after open (not in `order`) is appended deterministically.
        let mut extra: Vec<&String> = self
            .parts
            .keys()
            .filter(|k| !in_order.contains(k))
            .collect();
        extra.sort();
        for name in extra {
            if let Some(p) = self.parts.get(name) {
                let bytes = p.try_bytes()?;
                visit(name, Some(bytes.as_ref()))?;
            }
        }
        Ok(())
    }

    /// Serialized bytes of a part, if present (re-serializing a promoted tree).
    pub(crate) fn part(&self, name: &str) -> Option<Vec<u8>> {
        self.parts
            .get(name)
            .and_then(|p| p.try_bytes().ok().map(Cow::into_owned))
    }

    /// Zero-copy borrow of a still-`Raw` or lazily-loaded `Deferred` part's bytes
    /// (exact name match), distinguishing missing parts from read/limit errors.
    pub(crate) fn load_part(&self, name: &str) -> PartLoad<'_> {
        match self.parts.get(name) {
            Some(Part::Raw(b)) => PartLoad::Bytes(b.as_slice()),
            Some(Part::Deferred(d)) => match d.bytes_result() {
                Ok(b) => PartLoad::Bytes(b),
                Err(DeferredLoadError::Read(msg)) => PartLoad::ReadError(msg.as_str()),
                Err(DeferredLoadError::Limit(msg)) => PartLoad::LimitError(msg.as_str()),
            },
            _ => match self.read_error_ci(name) {
                Some(reason) => PartLoad::ReadError(reason),
                None => PartLoad::Missing,
            },
        }
    }

    /// Zero-copy borrow of a still-`Raw` or lazily-loaded `Deferred` part's bytes
    /// (exact match first, then deterministic ZIP-order ASCII case-insensitive match).
    pub(crate) fn load_part_ci(&self, name: &str) -> PartLoad<'_> {
        if self.parts.contains_key(name) {
            return self.load_part(name);
        }
        if let Some(actual) = self
            .order
            .iter()
            .find(|k| k.eq_ignore_ascii_case(name) && self.parts.contains_key(k.as_str()))
        {
            return self.load_part(actual);
        }
        match self.read_error_ci(name) {
            Some(reason) => PartLoad::ReadError(reason),
            None => PartLoad::Missing,
        }
    }

    /// Read/decompression failure reason recorded for `name` during `from_zip_with_limits`,
    /// if the entry existed in the central directory but could not be read cleanly.
    pub(crate) fn read_error_ci(&self, name: &str) -> Option<&str> {
        if self.read_errors.is_empty() {
            return None;
        }
        self.read_errors
            .get(&name.to_ascii_lowercase())
            .map(String::as_str)
    }

    /// Whether an entry exists in the package (either retained or skipped via
    /// `skip_image_bytes`), matched ASCII case-insensitively.
    pub(crate) fn has_entry_ci(&self, name: &str) -> bool {
        self.has_part(name)
            || (!self.skipped_parts_ci.is_empty()
                && self.skipped_parts_ci.contains(&name.to_ascii_lowercase()))
    }

    /// Whether an entry existed in the central directory (retained, skipped via
    /// `skip_image_bytes`, or failed to read).
    pub(crate) fn has_entry_or_error_ci(&self, name: &str) -> bool {
        self.has_entry_ci(name) || self.read_error_ci(name).is_some()
    }

    /// Total decompressed bytes read across the package so far (eager + lazily loaded).
    pub(crate) fn decompressed_bytes(&self) -> u64 {
        self.decompressed_total.load(Ordering::Relaxed)
    }

    /// Whether a part exists (no allocation, unlike [`Package::part`]).
    pub(crate) fn has_part(&self, name: &str) -> bool {
        self.parts.contains_key(name) || self.parts.keys().any(|p| p.eq_ignore_ascii_case(name))
    }

    /// Return the canonical stored part name matching `name` (exact match first,
    /// then deterministic ZIP-order ASCII case-insensitive match) without allocating.
    pub(crate) fn canonical_part_name_ref(&self, name: &str) -> Option<&str> {
        if let Some((k, _)) = self.parts.get_key_value(name) {
            return Some(k.as_str());
        }
        self.order
            .iter()
            .find(|p| p.eq_ignore_ascii_case(name) && self.parts.contains_key(p.as_str()))
            .map(String::as_str)
    }

    /// Return the canonical stored part name matching `name` (exact match first,
    /// then ASCII case-insensitive match).
    pub(crate) fn canonical_part_name(&self, name: &str) -> Option<String> {
        self.canonical_part_name_ref(name).map(str::to_owned)
    }

    /// Resolve the package's main WordprocessingML document part per ECMA-376 OPC:
    /// inspect `_rels/.rels` for an internal `officeDocument` relationship
    /// (Transitional or Strict OOXML), validate against path traversal, and fall
    /// back to `word/document.xml` when absent.
    pub(crate) fn main_document_path(&self) -> String {
        for rel in self.rels_for("") {
            if rel.external {
                continue;
            }
            if rel.rel_type == REL_OFFICE_DOCUMENT || rel.rel_type == REL_OFFICE_DOCUMENT_STRICT {
                if let Some(resolved) = resolve_rel_target_checked("", &rel.target) {
                    if let Some(canonical) = self.canonical_part_name(&resolved) {
                        return canonical;
                    }
                    return resolved;
                }
            }
        }
        self.canonical_part_name(DEFAULT_MAIN_DOCUMENT_PATH)
            .unwrap_or_else(|| DEFAULT_MAIN_DOCUMENT_PATH.to_string())
    }

    /// Remove one retained part and any matching content-type override.
    /// The part name remains in `touched` so edit diagnostics include a removed
    /// part, while write validation skips it because it is no longer emitted.
    fn remove_part(&mut self, name: &str) -> bool {
        let Some(actual) = self.canonical_part_name_ref(name).map(str::to_owned) else {
            return false;
        };
        self.parts.remove(&actual);
        self.order
            .retain(|part| !part.eq_ignore_ascii_case(&actual));
        self.touched.insert(actual.clone());

        let part_name = format!("/{actual}");
        let before = self.ctypes.overrides.len();
        self.ctypes
            .overrides
            .retain(|override_part| !override_part.part_name.eq_ignore_ascii_case(&part_name));
        if self.ctypes.overrides.len() != before {
            self.regen_content_types();
        }
        true
    }

    /// Whether the package declares exactly `content_type` for `part`, through
    /// either a matching Override or the part extension's Default.
    pub(crate) fn part_resolves_as(&self, part: &str, content_type: &str) -> bool {
        self.ctypes.resolves_as(part, content_type)
    }

    /// All retained part names, without a leading slash.
    pub(crate) fn part_names(&self) -> impl Iterator<Item = &str> {
        self.parts.keys().map(String::as_str)
    }

    /// Package parts that were added, replaced, promoted for XML editing, or
    /// regenerated during preservation edits in this session.
    pub(crate) fn touched_parts(&self) -> Vec<String> {
        let mut parts: Vec<String> = self.touched.iter().cloned().collect();
        parts.sort();
        parts
    }

    /// A read-only handle to a part's tree **iff it is already promoted** (`Part::Xml`).
    /// Returns `None` for a still-`Raw` (unedited) part — the caller can parse a throwaway
    /// copy instead. Unlike [`Package::part_tree_mut`] this never promotes or marks the
    /// part touched, so a preflight that reads the live tree can't dirty an unedited part.
    pub(crate) fn part_tree_ref(&self, name: &str) -> Option<&XmlTree> {
        match self.parts.get(name) {
            Some(Part::Xml(t)) => Some(t),
            _ => None,
        }
    }

    /// Promote a part to an editable [`XmlTree`] (lazy: parsed on first call,
    /// cached), returning a mutable handle. Subsequent [`Package::to_zip`] /
    /// [`Package::part`] re-serialize the edited tree; every other part stays raw.
    pub(crate) fn part_tree_mut(&mut self, name: &str) -> Result<&mut XmlTree> {
        let entry = self
            .parts
            .get_mut(name)
            .ok_or_else(|| Error::Docx(format!("no part {name}")))?;
        match entry {
            Part::Raw(bytes) => {
                // Promote first; only mark the part touched once promotion has succeeded, so
                // a failed lookup/parse leaves the package's validation state unchanged.
                *entry = Part::Xml(XmlTree::parse(bytes)?);
            }
            Part::Deferred(deferred) => {
                let bytes = match deferred.bytes_result() {
                    Ok(bytes) => bytes,
                    Err(DeferredLoadError::Limit(msg)) => return Err(Error::Docx(msg.clone())),
                    Err(DeferredLoadError::Read(msg)) => {
                        return Err(Error::Docx(format!("cannot read {name}: {msg}")));
                    }
                };
                *entry = Part::Xml(XmlTree::parse(bytes)?);
            }
            Part::Xml(_) => {}
        }
        self.touched.insert(name.to_string());
        match entry {
            Part::Xml(t) => Ok(t),
            Part::Raw(_) | Part::Deferred(_) => Err(Error::Docx(format!(
                "part {name} could not be promoted to XML"
            ))),
        }
    }

    /// Add or replace a part's bytes. `content_type` `Some` ⇒ ensure an `<Override>`
    /// declares exactly that type for the part (adding it, or correcting a stale/
    /// mismatched one), regenerating `[Content_Types].xml` only when it changes.
    pub(crate) fn set_part(&mut self, name: &str, bytes: Vec<u8>, content_type: Option<&str>) {
        let store_name = match self.canonical_part_name_ref(name).map(str::to_owned) {
            Some(existing) => existing,
            None => {
                self.order.push(name.to_string());
                name.to_string()
            }
        };
        self.touched.insert(store_name.clone());
        self.parts.insert(store_name.clone(), Part::Raw(bytes));
        if let Some(ct) = content_type {
            let pn = format!("/{store_name}");
            let mut matched = false;
            let mut changed = false;
            for o in self
                .ctypes
                .overrides
                .iter_mut()
                .filter(|o| o.part_name.eq_ignore_ascii_case(&pn))
            {
                matched = true;
                if o.content_type != ct {
                    o.content_type = ct.to_string(); // correct a mismatched override
                    changed = true;
                }
            }
            if matched {
                if changed {
                    self.regen_content_types();
                }
            } else if !self.ctypes.resolves_as(&store_name, ct) {
                self.ctypes.overrides.push(CtOverride::new(pn, ct));
                self.regen_content_types();
            }
        }
    }

    /// Ensure an existing part resolves to the expected content type (adding or
    /// correcting an `<Override>` and regenerating `[Content_Types].xml` only when
    /// needed), **without** touching the part's bytes.
    ///
    /// When the part already resolves (via `<Override>` or `<Default>`) to the
    /// exact requested type — or, for `CT_WML_DOCUMENT_MAIN`, to any valid
    /// WordprocessingML main-document type (`.docx`, `.docm`, `.dotx`, `.dotm`) —
    /// `[Content_Types].xml` is left untouched and byte-stable. A mistyped generic
    /// type such as `application/xml` is still repaired to an explicit `<Override>`.
    pub(crate) fn ensure_content_type(&mut self, name: &str, content_type: &str) {
        let satisfied = self
            .ctypes
            .resolved_content_type(name)
            .is_some_and(|resolved| {
                resolved == content_type
                    || (content_type == CT_WML_DOCUMENT_MAIN
                        && WML_MAIN_CONTENT_TYPES
                            .iter()
                            .any(|valid| resolved.eq_ignore_ascii_case(valid)))
            });
        if satisfied {
            self.touched.insert(name.to_string());
            return;
        }
        let pn = format!("/{name}");
        let mut matched = false;
        let mut changed = false;
        for o in self
            .ctypes
            .overrides
            .iter_mut()
            .filter(|o| o.part_name.eq_ignore_ascii_case(&pn))
        {
            matched = true;
            if o.content_type != content_type {
                o.content_type = content_type.to_string();
                changed = true;
            }
        }
        if matched {
            if changed {
                self.regen_content_types();
            }
        } else {
            self.ctypes
                .overrides
                .push(CtOverride::new(pn, content_type));
            self.regen_content_types();
        }
        self.touched.insert(name.to_string());
    }

    /// Relationships declared for `content_part` (resolves its sibling `_rels`).
    pub(crate) fn rels_for(&self, content_part: &str) -> &[Rel] {
        let path = rels_path_of(content_part);
        if let Some(v) = self.rels.get(&path) {
            return v.as_slice();
        }
        if let Some(actual) = self
            .order
            .iter()
            .find(|k| k.eq_ignore_ascii_case(&path) && self.rels.contains_key(k.as_str()))
        {
            if let Some(v) = self.rels.get(actual) {
                return v.as_slice();
            }
        }
        self.rels
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(&path))
            .map(|(_, v)| v.as_slice())
            .unwrap_or(&[])
    }

    /// Remove image relationships from an edited XML part only when their ids no
    /// longer occur in that part, and remove the target media part only when no
    /// other retained relationship points at it. This is deliberately narrower
    /// than general OPC garbage collection: unknown relationships and unrelated
    /// media remain preserved.
    pub(crate) fn prune_unreferenced_media_relationships(
        &mut self,
        content_part: &str,
    ) -> Result<()> {
        let rels_path = rels_path_of(content_part);
        let (retained, removed_targets) = {
            let Some(tree) = self.part_tree_ref(content_part) else {
                return Err(Error::Docx(format!("no XML part {content_part}")));
            };
            let references = tree.relationship_references();
            let Some(entries) = self.rels.get(&rels_path) else {
                return Ok(());
            };
            let mut retained = Vec::with_capacity(entries.len());
            let mut removed_targets = Vec::new();
            for rel in entries {
                let target = resolve_rel_target(content_part, rel_target_part_path(&rel.target));
                let removable = !rel.external
                    && rel.rel_type == REL_IMAGE
                    && is_word_media_part(&target)
                    && !references.contains(rel.id.as_bytes());
                if removable {
                    removed_targets.push(target);
                } else {
                    retained.push(rel.clone());
                }
            }
            (retained, removed_targets)
        };

        if removed_targets.is_empty() {
            return Ok(());
        }
        self.rels.insert(rels_path.clone(), retained);
        self.regen_rels(&rels_path);

        for target in removed_targets {
            let still_referenced = self.rels.iter().any(|(source_rels, entries)| {
                let Some(source_part) = source_part_of_rels_path(source_rels) else {
                    return false;
                };
                entries.iter().any(|rel| {
                    !rel.external
                        && resolve_rel_target(&source_part, rel_target_part_path(&rel.target))
                            .eq_ignore_ascii_case(&target)
                })
            });
            if !still_referenced {
                self.remove_part(&target);
            }
        }
        Ok(())
    }

    /// Whether `part` has a resolvable content type (Override or matching Default).
    /// Test-only, for asserting an added part is correctly typed.
    #[cfg(test)]
    pub(crate) fn part_has_content_type(&self, part: &str) -> bool {
        self.ctypes.resolves(part)
    }

    /// Allocate a fresh, collision-free relationship id. Starts above all existing
    /// ids but verifies against the live rels graph and `wrapping_add`s, so it is
    /// panic-free and never repeats even for a hostile `rId18446744073709551615`
    /// (which would saturate a naive counter into duplicates).
    pub(crate) fn alloc_rid(&mut self) -> String {
        loop {
            let cand = self.rid_next;
            self.rid_next = self.rid_next.wrapping_add(1);
            if !self.rid_in_use(cand) {
                return format!("rId{cand}");
            }
        }
    }

    /// Whether `rId{n}` is already declared in any `_rels` part.
    fn rid_in_use(&self, n: u64) -> bool {
        self.rels
            .values()
            .flatten()
            .any(|r| r.id.strip_prefix("rId").and_then(|s| s.parse::<u64>().ok()) == Some(n))
    }

    /// Add a part and a relationship to it from `src_part`, allocating the `rId`,
    /// content-type override, and rels entry together. Returns the new `rId`.
    pub(crate) fn add_related_part(
        &mut self,
        src_part: &str,
        rel_type: &str,
        new_part: &str,
        content_type: Option<&str>,
        bytes: Vec<u8>,
    ) -> String {
        self.set_part(new_part, bytes, content_type);
        let rid = self.alloc_rid();
        let target = rel_target(src_part, new_part);
        let rels_path = rels_path_of(src_part);
        self.rels.entry(rels_path.clone()).or_default().push(Rel {
            id: rid.clone(),
            rel_type: rel_type.to_string(),
            target,
            external: false,
        });
        self.regen_rels(&rels_path);
        rid
    }

    /// Ensure `src_part` has an internal relationship of `rel_type` to `target_part`,
    /// returning the existing or newly allocated relationship id.
    pub(crate) fn ensure_relationship(
        &mut self,
        src_part: &str,
        rel_type: &str,
        target_part: &str,
    ) -> String {
        let rels_path = rels_path_of(src_part);
        if let Some(existing) = self.rels.get(&rels_path).and_then(|entries| {
            entries.iter().find(|rel| {
                !rel.external
                    && rel.rel_type == rel_type
                    && resolve_rel_target(src_part, &rel.target).eq_ignore_ascii_case(target_part)
            })
        }) {
            return existing.id.clone();
        }

        let rid = self.alloc_rid();
        let target = rel_target(src_part, target_part);
        self.rels.entry(rels_path.clone()).or_default().push(Rel {
            id: rid.clone(),
            rel_type: rel_type.to_string(),
            target,
            external: false,
        });
        self.regen_rels(&rels_path);
        rid
    }

    /// Update the target of an existing external relationship and regenerate only
    /// that relationship part. The relationship must match the expected type so a
    /// caller cannot accidentally retarget images, headers, or internal package parts.
    pub(crate) fn set_external_relationship_target(
        &mut self,
        src_part: &str,
        rel_type: &str,
        rel_id: &str,
        target: &str,
    ) -> Result<()> {
        if target.is_empty() {
            return Err(Error::Docx("relationship target must not be empty".into()));
        }
        if target.chars().any(|c| !is_xml_legal_char(c)) {
            return Err(Error::Docx(
                "relationship target contains an XML-illegal character".into(),
            ));
        }

        let rels_path = rels_path_of(src_part);
        let changed = {
            let entries = self
                .rels
                .get_mut(&rels_path)
                .ok_or_else(|| Error::Docx(format!("missing relationships for {src_part}")))?;
            let rel = entries
                .iter_mut()
                .find(|rel| rel.id == rel_id && rel.rel_type == rel_type && rel.external)
                .ok_or_else(|| {
                    Error::Docx(format!(
                        "relationship {rel_id:?} is not an external relationship of the expected type"
                    ))
                })?;
            if rel.target == target {
                false
            } else {
                rel.target = target.to_string();
                true
            }
        };
        if changed {
            self.regen_rels(&rels_path);
        }
        Ok(())
    }

    /// Regenerate the `[Content_Types].xml` part bytes from the parsed view.
    fn regen_content_types(&mut self) {
        let mut s = String::new();
        s.push_str(XML_DECL);
        s.push_str(&format!(r#"<Types xmlns="{CT_NS}">"#));
        for d in &self.ctypes.defaults {
            s.push_str(&format!(
                r#"<Default Extension="{}" ContentType="{}"/>"#,
                esc(&d.extension),
                esc(&d.content_type)
            ));
        }
        for o in &self.ctypes.overrides {
            s.push_str(&format!(
                r#"<Override PartName="{}" ContentType="{}"/>"#,
                esc(&o.part_name),
                esc(&o.content_type)
            ));
        }
        s.push_str("</Types>");
        if !self.parts.contains_key(CONTENT_TYPES) {
            self.order.insert(0, CONTENT_TYPES.to_string());
        }
        self.parts
            .insert(CONTENT_TYPES.to_string(), Part::Raw(s.into_bytes()));
        self.touched.insert(CONTENT_TYPES.to_string());
    }

    /// Regenerate a `_rels/*.rels` part's bytes from the parsed view.
    fn regen_rels(&mut self, rels_path: &str) {
        let Some(entries) = self.rels.get(rels_path) else {
            return;
        };
        let mut s = String::new();
        s.push_str(XML_DECL);
        s.push_str(&format!(r#"<Relationships xmlns="{REL_NS}">"#));
        for r in entries {
            s.push_str(&format!(
                r#"<Relationship Id="{}" Type="{}" Target="{}""#,
                esc(&r.id),
                esc(&r.rel_type),
                esc(&r.target)
            ));
            if r.external {
                s.push_str(r#" TargetMode="External""#);
            }
            s.push_str("/>");
        }
        s.push_str("</Relationships>");
        if !self.parts.contains_key(rels_path) {
            self.order.push(rels_path.to_string());
        }
        self.parts
            .insert(rels_path.to_string(), Part::Raw(s.into_bytes()));
        self.touched.insert(rels_path.to_string());
        // If the source `[Content_Types].xml` lacked the mandatory `rels` Default (only
        // injected into the in-memory view), the `.rels` we just wrote would be untyped on
        // save. Regenerate `[Content_Types].xml` now so the injected default is serialized.
        // Only fires on an actual edit that writes relationships — no-op saves never reach
        // here, so the byte-stability of an unedited package is unaffected.
        if self.ct_rels_injected {
            self.regen_content_types();
        }
    }
}

fn validate_write_payload(name: &str, bytes: &[u8], total: &mut u64) -> Result<()> {
    if name.len() > MAX_NAME_LEN {
        return Err(Error::Docx(format!("part name too long on save: {name}")));
    }
    if bytes.len() as u64 > max_part() {
        return Err(Error::Docx(format!(
            "part {name} exceeds the per-part size budget on save"
        )));
    }
    *total = total.saturating_add(bytes.len() as u64);
    if *total > MAX_TOTAL {
        return Err(Error::Docx(
            "package exceeds the total size budget on save".into(),
        ));
    }
    Ok(())
}

/// `word/document.xml` → `word/_rels/document.xml.rels`; `` (root) handled too.
fn rels_path_of(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// Inverse of [`rels_path_of`]: `_rels/.rels` → ``,
/// `word/_rels/document.xml.rels` → `word/document.xml`.
fn source_part_of_rels_path(rels_path: &str) -> Option<String> {
    if rels_path == "_rels/.rels" {
        return Some(String::new());
    }
    let rels_source = rels_path.strip_suffix(".rels")?;
    if let Some(file) = rels_source.strip_prefix("_rels/") {
        return (!file.is_empty()).then(|| file.to_string());
    }
    let (dir, file) = rels_source.rsplit_once("/_rels/")?;
    (!dir.is_empty() && !file.is_empty()).then(|| format!("{dir}/{file}"))
}

/// Is this a relationships part — `.rels` under a `_rels/` directory? (A content
/// part merely *named* `foo.rels` outside `_rels/` is not a relationships part.)
fn is_rels(name: &str) -> bool {
    name.ends_with(".rels") && (name.starts_with("_rels/") || name.contains("/_rels/"))
}

fn is_word_media_part(name: &str) -> bool {
    name.strip_prefix("word/media/")
        .is_some_and(|rest| !rest.is_empty() && !rest.contains('/'))
}

/// Relationship target for `new_part` relative to `src_part`'s directory.
/// (Common case: both under `word/` ⇒ a path relative to `word/`.)
fn rel_target(src_part: &str, new_part: &str) -> String {
    let src_dir = src_part.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    if src_dir.is_empty() {
        return new_part.to_string();
    }
    if !src_dir.is_empty() {
        if let Some(rest) = new_part.strip_prefix(&format!("{src_dir}/")) {
            return rest.to_string();
        }
    }
    // Fall back to an absolute package path.
    format!("/{new_part}")
}

fn rel_target_part_path(target: &str) -> &str {
    let before_fragment = target.split_once('#').map_or(target, |(path, _)| path);
    before_fragment
        .split_once('?')
        .map_or(before_fragment, |(path, _)| path)
}

/// Resolve an internal relationship target against `src_part`'s directory and
/// normalize dot segments to an OPC package part name without a leading slash.
pub(crate) fn resolve_rel_target(src_part: &str, target: &str) -> String {
    let base: Vec<&str> = if target.starts_with('/') {
        Vec::new()
    } else {
        src_part
            .rsplit_once('/')
            .map(|(dir, _)| dir.split('/').filter(|s| !s.is_empty()).collect())
            .unwrap_or_default()
    };
    let mut segs = base;
    for seg in target.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            s => segs.push(s),
        }
    }
    segs.join("/")
}

/// Resolve an internal relationship target against `src_part`'s directory like
/// [`resolve_rel_target`], rejecting targets that escape the package root via
/// `..` traversal, contain backslashes, or resolve to an empty path.
pub(crate) fn resolve_rel_target_checked(src_part: &str, target: &str) -> Option<String> {
    let path = rel_target_part_path(target).trim();
    if path.is_empty() || path.contains('\\') {
        return None;
    }
    let mut segs: Vec<&str> = if path.starts_with('/') {
        Vec::new()
    } else {
        src_part
            .rsplit_once('/')
            .map(|(dir, _)| dir.split('/').filter(|s| !s.is_empty()).collect())
            .unwrap_or_default()
    };
    for seg in path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segs.pop()?;
            }
            s => segs.push(s),
        }
    }
    if segs.is_empty() {
        return None;
    }
    Some(segs.join("/"))
}

/// Minimal XML attribute-value escape.
fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            _ if is_xml_legal_char(c) => o.push(c),
            _ => {}
        }
    }
    o
}

fn is_xml_legal_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r')
        || matches!(
            c as u32,
            0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..=0x10FFFF
        )
}

fn is_xml_whitespace(s: &str) -> bool {
    s.as_bytes()
        .iter()
        .all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

/// Local name of a possibly-prefixed qualified name (`ct:Default` or `Default`). OPC
/// vocabularies may be namespace-prefixed, so element matching must be local-name
/// based (the OPC attributes themselves are always unprefixed / in no namespace).
fn local<T: AsRef<[u8]> + ?Sized>(name: &T) -> &[u8] {
    let bytes = name.as_ref();
    match bytes.iter().position(|&b| b == b':') {
        Some(i) => &bytes[i + 1..],
        None => bytes,
    }
}

/// All of an element's attributes as `(key, unescaped value)`, **propagating** any
/// attribute-iterator error (malformed syntax, duplicate names). Used by the OPC
/// metadata parsers so a malformed `[Content_Types].xml` / `.rels` fails cleanly rather
/// than being silently accepted as a partial graph that a later edit regenerates lossily.
fn attrs_of(e: &quick_xml::events::BytesStart<'_>) -> Result<Vec<(Vec<u8>, String)>> {
    let mut out = Vec::new();
    for a in e.attributes() {
        if out.len() >= max_meta_records() {
            return Err(Error::Docx("opc element has too many attributes".into()));
        }
        let a = a.map_err(|err| Error::Docx(format!("opc attr: {err}")))?;
        // Propagate (not swallow) a bad entity reference / non-UTF-8 value: malformed
        // metadata must fail cleanly, never parse to a lossy partial graph.
        let v = a
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)
            .map_err(|err| Error::Docx(format!("opc attr value: {err}")))?
            .into_owned();
        if v.chars().any(|c| !is_xml_legal_char(c)) {
            return Err(Error::Docx(
                "opc attr value contains an XML-illegal character".into(),
            ));
        }
        out.push((a.key.as_ref().as_bytes().to_vec(), v));
    }
    Ok(out)
}

fn validate_modeled_attrs(
    attrs: &[(Vec<u8>, String)],
    modeled: &[&[u8]],
    where_: &str,
) -> Result<()> {
    for (k, _) in attrs {
        if !modeled.contains(&k.as_slice()) {
            return Err(Error::Docx(format!("{where_}: unmodeled attribute")));
        }
    }
    Ok(())
}

fn validate_opc_root_attrs(attrs: &[(Vec<u8>, String)], want_ns: &str, part: &str) -> Result<()> {
    match attrs {
        [(k, v)] if k.as_slice() == b"xmlns" && v == want_ns => Ok(()),
        _ => Err(Error::Docx(format!(
            "{part}: root must carry only the default OPC namespace declaration"
        ))),
    }
}

/// First attribute value for `key` among already-extracted `(key, value)` pairs.
fn find_attr<'a>(attrs: &'a [(Vec<u8>, String)], key: &[u8]) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(k, _)| k.as_slice() == key)
        .map(|(_, v)| v.as_str())
}

/// Safe pre-allocation hint for reading a ZIP entry into a `Vec<u8>`.
///
/// Bounds the reservation by `compressed_size * 64` (with a 4 KiB floor, capped at
/// `read_cap` and 16 MiB) so a hostile ZIP with a tiny compressed payload and an
/// inflated `file.size()` header cannot force a multi-megabyte allocation up front,
/// while normal high-ratio XML (typically 10–35×) avoids `Vec` reallocations.
pub(crate) fn safe_zip_capacity_hint(
    declared_size: u64,
    compressed_size: u64,
    read_cap: u64,
) -> usize {
    const MAX_PREALLOC: u64 = 16 << 20;
    const MIN_COMPRESSED_BOUND: u64 = 4 << 10;
    let compressed_bound = compressed_size.saturating_mul(64).max(MIN_COMPRESSED_BOUND);
    let hint = declared_size
        .min(read_cap)
        .min(compressed_bound)
        .min(MAX_PREALLOC);
    usize::try_from(hint).unwrap_or(MAX_PREALLOC as usize)
}

fn read_zip_entry_bounded(
    file: &mut zip::read::ZipFile<'_, std::io::Cursor<&[u8]>>,
    name: &str,
    max_part_limit: u64,
    max_total_limit: u64,
    total: &mut u64,
) -> Result<std::result::Result<Vec<u8>, String>> {
    // Fast reject on the ZIP-declared size before decompressing.
    if file.size() > max_part_limit {
        return Err(Error::Docx(format!(
            "cannot read {name}: too large: {} bytes uncompressed, limit {max_part_limit}",
            file.size()
        )));
    }
    if total.saturating_add(file.size()) > max_total_limit {
        return Err(Error::Docx(format!(
            "decompressed package bytes exceed limit ({max_total_limit} bytes)"
        )));
    }
    let read_cap = max_part_limit
        .min(max_total_limit.saturating_sub(*total))
        .saturating_add(1);
    let mut buf = Vec::with_capacity(safe_zip_capacity_hint(
        file.size(),
        file.compressed_size(),
        read_cap,
    ));
    let read_result = file.take(read_cap).read_to_end(&mut buf);
    // Always charge actual decompressed bytes, even when a later CRC/I/O check fails.
    *total = total.saturating_add(buf.len() as u64);
    if buf.len() as u64 > max_part_limit {
        return Err(Error::Docx(format!(
            "cannot read {name}: too large: {} bytes uncompressed, limit {max_part_limit}",
            buf.len()
        )));
    }
    if *total > max_total_limit {
        return Err(Error::Docx(format!(
            "decompressed package bytes exceed limit ({max_total_limit} bytes)"
        )));
    }
    match read_result {
        Ok(_) => Ok(Ok(buf)),
        Err(err) => Ok(Err(err.to_string())),
    }
}

fn is_media_part_path(name: &str) -> bool {
    name.get(..11)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("word/media/"))
        && !name.ends_with('/')
}

/// Reject ZIP entries using compression methods other than `Stored` or `Deflated`
/// before reading any payload, so unsupported archives fail explicitly rather than
/// silently dropping unreadable entries.
pub(crate) fn validate_zip_compression<R: Read + std::io::Seek>(
    zip: &mut ZipArchive<R>,
) -> Result<()> {
    for index in 0..zip.len() {
        let Ok(file) = zip.by_index_raw(index) else {
            continue;
        };
        let Ok(name) = file.name() else {
            continue;
        };
        if name.ends_with('/') {
            continue;
        }
        let method = file.compression();
        if !matches!(
            method,
            zip::CompressionMethod::Stored | zip::CompressionMethod::Deflated
        ) {
            return Err(Error::Docx(format!(
                "part {name} uses unsupported ZIP compression method ({method})"
            )));
        }
    }
    Ok(())
}

/// Reject a ZIP whose End-Of-Central-Directory declares more than `limit` entries,
/// **before** any `ZipArchive::new` parses (and allocates) the central directory. Shared
/// by the package layer ([`Package::from_zip_with_limits`]) and the `.docx` reader so
/// both the read-model and preservation paths are guarded by one authoritative limit.
/// Best-effort (a non-locatable EOCD passes here; the post-construction `zip.len()`
/// check backstops it).
pub(crate) fn check_zip_entry_budget_with_limit(bytes: &[u8], limit: usize) -> Result<()> {
    if let Some(n) = eocd_entry_count(bytes) {
        if n > limit as u64 {
            return Err(Error::Docx(format!(
                "package declares too many entries ({n} > {limit})"
            )));
        }
    }
    Ok(())
}

/// Best-effort total-entry count from a ZIP's End-Of-Central-Directory record (handling
/// ZIP64), read straight from the bytes without parsing the central directory — so a
/// hostile archive can be rejected before the `zip` crate allocates per-entry state.
/// Returns `None` if the EOCD can't be located/parsed (caller falls back to the
/// post-construction count). Bounded: the backward scan covers only the EOCD + max
/// comment, and all indexing is checked.
fn eocd_entry_count(bytes: &[u8]) -> Option<u64> {
    const EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
    const Z64_LOC_SIG: [u8; 4] = [0x50, 0x4b, 0x06, 0x07];
    const Z64_EOCD_SIG: [u8; 4] = [0x50, 0x4b, 0x06, 0x06];
    const EOCD_MIN: usize = 22; // fixed EOCD size (no comment)
    if bytes.len() < EOCD_MIN {
        return None;
    }
    // Scan backward for an EOCD signature within the last EOCD_MIN + 65535 bytes, and
    // accept only a candidate whose declared comment length actually reaches EOF — a ZIP
    // comment can embed fake EOCD-looking bytes, so the signature alone isn't enough.
    let scan_start = bytes.len().saturating_sub(EOCD_MIN + 0xFFFF);
    let mut e = None;
    let mut i = bytes.len() - EOCD_MIN;
    loop {
        if bytes[i..i + 4] == EOCD_SIG {
            let comment_len = u16::from_le_bytes([bytes[i + 20], bytes[i + 21]]) as usize;
            if i + EOCD_MIN + comment_len == bytes.len() {
                e = Some(i);
                break;
            }
        }
        if i == scan_start {
            break;
        }
        i -= 1;
    }
    let e = e?;
    let total16 = u16::from_le_bytes([bytes[e + 10], bytes[e + 11]]);
    if total16 != 0xFFFF {
        return Some(u64::from(total16));
    }
    // ZIP64: the locator sits 20 bytes before the EOCD and points at the ZIP64 EOCD,
    // whose total-entries field (u64) is at offset +32.
    let loc = e.checked_sub(20)?;
    if bytes[loc..loc + 4] != Z64_LOC_SIG {
        return Some(u64::from(total16));
    }
    let z64_off = u64::from_le_bytes(bytes.get(loc + 8..loc + 16)?.try_into().ok()?) as usize;
    let z64 = bytes.get(z64_off..z64_off.checked_add(40)?)?;
    if z64[0..4] != Z64_EOCD_SIG {
        return None;
    }
    Some(u64::from_le_bytes(z64[32..40].try_into().ok()?))
}

/// Whether `name`'s local part is a `[Content_Types]` record element (`Default`/`Override`).
fn is_ct_record_name(name: &str) -> bool {
    matches!(local(name), b"Default" | b"Override")
}

/// Dispatch a non-root `[Content_Types].xml` child. A correct-namespace record is folded in;
/// an element whose *local* name is a record (`Default`/`Override`) but whose namespace is
/// NOT the content-types namespace (e.g. an `xmlns=""`-stripped or foreign-namespaced record)
/// is **rejected** — it must not be silently dropped, because a later edit would regenerate
/// `[Content_Types].xml` from the resulting partial view and lose that part's type. A
/// genuinely foreign element (a different local name) is ignored (forward-compatible).
fn ct_child(
    ns: &ResolveResult<'_>,
    e: &quick_xml::events::BytesStart<'_>,
    ct: &mut ContentTypes,
) -> Result<()> {
    if ns_is(ns, CT_NS) {
        ct_record(e, ct)
    } else if is_ct_record_name(e.name().as_ref()) {
        Err(Error::Docx(
            "[Content_Types].xml: a Default/Override is outside the content-types namespace".into(),
        ))
    } else {
        Ok(())
    }
}

/// Dispatch a non-root `.rels` child — the relationships analogue of [`ct_child`]: a
/// `Relationship` outside `REL_NS` is rejected (not silently dropped); other foreign
/// elements are ignored.
fn rel_child(
    ns: &ResolveResult<'_>,
    e: &quick_xml::events::BytesStart<'_>,
    out: &mut Vec<Rel>,
) -> Result<()> {
    if ns_is(ns, REL_NS) {
        rel_record(e, out)
    } else if local(e.name().as_ref()) == b"Relationship" {
        Err(Error::Docx(
            ".rels: a Relationship is outside the relationships namespace".into(),
        ))
    } else {
        Ok(())
    }
}

fn is_mime_token(s: &str) -> bool {
    !s.is_empty()
        && s.bytes().all(|b| {
            b.is_ascii()
                && !b.is_ascii_control()
                && !b.is_ascii_whitespace()
                && !matches!(
                    b,
                    b'(' | b')'
                        | b'<'
                        | b'>'
                        | b'@'
                        | b','
                        | b';'
                        | b':'
                        | b'\\'
                        | b'"'
                        | b'/'
                        | b'['
                        | b']'
                        | b'?'
                        | b'='
                )
        })
}

fn valid_media_type(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    let core = value.split(';').next().unwrap_or("").trim_end();
    let Some((ty, subtype)) = core.split_once('/') else {
        return false;
    };
    is_mime_token(ty) && is_mime_token(subtype) && !subtype.contains('/')
}

fn has_valid_percent_escapes(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if i + 2 >= b.len() || !b[i + 1].is_ascii_hexdigit() || !b[i + 2].is_ascii_hexdigit() {
                return false;
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    true
}

fn valid_ct_extension(ext: &str) -> bool {
    !ext.is_empty()
        && ext.trim() == ext
        && !ext
            .chars()
            .any(|c| !is_xml_legal_char(c) || c.is_ascii_whitespace())
        && !ext
            .as_bytes()
            .iter()
            .any(|&b| matches!(b, b'/' | b'\\' | b'.'))
        && has_valid_percent_escapes(ext)
}

/// Fold one `[Content_Types]` element (`Default`/`Override`) into `ct`. A correct-namespace
/// `Default`/`Override` missing its required attributes is an **error** (not silently
/// skipped): regenerating `[Content_Types].xml` from a view that dropped a malformed record
/// would lose the part it was meant to type — so such a package becomes `meta_lossy`
/// (read-only) instead. Unknown CT-namespace elements are ignored (forward-compatible).
fn ct_record(e: &quick_xml::events::BytesStart<'_>, ct: &mut ContentTypes) -> Result<()> {
    match local(e.name().as_ref()) {
        b"Default" => {
            let a = attrs_of(e)?;
            validate_modeled_attrs(
                &a,
                &[&b"Extension"[..], &b"ContentType"[..]],
                "[Content_Types].xml: <Default>",
            )?;
            match (find_attr(&a, b"Extension"), find_attr(&a, b"ContentType")) {
                (Some(x), Some(c)) => {
                    if !valid_ct_extension(x) {
                        return Err(Error::Docx(format!(
                            "[Content_Types].xml: <Default> has an invalid Extension {x:?}"
                        )));
                    }
                    if !valid_media_type(c) {
                        return Err(Error::Docx(format!(
                            "[Content_Types].xml: <Default> has an invalid ContentType {c:?}"
                        )));
                    }
                    ct.defaults.push(CtDefault::new(x, c));
                }
                _ => {
                    return Err(Error::Docx(
                        "[Content_Types].xml: <Default> missing Extension/ContentType".into(),
                    ))
                }
            }
        }
        b"Override" => {
            let a = attrs_of(e)?;
            validate_modeled_attrs(
                &a,
                &[&b"PartName"[..], &b"ContentType"[..]],
                "[Content_Types].xml: <Override>",
            )?;
            match (find_attr(&a, b"PartName"), find_attr(&a, b"ContentType")) {
                (Some(p), Some(c)) => {
                    if !valid_override_part_name(p) {
                        return Err(Error::Docx(format!(
                            "[Content_Types].xml: <Override> has an invalid PartName {p:?}"
                        )));
                    }
                    if !valid_media_type(c) {
                        return Err(Error::Docx(format!(
                            "[Content_Types].xml: <Override> has an invalid ContentType {c:?}"
                        )));
                    }
                    ct.overrides.push(CtOverride::new(p, c));
                }
                _ => {
                    return Err(Error::Docx(
                        "[Content_Types].xml: <Override> missing PartName/ContentType".into(),
                    ))
                }
            }
        }
        _ => {}
    }
    Ok(())
}

/// OPC Override `PartName` values are absolute pack part names (`/word/document.xml`).
/// Reject malformed values instead of parsing a graph that a later edit would regenerate
/// from lossy or ambiguous metadata.
fn valid_override_part_name(name: &str) -> bool {
    if name.eq_ignore_ascii_case("/[Content_Types].xml") {
        return false;
    }
    let Some(rest) = name.strip_prefix('/') else {
        return false;
    };
    if rest.is_empty() || rest.len() > MAX_NAME_LEN {
        return false;
    }
    rest.split('/').all(|seg| {
        !seg.is_empty()
            && seg != "."
            && seg != ".."
            && !seg.as_bytes().contains(&b'\\')
            && has_valid_percent_escapes(seg)
    })
}

/// Whether a resolved element namespace equals `want` (an OPC vocabulary URI). OPC
/// metadata records are only valid in their own namespace, so a foreign-namespace
/// `<x:Override>`/`<x:Relationship>` must NOT be treated as real metadata.
fn ns_is(ns: &ResolveResult<'_>, want: &str) -> bool {
    matches!(ns, ResolveResult::Bound(Namespace(uri)) if *uri == want)
}

/// Validate the single top-level element of an OPC metadata part: it must resolve to the
/// expected (`want_ns`, `want_local`) and there must be only one such root. A wrong root
/// (foreign/absent namespace, wrong name) or a second root makes the part malformed, so the
/// caller treats it as `meta_lossy` rather than regenerating from a misread (empty) graph.
fn validate_opc_root(
    ns: &ResolveResult<'_>,
    e: &quick_xml::events::BytesStart<'_>,
    want_ns: &str,
    want_local: &[u8],
    part: &str,
    saw_root: bool,
) -> Result<()> {
    if saw_root {
        return Err(Error::Docx(format!("{part}: multiple root elements")));
    }
    if !ns_is(ns, want_ns) || local(e.name().as_ref()) != want_local {
        return Err(Error::Docx(format!(
            "{part}: root is not <{}> in the expected namespace",
            String::from_utf8_lossy(want_local)
        )));
    }
    Ok(())
}

#[cfg(test)]
fn parse_content_types(xml: &[u8]) -> Result<ContentTypes> {
    parse_content_types_with_ref_limit(xml, crate::limits::DEFAULT_MAX_XML_GENERAL_REFS)
}

fn parse_content_types_with_ref_limit(xml: &[u8], max_refs: usize) -> Result<ContentTypes> {
    check_xml_general_refs(xml, max_refs)
        .map_err(|reason| Error::Docx(format!("[Content_Types].xml: {reason}")))?;
    let mut r = NsReader::from_reader(xml);
    r.config_mut().check_end_names = true; // reject mismatched end tags
    r.resolver_mut()
        .set_max_namespace_bindings(MAX_NAMESPACE_DECLARATIONS_PER_ELEMENT);
    let mut ct = ContentTypes::default();
    let mut buf = Vec::new();
    let mut depth: i32 = 0;
    let mut open_record_depth: Option<i32> = None;
    // The document SHAPE must be validated, not just individual namespaced children: a
    // wrong-namespace (e.g. unnamespaced) `[Content_Types].xml` would otherwise parse to a
    // clean *empty* graph, and a later edit would regenerate it — dropping the real records
    // for styles/numbering/media/etc. Require exactly one `<Types>` root in `CT_NS`.
    let mut saw_root = false;
    let mut saw_decl = false;
    loop {
        // `>` (not `>=`) so a file with exactly the cap reaches EOF; only cap+1 is rejected.
        if ct.defaults.len() + ct.overrides.len() > max_meta_records() {
            return Err(Error::Docx(
                "[Content_Types].xml has too many entries".into(),
            ));
        }
        match r.read_resolved_event_into(&mut buf) {
            Ok((ns, Event::Start(e))) => {
                if depth >= MAX_OPC_XML_DEPTH as i32 {
                    return Err(Error::Docx(format!(
                        "[Content_Types].xml: XML nesting exceeds {MAX_OPC_XML_DEPTH} elements"
                    )));
                }
                if open_record_depth.is_some_and(|d| depth >= d) {
                    return Err(Error::Docx(
                        "[Content_Types].xml: Default/Override must be empty".into(),
                    ));
                }
                if depth == 0 {
                    validate_opc_root(&ns, &e, CT_NS, b"Types", "[Content_Types].xml", saw_root)?;
                    let attrs = attrs_of(&e)?;
                    validate_opc_root_attrs(&attrs, CT_NS, "[Content_Types].xml")?;
                    saw_root = true;
                } else if depth == 1 {
                    ct_child(&ns, &e, &mut ct)?;
                    if ns_is(&ns, CT_NS) && is_ct_record_name(e.name().as_ref()) {
                        open_record_depth = Some(depth + 1);
                    }
                } else if is_ct_record_name(e.name().as_ref()) {
                    return Err(Error::Docx(
                        "[Content_Types].xml: Default/Override is not a direct child of Types"
                            .into(),
                    ));
                }
                depth += 1;
            }
            Ok((ns, Event::Empty(e))) => {
                if open_record_depth.is_some_and(|d| depth >= d) {
                    return Err(Error::Docx(
                        "[Content_Types].xml: Default/Override must be empty".into(),
                    ));
                }
                if depth == 0 {
                    // A self-closing root: `<Types …/>` (valid empty content types).
                    validate_opc_root(&ns, &e, CT_NS, b"Types", "[Content_Types].xml", saw_root)?;
                    let attrs = attrs_of(&e)?;
                    validate_opc_root_attrs(&attrs, CT_NS, "[Content_Types].xml")?;
                    saw_root = true;
                } else if depth == 1 {
                    ct_child(&ns, &e, &mut ct)?;
                } else if is_ct_record_name(e.name().as_ref()) {
                    return Err(Error::Docx(
                        "[Content_Types].xml: Default/Override is not a direct child of Types"
                            .into(),
                    ));
                }
            }
            Ok((_, Event::End(_))) => {
                depth -= 1;
                if open_record_depth.is_some_and(|d| depth < d) {
                    open_record_depth = None;
                }
            }
            Ok((_, Event::Text(t))) => {
                if open_record_depth.is_some_and(|d| depth >= d) && !t.is_empty() {
                    return Err(Error::Docx(
                        "[Content_Types].xml: Default/Override must be empty".into(),
                    ));
                }
                if !is_xml_whitespace(t.as_ref()) {
                    return Err(Error::Docx(
                        "[Content_Types].xml: non-whitespace text outside metadata records".into(),
                    ));
                }
            }
            Ok((_, Event::Comment(_))) | Ok((_, Event::PI(_)))
                if open_record_depth.is_some_and(|d| depth >= d) =>
            {
                return Err(Error::Docx(
                    "[Content_Types].xml: Default/Override must be empty".into(),
                ));
            }
            Ok((_, Event::Decl(_))) => {
                if depth != 0 || saw_root || saw_decl {
                    return Err(Error::Docx(
                        "[Content_Types].xml: XML declaration is only allowed before the root"
                            .into(),
                    ));
                }
                saw_decl = true;
            }
            Ok((_, Event::CData(_))) => {
                return Err(Error::Docx(
                    "[Content_Types].xml: character data outside metadata records".into(),
                ));
            }
            Ok((_, Event::GeneralRef(_))) => {
                return Err(Error::Docx(
                    "[Content_Types].xml: character data outside metadata records".into(),
                ));
            }
            Ok((_, Event::DocType(_))) => {
                return Err(Error::Docx(
                    "[Content_Types].xml: doctype is not allowed".into(),
                ));
            }
            // A malformed `[Content_Types].xml` must NOT be accepted as a partial graph:
            // a later edit would regenerate it from that lossy view and silently drop
            // records. Reject EOF with elements still open (unclosed root), and propagate
            // parse errors. (A no-op save still preserves the raw part — never re-parsed.)
            Ok((_, Event::Eof)) => {
                if depth != 0 {
                    return Err(Error::Docx("[Content_Types].xml: unclosed element".into()));
                }
                break;
            }
            Err(e) => {
                return Err(Error::Docx(format!(
                    "[Content_Types].xml parse: {}",
                    format_xml_error(&e)
                )));
            }
            _ => {}
        }
        buf.clear();
    }
    if !saw_root {
        return Err(Error::Docx(
            "[Content_Types].xml: no <Types> root element".into(),
        ));
    }
    // Collapse exact-duplicate records (same key AND value). They are harmless in the source,
    // but if left in place an edit that repairs a part's type via `set_part`/`ensure_content_type`
    // would rewrite only the FIRST matching `<Override>` and strand the rest as now-conflicting
    // duplicates — producing a `[Content_Types].xml` this very parser rejects on reopen.
    dedup_identical_defaults(&mut ct.defaults);
    dedup_identical_overrides(&mut ct.overrides);
    // Conflicting duplicate records (same key, different content type) are ambiguous —
    // regenerating from such a view could pick the wrong type. Reject (→ `meta_lossy`,
    // read-only) rather than guess. Extensions and part names are matched
    // case-insensitively.
    if has_default_conflict(&ct.defaults) || has_override_conflict(&ct.overrides) {
        return Err(Error::Docx(
            "[Content_Types].xml has conflicting duplicate records".into(),
        ));
    }
    // The mandatory `rels` Default must resolve `.rels` parts to the relationships type.
    // A *wrong-typed* one is malformed and ambiguous → reject (→ `meta_lossy`, read-only).
    // A *missing* one is injected into this view AND flagged: real-world `.docx` files
    // (including some in the wild) omit it, so refusing them would needlessly block edits;
    // instead `Package::regen_rels` regenerates `[Content_Types].xml` on any edit that
    // writes a `.rels` part, so the injected default reaches disk and the part is typed
    // (a no-op save still preserves the original raw bytes verbatim — never re-serialized).
    match ct
        .defaults
        .iter()
        .find(|d| d.extension.eq_ignore_ascii_case("rels"))
    {
        Some(d) if d.content_type == CT_RELS => {}
        Some(_) => {
            return Err(Error::Docx(
                "[Content_Types].xml: `rels` Default has the wrong content type".into(),
            ));
        }
        None => {
            ct.defaults.push(CtDefault::new("rels", CT_RELS));
            ct.rels_default_injected = true;
        }
    }
    Ok(ct)
}

/// Drop exact-duplicate content-type records, keeping the first.
fn dedup_identical_defaults(defaults: &mut Vec<CtDefault>) {
    let mut seen: HashSet<CtRecordIdentity> = HashSet::new();
    defaults.retain(|d| seen.insert((d.extension.to_ascii_lowercase(), d.content_type.clone())));
}

fn dedup_identical_overrides(overrides: &mut Vec<CtOverride>) {
    let mut seen: HashSet<CtRecordIdentity> = HashSet::new();
    overrides.retain(|o| seen.insert((o.part_name.to_ascii_lowercase(), o.content_type.clone())));
}

/// Whether the same content-type identity key has two different content types.
fn has_content_type_conflict<I>(items: I) -> bool
where
    I: IntoIterator<Item = (String, String)>,
{
    let mut seen: HashMap<String, String> = HashMap::new();
    for (key, value) in items {
        if let Some(prev) = seen.insert(key, value.clone()) {
            if prev != value {
                return true;
            }
        }
    }
    false
}

fn has_default_conflict(defaults: &[CtDefault]) -> bool {
    has_content_type_conflict(
        defaults
            .iter()
            .map(|d| (d.extension.to_ascii_lowercase(), d.content_type.clone())),
    )
}

fn has_override_conflict(overrides: &[CtOverride]) -> bool {
    has_content_type_conflict(
        overrides
            .iter()
            .map(|o| (o.part_name.to_ascii_lowercase(), o.content_type.clone())),
    )
}

fn is_xml_ncname_start(c: char) -> bool {
    let u = c as u32;
    c == '_'
        || matches!(
            u,
            0x41..=0x5A
                | 0x61..=0x7A
                | 0xC0..=0xD6
                | 0xD8..=0xF6
                | 0xF8..=0x2FF
                | 0x370..=0x37D
                | 0x37F..=0x1FFF
                | 0x200C..=0x200D
                | 0x2070..=0x218F
                | 0x2C00..=0x2FEF
                | 0x3001..=0xD7FF
                | 0xF900..=0xFDCF
                | 0xFDF0..=0xFFFD
                | 0x10000..=0xEFFFF
        )
}

fn is_xml_ncname_char(c: char) -> bool {
    let u = c as u32;
    is_xml_ncname_start(c)
        || c == '-'
        || c == '.'
        || matches!(u, 0x30..=0x39 | 0xB7 | 0x0300..=0x036F | 0x203F..=0x2040)
}

fn valid_rel_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    is_xml_ncname_start(first) && chars.all(is_xml_ncname_char)
}

/// Fold one `Relationship` element into `out`. A correct-namespace `Relationship` missing
/// its required attributes is an **error** (not silently skipped) — see [`ct_record`] for
/// why dropping a malformed record before a potential metadata regeneration is unsafe.
fn rel_record(e: &quick_xml::events::BytesStart<'_>, out: &mut Vec<Rel>) -> Result<()> {
    if local(e.name().as_ref()) == b"Relationship" {
        let a = attrs_of(e)?;
        validate_modeled_attrs(
            &a,
            &[&b"Id"[..], &b"Type"[..], &b"Target"[..], &b"TargetMode"[..]],
            ".rels: <Relationship>",
        )?;
        match (
            find_attr(&a, b"Id"),
            find_attr(&a, b"Type"),
            find_attr(&a, b"Target"),
        ) {
            (Some(id), Some(rel_type), Some(target)) => {
                if !valid_rel_id(id) {
                    return Err(Error::Docx(format!(
                        ".rels: <Relationship> has an invalid Id {id:?}"
                    )));
                }
                if rel_type.trim().is_empty() {
                    return Err(Error::Docx(
                        ".rels: <Relationship> has an empty Type".into(),
                    ));
                }
                if target.is_empty() {
                    return Err(Error::Docx(
                        ".rels: <Relationship> has an empty Target".into(),
                    ));
                }
                // `TargetMode` is a closed OPC enum: absent (≡ Internal), `Internal`, or
                // `External`. Any other value (e.g. lowercase `external`) is malformed — do
                // NOT coerce it to internal, because `regen_rels` would then drop `TargetMode`
                // and silently turn an external target into a package-internal one. Reject it
                // → `meta_lossy` so the edit surface refuses to regenerate the part lossily.
                let external = match find_attr(&a, b"TargetMode") {
                    None | Some("Internal") => false,
                    Some("External") => true,
                    Some(other) => {
                        return Err(Error::Docx(format!(
                            ".rels: <Relationship> has an invalid TargetMode {other:?}"
                        )))
                    }
                };
                out.push(Rel {
                    id: id.to_string(),
                    rel_type: rel_type.to_string(),
                    target: target.to_string(),
                    external,
                });
            }
            _ => {
                return Err(Error::Docx(
                    ".rels: <Relationship> missing Id/Type/Target".into(),
                ))
            }
        }
    }
    Ok(())
}

#[cfg(test)]
fn parse_rels(xml: &[u8]) -> Result<Vec<Rel>> {
    parse_rels_with_ref_limit(xml, crate::limits::DEFAULT_MAX_XML_GENERAL_REFS)
}

fn parse_rels_with_ref_limit(xml: &[u8], max_refs: usize) -> Result<Vec<Rel>> {
    check_xml_general_refs(xml, max_refs)
        .map_err(|reason| Error::Docx(format!(".rels: {reason}")))?;
    let mut r = NsReader::from_reader(xml);
    r.config_mut().check_end_names = true;
    r.resolver_mut()
        .set_max_namespace_bindings(MAX_NAMESPACE_DECLARATIONS_PER_ELEMENT);
    let mut out = Vec::new();
    let mut buf = Vec::new();
    let mut depth: i32 = 0;
    let mut open_record_depth: Option<i32> = None;
    // Validate the document shape (see `parse_content_types`): a wrong-namespace `.rels`
    // would otherwise parse to an empty graph, and an edit regenerating it would drop the
    // original relationships. Require exactly one `<Relationships>` root in `REL_NS`.
    let mut saw_root = false;
    let mut saw_decl = false;
    loop {
        // `>` (not `>=`) so a file with exactly the cap reaches EOF; only cap+1 is rejected.
        if out.len() > max_meta_records() {
            return Err(Error::Docx(
                "a .rels part has too many relationships".into(),
            ));
        }
        match r.read_resolved_event_into(&mut buf) {
            Ok((ns, Event::Start(e))) => {
                if depth >= MAX_OPC_XML_DEPTH as i32 {
                    return Err(Error::Docx(format!(
                        ".rels: XML nesting exceeds {MAX_OPC_XML_DEPTH} elements"
                    )));
                }
                if open_record_depth.is_some_and(|d| depth >= d) {
                    return Err(Error::Docx(".rels: Relationship must be empty".into()));
                }
                if depth == 0 {
                    validate_opc_root(&ns, &e, REL_NS, b"Relationships", ".rels", saw_root)?;
                    let attrs = attrs_of(&e)?;
                    validate_opc_root_attrs(&attrs, REL_NS, ".rels")?;
                    saw_root = true;
                } else if depth == 1 {
                    rel_child(&ns, &e, &mut out)?;
                    if ns_is(&ns, REL_NS) && local(e.name().as_ref()) == b"Relationship" {
                        open_record_depth = Some(depth + 1);
                    }
                } else if local(e.name().as_ref()) == b"Relationship" {
                    return Err(Error::Docx(
                        ".rels: Relationship is not a direct child of Relationships".into(),
                    ));
                }
                depth += 1;
            }
            Ok((ns, Event::Empty(e))) => {
                if open_record_depth.is_some_and(|d| depth >= d) {
                    return Err(Error::Docx(".rels: Relationship must be empty".into()));
                }
                if depth == 0 {
                    // A self-closing root: `<Relationships …/>` (valid empty rels part).
                    validate_opc_root(&ns, &e, REL_NS, b"Relationships", ".rels", saw_root)?;
                    let attrs = attrs_of(&e)?;
                    validate_opc_root_attrs(&attrs, REL_NS, ".rels")?;
                    saw_root = true;
                } else if depth == 1 {
                    rel_child(&ns, &e, &mut out)?;
                } else if local(e.name().as_ref()) == b"Relationship" {
                    return Err(Error::Docx(
                        ".rels: Relationship is not a direct child of Relationships".into(),
                    ));
                }
            }
            Ok((_, Event::End(_))) => {
                depth -= 1;
                if open_record_depth.is_some_and(|d| depth < d) {
                    open_record_depth = None;
                }
            }
            Ok((_, Event::Text(t))) => {
                if open_record_depth.is_some_and(|d| depth >= d) && !t.is_empty() {
                    return Err(Error::Docx(".rels: Relationship must be empty".into()));
                }
                if !is_xml_whitespace(t.as_ref()) {
                    return Err(Error::Docx(
                        ".rels: non-whitespace text outside relationship records".into(),
                    ));
                }
            }
            Ok((_, Event::Comment(_))) | Ok((_, Event::PI(_)))
                if open_record_depth.is_some_and(|d| depth >= d) =>
            {
                return Err(Error::Docx(".rels: Relationship must be empty".into()));
            }
            Ok((_, Event::Decl(_))) => {
                if depth != 0 || saw_root || saw_decl {
                    return Err(Error::Docx(
                        ".rels: XML declaration is only allowed before the root".into(),
                    ));
                }
                saw_decl = true;
            }
            Ok((_, Event::CData(_))) => {
                return Err(Error::Docx(
                    ".rels: character data outside relationship records".into(),
                ));
            }
            Ok((_, Event::GeneralRef(_))) => {
                return Err(Error::Docx(
                    ".rels: character data outside relationship records".into(),
                ));
            }
            Ok((_, Event::DocType(_))) => {
                return Err(Error::Docx(".rels: doctype is not allowed".into()));
            }
            // Malformed `.rels` must fail cleanly, not parse to a partial graph that a
            // later edit would regenerate lossily (see `parse_content_types`).
            Ok((_, Event::Eof)) => {
                if depth != 0 {
                    return Err(Error::Docx(".rels: unclosed element".into()));
                }
                break;
            }
            Err(e) => {
                return Err(Error::Docx(format!(
                    ".rels parse: {}",
                    format_xml_error(&e)
                )))
            }
            _ => {}
        }
        buf.clear();
    }
    if !saw_root {
        return Err(Error::Docx(".rels: no <Relationships> root element".into()));
    }
    // Duplicate relationship Ids are invalid OPC and make `rId` references ambiguous —
    // reject (→ `meta_lossy`, read-only) rather than regenerate from an ambiguous graph.
    let mut ids: HashSet<&str> = HashSet::with_capacity(out.len());
    for r in &out {
        if !ids.insert(r.id.as_str()) {
            return Err(Error::Docx(".rels has duplicate relationship Id".into()));
        }
    }
    Ok(out)
}

fn format_xml_error(err: &quick_xml::Error) -> String {
    match std::error::Error::source(err) {
        Some(source) => format!("{err}: {source}"),
        None => err.to_string(),
    }
}

#[cfg(test)]
mod tests;
