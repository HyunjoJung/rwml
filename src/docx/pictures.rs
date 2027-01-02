//! Picture bytes and chart data of a `.docx`.
//!
//! Each picture or chart part is read once per document. Parsed blocks refer to it by key,
//! and [`PicturePlacer::place`] then copies the content in, which is the only place where
//! it is copied. The model owns its data, so every reference needs its own copy; the
//! placer bounds how much that adds up to.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use super::{
    chart, is_authored_chart_part, mime_for, normalize_part_from, ContentParts, DocxSource,
    PartBytesLoad, Rels,
};
use crate::limits::{DecompressionBudget, TextBudget};
use crate::model::{for_each_large_mut, Block, Chart, Image, LargeContent};
use crate::report::ContentWarning;

/// Budget for the picture bytes read from one document, each part counted once.
#[cfg(test)]
const MAX_TOTAL_MEDIA: u64 = crate::limits::DEFAULT_MAX_TOTAL_MEDIA_BYTES;

/// Read from the start of a picture that is over the budget, to find its size in pixels.
const PICTURE_HEADER_LEN: u64 = 64 << 10;

/// Most chart parts one story may refer to.
const MAX_CHARTS_PER_STORY: usize = 256;

#[cfg(test)]
thread_local! {
    pub(super) static TEST_MAX_TOTAL_MEDIA: std::cell::Cell<u64> =
        const { std::cell::Cell::new(MAX_TOTAL_MEDIA) };
}

#[cfg(test)]
pub(super) fn test_max_total_media() -> u64 {
    TEST_MAX_TOTAL_MEDIA.get()
}

/// The picture parts read so far, by key.
pub(super) struct PictureStore {
    max_total_media: u64,
    skip_image_bytes: bool,
    /// `None` for a part that is missing or holds no extractable raster.
    by_path: HashMap<String, Option<Image>>,
    /// Lowercased media path → human-readable reason when a media part was
    /// missing, unreadable, or failed image validation (excluding intentional
    /// `skip_image_bytes` skips and `max_total_media` budget omissions).
    media_errors: HashMap<String, String>,
    /// Bytes by key, `None` when `max_total_media` was reached or `skip_image_bytes` is set.
    bytes: Vec<Option<Vec<u8>>>,
    total: u64,
    /// Bytes of metafiles read after the budget was reached, to tell those that hold a
    /// picture from those that never have one in the model.
    checked: u64,
    /// Chart parts by path, `None` for one that is missing or not supported.
    charts_by_path: HashMap<String, Option<usize>>,
    /// Extracted plain text for each chart part read so far (keyed by lowercased path),
    /// paired with whether the initial `TextBudget` charge has already been consumed by
    /// a story reference. Avoids double-reading ZIP entries while ensuring additional
    /// distinct `r:id`s pointing to the same chart part are charged before cloning.
    chart_text_by_path: HashMap<String, (String, bool)>,
    /// Charts by key, with the size of their data once it is needed.
    charts: Vec<(Chart, OnceCell<usize>)>,
}

impl PictureStore {
    pub(super) fn new(max_total_media: u64, skip_image_bytes: bool) -> Self {
        Self {
            max_total_media,
            skip_image_bytes,
            by_path: HashMap::new(),
            media_errors: HashMap::new(),
            bytes: Vec::new(),
            total: 0,
            checked: 0,
            charts_by_path: HashMap::new(),
            chart_text_by_path: HashMap::new(),
            charts: Vec::new(),
        }
    }

    /// Read every embedded picture `rels` points to and return them by relationship id,
    /// with a key in place of the bytes. Metafiles are extracted only when they are a
    /// bounded single-DIB wrapper; vector metafiles stay placeholders.
    pub(super) fn read(
        &mut self,
        source: &mut DocxSource<'_>,
        source_part: &str,
        rels: &Rels,
        budget: &mut DecompressionBudget,
    ) -> HashMap<String, Image> {
        let mut targets: Vec<(String, &String)> = rels
            .iter()
            .filter(|(_, (target, external))| {
                !external
                    && (mime_for(target).is_some()
                        || crate::metafile::format_for_part(target).is_some())
            })
            .map(|(id, (target, _))| (normalize_part_from(source_part, target), id))
            .collect();
        // Which pictures fit the budget must not depend on the map's order.
        targets.sort_unstable();
        let mut media = HashMap::new();
        for (path, id) in targets {
            if budget.is_exceeded() {
                break;
            }
            if !self.by_path.contains_key(&path) {
                let image = self.load(source, &path, budget);
                self.by_path.insert(path.clone(), image);
            }
            if let Some(image) = &self.by_path[&path] {
                media.insert(id.clone(), image.clone());
            }
        }
        media
    }

