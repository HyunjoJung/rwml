//! Minimal OLE2/CFB access: open the container and read named streams.

use std::io::{Cursor, Read};

use crate::error::{Error, Result};
use crate::util::{u16le, u32le};

/// `.doc` magic — OLE2/CFB compound file header.
pub(crate) fn is_ole2(bytes: &[u8]) -> bool {
    bytes.len() >= 8 && bytes[0..8] == [0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]
}

/// Ends a chain in a sector table ([MS-CFB] 2.3).
const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
/// The largest sector number and directory entry number. Larger ones are reserved.
const LAST_REGULAR: u32 = 0xFFFF_FFFA;

/// The FAT or the MiniFAT: the sector after each sector, and which ones are in use.
struct SectorTable {
    next: Vec<u32>,
    used: Vec<bool>,
    sector_len: u64,
    /// The bytes that the sectors of this table are cut from.
    data_len: u64,
}

impl SectorTable {
    /// Ends a chain at a link that leaves the table, and at a link to a sector that an
    /// earlier link leads to, which is also how `cfb` reads a damaged table.
    fn new(mut next: Vec<u32>, sector_len: u64, data_len: u64) -> Self {
        let mut linked = vec![false; next.len()];
        for link in &mut next {
            if *link <= LAST_REGULAR {
                match linked.get_mut(*link as usize) {
                    Some(linked @ false) => *linked = true,
                    _ => *link = END_OF_CHAIN,
                }
            }
        }
        Self {
            used: vec![false; next.len()],
            next,
            sector_len,
            data_len,
        }
    }

    /// Take the sectors of the chain at `start` that hold its first `len` bytes, and
    /// return how many of these bytes there are before the chain ends or runs into a
    /// sector already in use. No sector is taken twice, so all calls together take no
    /// more steps than there are sectors and calls.
    fn take(&mut self, start: u32, len: u64, mut each: impl FnMut(u32)) -> u64 {
        let mut taken = 0;
        let mut id = start;
        while taken < len {
            let Some(used @ false) = self.used.get_mut(id as usize) else {
                break;
            };
            let next = self.next[id as usize];
            if next > LAST_REGULAR && next != END_OF_CHAIN {
                break;
            }
            #[cfg(all(test, feature = "docx"))]
            crate::util::work::add(crate::util::work::Work::ContainerSectors, 1);
            *used = true;
            each(id);
            let wanted = self.sector_len.min(len - taken);
            let present = self
                .data_len
                .saturating_sub(u64::from(id) * self.sector_len);
            taken += wanted.min(present);
            if present < wanted {
                break;
            }
            id = next;
        }
        taken
    }
}

