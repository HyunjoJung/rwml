//! Picture bytes of a `.docx`.
//!
//! Each picture part is read once per document. Parsed blocks refer to it by key, and
//! [`PicturePlacer::place`] then copies the bytes in, which is the only place where
//! they are copied. `Image::bytes` is owned public data, so every reference needs its
//! own copy; the placer bounds how much that adds up to.

use std::collections::{HashMap, HashSet};
use std::io::Cursor;

use super::{mime_for, normalize_part, part_bytes, Rels};
use crate::model::{for_each_image_mut, repeat_limits, Block, Image};

/// Budget for the picture bytes read from one document, each part counted once.
const MAX_TOTAL_MEDIA: u64 = 256 << 20;

#[cfg(test)]
thread_local! {
    pub(super) static TEST_MAX_TOTAL_MEDIA: std::cell::Cell<u64> =
        const { std::cell::Cell::new(MAX_TOTAL_MEDIA) };
}

fn max_total_media() -> u64 {
    #[cfg(test)]
    return TEST_MAX_TOTAL_MEDIA.get();
    #[cfg(not(test))]
    MAX_TOTAL_MEDIA
}

/// The picture parts read so far, by key.
#[derive(Default)]
pub(super) struct PictureStore {
    /// `None` for a part that is missing or holds no extractable raster.
    by_path: HashMap<String, Option<Image>>,
    /// Bytes by key, `None` when [`MAX_TOTAL_MEDIA`] was reached.
    bytes: Vec<Option<Vec<u8>>>,
    total: u64,
    full: bool,
}

impl PictureStore {
    /// Read every embedded picture `rels` points to and return them by relationship id,
    /// with a key in place of the bytes. Metafiles are extracted only when they are a
    /// bounded single-DIB wrapper; vector metafiles stay placeholders.
    pub(super) fn read(
        &mut self,
        zip: &mut zip::ZipArchive<Cursor<&[u8]>>,
        rels: &Rels,
    ) -> HashMap<String, Image> {
        let mut targets: Vec<(String, &String)> = rels
            .iter()
            .filter(|(_, (target, external))| {
                !external
                    && (mime_for(target).is_some()
                        || crate::metafile::format_for_part(target).is_some())
            })
            .map(|(id, (target, _))| (normalize_part(target), id))
            .collect();
        // Which pictures fit the budget must not depend on the map's order.
        targets.sort_unstable();
        let mut media = HashMap::new();
        for (path, id) in targets {
            if !self.by_path.contains_key(&path) {
                let image = self.load(zip, &path);
                self.by_path.insert(path.clone(), image);
            }
            if let Some(image) = &self.by_path[&path] {
                media.insert(id.clone(), image.clone());
            }
        }
        media
    }

    fn load(&mut self, zip: &mut zip::ZipArchive<Cursor<&[u8]>>, path: &str) -> Option<Image> {
        if self.full {
            return Some(self.keep(Image::default(), None));
        }
        let bytes = part_bytes(zip, path)?;
        let (image, bytes) = if let Some(mime) = mime_for(path) {
            let (width_px, height_px) = crate::image::dims(&bytes, mime).unzip();
            let image = Image {
                mime: Some(mime.to_string()),
                width_px,
                height_px,
                ..Image::default()
            };
            (image, bytes)
        } else {
            let (kind, compressed_by_extension) = crate::metafile::format_for_part(path)?;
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
        if total > max_total_media() {
            self.full = true;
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
}

/// Copies pictures into parsed blocks. Clone it to fill a second version of the same
/// blocks with the same outcome.
#[derive(Clone)]
pub(super) struct PicturePlacer {
    placed: HashSet<usize>,
    /// Bytes that repeated references may still copy. The first reference to a picture
    /// is always filled and does not count.
    repeats_left: usize,
    /// References left without bytes because a limit was reached.
    pub(super) omitted: usize,
}

impl Default for PicturePlacer {
    fn default() -> Self {
        Self {
            placed: HashSet::new(),
            repeats_left: repeat_limits().pictures,
            omitted: 0,
        }
    }
}

impl PicturePlacer {
    /// Replace each picture key in `blocks` with a copy of the picture's bytes, or with
    /// nothing when a limit is reached: the picture stays in the model as a placeholder.
    pub(super) fn place(&mut self, store: &PictureStore, blocks: &mut [Block]) {
        for_each_image_mut(blocks, &mut |image| {
            let Some(key) = image.bytes.take() else {
                return;
            };
            let key = key
                .try_into()
                .map(usize::from_le_bytes)
                .unwrap_or(usize::MAX);
            let Some(Some(bytes)) = store.bytes.get(key) else {
                self.omitted += 1;
                return;
            };
            if self.placed.contains(&key) {
                let Some(left) = self.repeats_left.checked_sub(bytes.len()) else {
                    self.omitted += 1;
                    return;
                };
                self.repeats_left = left;
            } else {
                self.placed.insert(key);
            }
            #[cfg(test)]
            crate::util::work::add(crate::util::work::Work::PictureBytes, bytes.len());
            image.bytes = Some(bytes.clone());
        });
    }
}