    pub(super) fn media_error(&self, path: &str) -> Option<&str> {
        self.media_errors
            .get(&path.to_ascii_lowercase())
            .map(String::as_str)
    }

    pub(super) fn skip_image_bytes(&self) -> bool {
        self.skip_image_bytes
    }

    fn record_media_error(&mut self, path: &str, reason: impl Into<String>) {
        self.media_errors
            .entry(path.to_ascii_lowercase())
            .or_insert_with(|| reason.into());
    }

    fn load(
        &mut self,
        source: &mut DocxSource<'_>,
        path: &str,
        budget: &mut DecompressionBudget,
    ) -> Option<Image> {
        if self.skip_image_bytes {
            if !source.has_entry_ci(path) {
                let reason = source
                    .read_error_ci(path)
                    .unwrap_or("the part is missing from the file");
                self.record_media_error(path, reason);
                return None;
            }
            let mime = mime_for(path).map(str::to_string).or_else(|| {
                crate::metafile::format_for_part(path).map(|(kind, _)| match kind {
                    crate::metafile::MetafileKind::Emf => "image/x-emf".to_string(),
                    crate::metafile::MetafileKind::Wmf => "image/x-wmf".to_string(),
                })
            })?;
            let image = Image {
                mime: Some(mime),
                ..Image::default()
            };
            return Some(self.keep(image, None));
        }
        let full = self.total >= self.max_total_media;
        let (image, bytes) = if let Some(mime) = mime_for(path) {
            if full {
                let start =
                    match source.load_part_header_bytes_checked(path, PICTURE_HEADER_LEN, budget) {
                        PartBytesLoad::Bytes(b) => b,
                        PartBytesLoad::Missing => {
                            self.record_media_error(path, "the part is missing from the file");
                            return None;
                        }
                        PartBytesLoad::ReadError(reason) => {
                            self.record_media_error(path, reason);
                            return None;
                        }
                        PartBytesLoad::LimitExceeded => return None,
                    };
                let (width_px, height_px) = crate::image::dims(&start, mime).unzip();
                let image = Image {
                    mime: Some(mime.to_string()),
                    width_px,
                    height_px,
                    ..Image::default()
                };
                self.total = u64::MAX;
                return Some(self.keep(image, None));
            }
            let bytes = match source.load_part_bytes_checked(path, budget) {
                PartBytesLoad::Bytes(b) => b,
                PartBytesLoad::Missing => {
                    self.record_media_error(path, "the part is missing from the file");
                    return None;
                }
                PartBytesLoad::ReadError(reason) => {
                    self.record_media_error(path, reason);
                    return None;
                }
                PartBytesLoad::LimitExceeded => return None,
            };
            if let Err(reason) = crate::image::validate_raster(&bytes, mime) {
                self.record_media_error(path, reason);
            }
            let (width_px, height_px) = crate::image::dims(&bytes, mime).unzip();
            let image = Image {
                mime: Some(mime.to_string()),
                width_px,
                height_px,
                ..Image::default()
            };
            let total = self.total.saturating_add(bytes.len() as u64);
            if total > self.max_total_media {
                self.total = u64::MAX;
                return Some(self.keep(image, None));
            }
            self.total = total;
            return Some(self.keep(image, Some(bytes.into_owned())));
        } else {
            if full && self.checked >= self.max_total_media {
                if !source.has_entry_ci(path) {
                    let reason = source
                        .read_error_ci(path)
                        .unwrap_or("the part is missing from the file");
                    self.record_media_error(path, reason);
                    return None;
                }
                return Some(self.keep(Image::default(), None));
            }
            let bytes = match source.load_part_bytes_checked(path, budget) {
                PartBytesLoad::Bytes(b) => b,
                PartBytesLoad::Missing => {
                    self.record_media_error(path, "the part is missing from the file");
                    return None;
                }
                PartBytesLoad::ReadError(reason) => {
                    self.record_media_error(path, reason);
                    return None;
                }
                PartBytesLoad::LimitExceeded => return None,
            };
            if full {
                self.checked = self.checked.saturating_add(bytes.len() as u64);
            }
            let (kind, compressed_by_extension) = crate::metafile::format_for_part(path)?;
            if let Err(reason) =
                crate::metafile::validate_metafile(kind, &bytes, compressed_by_extension)
            {
                self.record_media_error(path, reason);
            }
            let compressed = compressed_by_extension || crate::metafile::is_gzip_payload(&bytes);
            let raster = crate::metafile::extract_raster(kind, &bytes, compressed)?;
            let image = Image {
                mime: Some(crate::image::MIME_RAW_RGBA.to_string()),
                width_px: Some(raster.width_px),
                height_px: Some(raster.height_px),
                ..Image::default()
            };
            (image, raster.rgba)
        };
        let total = self.total.saturating_add(bytes.len() as u64);
        if full || total > self.max_total_media {
            // Later pictures are left out too, even if they are small.
            self.total = u64::MAX;
            return Some(self.keep(image, None));
        }
        self.total = total;
        Some(self.keep(image, Some(bytes)))
    }

