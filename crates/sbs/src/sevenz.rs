//! A bounded reader for the 7z archives that hold compiled SBS packages.
//!
//! The layout follows `7zFormat.txt` of the LZMA SDK (<https://www.7-zip.org/sdk.html>). Stored, LZMA and LZMA2 folders
//! with one coder are read. Encryption, filters and coder chains give [`Error::Unsupported`].

use crate::sbsar::{Error, Limits, is_description};
use lzma_rust2::{Lzma2Reader, LzmaReader};
use std::collections::HashSet;
use std::io::Read;

pub(crate) const SIGNATURE: [u8; 6] = [0x37, 0x7a, 0xbc, 0xaf, 0x27, 0x1c];
const START_HEADER: usize = 32;
/// The unpacked size up to which [`Limits::expansion`] is not applied.
const SMALL_FOLDER: u64 = 1 << 20;
const MAX_HEADER: u64 = 16 << 20;
const SMALLEST_DICTIONARY: u32 = 4096;

const END: u64 = 0x00;
const HEADER: u64 = 0x01;
const ARCHIVE_PROPERTIES: u64 = 0x02;
const ADDITIONAL_STREAMS: u64 = 0x03;
const MAIN_STREAMS: u64 = 0x04;
const FILES_INFO: u64 = 0x05;
const PACK_INFO: u64 = 0x06;
const UNPACK_INFO: u64 = 0x07;
const SUB_STREAMS: u64 = 0x08;
const SIZE: u64 = 0x09;
const CRC: u64 = 0x0a;
const FOLDER: u64 = 0x0b;
const CODERS_UNPACK_SIZE: u64 = 0x0c;
const NUM_UNPACK_STREAM: u64 = 0x0d;
const EMPTY_STREAM: u64 = 0x0e;
const EMPTY_FILE: u64 = 0x0f;
const ANTI: u64 = 0x10;
const NAMES: u64 = 0x11;
const ENCODED_HEADER: u64 = 0x17;

/// One file of the archive.
pub(crate) struct Member {
    pub path: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Copy)]
enum Coder {
    Stored,
    Lzma { props: u8, dictionary: u32 },
    Lzma2 { dictionary: u32 },
}

/// One unpacked file inside a folder.
struct Stream {
    size: u64,
    crc: Option<u32>,
}

/// The packed bytes of a folder, as a range of the archive.
#[derive(Clone, Copy)]
struct Packed {
    offset: u64,
    size: u64,
    crc: Option<u32>,
}

/// One packed block and the files it unpacks to.
struct Folder {
    coder: Coder,
    packed: Packed,
    unpacked: u64,
    crc: Option<u32>,
    streams: Vec<Stream>,
}

/// Unpack every file of `archive`: the files with data in archive order, then the empty ones. Folder entries are left out.
pub(crate) fn read(archive: &[u8], limits: &Limits) -> Result<Vec<Member>, Error> {
    if archive.len() as u64 > limits.archive_bytes {
        return Err(Error::TooLarge { what: "the archive", limit: limits.archive_bytes });
    }
    let (header, packed_end) = header(archive, limits)?;
    let mut cursor = Cursor(&header);
    if cursor.number()? != HEADER {
        return Err(Error::Invalid("the archive header has an unknown type"));
    }

    let mut folders = Vec::new();
    let mut files = Vec::new();
    loop {
        match cursor.number()? {
            END => break,
            ARCHIVE_PROPERTIES => skip_properties(&mut cursor)?,
            ADDITIONAL_STREAMS => return Err(Error::Unsupported("additional archive streams".into())),
            MAIN_STREAMS if folders.is_empty() => folders = streams_info(&mut cursor, packed_end, limits)?,
            FILES_INFO if files.is_empty() => files = files_info(&mut cursor, limits)?,
            _ => return Err(Error::Invalid("the archive header has an unknown or repeated section")),
        }
    }
    unpack(archive, &folders, files, limits)
}

