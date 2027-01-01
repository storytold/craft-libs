//! The Affinity archive: header, the chain of file allocation tables (one per save) and
//! bounded, CRC-checked extraction of named entries such as `doc.dat` and raster tiles.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Read};

use craft_media::ByteSource;

use crate::source::{Src, Walk};
use crate::{Error, stream};

pub const MAGIC: &[u8; 4] = b"\x00\xffKA";
/// Oldest and newest container versions seen in real documents (Affinity 1.x writes 8,
/// Affinity 3 writes 12). Version 7 is described by afread but no sample exists.
pub const VERSIONS: std::ops::RangeInclusive<u16> = 8..=12;
/// `Prsn` (stored byte-reversed): documents. Asset, brush and style libraries share the magic.
const DOCUMENT_KIND: &[u8; 4] = b"nsrP";

/// A save appends one table; real files have one to a few hundred.
const MAX_TABLES: usize = 4096;
/// zstd window ceiling: real documents use a few MiB; this stops a header from reserving gigabytes.
const MAX_ZSTD_WINDOW: u64 = 64 << 20;
/// The maximum size of the first buffer, allocated after decoding one byte.
const FIRST_BUFFER: usize = 64 << 20;

/// What one import may take. Every entry declares its size, which is checked against
/// these limits before anything is allocated, and the decoded length must match it exactly.
///
/// The limits of the document hold for the whole read, documents embedded in it included; the
/// limits of an archive's tables and of a stream hold for each archive and each stream. A caller
/// that opens large files raises them, for example with the size of the file and the free memory,
/// and takes the rest from [`Limits::default`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Largest single entry (`doc.dat` or one tile).
    pub max_entry: usize,
    /// Total bytes extracted over the whole import.
    pub max_total: usize,
    /// Bytes of decoded pixels the pixel layers of one import may hold together, counted as RGBA
    /// (4 bytes a pixel). The entry limits bound what is extracted, not what the layers made of
    /// it cost: a layer of one flat colour needs no entry at all. A layer that alone is over 64
    /// megapixels is read at a lower resolution; layers past this allowance are left out and said.
    pub max_pixel_bytes: usize,
    /// Allocation records read over the whole table chain of an archive. Each save lists every
    /// entry again, so a document with a few hundred saves of a few thousand entries stays far
    /// below the default; tables whose record regions overlap (or a table chain of thousands of
    /// huge tables) can't multiply the work.
    pub max_records: usize,
    /// Bytes of entry names kept by the index of an archive (after lossy UTF-8 decoding, which can
    /// triple a name). Real names (`doc.dat`, `d/12`) are a few bytes each.
    pub max_record_name_bytes: usize,
    /// Objects in one stream (`doc.dat`, or the block that holds an original image).
    pub max_objects: usize,
    /// Values (fields and array elements) decoded from one stream. A value takes about 40 bytes in
    /// memory however few it took in the file (a bool array packs eight in a byte), so the size of
    /// the input alone doesn't bound what parsing allocates: a small compressed entry could
    /// otherwise ask for tens of gigabytes.
    pub max_values: usize,
    /// Visits to layers of the document, counting a shared layer once per link. Pixel mask
    /// layers aren't counted.
    pub max_layers: usize,
    /// Nodes of one curve (anchors and handles), and the geometry work of one outline: its curve
    /// nodes, contours and segments, those of a compound's operands included.
    pub max_outline_nodes: usize,
    /// Characters of all stories together (a story may be shared by many text layers).
    pub max_chars: usize,
    /// Table cells of all tables together (each becomes a text object with its edge lines).
    pub max_cells: usize,
    /// Points of all strokes' pressure curves together (a stroke style may be shared by many layers).
    pub max_pressure_points: usize,
    /// Slots of object lists inspected, page rectangles produced, and outline segments of shapes
    /// retained, plus one unit per spread (including master spreads). Shared objects are visited
    /// once per link, so each visit is charged. The document's own lists of spreads and master
    /// spreads, the outlines of vector masks and artboards, and the rectangles of fill layers
    /// aren't counted. Real documents stay within a few times their layers. The default is about
    /// 30 times the default of [`Limits::max_layers`].
    pub max_work: usize,
    /// Characters of layer names kept in all (each visit of a shared object keeps its own copy).
    /// Each name keeps at most 1,024 characters regardless of this limit. Only hitting the
    /// document-wide limit gives a warning.
    pub max_layer_name_chars: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_entry: 256 << 20,
            max_total: 1 << 30,
            max_pixel_bytes: 2 << 30,
            max_records: 1 << 22,
            max_record_name_bytes: 16 << 20,
            max_objects: 8_000_000,
            max_values: stream::MAX_VALUES,
            max_layers: 500_000,
            max_outline_nodes: 4_000_000,
            max_chars: 16 << 20,
            max_cells: 1 << 18,
            max_pressure_points: 1 << 20,
            max_work: 1 << 24,
            max_layer_name_chars: 16 << 20,
        }
    }
}