    fn keep(&mut self, mut image: Image, bytes: Option<Vec<u8>>) -> Image {
        image.bytes = Some(self.bytes.len().to_le_bytes().to_vec());
        self.bytes.push(bytes);
        image
    }

    /// Absorb already-placed `Image` and `Chart` payloads from nested `<w:altChunk>`
    /// blocks into this store and replace them with store keys so the parent
    /// [`PicturePlacer`] restores them intact on first occurrence and enforces
    /// repeat budgets on repeated `<w:altChunk>` insertions.
    pub(super) fn absorb_resolved_blocks(&mut self, blocks: &mut [Block]) {
        for_each_large_mut(blocks, &mut |content| match content {
            LargeContent::Image(image) => self.absorb_image(image),
            LargeContent::Chart(chart) => self.absorb_chart(chart),
            LargeContent::Section(_) => {}
        });
    }

    fn absorb_image(&mut self, image: &mut Image) {
        let Some(bytes) = image.bytes.take() else {
            return;
        };
        if self.skip_image_bytes {
            let key = self.bytes.len();
            self.bytes.push(None);
            image.bytes = Some(key.to_le_bytes().to_vec());
            return;
        }
        let full = self.total >= self.max_total_media;
        let total = self.total.saturating_add(bytes.len() as u64);
        let stored = if full || total > self.max_total_media {
            self.total = u64::MAX;
            None
        } else {
            self.total = total;
            Some(bytes)
        };
        let key = self.bytes.len();
        self.bytes.push(stored);
        image.bytes = Some(key.to_le_bytes().to_vec());
    }

    fn absorb_chart(&mut self, chart: &mut Chart) {
        let stored = Chart {
            title: chart.title.take(),
            categories: std::mem::take(&mut chart.categories),
            series: std::mem::take(&mut chart.series),
            ..Chart::default()
        };
        let key = self.charts.len();
        self.charts.push((stored, OnceCell::new()));
        chart.categories = vec![key.to_string()];
    }