/// The archive's header, unpacked when the archive stores it packed, and the offset where the packed streams must end.
fn header(archive: &[u8], limits: &Limits) -> Result<(Vec<u8>, u64), Error> {
    if !archive.starts_with(&SIGNATURE) {
        return Err(Error::NotArchive);
    }
    let mut start = Cursor(archive.get(SIGNATURE.len()..START_HEADER).ok_or(Error::Truncated)?);
    if start.byte()? != 0 {
        return Err(Error::Unsupported("this version of the archive format".into()));
    }
    start.byte()?;
    let crc = start.u32()?;
    check_crc(start.0, Some(crc), "the start header")?;
    let (offset, size, crc) = (start.u64()?, start.u64()?, start.u32()?);
    if size > MAX_HEADER {
        return Err(Error::TooLarge { what: "the archive header", limit: MAX_HEADER });
    }
    let packed_end = (START_HEADER as u64).checked_add(offset).ok_or(Error::Truncated)?;
    let bytes = slice(archive, packed_end, size)?;
    check_crc(bytes, Some(crc), "the archive header")?;

    let mut cursor = Cursor(bytes);
    if bytes.first().map(|byte| u64::from(*byte)) != Some(ENCODED_HEADER) {
        return Ok((bytes.to_vec(), packed_end));
    }
    cursor.byte()?;
    let folders = streams_info(&mut cursor, packed_end, limits)?;
    let [folder] = folders.as_slice() else {
        return Err(Error::Invalid("a packed archive header must be one folder"));
    };
    if folder.unpacked > MAX_HEADER {
        return Err(Error::TooLarge { what: "the archive header", limit: MAX_HEADER });
    }
    let [stream] = folder.streams.as_slice() else {
        return Err(Error::Invalid("a packed archive header must be one stream"));
    };
    let mut unpacker = Unpacker::new(archive, folder, limits)?;
    let header = unpacker.read(stream, "the archive header")?;
    unpacker.finish(folder)?;
    Ok((header, packed_end))
}

fn unpack(archive: &[u8], folders: &[Folder], files: Vec<File>, limits: &Limits) -> Result<Vec<Member>, Error> {
    let mut total = 0_u64;
    for folder in folders {
        total = total.saturating_add(folder.unpacked);
    }
    if total > limits.unpacked_bytes {
        return Err(Error::TooLarge { what: "the unpacked archive", limit: limits.unpacked_bytes });
    }

    check_paths(&files)?;
    // Files without data are folder entries or empty files, and take no stream.
    let (with_data, empty): (Vec<File>, Vec<File>) = files.into_iter().partition(|file| file.kind == FileKind::Data);
    let streams: Vec<&Stream> = folders.iter().flat_map(|folder| &folder.streams).collect();
    if with_data.len() != streams.len() {
        return Err(Error::Invalid("the archive's files and data streams differ in number"));
    }
    if with_data.iter().zip(&streams).any(|(file, stream)| is_description(&file.path) && stream.size > limits.description_bytes) {
        return Err(Error::TooLarge { what: "a graph description", limit: limits.description_bytes });
    }

    let mut members = Vec::new();
    let mut paths = with_data.into_iter().map(|file| file.path);
    for folder in folders {
        let mut unpacker = Unpacker::new(archive, folder, limits)?;
        for (stream, path) in folder.streams.iter().zip(paths.by_ref()) {
            let data = unpacker.read(stream, &path)?;
            members.push(Member { path, data });
        }
        unpacker.finish(folder)?;
    }
    let empty_files = empty.into_iter().filter(|file| file.kind == FileKind::Empty);
    members.extend(empty_files.map(|file| Member { path: file.path, data: Vec::new() }));
    Ok(members)
}

/// Refuse paths that would leave the folder an archive is unpacked into, and paths that repeat.
fn check_paths(files: &[File]) -> Result<(), Error> {
    let mut seen = HashSet::new();
    for file in files {
        let path = file.path.as_str();
        if path.contains(['\\', ':', '\0']) || path.split('/').any(|part| matches!(part, "" | "." | "..")) {
            return Err(Error::Invalid("an archive member has an unsafe path"));
        }
        if !seen.insert(path) {
            return Err(Error::Invalid("two archive members have the same path"));
        }
    }
    Ok(())
}

