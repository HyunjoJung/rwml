//! Exporters: pure folds over the [`crate::model::DocModel`] into Markdown (GFM)
//! and semantic HTML. They never touch the binary format.

use crate::error::{Error, Result};

pub(crate) mod html;
pub(crate) mod markdown;

pub(crate) struct BoundedString {
    buf: String,
    max_bytes: usize,
    reported_limit: usize,
    format: &'static str,
}

impl BoundedString {
    pub(crate) fn new(max_bytes: usize, format: &'static str) -> Self {
        Self::with_reported_limit(max_bytes, max_bytes, format)
    }

    pub(crate) fn with_reported_limit(
        max_bytes: usize,
        reported_limit: usize,
        format: &'static str,
    ) -> Self {
        Self {
            buf: String::new(),
            max_bytes,
            reported_limit,
            format,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub(crate) fn remaining(&self) -> usize {
        self.max_bytes.saturating_sub(self.buf.len())
    }

    pub(crate) fn check_additional(&self, additional: usize) -> Result<()> {
        if self
            .buf
            .len()
            .checked_add(additional)
            .is_none_or(|total| total > self.max_bytes)
        {
            return Err(Error::Render(format!(
                "{} export output exceeds the configured {}-byte limit",
                self.format, self.reported_limit
            )));
        }
        Ok(())
    }

    pub(crate) fn push_str(&mut self, s: &str) -> Result<()> {
        self.check_additional(s.len())?;
        self.buf.push_str(s);
        Ok(())
    }

    pub(crate) fn push(&mut self, ch: char) -> Result<()> {
        self.check_additional(ch.len_utf8())?;
        self.buf.push(ch);
        Ok(())
    }

    pub(crate) fn into_inner(self) -> String {
        self.buf
    }
}

pub(crate) fn estimated_data_uri_len(image: &crate::model::Image) -> Option<usize> {
    let (mime, bytes) = crate::image::inlineable_data_uri_parts(image)?;
    let b64_len = bytes.len().div_ceil(3).saturating_mul(4);
    Some("data:".len() + mime.len() + ";base64,".len() + b64_len)
}