    /// Read every supported chart `story.rels` points to and return them by relationship id,
    /// with a key in place of the title, the categories and the series.
    pub(super) fn read_charts(
        &mut self,
        source: &mut DocxSource<'_>,
        story: StoryChartSource<'_>,
        content_parts: &mut ContentParts<'_>,
        text_budget: &TextBudget,
    ) -> crate::error::Result<HashMap<String, Chart>> {
        let StoryChartSource {
            source_part,
            chart_rids,
            rels,
            rels_damaged: _,
            max_xml_general_refs,
        } = story;
        let referenced_paths: HashSet<String> = chart_rids
            .iter()
            .filter_map(|rid| {
                let (target, false) = rels.get(rid)? else {
                    return None;
                };
                crate::opc::resolve_rel_target_checked(source_part, target)
                    .map(|p| p.to_ascii_lowercase())
            })
            .collect();
        let mut targets: Vec<(&String, String)> = rels
            .iter()
            .filter(|(_, (_, external))| !external)
            .map(|(id, (target, _))| (id, normalize_part_from(source_part, target)))
            .filter(|(_, path)| is_authored_chart_part(path))
            .collect();
        targets.sort_unstable();
        targets.truncate(MAX_CHARTS_PER_STORY);
        let mut charts = HashMap::new();
        for (id, path) in targets {
            content_parts.decomp.ensure_within_limit()?;
            let key = match self.charts_by_path.get(&path) {
                Some(key) => *key,
                None => {
                    let path_key = path.to_ascii_lowercase();
                    let is_referenced = referenced_paths.contains(&path_key);
                    let xml = if is_referenced {
                        content_parts.referenced_xml_part(source, &path, false)?
                    } else {
                        source.part_str_ci(&path, content_parts.decomp, max_xml_general_refs)?
                    };
                    if is_referenced {
                        match xml.as_deref() {
                            Some(xml_ref) => {
                                let extracted = chart::extract_text(xml_ref, text_budget);
                                text_budget.ensure_within_limit()?;
                                self.chart_text_by_path.insert(path_key, (extracted, false));
                            }
                            None => {
                                self.chart_text_by_path
                                    .insert(path_key, (String::new(), true));
                            }
                        }
                    }
                    let chart = xml.as_deref().and_then(chart::parse);
                    let key = chart.map(|chart| {
                        self.charts.push((chart, OnceCell::new()));
                        self.charts.len() - 1
                    });
                    self.charts_by_path.insert(path, key);
                    key
                }
            };
            if let Some(key) = key {
                let (chart, _) = &self.charts[key];
                let reference = Chart {
                    kind: chart.kind,
                    categories: vec![key.to_string()],
                    width_px: chart.width_px,
                    height_px: chart.height_px,
                    wireframe: chart.wireframe,
                    shape: chart.shape,
                    ..Chart::default()
                };
                charts.insert(id.clone(), reference);
            }
        }
        Ok(charts)
    }

    /// Collect extracted plain text for charts referenced by `story_xml`, reusing
    /// already-parsed chart parts when possible and reading any non-standard chart
    /// paths under caller budgets.
    pub(super) fn read_story_chart_text(
        &mut self,
        source: &mut DocxSource<'_>,
        story: StoryChartSource<'_>,
        content_parts: &mut ContentParts<'_>,
        text_budget: &TextBudget,
    ) -> crate::error::Result<String> {
        let StoryChartSource {
            source_part,
            chart_rids,
            rels,
            rels_damaged,
            max_xml_general_refs: _,
        } = story;
        if chart_rids.is_empty() {
            return Ok(String::new());
        }
        let mut seen = HashSet::new();
        let mut out = String::new();
        let mut truncated = false;
        for rid in chart_rids {
            if seen.contains(rid.as_str()) {
                continue;
            }
            if seen.len() >= MAX_CHARTS_PER_STORY {
                truncated = true;
                break;
            }
            seen.insert(rid.as_str());
            let Some((target, false)) = rels.get(rid) else {
                if !rels_damaged {
                    content_parts.warnings.push(ContentWarning::UnreadablePart {
                        part: source_part.to_string(),
                        reason: format!("missing relationship {rid} for chart"),
                    });
                }
                continue;
            };
            let Some(path) = crate::opc::resolve_rel_target_checked(source_part, target) else {
                if !rels_damaged {
                    content_parts.warnings.push(ContentWarning::UnreadablePart {
                        part: source_part.to_string(),
                        reason: format!("invalid chart relationship target for {rid}"),
                    });
                }
                continue;
            };
            let key = path.to_ascii_lowercase();
            let text = if let Some((cached, consumed)) = self.chart_text_by_path.get_mut(&key) {
                if *consumed {
                    // Additional distinct rId or story referencing the same chart part:
                    // charge TextBudget BEFORE cloning/appending.
                    text_budget.charge_str(cached);
                    text_budget.ensure_within_limit()?;
                } else {
                    *consumed = true;
                }
                cached.clone()
            } else {
                content_parts.decomp.ensure_within_limit()?;
                let extracted = content_parts
                    .referenced_xml_part(source, &path, false)?
                    .map(|xml| chart::extract_text(&xml, text_budget))
                    .unwrap_or_default();
                text_budget.ensure_within_limit()?;
                self.chart_text_by_path
                    .insert(key, (extracted.clone(), true));
                extracted
            };
            if !text.is_empty() {
                if !out.is_empty() {
                    out.push('\n');
                }
                out.push_str(&text);
            }
        }
        if truncated {
            content_parts.warnings.push(ContentWarning::UnreadablePart {
                part: source_part.to_string(),
                reason: format!(
                    "story references more than {MAX_CHARTS_PER_STORY} chart parts; remaining charts were skipped"
                ),
            });
        }
        Ok(out)
    }
}