enum Decoder<'a> {
    Stored(&'a [u8]),
    Lzma(LzmaReader<&'a [u8]>),
    Lzma2(Lzma2Reader<&'a [u8]>),
}

impl Decoder<'_> {
    /// Read up to `size` bytes. The vector grows with the data, so a false size cannot reserve memory.
    fn read(&mut self, size: u64) -> Result<Vec<u8>, Error> {
        let mut data = Vec::new();
        match self {
            Self::Stored(reader) => reader.take(size).read_to_end(&mut data),
            Self::Lzma(reader) => reader.take(size).read_to_end(&mut data),
            Self::Lzma2(reader) => reader.take(size).read_to_end(&mut data),
        }
        .map_err(|error| Error::Damaged(error.to_string()))?;
        Ok(data)
    }

    /// Whether packed bytes are left that were not needed.
    fn has_unread_bytes(self) -> bool {
        match self {
            Self::Stored(rest) => !rest.is_empty(),
            Self::Lzma(reader) => {
                let (rest, buffered) = reader.into_parts();
                !(rest.is_empty() && buffered.is_empty())
            }
            Self::Lzma2(reader) => !reader.into_inner().is_empty(),
        }
    }
}

/// Reads the files of one folder in order.
struct Unpacker<'a> {
    decoder: Decoder<'a>,
    /// The checksum of everything read so far, for a folder that has one of its own.
    crc: Option<flate2::Crc>,
}

impl<'a> Unpacker<'a> {
    fn new(archive: &'a [u8], folder: &Folder, limits: &Limits) -> Result<Self, Error> {
        Ok(Self { decoder: decoder(archive, folder, limits)?, crc: folder.crc.map(|_| flate2::Crc::new()) })
    }

    fn read(&mut self, stream: &Stream, what: &str) -> Result<Vec<u8>, Error> {
        let data = self.decoder.read(stream.size)?;
        if data.len() as u64 != stream.size {
            return Err(Error::Truncated);
        }
        check_crc(&data, stream.crc, what)?;
        if let Some(crc) = &mut self.crc {
            crc.update(&data);
        }
        Ok(data)
    }

    /// Check that the folder ends where its header says and matches its own checksum.
    fn finish(mut self, folder: &Folder) -> Result<(), Error> {
        // Reading once more also takes the end mark of the packed data.
        if !self.decoder.read(1)?.is_empty() {
            return Err(Error::Invalid("a folder unpacks to more data than it declares"));
        }
        if self.decoder.has_unread_bytes() {
            return Err(Error::Invalid("a folder has data after its end"));
        }
        if self.crc.map(|crc| crc.sum()) == folder.crc { Ok(()) } else { Err(Error::Checksum("a packed block".into())) }
    }
}

fn decoder<'a>(archive: &'a [u8], folder: &Folder, limits: &Limits) -> Result<Decoder<'a>, Error> {
    if folder.unpacked > SMALL_FOLDER && folder.unpacked > folder.packed.size.saturating_mul(limits.expansion) {
        return Err(Error::Expansion { limit: limits.expansion });
    }
    let packed = slice(archive, folder.packed.offset, folder.packed.size)?;
    check_crc(packed, folder.packed.crc, "a packed block")?;
    // No match can reach back further than the data unpacked so far, so a larger dictionary is not needed.
    let needed = u32::try_from(folder.unpacked).unwrap_or(u32::MAX).max(SMALLEST_DICTIONARY);
    let dictionary = |size: u32| size.clamp(SMALLEST_DICTIONARY, needed).min(lzma_rust2::DICT_SIZE_MAX);
    Ok(match folder.coder {
        Coder::Stored => {
            if folder.packed.size != folder.unpacked {
                return Err(Error::Invalid("a stored folder has two different sizes"));
            }
            Decoder::Stored(packed)
        }
        Coder::Lzma { props, dictionary: size } => {
            let mut reader = LzmaReader::new_with_props(packed, folder.unpacked, props, dictionary(size), None)
                .map_err(|error| Error::Damaged(error.to_string()))?;
            reader.set_relaxed_end_condition(false);
            Decoder::Lzma(reader)
        }
        Coder::Lzma2 { dictionary: size } => Decoder::Lzma2(Lzma2Reader::new(packed, dictionary(size), None)),
    })
}

fn check_crc(data: &[u8], expected: Option<u32>, what: &str) -> Result<(), Error> {
    let Some(expected) = expected else { return Ok(()) };
    let mut crc = flate2::Crc::new();
    crc.update(data);
    if crc.sum() == expected { Ok(()) } else { Err(Error::Checksum(what.to_string())) }
}

