//! Images built in memory, and checks written apart from the crate's own code.

use craft_udf::{Data, Entry, FirstDir, ImageFile, Report, Source, WriteOptions};
use std::io::Cursor;

pub const SECTOR: usize = craft_udf::SECTOR_SIZE;

pub fn options(label: &str) -> WriteOptions {
    let mut options = WriteOptions::new(label);
    options.unix_time = 1_700_000_000;
    options
}

pub fn file(path: &str, bytes: &[u8]) -> ImageFile {
    ImageFile::new(path, Source::Bytes(bytes.to_vec()))
}

/// Bytes that differ from file to file and from position to position.
pub fn pattern(len: usize, salt: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(7).wrapping_add(salt)).collect()
}

pub fn bridge(first: Option<&FirstDir>, files: &[ImageFile]) -> (Vec<u8>, Report) {
    let mut image = Vec::new();
    let report = craft_udf::write_bridge(&mut image, first, files, &options("TEST")).unwrap();
    (image, report)
}

pub fn udf250(files: &[ImageFile], dirs: &[&str]) -> (Vec<u8>, Report) {
    let dirs: Vec<String> = dirs.iter().map(|d| d.to_string()).collect();
    let mut image = Vec::new();
    let report = craft_udf::write_udf250(&mut image, files, &dirs, &options("TEST")).unwrap();
    (image, report)
}

pub fn list_udf(image: &[u8]) -> Vec<Entry> {
    craft_udf::list_udf(&mut Cursor::new(image)).unwrap()
}

pub fn list_iso(image: &[u8]) -> Vec<Entry> {
    craft_udf::list_iso9660(&mut Cursor::new(image)).unwrap()
}

pub fn find<'a>(entries: &'a [Entry], path: &str) -> &'a Entry {
    entries.iter().find(|e| e.path == path).unwrap_or_else(|| panic!("{path} is not in {:?}", paths(entries)))
}

pub fn paths(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|e| e.path.as_str()).collect()
}

/// An entry's bytes, read from the image through its extents.
pub fn read(image: &[u8], entry: &Entry) -> Vec<u8> {
    match &entry.data {
        Data::Embedded(bytes) => bytes.clone(),
        Data::Extents(extents) => {
            let mut out = Vec::new();
            for extent in extents {
                let start = extent.sector as usize * SECTOR;
                out.extend_from_slice(&image[start..start + extent.length as usize]);
            }
            out.truncate(entry.size as usize);
            out
        }
    }
}

pub fn sector(image: &[u8], n: usize) -> &[u8] {
    &image[n * SECTOR..(n + 1) * SECTOR]
}

pub fn le16(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

pub fn le32(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

pub fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes(b[at..at + 4].try_into().unwrap())
}

/// CRC-ITU-T (ECMA-167 1/7.2.6) from a table built here, apart from the crate's bitwise one.
pub fn crc(data: &[u8]) -> u16 {
    static TABLE: std::sync::OnceLock<Vec<u16>> = std::sync::OnceLock::new();
    let table = TABLE.get_or_init(|| {
        (0..256u16)
            .map(|i| {
                let mut c = i << 8;
                for _ in 0..8 {
                    c = if c & 0x8000 != 0 { (c << 1) ^ 0x1021 } else { c << 1 };
                }
                c
            })
            .collect()
    });
    data.iter().fold(0u16, |c, &b| (c << 8) ^ table[usize::from((c >> 8) as u8 ^ b)])
}

/// A descriptor tag at `at` (ECMA-167 3/7.2): its identifier, version and location, when its
/// checksum and CRC are right.
pub fn tag(buf: &[u8], at: usize) -> Option<(u16, u16, u32)> {
    let t = buf.get(at..at + 16)?;
    let sum = t.iter().enumerate().filter(|(i, _)| *i != 4).fold(0u8, |s, (_, b)| s.wrapping_add(*b));
    let crc_len = usize::from(le16(t, 10));
    let body = buf.get(at + 16..at + 16 + crc_len)?;
    (sum == t[4] && crc(body) == le16(t, 8)).then(|| (le16(t, 0), le16(t, 2), le32(t, 12)))
}

/// Recomputes the checksum and CRC of the tag at `at`, as far as `buf` holds what the tag covers.
pub fn fix_tag(buf: &mut [u8], at: usize) {
    let Some(t) = buf.get(at..at + 16) else { return };
    let crc_len = usize::from(le16(t, 10));
    if let Some(body) = buf.get(at + 16..at + 16 + crc_len) {
        let c = crc(body);
        buf[at + 8..at + 10].copy_from_slice(&c.to_le_bytes());
    }
    let sum = buf[at..at + 16].iter().enumerate().filter(|(i, _)| *i != 4).fold(0u8, |s, (_, b)| s.wrapping_add(*b));
    buf[at + 4] = sum;
}

/// The file identifier descriptors of a directory stream: (offset, tag location, name bytes).
pub fn fids(stream: &[u8]) -> Vec<(usize, u32, Vec<u8>)> {
    let mut out = Vec::new();
    let mut off = 0;
    while off + 38 <= stream.len() && le16(stream, off) == 257 {
        let (_, _, location) = tag(stream, off).unwrap_or_else(|| panic!("the identifier at {off} has a bad tag"));
        let l_fi = usize::from(stream[off + 19]);
        let l_iu = usize::from(le16(stream, off + 36));
        out.push((off, location, stream[off + 38 + l_iu..off + 38 + l_iu + l_fi].to_vec()));
        off = (off + 38 + l_iu + l_fi).next_multiple_of(4);
    }
    out
}
