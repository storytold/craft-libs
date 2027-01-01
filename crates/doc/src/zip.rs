//! A ZIP reader for `.pcraft` bundles: STORE and DEFLATE entries, found through the central
//! directory, CRC-checked. No ZIP64, no encryption, no archives split across disks.

use std::borrow::Cow;
use std::cell::RefCell;
#[cfg(feature = "pcraft-pixels")]
use std::collections::HashMap;
#[cfg(feature = "pcraft-pixels")]
use std::hash::{BuildHasher, RandomState};
use std::io::Read;
use std::ops::Range;

use crate::source::{self, Ahead, Src};
use crate::{Budget, Error, malformed};

const LOCAL_SIG: u32 = 0x0403_4b50;
const CENTRAL_SIG: u32 = 0x0201_4b50;
const EOCD_SIG: u32 = 0x0605_4b50;
const ZIP64_LOCATOR_SIG: u32 = 0x0706_4b50;
const EOCD_LEN: usize = 22;
const CENTRAL_LEN: usize = 46;
const LOCAL_LEN: usize = 30;
const LOCATOR_LEN: usize = 20;
/// Most bytes at the end of the file that the end record and what is looked for before it take.
const TAIL_LEN: usize = LOCATOR_LEN + EOCD_LEN + u16::MAX as usize;

/// The largest central directory read from a file that is not in memory: about 1 KiB for each of
/// the most entries it can list.
const MAX_DIRECTORY: usize = 64 << 20;

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    let s = b.get(at..at.checked_add(2)?)?;
    Some(u16::from_le_bytes([*s.first()?, *s.get(1)?]))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    let s = b.get(at..at.checked_add(4)?)?;
    Some(u32::from_le_bytes([*s.first()?, *s.get(1)?, *s.get(2)?, *s.get(3)?]))
}

fn truncated() -> Error {
    malformed("truncated ZIP archive")
}

/// One entry of the central directory.
#[derive(Clone)]
pub(crate) struct Entry {
    /// Where its name is in the central directory.
    name: Range<usize>,
    flags: u16,
    method: u16,
    crc: u32,
    compressed: u64,
    size: u64,
    /// Where the entry's local header is in the file.
    local: u64,
}

/// The central directory: where it is in the file, and how many entries it says it has.
struct Directory {
    at: u64,
    size: usize,
    count: usize,
}

/// Where the record of the end of the archive is in `tail`, the end of the file from `start` on. The
/// archive's comment may itself hold the signature, so this is a record whose comment ends the file and
/// whose central directory ends where the record starts.
fn end_record(tail: &[u8], start: u64) -> Option<usize> {
    let last = tail.len().checked_sub(EOCD_LEN)?;
    (last.saturating_sub(65535)..=last).rev().find(|&i| {
        let comment_end = u16_at(tail, i + 20).map(|n| i + EOCD_LEN + usize::from(n));
        let dir_end = u32_at(tail, i + 16).zip(u32_at(tail, i + 12)).map(|(off, size)| u64::from(off) + u64::from(size));
        u32_at(tail, i) == Some(EOCD_SIG) && comment_end == Some(tail.len()) && dir_end == Some(start + i as u64)
    })
}