fn slice(archive: &[u8], offset: u64, size: u64) -> Result<&[u8], Error> {
    let range = offset.checked_add(size).and_then(|end| Some(usize::try_from(offset).ok()?..usize::try_from(end).ok()?));
    range.and_then(|range| archive.get(range)).ok_or(Error::Truncated)
}

fn skip_properties(cursor: &mut Cursor<'_>) -> Result<(), Error> {
    while cursor.number()? != END {
        let size = cursor.number()?;
        cursor.take(size)?;
    }
    Ok(())
}

/// Read the packed streams, the folders that unpack them, and the files in each folder.
fn streams_info(cursor: &mut Cursor<'_>, packed_end: u64, limits: &Limits) -> Result<Vec<Folder>, Error> {
    let mut id = cursor.number()?;
    let mut packed = Vec::new();
    if id == PACK_INFO {
        packed = pack_info(cursor, packed_end, limits)?;
        id = cursor.number()?;
    }
    let mut folders = Vec::new();
    if id == UNPACK_INFO {
        folders = unpack_info(cursor, &packed, limits)?;
        id = cursor.number()?;
    }
    if folders.len() != packed.len() {
        return Err(Error::Invalid("the archive has packed data that no folder unpacks"));
    }
    if id == SUB_STREAMS {
        sub_streams(cursor, &mut folders, limits)?;
        id = cursor.number()?;
    } else {
        for folder in &mut folders {
            folder.streams.push(Stream { size: folder.unpacked, crc: folder.crc });
        }
    }
    if id == END { Ok(folders) } else { Err(Error::Invalid("the archive's stream list has an unknown section")) }
}

fn pack_info(cursor: &mut Cursor<'_>, packed_end: u64, limits: &Limits) -> Result<Vec<Packed>, Error> {
    let mut offset = cursor.number()?.checked_add(START_HEADER as u64).ok_or(Error::Truncated)?;
    let count = cursor.count(limits)?;
    let mut streams = Vec::new();
    let mut has_crc = false;
    loop {
        match cursor.number()? {
            END => break,
            SIZE if streams.is_empty() => {
                for _ in 0..count {
                    let size = cursor.number()?;
                    let end = offset.checked_add(size).filter(|end| *end <= packed_end).ok_or(Error::Truncated)?;
                    streams.push(Packed { offset, size, crc: None });
                    offset = end;
                }
            }
            CRC if !has_crc && streams.len() == count => {
                has_crc = true;
                for (stream, crc) in streams.iter_mut().zip(cursor.checksums(count)?) {
                    stream.crc = crc;
                }
            }
            CRC if has_crc => return Err(Error::Invalid("the archive's packed stream list has a repeated checksum section")),
            _ => return Err(Error::Invalid("the archive's packed stream list has an unknown section")),
        }
    }
    if streams.len() == count { Ok(streams) } else { Err(Error::Invalid("the archive does not give the sizes of its packed streams")) }
}

fn unpack_info(cursor: &mut Cursor<'_>, packed: &[Packed], limits: &Limits) -> Result<Vec<Folder>, Error> {
    cursor.expect(FOLDER)?;
    let count = cursor.count(limits)?;
    cursor.internal()?;
    if count != packed.len() {
        return Err(Error::Invalid("the archive's folders and packed streams differ in number"));
    }
    let coders = (0..count).map(|_| coder(cursor)).collect::<Result<Vec<_>, _>>()?;
    cursor.expect(CODERS_UNPACK_SIZE)?;
    let mut folders = Vec::new();
    for (coder, packed) in coders.into_iter().zip(packed) {
        folders.push(Folder { coder, packed: *packed, unpacked: cursor.number()?, crc: None, streams: Vec::new() });
    }
    let mut has_crc = false;
    loop {
        match cursor.number()? {
            END => return Ok(folders),
            CRC if !has_crc => {
                has_crc = true;
                for (folder, crc) in folders.iter_mut().zip(cursor.checksums(count)?) {
                    folder.crc = crc;
                }
            }
            CRC => return Err(Error::Invalid("the archive's folder list has a repeated checksum section")),
            _ => return Err(Error::Invalid("the archive's folder list has an unknown section")),
        }
    }
}