/// The container header, all integers little-endian.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub version: u16,
    /// Seen as 0, 4 or 8 in real files; bits 0 and 1 mark container variants that are rejected.
    pub flags: u16,
    pub(crate) fat_offset: u64,
    pub(crate) thumbnail_offset: u64,
    /// Save time in Unix seconds, as written by the application.
    pub saved: u32,
}

/// One FAT record, as of the newest table that mentions its id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub id: u32,
    pub name: String,
    offset: u64,
    size: u64,
    compressed: u64,
    crc: u32,
    compression: u8,
}

impl Entry {
    /// Decompressed size declared by the table.
    pub fn size(&self) -> u64 {
        self.size
    }
}

#[derive(Debug)]
struct IndexedEntry {
    entry: Entry,
    /// An extraction error to return on retry without charging the entry again.
    failed: Option<Error>,
}

#[derive(Debug)]
pub struct Archive<'a> {
    src: Src<'a>,
    pub header: Header,
    /// Head revision of every named, non-deleted entry.
    entries: HashMap<String, IndexedEntry>,
    /// Number of tables (saves) in the chain.
    pub revisions: usize,
    extracted: usize,
    limits: Limits,
    /// Why the source could not be read, the first time it failed.
    unread: Option<ErrorKind>,
}

pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    pub(crate) pos: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(bytes: &'a [u8], pos: usize) -> Self {
        Self { bytes, pos }
    }
    pub(crate) fn remaining(&self) -> usize {
        self.bytes.len().saturating_sub(self.pos)
    }
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.pos.checked_add(n).ok_or(Error::Malformed("length overflow"))?;
        let s = self.bytes.get(self.pos..end).ok_or(Error::Malformed("truncated data"))?;
        self.pos = end;
        Ok(s)
    }
    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let s = self.take(N)?;
        let mut a = [0u8; N];
        a.copy_from_slice(s);
        Ok(a)
    }
    pub(crate) fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.array::<1>()?[0])
    }
    pub(crate) fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    pub(crate) fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    pub(crate) fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.array()?))
    }
}

/// Bytes at the start of a file that hold all of its [`Header`].
pub(crate) const HEADER_LEN: usize = 72;

