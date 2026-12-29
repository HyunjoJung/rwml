//! RTF `\pict` image extraction and bounded media budgeting.
//!
//! Supports `\pngblip` and `\jpegblip` payloads encoded as ASCII hex digits or
//! `\binN` raw binary runs, deduplicates `{\*\shppict ...}{\nonshppict ...}`
//! pairs via parser coordination, records `\wmetafile`/`\emfblip`/`\macpict`
//! as unsupported metafile placeholders, and enforces `skip_image_bytes`,
//! `max_total_media_bytes`, and per-document picture count ceilings without
//! preallocating attacker-controlled sizes.

use crate::model::Image;

/// Maximum number of `\pict` destinations processed in one RTF document.
pub(crate) const MAX_PICTURES: usize = 16_384;

/// Format tag inside an RTF `\pict` destination.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PictKind {
    /// No recognized picture type control word observed yet.
    #[default]
    Unknown,
    /// PNG raster (`\pngblip`).
    Png,
    /// JPEG raster (`\jpegblip`).
    Jpeg,
    /// Windows Metafile (`\wmetafile`).
    Wmf,
    /// Enhanced Metafile (`\emfblip`).
    Emf,
    /// QuickDraw / Macintosh picture (`\macpict`).
    MacPict,
}

impl PictKind {
    fn is_raster(self) -> bool {
        matches!(self, PictKind::Png | PictKind::Jpeg)
    }

    fn mime(self) -> Option<&'static str> {
        match self {
            PictKind::Png => Some("image/png"),
            PictKind::Jpeg => Some("image/jpeg"),
            PictKind::Wmf | PictKind::Emf | PictKind::MacPict | PictKind::Unknown => None,
        }
    }
}

/// Result produced when closing an RTF `\pict` group.
#[derive(Debug)]
pub(crate) enum PictOutcome {
    /// Raster PNG/JPEG image extracted within `max_total_media_bytes`.
    Extracted {
        /// Extracted image model node with raw bytes and resolved dimensions.
        image: Image,
        /// Number of raw payload bytes committed against the media budget.
        byte_len: u64,
    },
    /// Raster image opened with `DocumentLimits::skip_image_bytes = true`.
    /// Keeps placeholder dimensions/MIME without triggering `OmittedPictures`.
    PlaceholderRaster(Image),
    /// Raster image omitted because cumulative media bytes exceeded
    /// `DocumentLimits::max_total_media_bytes`.
    OmittedRaster(Image),
    /// Metafile (`\wmetafile`, `\emfblip`, `\macpict`) left as a placeholder
    /// and counted in `FeatureInventory::unsupported_metafiles`.
    UnsupportedMetafile(Image),
    /// Unrecognized or empty `\pict` destination omitted with a warning.
    OmittedOther,
}

/// Incremental builder for one active RTF `\pict` destination.
#[derive(Debug, Default)]
pub(crate) struct PictBuilder {
    kind: PictKind,
    picw_goal: Option<i32>,
    pich_goal: Option<i32>,
    bytes: Vec<u8>,
    pending_nibble: Option<u8>,
    over_budget: bool,
}

impl PictBuilder {
    /// Start a fresh `\pict` builder.
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Process a control word inside `\pict`.
    pub(crate) fn handle_control_word(&mut self, word: &[u8], param: Option<i32>) {
        match word {
            b"pngblip" => self.set_kind(PictKind::Png),
            b"jpegblip" => self.set_kind(PictKind::Jpeg),
            b"wmetafile" => self.set_kind(PictKind::Wmf),
            b"emfblip" => self.set_kind(PictKind::Emf),
            b"macpict" => self.set_kind(PictKind::MacPict),
            b"picwgoal" => {
                self.picw_goal = param.filter(|&v| v > 0);
            }
            b"pichgoal" => {
                self.pich_goal = param.filter(|&v| v > 0);
            }
            _ => {}
        }
    }

    fn set_kind(&mut self, kind: PictKind) {
        self.kind = kind;
        if !kind.is_raster() {
            self.bytes.clear();
            self.bytes.shrink_to_fit();
            self.pending_nibble = None;
        }
    }

    /// Incrementally decode ASCII hex text inside `\pict` without exceeding
    /// `remaining_budget` bytes in memory.
    pub(crate) fn push_hex_text(
        &mut self,
        slice: &[u8],
        skip_image_bytes: bool,
        budget_exhausted: bool,
        remaining_budget: u64,
    ) {
        if !self.kind.is_raster() || skip_image_bytes || self.over_budget {
            return;
        }
        if budget_exhausted {
            if slice.iter().any(|&b| hex_nibble(b).is_some()) {
                self.drop_over_budget();
            }
            return;
        }
        for &b in slice {
            let Some(nibble) = hex_nibble(b) else {
                continue;
            };
            if let Some(hi) = self.pending_nibble.take() {
                if (self.bytes.len() as u64) >= remaining_budget {
                    self.drop_over_budget();
                    return;
                }
                self.bytes.push((hi << 4) | nibble);
            } else {
                self.pending_nibble = Some(nibble);
            }
        }
    }