/// Finds the central directory from the record at the end of the file.
fn directory(src: Src, control: Option<&crate::cancel::Control<'_>>) -> Result<Directory, Error> {
    let len = src.len();
    let end = |most: usize| {
        let len_read = usize::try_from(len).unwrap_or(usize::MAX).min(most);
        let start = len - len_read as u64;
        Ok::<_, Error>((start, src.range(start, len_read, control)?))
    };
    if len < EOCD_LEN as u64 {
        return Err(malformed("not a ZIP archive (too short)"));
    }
    // More is read only while the record is not found: the bytes before it may be those of an entry.
    let (mut most, mut tail, mut found) = (EOCD_LEN, Cow::Borrowed(&[][..]), None);
    while found.is_none() && tail.len() < TAIL_LEN && (tail.len() as u64) < len {
        let start;
        (start, tail) = end(most)?;
        found = end_record(&tail, start);
        most = (most * 16).min(TAIL_LEN);
    }
    let eocd = found.ok_or_else(|| {
        if tail.windows(LOCATOR_LEN + EOCD_LEN).any(|w| u32_at(w, 0) == Some(ZIP64_LOCATOR_SIG)) {
            Error::Unsupported("ZIP64 archives are not supported".into())
        } else {
            malformed("ZIP end of central directory not found")
        }
    })?;
    let disk = u16_at(&tail, eocd + 4).ok_or_else(truncated)?;
    let dir_disk = u16_at(&tail, eocd + 6).ok_or_else(truncated)?;
    let count = usize::from(u16_at(&tail, eocd + 10).ok_or_else(truncated)?);
    if disk != 0 || dir_disk != 0 {
        return Err(Error::Unsupported("ZIP archives split across disks are not supported".into()));
    }
    let size = u32_at(&tail, eocd + 12).ok_or_else(truncated)? as usize;
    if matches!(src, Src::Ranges(_)) && size > MAX_DIRECTORY {
        return Err(Error::LimitExceeded(format!("the ZIP central directory is {size} bytes, more than the limit ({MAX_DIRECTORY})")));
    }
    let at = u32_at(&tail, eocd + 16).ok_or_else(truncated)?;
    Ok(Directory { at: u64::from(at), size, count })
}

/// Where the data of the entry with its local header at `local` starts and ends.
fn data(src: Src, local: u64, compressed: u64, control: Option<&crate::cancel::Control<'_>>) -> Result<Range<u64>, Error> {
    let len = usize::try_from(src.len().saturating_sub(local)).unwrap_or(usize::MAX).min(LOCAL_LEN);
    let header = src.range(local, len, control).map_err(|e| match e {
        Error::Malformed(_) => malformed("bad ZIP local header"),
        e => e,
    })?;
    if u32_at(&header, 0) != Some(LOCAL_SIG) {
        return Err(malformed("bad ZIP local header"));
    }
    let name = u64::from(u16_at(&header, 26).ok_or_else(truncated)?);
    let extra = u64::from(u16_at(&header, 28).ok_or_else(truncated)?);
    let start = local + LOCAL_LEN as u64 + name + extra;
    let end = src.end_of(start, compressed).ok_or_else(|| malformed("ZIP entry data out of range"))?;
    Ok(start..end)
}

/// The place of the first entry of each name, by the name's hash.
#[cfg(feature = "pcraft-pixels")]
pub(crate) struct Index {
    hasher: RandomState,
    places: HashMap<u64, usize>,
}

pub(crate) struct Zip<'a> {
    src: Src<'a>,
    directory: Cow<'a, [u8]>,
    entries: Cow<'a, [Entry]>,
}

impl<'a> Zip<'a> {
    /// The archive `src`. The local header of each entry is checked here when the file is in
    /// memory, and otherwise when the entry is read.
    pub(crate) fn open(src: Src<'a>, control: Option<&crate::cancel::Control<'_>>) -> Result<Self, Error> {
        crate::cancel::check(control)?;
        let Directory { at, size: dir_size, count } = directory(src, control)?;
        let directory = src.range(at, dir_size, control)?;
        let mut entries = Vec::with_capacity(count.min(dir_size / CENTRAL_LEN));
        let mut p = 0;
        for _ in 0..count {
            crate::cancel::check(control)?;
            if u32_at(&directory, p) != Some(CENTRAL_SIG) || p + CENTRAL_LEN > dir_size {
                return Err(malformed("bad ZIP central directory entry"));
            }
            let field16 = |o: usize| u16_at(&directory, p + o).ok_or_else(truncated);
            let field32 = |o: usize| u32_at(&directory, p + o).ok_or_else(truncated);
            let (flags, method, crc) = (field16(8)?, field16(10)?, field32(16)?);
            let (compressed, size, local) = (field32(20)?, field32(24)?, field32(42)?);
            let (name_len, extra_len, comment_len) = (usize::from(field16(28)?), usize::from(field16(30)?), usize::from(field16(32)?));
            if compressed == u32::MAX || size == u32::MAX || local == u32::MAX {
                return Err(Error::Unsupported("ZIP64 entries are not supported".into()));
            }
            let (compressed, size, local) = (u64::from(compressed), u64::from(size), u64::from(local));
            let name_start = p + CENTRAL_LEN;
            let name_end = name_start + name_len;
            let next = name_end + extra_len + comment_len;
            if next > dir_size {
                return Err(malformed("ZIP central directory entry out of range"));
            }
            if matches!(src, Src::Bytes(_)) {
                data(src, local, compressed, control)?;
            }
            entries.push(Entry { name: name_start..name_end, flags, method, crc, compressed, size, local });
            p = next;
        }
        Ok(Zip { src, directory, entries: Cow::Owned(entries) })
    }