/// True when `bytes` start with the Affinity container signature (documents and libraries).
pub fn is_affinity(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// Check the signature, version and document kind.
pub fn header(bytes: &[u8]) -> Result<Header, Error> {
    if !is_affinity(bytes) {
        return Err(Error::Malformed("missing container signature"));
    }
    let mut c = Cursor::new(bytes, 4);
    let version = c.u16()?;
    let flags = c.u16()?;
    if !VERSIONS.contains(&version) {
        return Err(Error::Unsupported("unknown container version"));
    }
    if flags & 3 != 0 {
        return Err(Error::Unsupported("container variant"));
    }
    if c.take(4)? != DOCUMENT_KIND {
        return Err(Error::Unsupported("this Affinity file is a library (assets, brushes or styles), not a document"));
    }
    if c.take(4)? != b"#Inf" {
        return Err(Error::Malformed("missing information header"));
    }
    let fat_offset = c.u64()?;
    let thumbnail_offset = c.u64()?;
    c.take(16)?;
    let saved = u32::try_from(c.u64()?).unwrap_or(0);
    c.take(8)?;
    if c.take(4)? != b"Prot" {
        return Err(Error::Malformed("missing protocol header"));
    }
    Ok(Header { version, flags, fat_offset, thumbnail_offset, saved })
}

impl<'a> Archive<'a> {
    /// Read the header and index the allocation tables in `bytes`. Entries are extracted on demand.
    pub fn open(bytes: &'a [u8], limits: Limits) -> Result<Self, Error> {
        Self::open_src(Src::Bytes(bytes), limits)
    }

    /// [`Archive::open`] of a file that is read by ranges: the header and the tables now, and each
    /// entry when it is asked for.
    pub fn open_from(source: &'a (dyn ByteSource + Sync), limits: Limits) -> Result<Self, Error> {
        Self::open_src(Src::Ranges(source), limits)
    }

    pub(crate) fn open_src(src: Src<'a>, limits: Limits) -> Result<Self, Error> {
        let header = header(&src.head(HEADER_LEN)?)?;
        let mut room = src.room();
        let mut records_left = limits.max_records;
        let mut name_bytes_left = limits.max_record_name_bytes;
        // Newest record per id: (table date, table index, record).
        let mut latest: HashMap<u32, (u64, usize, Option<Entry>)> = HashMap::new();
        let mut names: HashMap<u32, String> = HashMap::new();
        let mut seen: HashMap<u64, ()> = HashMap::new();
        let mut next = header.fat_offset;
        let mut tables = 0usize;
        while next != 0 {
            if seen.contains_key(&next) {
                return Err(Error::Malformed("allocation tables form a cycle"));
            }
            tables += 1;
            if tables > MAX_TABLES {
                return Err(Error::Limit("too many saved revisions"));
            }
            let at = next;
            let mut c = Walk::new(src, at);
            let tag = c.array::<4>()?;
            let level = match &tag {
                b"#FAT" => 1,
                b"#FT2" => 2,
                b"#FT3" => 3,
                b"#FT4" => 4,
                _ => return Err(Error::Malformed("missing allocation table")),
            };
            next = c.u64()?;
            if next != 0 {
                room.insert(&mut seen, at, ())?;
            }
            let date = c.u64()?;
            c.skip(24)?;
            let files = c.u32()?;
            c.skip(8)?;
            let dirs = c.u16()?;
            c.skip(1)?;
            for _ in 0..files {
                records_left = records_left.checked_sub(1).ok_or(Error::Limit("too many archive entries"))?;
                let id = c.u32()?;
                let flag = c.u8()?;
                let mut record = None;
                match flag {
                    0 | 1 => {
                        let offset = c.u64()?;
                        let size = c.u64()?;
                        let compressed = c.u64()?;
                        let crc = c.u32()?;
                        let stored = c.u8()?;
                        if level >= 2 {
                            c.skip(4)?;
                        }
                        if level >= 4 {
                            c.skip(4)?;
                        }
                        // Old tables number the methods; newer ones store the method byte itself.
                        let compression = if level <= 2 {
                            match stored {
                                1 => 0x01,
                                2 => 0x41,
                                3 => 0x81,
                                4 => 0xC1,
                                _ => 0,
                            }
                        } else {
                            stored
                        };
                        record = Some(Entry { id, name: String::new(), offset, size, compressed, crc, compression });
                    }
                    2 => {}
                    _ => return Err(Error::Malformed("unknown allocation record")),
                }
                if flag == 0 {
                    let len = usize::from(c.u16()?);
                    // Only the first name of an id is kept: later ones are not even decoded.
                    if names.contains_key(&id) {
                        c.skip(len)?;
                    } else {
                        let name = room.text_checked(c.take(len)?, |len| {
                            name_bytes_left = name_bytes_left.checked_sub(len).ok_or(Error::Limit("archive entry names too long"))?;
                            Ok(())
                        })?;
                        room.insert(&mut names, id, name)?;
                    }
                }
                // Equal dates: the first table in the chain (the newest) wins, as in afread.
                let replace = latest.get(&id).is_none_or(|(d, _, _)| date > *d);
                if replace {
                    room.insert(&mut latest, id, (date, tables, record))?;
                }
            }
            for _ in 0..dirs {
                records_left = records_left.checked_sub(1).ok_or(Error::Limit("too many archive entries"))?;
                let len = usize::from(c.u16()?);
                c.skip(10)?;
                c.skip(len)?;
            }
        }
        let mut entries = HashMap::new();
        for (id, (_, _, record)) in latest {
            if let (Some(mut e), Some(name)) = (record, names.remove(&id)) {
                e.name = room.text(name.as_bytes())?;
                room.insert(&mut entries, name, IndexedEntry { entry: e, failed: None })?;
            }
        }
        Ok(Self { src, header, entries, revisions: tables, extracted: 0, limits, unread: None })
    }

    /// Why the source could not be read or refused memory, when an entry asked for so far could not
    /// be read for that reason ([`Error::Io`]).
    pub(crate) fn unread(&self) -> Option<Error> {
        self.unread.map(Error::Io)
    }

    /// Keeps the error of a document embedded in this one when it ends this read as well
    /// ([`Archive::unread`]).
    pub(crate) fn note_unread<T>(&mut self, embedded: &Result<T, Error>) {
        if let Err(Error::Io(kind)) = embedded {
            self.unread.get_or_insert(*kind);
        }
    }

    /// What the archive reads from, which is also asked for the memory that its entries take.
    pub(crate) fn src(&self) -> Src<'a> {
        self.src
    }

    /// Returns metadata for the live entry without extracting it, or `None` if the name is absent
    /// from the index.
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.get(name).map(|e| &e.entry)
    }

    pub fn entry_names(&self) -> impl Iterator<Item = &str> {
        self.entries.keys().map(String::as_str)
    }

    /// Bytes extracted so far, counted against [`Limits::max_total`].
    pub fn extracted(&self) -> usize {
        self.extracted
    }

    /// The limits the archive was opened with.
    pub(crate) fn limits(&self) -> &Limits {
        &self.limits
    }

    /// What is left of the limits for documents embedded in this one.
    pub(crate) fn remaining(&self) -> Limits {
        Limits { max_total: self.limits.max_total.saturating_sub(self.extracted), ..self.limits }
    }

    /// Count `n` bytes extracted elsewhere (from embedded documents) against this import.
    pub(crate) fn charge(&mut self, n: usize) -> Result<(), Error> {
        let total = self.extracted.checked_add(n).ok_or(Error::Limit("document too large"))?;
        if total > self.limits.max_total {
            return Err(Error::Limit("document too large"));
        }
        self.extracted = total;
        Ok(())
    }

    /// Extract an entry by name. Decompress it as needed, undo its byte predictor, and verify its CRC.
    /// Check the entry's declared unpacked size against both size limits and charge it to the
    /// total budget before extraction. If extraction fails, keep the charge and return the
    /// same error on later requests. Missing entries return [`Error::Malformed`], exceeded
    /// limits return [`Error::Limit`], and [`Error::Io`] stands for a source that could not be read
    /// or that refused the memory for the entry, and for memory that could not be allocated.
    pub fn read(&mut self, name: &str) -> Result<Vec<u8>, Error> {
        let IndexedEntry { entry, failed } = self.entries.get_mut(name).ok_or(Error::Malformed("missing archive entry"))?;
        if let Some(err) = *failed {
            return Err(err);
        }
        let size = usize::try_from(entry.size).map_err(|_| Error::Limit("archive entry too large"))?;
        if size > self.limits.max_entry {
            return Err(Error::Limit("archive entry too large"));
        }
        let total = self.extracted.checked_add(size).ok_or(Error::Limit("document too large"))?;
        if total > self.limits.max_total {
            return Err(Error::Limit("document too large"));
        }
        // Charged before the work, and kept when it fails: an entry that fails its checksum
        // can't be decompressed over and over for free.
        self.extracted = total;
        let result = extract(self.src, entry, size);
        *failed = result.as_ref().err().copied();
        self.note_unread(&result);
        result
    }
}