/// The first stream whose bytes are not all there, share a sector with something else,
/// or have no directory entry leading to them.
///
/// `cfb` opens a file whose chains run into each other by ending one of them, and reads
/// a reserved value in a directory link as no link. What is lost that way may belong to
/// a stream rwml does not use, so all of them are checked. Only the tables are read, in
/// time and memory proportional to the length of the file. `bytes` is a file that `cfb`
/// has opened, with sectors of `sector_len` bytes.
fn damaged_stream(bytes: &[u8], sector_len: usize) -> Option<String> {
    let sector = |id: u32| {
        let start = (id as usize).saturating_add(1).saturating_mul(sector_len);
        let end = start.saturating_add(sector_len).min(bytes.len());
        bytes.get(start..end).unwrap_or_default()
    };
    let numbers = |id: u32| {
        let numbers = sector(id).chunks_exact(4);
        numbers.map(|n| u32::from_le_bytes([n[0], n[1], n[2], n[3]]))
    };
    let sector_count = (bytes.len().div_ceil(sector_len)).saturating_sub(1);

    // The sectors of the FAT: the first 109 in the header, the others in a chain.
    let mut table_sectors: Vec<u32> = (0..109).filter_map(|i| u32le(bytes, 76 + 4 * i)).collect();
    let mut is_table = vec![false; sector_count];
    let mut list = u32le(bytes, 68)?;
    while let Some(seen @ false) = is_table.get_mut(list as usize) {
        *seen = true;
        table_sectors.extend(numbers(list).take(sector_len / 4 - 1));
        list = numbers(list).next_back()?;
    }
    // Some writers fill the unused places with 0, which is a sector number.
    let listed = u32le(bytes, 44)? as usize;
    while table_sectors.len() > listed.max(109) && table_sectors.last() == Some(&0) {
        table_sectors.pop();
    }
    let mut fat = Vec::new();
    for id in table_sectors {
        if let Some(seen @ false) = is_table.get_mut(id as usize) {
            *seen = true;
            fat.extend(numbers(id));
        }
    }
    fat.resize(sector_count, u32::MAX);
    for (link, is_table) in fat.iter_mut().zip(is_table) {
        if is_table {
            *link = u32::MAX;
        }
    }
    let data_len = (bytes.len() - sector_len.min(bytes.len())) as u64;
    let mut fat = SectorTable::new(fat, sector_len as u64, data_len);

    let mut entries: Vec<&[u8]> = Vec::new();
    fat.take(u32le(bytes, 48)?, u64::MAX, |id| {
        entries.extend(sector(id).chunks_exact(128));
    });
    let mut minifat: Vec<u32> = Vec::new();
    fat.take(u32le(bytes, 60)?, u64::MAX, |id| {
        minifat.extend(numbers(id))
    });

    // Where a stream starts and its length, which has 32 bits in files with small sectors.
    let place = |entry: &[u8]| {
        let high = if sector_len > 512 {
            u32le(entry, 124)?
        } else {
            0
        };
        let len = u64::from(high) << 32 | u64::from(u32le(entry, 120)?);
        Some((u32le(entry, 116)?, len))
    };
    let (start, len) = place(entries.first()?)?;
    let mini_len = fat.take(start, len, |_| {});
    minifat.truncate(usize::try_from(len / 64).unwrap_or(usize::MAX));
    let mut minifat = SectorTable::new(minifat, 64, mini_len);
    let mut is_whole = |entry: &[u8]| {
        place(entry).is_some_and(|(start, len)| {
            let table = if len < 4096 { &mut minifat } else { &mut fat };
            table.take(start, len, |_| {}) == len
        })
    };

    // The storage each entry is in, for the entries that a link leads to. Object types:
    // 0 unused, 1 storage, 2 stream, 5 root. A stream has no child.
    let mut storage: Vec<Option<u32>> = vec![None; entries.len()];
    let mut next = vec![(0, 0)];
    while let Some((id, parent)) = next.pop() {
        let Some(found @ None) = storage.get_mut(id as usize) else {
            continue;
        };
        *found = Some(parent);
        let entry = entries[id as usize];
        let mut follow = |at: usize, parent: u32| {
            let link = u32le(entry, at).filter(|&link| link <= LAST_REGULAR);
            next.extend(link.map(|link| (link, parent)));
        };
        follow(68, parent);
        follow(72, parent);
        if entry[66] != 2 {
            follow(76, id);
        }
    }

    let streams = || (0..entries.len()).filter(|&id| entries[id][66] == 2);
    if let Some(id) = streams().find(|&id| storage[id].is_some() && !is_whole(entries[id])) {
        let mut names = vec![entry_name(entries[id])];
        let mut parent = storage[id];
        while let Some(id) = parent.filter(|&id| id != 0) {
            names.push(entry_name(entries[id as usize]));
            parent = storage[id as usize];
        }
        names.reverse();
        return Some(names.join("/"));
    }
    // An entry nothing leads to may be left over from a removed stream. One that is lost
    // still has all its sectors to itself.
    streams()
        .filter(|&id| storage[id].is_none())
        .find(|&id| place(entries[id]).is_some_and(|(_, len)| len > 0) && is_whole(entries[id]))
        .map(|id| entry_name(entries[id]))
}

/// The name in a directory entry without control characters: names such as
/// `\u{1}CompObj` start with one.
fn entry_name(entry: &[u8]) -> String {
    let len = usize::from(u16le(entry, 64).unwrap_or(0)).clamp(2, 64) / 2 - 1;
    let name: Vec<u16> = (0..len).filter_map(|i| u16le(entry, 2 * i)).collect();
    let name = String::from_utf16_lossy(&name);
    name.chars().filter(|c| !c.is_control()).collect()
}

/// An opened compound file backed by an owned byte buffer.
pub(crate) struct Container {
    inner: cfb::CompoundFile<Cursor<Vec<u8>>>,
    damaged_stream: Option<String>,
}

impl Container {
    pub(crate) fn open(bytes: &[u8]) -> Result<Self> {
        if !is_ole2(bytes) {
            return Err(Error::NotOle2);
        }
        let inner = cfb::CompoundFile::open(Cursor::new(bytes.to_vec()))?;
        let damaged_stream = damaged_stream(bytes, inner.version().sector_len());
        Ok(Self {
            inner,
            damaged_stream,
        })
    }