fn coder(cursor: &mut Cursor<'_>) -> Result<Coder, Error> {
    if cursor.number()? != 1 {
        return Err(Error::Unsupported("a chain of compression methods".into()));
    }
    let flags = cursor.byte()?;
    if flags & 0xd0 != 0 {
        return Err(Error::Unsupported("a compression method with several streams".into()));
    }
    let method = cursor.take(u64::from(flags & 0x0f))?;
    let properties: &[u8] = if flags & 0x20 == 0 {
        &[]
    } else {
        let size = cursor.number()?;
        cursor.take(size)?
    };
    match (method, properties) {
        ([0x00], []) => Ok(Coder::Stored),
        ([0x03, 0x01, 0x01], [props, a, b, c, d]) => Ok(Coder::Lzma { props: *props, dictionary: u32::from_le_bytes([*a, *b, *c, *d]) }),
        ([0x21], [bits @ 0..=39]) => Ok(Coder::Lzma2 { dictionary: (2 | u32::from(bits & 1)) << (bits / 2 + 11) }),
        ([0x21], [40]) => Ok(Coder::Lzma2 { dictionary: u32::MAX }),
        ([0x00] | [0x03, 0x01, 0x01] | [0x21], _) => Err(Error::Invalid("a compression method has invalid properties")),
        ([0x06, 0xf1, 0x07, ..], _) => Err(Error::Unsupported("encryption".into())),
        _ => Err(Error::Unsupported(format!("the compression method {method:02x?}"))),
    }
}