    /// This archive again, with the central directory it has read.
    #[cfg(feature = "pcraft-pixels")]
    pub(crate) fn share(&self) -> Zip<'_> {
        Zip { src: self.src, directory: Cow::Borrowed(&self.directory), entries: Cow::Borrowed(&self.entries) }
    }

    /// The bytes of the central directory.
    pub(crate) fn directory_size(&self) -> u64 {
        self.directory.len() as u64
    }

    /// The bytes by which the entries are larger packed than unpacked, added up.
    pub(crate) fn padding(&self) -> u64 {
        self.entries.iter().map(|e| e.compressed.saturating_sub(e.size)).sum()
    }

    fn name(&self, e: &Entry) -> &[u8] {
        self.directory.get(e.name.clone()).unwrap_or_default()
    }

    /// The first entry named `name`. Each call walks the central directory; for many lookups,
    /// use [`Zip::index`].
    pub(crate) fn find(&self, name: &str, control: Option<&crate::cancel::Control<'_>>) -> Result<Option<&Entry>, Error> {
        for e in self.entries.iter() {
            crate::cancel::check(control)?;
            if self.name(e) == name.as_bytes() {
                return Ok(Some(e));
            }
        }
        Ok(None)
    }

    /// Where the entries are, for [`Zip::indexed`], built in one walk of the central directory.
    #[cfg(feature = "pcraft-pixels")]
    pub(crate) fn index(&self, control: Option<&crate::cancel::Control<'_>>) -> Result<Index, Error> {
        // random/source: allow(the hashes are only looked up in this index, and `indexed` compares the names)
        let hasher = RandomState::new();
        let mut places = HashMap::with_capacity(self.entries.len());
        for (i, e) in self.entries.iter().enumerate() {
            crate::cancel::check(control)?;
            places.entry(hasher.hash_one(self.name(e))).or_insert(i);
        }
        Ok(Index { hasher, places })
    }

    /// The first entry named `name`, as [`Zip::find`] gives it, found with the [`Zip::index`] of this
    /// archive.
    #[cfg(feature = "pcraft-pixels")]
    pub(crate) fn indexed(&self, index: &Index, name: &str, control: Option<&crate::cancel::Control<'_>>) -> Result<Option<&Entry>, Error> {
        let Some(&place) = index.places.get(&index.hasher.hash_one(name.as_bytes())) else { return Ok(None) };
        match self.entries.get(place).filter(|e| self.name(e) == name.as_bytes()) {
            Some(entry) => Ok(Some(entry)),
            // Another name with the same hash comes first.
            None => self.find(name, control),
        }
    }

    /// The size that the entry unpacks to, as the central directory gives it.
    pub(crate) fn size(e: &Entry) -> u64 {
        e.size
    }

    /// The entry's bytes, decompressed and CRC-checked; their size is checked against `max` and
    /// counted against `budget` first. For a file that is not in memory, the packed size counts when it
    /// is the larger one.
    pub(crate) fn read(&self, e: &Entry, max: u64, budget: &mut Budget, what: &str) -> Result<Vec<u8>, Error> {
        if e.flags & 1 != 0 {
            return Err(Error::Unsupported(format!("{what} is encrypted")));
        }
        if !matches!(e.method, 0 | 8) {
            return Err(Error::Unsupported(format!("{what} uses ZIP compression method {}", e.method)));
        }
        // An entry may be larger packed than unpacked, and a file that is not in memory is read then.
        let counted = match self.src {
            Src::Bytes(_) => e.size,
            Src::Ranges(_) => e.size.max(e.compressed),
        };
        if counted > max {
            return Err(Error::LimitExceeded(format!("{what} is {counted} bytes, more than the limit ({max})")));
        }
        budget.take(counted, what)?;
        let packed = data(self.src, e.local, e.compressed, budget.control)?;
        let size = usize::try_from(e.size).map_err(|_| Error::LimitExceeded(format!("{what} does not fit in memory")))?;
        let wrong_size = || malformed(format!("{what} has the wrong size"));
        if e.method == 0 && e.compressed != e.size {
            return Err(wrong_size());
        }
        // DEFLATE expands at most 1032 times.
        let expanded = usize::try_from(e.compressed.saturating_mul(1032)).unwrap_or(usize::MAX);
        let mut data = Vec::with_capacity(size.min(expanded));
        let failed = RefCell::new(None);
        let input = source::Reader { src: self.src, at: packed.start, end: packed.end, failed: &failed };
        let mut input = crate::cancel::Reader::new(input, budget.control);
        let read = if e.method == 0 {
            input.read_to_end(&mut data)
        } else {
            let decoder = flate2::read::DeflateDecoder::new(input);
            crate::cancel::Reader::new(decoder, budget.control).take(e.size + 1).read_to_end(&mut data)
        };
        if let Some(why) = failed.take() {
            return Err(Error::Read(why));
        }
        read.map_err(|err| malformed(format!("{what}: {err}")))?;
        if data.len() != size {
            return Err(wrong_size());
        }
        let mut crc = flate2::Crc::new();
        for chunk in data.chunks(crate::cancel::CHUNK) {
            budget.check_cancelled()?;
            crc.update(chunk);
        }
        if crc.sum() != e.crc {
            return Err(malformed(format!("{what} failed its CRC check")));
        }
        Ok(data)
    }
}