    /// The first stream that cannot be read as it was written, by its path.
    pub(crate) fn damaged_stream(&mut self) -> Option<String> {
        self.damaged_stream.take()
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

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    const SECTOR: usize = 4096;

    /// A compound file with `streams`, each filled with its own byte value.
    fn file_with(storage: &str, streams: &[(String, usize)]) -> Vec<u8> {
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        if !storage.is_empty() {
            file.create_storage_all(storage).unwrap();
        }
        for (index, (name, len)) in streams.iter().enumerate() {
            let mut stream = file.create_new_stream(format!("{storage}/{name}")).unwrap();
            stream
                .write_all(&vec![(index % 200) as u8 + 1; *len])
                .unwrap();
        }
        file.flush().unwrap();
        file.into_inner().into_inner()
    }

    fn check(bytes: &[u8]) -> Option<String> {
        Container::open(bytes).unwrap().damaged_stream()
    }

    /// The offset of the directory entry called `name`.
    fn entry(bytes: &[u8], name: &str) -> usize {
        let name: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        bytes
            .chunks_exact(128)
            .position(|entry| {
                entry.starts_with(&name) && entry[64..66] == [name.len() as u8 + 2, 0]
            })
            .unwrap()
            * 128
    }

    fn put(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn streams_that_share_sectors_are_reported() {
        for len in [3 * SECTOR, 640] {
            let bytes = file_with("", &[("One".into(), len), ("Two".into(), len)]);
            assert_eq!(check(&bytes), None);
            let one = u32le(&bytes, entry(&bytes, "One") + 116).unwrap();
            for shared in [one, one + 1] {
                // Together they are shorter than the file.
                let mut bytes = bytes.clone();
                let two = entry(&bytes, "Two");
                put(&mut bytes, two + 116, shared);
                put(&mut bytes, two + 120, if len < SECTOR { 10 } else { 4096 });
                assert_eq!(check(&bytes).as_deref(), Some("Two"), "{len} {shared}");
            }
        }
    }

    #[test]
    fn a_damaged_stream_is_named_with_its_storages() {
        let mut bytes = file_with("/A/B", &[("Inner".into(), 9000)]);
        let at = entry(&bytes, "Inner");
        put(&mut bytes, at + 120, 90_000);
        assert_eq!(check(&bytes).as_deref(), Some("A/B/Inner"));
    }

    #[test]
    fn a_file_that_ends_within_its_last_sector_is_checked() {
        let bytes = file_with("", &[("One".into(), 3 * SECTOR), ("Two".into(), 5000)]);
        let end = bytes.len() - SECTOR + 5000 % SECTOR;
        assert!(bytes[end..].iter().all(|&byte| byte == 0));
        assert_eq!(check(&bytes[..end]), None);
        assert_eq!(check(&bytes[..end - 1]).as_deref(), Some("Two"));
    }

    #[test]
    fn only_an_entry_that_still_has_its_sectors_is_lost() {
        let bytes = file_with("", &[("One".into(), 5000), ("Two".into(), 5000)]);
        let (one, two) = (entry(&bytes, "One"), entry(&bytes, "Two"));
        let root = entry(&bytes, "Root Entry");
        let link_to_two = [root + 76, one + 68, one + 72]
            .into_iter()
            .find(|&at| u32le(&bytes, at) == Some(((two - root) / 128) as u32))
            .unwrap();
        for no_link in [END_OF_CHAIN, u32::MAX] {
            let mut lost = bytes.clone();
            put(&mut lost, link_to_two, no_link);
            assert_eq!(check(&lost).as_deref(), Some("Two"));

            // What stays behind when a stream is removed: its sectors are free, or in
            // use by another stream.
            let fat = (u32le(&bytes, 76).unwrap() as usize + 1) * SECTOR;
            let start = u32le(&bytes, two + 116).unwrap() as usize;
            let mut removed = lost.clone();
            put(&mut removed, fat + 4 * start, u32::MAX);
            assert_eq!(check(&removed), None);
            let mut reused = lost;
            put(&mut reused, two + 116, u32le(&bytes, one + 116).unwrap());
            assert_eq!(check(&reused), None);
        }
    }

    #[cfg(feature = "docx")]
    #[test]
    fn checking_streams_visits_each_sector_once() {
        use crate::util::work::{during, Work};

        // Every stream starts one mini sector further along the same chain.
        const STREAMS: usize = 1500;
        let streams: Vec<_> = (0..STREAMS).map(|i| (format!("S{i}"), 64)).collect();
        let mut bytes = file_with("", &streams);
        let minifat = u32le(&bytes, 60).unwrap() as usize;
        for index in 0..1000 {
            let at = (minifat + 1) * SECTOR + 4 * index;
            assert_eq!(u32le(&bytes, at), Some(END_OF_CHAIN));
            put(&mut bytes, at, index as u32 + 1);
        }
        let (visited, damaged) = during(Work::ContainerSectors, || check(&bytes));
        assert_eq!(damaged, None);
        assert!(visited <= STREAMS + bytes.len() / SECTOR, "{visited}");
    }

    #[test]
    fn streams_in_deeply_nested_storages_are_checked() {
        const COUNT: usize = 4000;
        let mut file = cfb::CompoundFile::create(Cursor::new(Vec::new())).unwrap();
        for index in 0..2 * COUNT {
            let path = format!("/an entry with a long name {index:04}");
            if index < COUNT {
                file.create_storage(path).unwrap();
            } else {
                file.create_new_stream(path).unwrap();
            }
        }
        file.flush().unwrap();
        let mut bytes = file.into_inner().into_inner();
        // Put each storage into the one before it and the streams into the last one.
        for index in 0..2 * COUNT {
            let at = entry(&bytes, "an entry with a long name 0000") + 128 * index;
            assert_eq!(bytes[at + 66], if index < COUNT { 1 } else { 2 });
            let next = index as u32 + 2;
            let (sibling, child) = match index {
                _ if index < COUNT => (u32::MAX, next),
                _ if index + 1 < 2 * COUNT => (next, u32::MAX),
                _ => (u32::MAX, u32::MAX),
            };
            put(&mut bytes, at + 68, u32::MAX);
            put(&mut bytes, at + 72, sibling);
            put(&mut bytes, at + 76, child);
        }
        let root = entry(&bytes, "Root Entry");
        put(&mut bytes, root + 76, 1);
        assert_eq!(check(&bytes), None);
    }
}