/// Split each folder into its files.
fn sub_streams(cursor: &mut Cursor<'_>, folders: &mut [Folder], limits: &Limits) -> Result<(), Error> {
    let mut id = cursor.number()?;
    let mut counts = vec![1; folders.len()];
    if id == NUM_UNPACK_STREAM {
        let mut total = 0_usize;
        for count in &mut counts {
            *count = cursor.count(limits)?;
            total = total.saturating_add(*count);
            if total > limits.entries {
                return Err(too_many(limits));
            }
        }
        id = cursor.number()?;
    }

    // The last size of a folder is not stored: it is what the others leave.
    let sizes_stored = id == SIZE;
    for (folder, count) in folders.iter_mut().zip(&counts) {
        let mut left = folder.unpacked;
        for index in 0..*count {
            let size = if index + 1 == *count {
                left
            } else if sizes_stored {
                cursor.number()?
            } else {
                return Err(Error::Invalid("the archive does not give the sizes of its files"));
            };
            left = left.checked_sub(size).ok_or(Error::Invalid("the files of a folder are larger than the folder"))?;
            folder.streams.push(Stream { size, crc: None });
        }
    }
    if sizes_stored {
        id = cursor.number()?;
    }

    // A folder that holds one file and has a checksum does not repeat it here.
    let mut unchecked = Vec::new();
    for folder in folders {
        match folder.streams.as_mut_slice() {
            [stream] if folder.crc.is_some() => stream.crc = folder.crc,
            streams => unchecked.extend(streams),
        }
    }
    if id == CRC {
        let checksums = cursor.checksums(unchecked.len())?;
        for (stream, crc) in unchecked.into_iter().zip(checksums) {
            stream.crc = crc;
        }
        id = cursor.number()?;
    }
    if id == END { Ok(()) } else { Err(Error::Invalid("the archive's file size list has an unknown section")) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Data,
    Empty,
    Directory,
}

struct File {
    path: String,
    kind: FileKind,
}

fn files_info(cursor: &mut Cursor<'_>, limits: &Limits) -> Result<Vec<File>, Error> {
    let count = cursor.count(limits)?;
    // Every file has a name, which ends with a zero of two bytes.
    if count > cursor.0.len() / 2 {
        return Err(Error::Truncated);
    }
    let mut names = Vec::new();
    let mut without_data = vec![false; count];
    let mut empty_files = Vec::new();
    let mut anti = None;
    loop {
        let id = cursor.number()?;
        if id == END {
            break;
        }
        let size = cursor.number()?;
        let mut property = Cursor(cursor.take(size)?);
        match id {
            EMPTY_STREAM => without_data = property.bits(count)?,
            EMPTY_FILE => empty_files = property.bits(without_data.iter().filter(|empty| **empty).count())?,
            ANTI if anti.is_none() => anti = Some(property),
            ANTI => return Err(Error::Invalid("the archive has a repeated deletion marker property")),
            NAMES => {
                property.internal()?;
                names = (0..count).map(|_| property.name()).collect::<Result<Vec<_>, _>>()?;
            }
            // Times, attributes and padding are not needed.
            _ => {}
        }
    }
    if let Some(mut anti) = anti
        && anti.bits(without_data.iter().filter(|empty| **empty).count())?.into_iter().any(|deleted| deleted)
    {
        return Err(Error::Unsupported("deletion markers".into()));
    }
    if names.len() != count {
        return Err(Error::Invalid("the archive does not name its files"));
    }

    let mut empty_files = empty_files.into_iter();
    let kinds = without_data.into_iter().map(|empty| match empty {
        false => FileKind::Data,
        true if empty_files.next() == Some(true) => FileKind::Empty,
        true => FileKind::Directory,
    });
    Ok(names.into_iter().zip(kinds).map(|(path, kind)| File { path, kind }).collect())
}

fn too_many(limits: &Limits) -> Error {
    Error::TooLarge { what: "the number of archive members", limit: limits.entries as u64 }
}

/// The unread rest of a header.
struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take(&mut self, size: u64) -> Result<&'a [u8], Error> {
        let size = usize::try_from(size).map_err(|_| Error::Truncated)?;
        let (head, rest) = self.0.split_at_checked(size).ok_or(Error::Truncated)?;
        self.0 = rest;
        Ok(head)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let (head, rest) = self.0.split_first_chunk::<N>().ok_or(Error::Truncated)?;
        self.0 = rest;
        Ok(*head)
    }

    fn byte(&mut self) -> Result<u8, Error> {
        self.array::<1>().map(|[byte]| byte)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        self.array().map(u64::from_le_bytes)
    }

    /// A number whose first byte tells, by its leading ones, how many low bytes follow. Its other bits are the high part.
    fn number(&mut self) -> Result<u64, Error> {
        let first = self.byte()?;
        let extra = first.leading_ones();
        let mut low = 0;
        for index in 0..extra {
            low |= u64::from(self.byte()?) << (8 * index);
        }
        let high = if extra >= 7 { 0 } else { u64::from(first & (0x7f >> extra)) << (8 * extra) };
        Ok(high | low)
    }

    fn count(&mut self, limits: &Limits) -> Result<usize, Error> {
        let count = self.number()?;
        usize::try_from(count).ok().filter(|count| *count <= limits.entries).ok_or_else(|| too_many(limits))
    }

    fn expect(&mut self, id: u64) -> Result<(), Error> {
        if self.number()? == id { Ok(()) } else { Err(Error::Invalid("a section of the archive header is missing")) }
    }

    /// Refuse a list that is kept in another stream of the archive.
    fn internal(&mut self) -> Result<(), Error> {
        if self.byte()? == 0 { Ok(()) } else { Err(Error::Unsupported("header data in a separate stream".into())) }
    }

    fn bits(&mut self, count: usize) -> Result<Vec<bool>, Error> {
        let bytes = self.take(count.div_ceil(8) as u64)?;
        Ok(bytes.iter().flat_map(|byte| (0..8).map(move |bit| byte & (0x80 >> bit) != 0)).take(count).collect())
    }

    fn checksums(&mut self, count: usize) -> Result<Vec<Option<u32>>, Error> {
        let defined = if self.byte()? == 0 { self.bits(count)? } else { vec![true; count] };
        defined.into_iter().map(|defined| if defined { self.u32().map(Some) } else { Ok(None) }).collect()
    }

    /// A path in UTF-16 that ends with a zero.
    fn name(&mut self) -> Result<String, Error> {
        let mut units = Vec::new();
        loop {
            match self.array().map(u16::from_le_bytes)? {
                0 => break,
                unit => units.push(unit),
            }
        }
        String::from_utf16(&units).map_err(|_| Error::Invalid("an archive member's name is not UTF-16 text"))
    }
}

#[cfg(test)]
pub(crate) mod tests;