/// Decodes a compressed entry that declares the given size in bytes.
type Decode = fn(Src<'_>, &mut dyn BufRead, usize) -> Result<Vec<u8>, Error>;

/// Decompress entry `e` of `src` (declared `size` bytes), undo its predictor and check its CRC.
/// Compressed data is read as it is decoded, so its length takes no memory.
fn extract(src: Src<'_>, e: &Entry, size: usize) -> Result<Vec<u8>, Error> {
    if src.range(e.offset, 4)?.as_ref() != b"#Fil" {
        return Err(Error::Malformed("archive entry has no data block"));
    }
    let data = e.offset.checked_add(4).ok_or(Error::Malformed("length overflow"))?;
    let decoded = |decode: Decode| {
        let mut reader = BufReader::new(src.reader(data, e.compressed)?);
        let out = decode(src, &mut reader, size);
        reader.get_ref().failed.map_or(out, |kind| Err(Error::Io(kind)))
    };
    let mut out = match e.compression & 3 {
        1 => decoded(inflate)?,
        2 => decoded(unzstd)?,
        _ => match src.range(data, size)? {
            Cow::Owned(bytes) => bytes,
            Cow::Borrowed(bytes) => src.copy(bytes)?,
        },
    };
    if out.len() != size {
        return Err(Error::Malformed("archive entry size mismatch"));
    }
    unpredict(src, &mut out, e.compression)?;
    if crc32fast::hash(&out) != e.crc {
        return Err(Error::Malformed("archive entry checksum mismatch"));
    }
    Ok(out)
}

/// Adds what `r` decodes to `out`, which then holds at most `size` bytes: a stream that decodes past
/// its declared size is an error. After one byte is decoded, the first buffer holds the smaller of
/// 64 MiB and the declared size. It doubles as it fills, up to `size`. `src` is asked for each
/// buffer once there is a byte to put in it.
fn read_bounded(src: Src<'_>, mut r: impl Read, size: usize, out: &mut Vec<u8>) -> Result<(), Error> {
    let corrupt = |_| Error::Malformed("corrupt compressed entry");
    let mut next = [0];
    while r.read(&mut next).map_err(corrupt)? > 0 {
        let left = size.checked_sub(out.len()).filter(|left| *left > 0).ok_or(Error::Malformed("archive entry size mismatch"))?;
        if out.len() == out.capacity() {
            src.reserve(out, left.min(out.len().max(FIRST_BUFFER)))?;
        }
        out.extend_from_slice(&next);
        let room = (left - 1).min(out.capacity() - out.len());
        if r.by_ref().take(room as u64).read_to_end(out).map_err(corrupt)? < room {
            break;
        }
    }
    Ok(())
}

fn inflate(src: Src<'_>, data: &mut dyn BufRead, size: usize) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    read_bounded(src, flate2::bufread::ZlibDecoder::new(data), size, &mut out)?;
    Ok(out)
}

fn unzstd(src: Src<'_>, mut data: &mut dyn BufRead, size: usize) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    // Entries may hold several concatenated frames.
    while !data.fill_buf().map_err(|_| Error::Malformed("corrupt compressed entry"))?.is_empty() {
        let decoder = ruzstd::decoding::StreamingDecoder::new_with_max_window_size(&mut data, MAX_ZSTD_WINDOW)
            .map_err(|_| Error::Malformed("corrupt compressed entry"))?;
        let before = out.len();
        read_bounded(src, decoder, size, &mut out)?;
        if out.len() == before {
            return Err(Error::Malformed("corrupt compressed entry"));
        }
    }
    Ok(out)
}

/// Undo the byte predictor selected by the high bits of the compression byte, for an entry of `src`.
fn unpredict(src: Src<'_>, b: &mut [u8], compression: u8) -> Result<(), Error> {
    match (compression & 0xC0, compression & 0x20 != 0) {
        (0x00, _) => {}
        (0x40, _) => byte_delta(b),
        (0x80, false) => {
            let mut prev = 0u16;
            for pair in b.as_chunks_mut::<2>().0.iter_mut() {
                let v = u16::from_le_bytes([pair[0], pair[1]]).wrapping_add(prev);
                pair.copy_from_slice(&v.to_le_bytes());
                prev = v;
            }
        }
        (0x80, true) => {
            byte_delta(b);
            // A 64 KiB tile of 16-bit samples is stored as all high bytes, then all low bytes.
            if b.len() == 0x10000 {
                let planes = src.copy(b)?;
                let (hi, lo) = planes.split_at(0x8000);
                for (i, out) in b.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    let (Some(h), Some(l)) = (hi.get(2 * i..2 * i + 2), lo.get(2 * i..2 * i + 2)) else {
                        return Err(Error::Malformed("tile size"));
                    };
                    out.copy_from_slice(&[l[0], h[0], l[1], h[1]]);
                }
            }
        }
        _ => return Err(Error::Unsupported("archive entry predictor")),
    }
    Ok(())
}

fn byte_delta(b: &mut [u8]) {
    let mut prev = 0u8;
    for v in b {
        *v = v.wrapping_add(prev);
        prev = *v;
    }
}