/// Does a local header in `src` name `name`? Walks the local headers from the start, for a file
/// whose central directory is missing or damaged; stops at an entry whose size is only in a data
/// descriptor. The headers are read in blocks that grow to 64 KiB, so a file of many small entries takes
/// few reads, and that start small again after an entry too long for a block. A block can hold data of entries.
pub(crate) fn local_names_include(src: Src, name: &str, control: Option<&crate::cancel::Control<'_>>) -> Result<bool, Error> {
    let mut ahead = Ahead::new(src, LOCAL_LEN);
    let mut at = 0u64;
    while let Some(left) = src.len().checked_sub(at) {
        let header = ahead.range(at, usize::try_from(left).unwrap_or(usize::MAX).min(LOCAL_LEN), control)?;
        if u32_at(header, 0) != Some(LOCAL_SIG) {
            break;
        }
        crate::cancel::check(control)?;
        let (Some(flags), Some(compressed), Some(name_len), Some(extra_len)) =
            (u16_at(header, 6), u32_at(header, 18), u16_at(header, 26), u16_at(header, 28))
        else {
            break;
        };
        let name_fits = left - header.len() as u64 >= u64::from(name_len);
        if usize::from(name_len) == name.len() && name_fits && ahead.range(at + LOCAL_LEN as u64, name.len(), control)? == name.as_bytes() {
            return Ok(true);
        }
        if flags & 8 != 0 {
            break;
        }
        let size = LOCAL_LEN as u64 + u64::from(name_len) + u64::from(extra_len) + u64::from(compressed);
        let Some(next) = at.checked_add(size) else { break };
        at = next;
    }
    Ok(false)
}

#[cfg(all(test, feature = "pcraft-pixels"))]
mod tests {
    use super::*;
    use crate::integration::common::{store, zip};

    #[test]
    fn indexed_lookup_keeps_the_first_duplicate_after_a_hash_collision() {
        let name = "duplicate";
        let bytes = zip(&[store("other", b""), store(name, b"first"), store(name, b"second")]);
        let zip = Zip::open(Src::Bytes(&bytes), None).unwrap();
        let first = zip.find(name, None).unwrap().unwrap();
        assert!(std::ptr::eq(first, &zip.entries[1]));

        let mut index = zip.index(None).unwrap();
        let indexed = |index: &Index| zip.indexed(index, name, None).unwrap().unwrap();
        assert!(std::ptr::eq(first, indexed(&index)));

        // Make the name's hash point to the earlier entry with a different name.
        index.places.insert(index.hasher.hash_one(name.as_bytes()), 0);
        assert!(std::ptr::eq(first, indexed(&index)));
    }
}