/// Story part metadata needed to resolve and extract text from referenced charts.
#[derive(Clone, Copy)]
pub(super) struct StoryChartSource<'a> {
    pub(super) source_part: &'a str,
    pub(super) chart_rids: &'a [String],
    pub(super) rels: &'a Rels,
    pub(super) rels_damaged: bool,
    pub(super) max_xml_general_refs: usize,
}

/// Copies pictures and chart data into parsed blocks.
pub(super) struct PicturePlacer {
    placed: HashSet<usize>,
    /// Bytes that repeated references may still copy. The first reference to a picture
    /// is always filled and does not count.
    repeats_left: usize,
    /// References left without bytes because a limit was reached.
    pub(super) omitted: usize,
    placed_charts: HashSet<usize>,
    /// The same for the data of charts.
    chart_repeats_left: usize,
    pub(super) omitted_charts: usize,
    skip_image_bytes: bool,
}

impl PicturePlacer {
    pub(super) fn new(
        max_repeated_picture_bytes: usize,
        max_repeated_chart_bytes: usize,
        skip_image_bytes: bool,
    ) -> Self {
        Self {
            placed: HashSet::new(),
            repeats_left: max_repeated_picture_bytes,
            omitted: 0,
            placed_charts: HashSet::new(),
            chart_repeats_left: max_repeated_chart_bytes,
            omitted_charts: 0,
            skip_image_bytes,
        }
    }

    /// Replace each key in `blocks` with a copy of the picture's bytes or the chart's data,
    /// or with nothing when a limit is reached: the picture or chart stays in the model as
    /// a placeholder.
    pub(super) fn place(&mut self, store: &PictureStore, blocks: &mut [Block]) {
        for_each_large_mut(blocks, &mut |content| match content {
            LargeContent::Image(image) => self.place_picture(store, image),
            LargeContent::Chart(chart) => self.place_chart(store, chart),
            LargeContent::Section(_) => {}
        });
    }

    fn place_picture(&mut self, store: &PictureStore, image: &mut Image) {
        let Some(key) = image.bytes.take() else {
            return;
        };
        if self.skip_image_bytes {
            return;
        }
        let key = key
            .try_into()
            .map(usize::from_le_bytes)
            .unwrap_or(usize::MAX);
        let Some(Some(bytes)) = store.bytes.get(key) else {
            self.omitted += 1;
            return;
        };
        if !self.placed.insert(key) {
            let Some(left) = self.repeats_left.checked_sub(bytes.len()) else {
                self.omitted += 1;
                return;
            };
            self.repeats_left = left;
        }
        #[cfg(test)]
        crate::util::work::add(crate::util::work::Work::PictureBytes, bytes.len());
        image.bytes = Some(bytes.clone());
    }

    fn place_chart(&mut self, store: &PictureStore, chart: &mut Chart) {
        let Some(key) = chart.categories.pop().and_then(|key| key.parse().ok()) else {
            return;
        };
        let Some((data, size)) = store.charts.get::<usize>(key) else {
            return;
        };
        if !self.placed_charts.insert(key) {
            let size = *size.get_or_init(|| crate::util::debug_size(data));
            let Some(left) = self.chart_repeats_left.checked_sub(size) else {
                self.omitted_charts += 1;
                return;
            };
            self.chart_repeats_left = left;
        }
        chart.title.clone_from(&data.title);
        chart.categories.clone_from(&data.categories);
        chart.series.clone_from(&data.series);
    }
}
