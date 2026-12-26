//! Minimal OLE2/CFB access: open the container and read named streams.

use std::io::{Cursor, Read};

use crate::error::{Error, Result};
use crate::util::{u16le, u32le};

/// `.doc` magic — OLE2/CFB compound file header.
pub(crate) fn is_ole2(bytes: &[u8]) -> bool {
    bytes.len() >= 8 && bytes[0..8] == [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]
}

/// The first directory entry ([MS-CFB] 2.6) that no other entry leads to, when a link in
/// the directory holds a reserved value. `cfb` reads such a link as no link, so the entry
/// is gone from the opened file. Some writers leave a reserved value where there is
/// nothing to link to, which loses no entry.
fn unlinked_stream(bytes: &[u8]) -> Option<String> {
    const LAST_REGULAR: u32 = 0xFFFF_FFFA;
    const NO_STREAM: u32 = 0xFFFF_FFFF;
    const ENTRY_LEN: usize = 128;

    let sector_len = 1usize.checked_shl(u16le(bytes, 30)?.into())?;
    let sector = |id: u32| {
        let start = (id as usize).checked_add(1)?.checked_mul(sector_len)?;
        bytes.get(start..start.checked_add(sector_len)?)
    };
    let sector_count = bytes.len() / sector_len;
    let ids_per_sector = sector_len / 4;

    // The sectors of the FAT: the first 109 in the header, the others in a chain.
    let mut fat: Vec<u32> = (0..109).map_while(|i| u32le(bytes, 76 + 4 * i)).collect();
    let mut difat = u32le(bytes, 68)?;
    while difat < LAST_REGULAR && fat.len() <= sector_count + 109 {
        let ids = sector(difat)?;
        fat.extend((0..ids_per_sector - 1).filter_map(|i| u32le(ids, 4 * i)));
        difat = u32le(ids, sector_len - 4)?;
    }

    let mut entries: Vec<&[u8]> = Vec::new();
    let mut directory = u32le(bytes, 48)?;
    while directory < LAST_REGULAR && entries.len() * ENTRY_LEN < bytes.len() {
        entries.extend(sector(directory)?.chunks_exact(ENTRY_LEN));
        let table = sector(*fat.get(directory as usize / ids_per_sector)?)?;
        directory = u32le(table, 4 * (directory as usize % ids_per_sector))?;
    }

    // Object types: 0 unused, 1 storage, 2 stream, 5 root. A stream has no child.
    let links = |entry: &[u8]| {
        let child = if entry[66] == 2 {
            None
        } else {
            u32le(entry, 76)
        };
        [u32le(entry, 68), u32le(entry, 72), child]
            .into_iter()
            .flatten()
            .filter(|&link| link != NO_STREAM)
            .collect::<Vec<_>>()
    };
    let mut reached = vec![false; entries.len()];
    let mut reserved_link = false;
    let mut next = vec![0u32];
    while let Some(id) = next.pop() {
        reserved_link |= id > LAST_REGULAR;
        if let Some(seen @ false) = reached.get_mut(id as usize) {
            *seen = true;
            next.extend(links(entries[id as usize]));
        }
    }
    if !reserved_link {
        return None;
    }
    let lost = (entries.iter().zip(reached)).find(|(entry, reached)| entry[66] != 0 && !reached)?;
    let name_len = usize::from(u16le(lost.0, 64)?).clamp(2, 64) / 2 - 1;
    let name: Vec<u16> = (0..name_len).filter_map(|i| u16le(lost.0, 2 * i)).collect();
    Some(printable(&String::from_utf16_lossy(&name)))
}

/// `name` without control characters: OLE names such as `\u{1}CompObj` start with one.
fn printable(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).collect()
}

/// `path` without the leading separator and with `/` between storages on every platform.
fn stream_name(path: &std::path::Path) -> String {
    path.components()
        .filter_map(|part| match part {
            std::path::Component::Normal(name) => Some(printable(&name.to_string_lossy())),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// An opened compound file backed by an owned byte buffer.
pub(crate) struct Container {
    inner: cfb::CompoundFile<Cursor<Vec<u8>>>,
    file_len: u64,
    unlinked_stream: Option<String>,
}

impl Container {
    pub(crate) fn open(bytes: &[u8]) -> Result<Self> {
        if !is_ole2(bytes) {
            return Err(Error::NotOle2);
        }
        let inner = cfb::CompoundFile::open(Cursor::new(bytes.to_vec()))?;
        Ok(Self {
            inner,
            file_len: bytes.len() as u64,
            unlinked_stream: unlinked_stream(bytes),
        })
    }

    /// The first stream that the directory no longer links to, that cannot be read to its
    /// full length, or that no longer fits in the file together with the streams before it.
    ///
    /// `cfb` opens a file whose sector chains ([MS-CFB] 2.3) run into each other by ending
    /// one of them. A stream can then hold sectors that belong to another one, which shows
    /// only in the other one being too short. That may be a stream rwml does not use, so
    /// all of them are read. No more than the length of the file is read in total.
    pub(crate) fn damaged_stream(&mut self) -> Option<String> {
        if self.unlinked_stream.is_some() {
            return self.unlinked_stream.clone();
        }
        let streams: Vec<_> = self
            .inner
            .walk()
            .filter(|entry| entry.is_stream())
            .map(|entry| (entry.path().to_path_buf(), entry.len()))
            .collect();
        let mut left = self.file_len;
        streams.into_iter().find_map(|(path, len)| {
            let fits = left.checked_sub(len);
            left = fits.unwrap_or(0);
            let read = fits.is_some()
                && self
                    .inner
                    .open_stream(&path)
                    .and_then(|mut stream| std::io::copy(&mut stream, &mut std::io::sink()))
                    .is_ok_and(|read| read == len);
            (!read).then(|| stream_name(&path))
        })
    }

    /// Read a root-level stream by name, e.g. `"WordDocument"`. Returns `None`
    /// when the stream does not exist (so callers can try alternates).
    pub(crate) fn stream(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        let path = format!("/{name}");
        if !self.inner.exists(&path) || !self.inner.is_stream(&path) {
            return Ok(None);
        }
        let mut s = self.inner.open_stream(&path)?;
        let mut buf = Vec::new();
        s.read_to_end(&mut buf)?;
        if buf.len() as u64 != s.len() {
            return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
        }
        Ok(Some(buf))
    }

    /// Read a required stream, erroring if absent.
    pub(crate) fn required(&mut self, name: &'static str) -> Result<Vec<u8>> {
        self.stream(name)?.ok_or(Error::MissingStream(name))
    }
}