    /// Append a `\binN` binary payload inside `\pict` within `remaining_budget`.
    pub(crate) fn push_binary(
        &mut self,
        data: &[u8],
        skip_image_bytes: bool,
        budget_exhausted: bool,
        remaining_budget: u64,
    ) {
        self.pending_nibble = None;
        if !self.kind.is_raster() || skip_image_bytes || self.over_budget || data.is_empty() {
            return;
        }
        if budget_exhausted {
            self.drop_over_budget();
            return;
        }
        let next_len = (self.bytes.len() as u64).checked_add(data.len() as u64);
        if next_len.is_none_or(|len| len > remaining_budget) {
            self.drop_over_budget();
            return;
        }
        self.bytes.extend_from_slice(data);
    }

    fn drop_over_budget(&mut self) {
        self.bytes.clear();
        self.bytes.shrink_to_fit();
        self.pending_nibble = None;
        self.over_budget = true;
    }

    /// Finalize the `\pict` destination into a [`PictOutcome`].
    pub(crate) fn finish(self, skip_image_bytes: bool) -> PictOutcome {
        let goal_w = self.picw_goal.and_then(twips_to_px);
        let goal_h = self.pich_goal.and_then(twips_to_px);

        match self.kind {
            PictKind::Png | PictKind::Jpeg => {
                let mime = self.kind.mime().unwrap_or("application/octet-stream");
                if self.over_budget {
                    return PictOutcome::OmittedRaster(Image {
                        bytes: None,
                        mime: Some(mime.to_string()),
                        width_px: goal_w,
                        height_px: goal_h,
                        ..Image::default()
                    });
                }
                if skip_image_bytes {
                    return PictOutcome::PlaceholderRaster(Image {
                        bytes: None,
                        mime: Some(mime.to_string()),
                        width_px: goal_w,
                        height_px: goal_h,
                        ..Image::default()
                    });
                }
                if self.bytes.is_empty() {
                    return PictOutcome::OmittedOther;
                }
                let (width_px, height_px) = match crate::image::dims(&self.bytes, mime) {
                    Some((w, h)) => (Some(w), Some(h)),
                    None => (goal_w, goal_h),
                };
                let byte_len = self.bytes.len() as u64;
                PictOutcome::Extracted {
                    image: Image {
                        bytes: Some(self.bytes),
                        mime: Some(mime.to_string()),
                        width_px,
                        height_px,
                        ..Image::default()
                    },
                    byte_len,
                }
            }
            PictKind::Wmf | PictKind::Emf | PictKind::MacPict => {
                PictOutcome::UnsupportedMetafile(Image {
                    bytes: None,
                    mime: None,
                    width_px: goal_w,
                    height_px: goal_h,
                    ..Image::default()
                })
            }
            PictKind::Unknown => PictOutcome::OmittedOther,
        }
    }
}

fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Convert positive RTF twips (1/1440 inch) to pixels at 96 dpi.
fn twips_to_px(twips: i32) -> Option<u32> {
    if twips <= 0 {
        return None;
    }
    let px = ((i64::from(twips) * 96 + 720) / 1440).clamp(1, i64::from(u32::MAX)) as u32;
    Some(px)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twips_to_px_converts_96_dpi_and_ignores_non_positive() {
        assert_eq!(twips_to_px(1440), Some(96));
        assert_eq!(twips_to_px(720), Some(48));
        assert_eq!(twips_to_px(0), None);
        assert_eq!(twips_to_px(-100), None);
    }

    #[test]
    fn hex_decoding_handles_split_nibbles_and_media_cap() {
        let mut builder = PictBuilder::new();
        builder.handle_control_word(b"pngblip", None);
        builder.handle_control_word(b"picwgoal", Some(1440));
        builder.handle_control_word(b"pichgoal", Some(720));
        builder.push_hex_text(b"89 5", false, false, 4);
        builder.push_hex_text(b"04e47", false, false, 4);
        match builder.finish(false) {
            PictOutcome::Extracted { image, byte_len } => {
                assert_eq!(byte_len, 4);
                assert_eq!(image.bytes.as_deref(), Some(&[0x89, 0x50, 0x4E, 0x47][..]));
                assert_eq!(image.mime.as_deref(), Some("image/png"));
                assert_eq!(image.width_px, Some(96));
                assert_eq!(image.height_px, Some(48));
            }
            other => panic!("expected Extracted, got {other:?}"),
        }

        let mut capped = PictBuilder::new();
        capped.handle_control_word(b"pngblip", None);
        capped.push_hex_text(b"89504e470d", false, false, 4);
        assert!(matches!(
            capped.finish(false),
            PictOutcome::OmittedRaster(_)
        ));
    }
}
