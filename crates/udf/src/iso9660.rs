//! ECMA-119 (ISO 9660) structures of a bridge image: the primary volume descriptor, the path tables
//! and the directory records, interchange level 1 names.

use crate::desc::{put_bytes, put_u8};
use crate::time;

/// The logical sector size.
const SECTOR_SIZE: usize = crate::SECTOR_SIZE;

/// The primary volume descriptor's sector (ECMA-119 6.2.1: the volume descriptor set starts at 16).
pub(crate) const PVD_SECTOR: u32 = 16;
/// The volume descriptor set terminator's sector.
pub(crate) const TERMINATOR_SECTOR: u32 = 17;
/// The little-endian (type L) path table's sector, unless the table is too long for one sector.
pub(crate) const PATH_TABLE_L_SECTOR: u32 = 257;
/// The big-endian (type M) path table's sector, likewise.
pub(crate) const PATH_TABLE_M_SECTOR: u32 = 258;
/// The root directory's sector, unless it is too long for one sector.
pub(crate) const ROOT_DIR_SECTOR: u32 = 259;
/// The first directory's sector ([`crate::FirstDir`]).
pub(crate) const FIRST_DIR_SECTOR: u32 = 260;

/// What the primary volume descriptor records.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PvdParams<'a> {
    /// The volume identifier, already in d-characters.
    pub(crate) volume_id: &'a str,
    /// The application identifier, in a-characters.
    pub(crate) application_id: &'a str,
    pub(crate) volume_space_size: u32,
    /// The size in bytes of one path table.
    pub(crate) path_table_size: u32,
    /// The sectors of the type L and type M path tables.
    pub(crate) path_tables: (u32, u32),
    pub(crate) root_extent: u32,
    pub(crate) root_size: u64,
    pub(crate) unix_time: i64,
}

/// One directory record to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DirEntry {
    /// The identifier, without the `;1` of a file.
    pub(crate) name: String,
    pub(crate) extent: u32,
    pub(crate) size: u64,
    pub(crate) is_dir: bool,
}

/// One path table record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PathEntry {
    pub(crate) name: Vec<u8>,
    pub(crate) extent: u32,
    /// The number of the parent directory's record (ECMA-119 9.4.6).
    pub(crate) parent: u16,
}

/// `text` upper-cased in d-characters (ECMA-119 7.4.1: `A`-`Z`, `0`-`9`, `_`), every other character
/// replaced by `_`, at most `max` characters.
pub(crate) fn d_characters(text: &str, max: usize) -> String {
    text.chars()
        .take(max)
        .map(|ch| {
            let up = ch.to_ascii_uppercase();
            if up.is_ascii_uppercase() || up.is_ascii_digit() || up == '_' { up } else { '_' }
        })
        .collect()
}

/// A directory name of interchange level 1 (ECMA-119 10.1: at most eight d-characters).
pub(crate) fn level1_dir_name(name: &str) -> String {
    let out = d_characters(name, 8);
    if out.is_empty() { String::from("DIR") } else { out }
}

/// A file name of interchange level 1 (ECMA-119 10.1: a name of at most eight d-characters and an
/// extension of at most three), without the separators and version.
pub(crate) fn level1_file_name(name: &str) -> String {
    let (base, ext) = match name.rfind('.') {
        Some(dot) => (name.get(..dot).unwrap_or_default(), name.get(dot + 1..).unwrap_or_default()),
        None => (name, ""),
    };
    let mut base = d_characters(base, 8);
    if base.is_empty() {
        base = String::from("FILE");
    }
    let ext = d_characters(ext, 3);
    if ext.is_empty() { base } else { format!("{base}.{ext}") }
}

/// The primary volume descriptor (ECMA-119 8.4).
pub(crate) fn pvd(params: &PvdParams<'_>) -> [u8; SECTOR_SIZE] {
    let mut out = [0u8; SECTOR_SIZE];
    put_u8(&mut out, 0, 1);
    put_bytes(&mut out, 1, b"CD001");
    put_u8(&mut out, 6, 1);
    put_identifier(&mut out, 8, 32, ""); // system identifier
    put_identifier(&mut out, 40, 32, params.volume_id);
    put_both_u32(&mut out, 80, params.volume_space_size);
    put_both_u16(&mut out, 120, 1); // volume set size
    put_both_u16(&mut out, 124, 1); // volume sequence number
    put_both_u16(&mut out, 128, SECTOR_SIZE as u16); // logical block size
    put_both_u32(&mut out, 132, params.path_table_size);
    put_bytes(&mut out, 140, &params.path_tables.0.to_le_bytes());
    put_bytes(&mut out, 148, &params.path_tables.1.to_be_bytes());
    let root = directory_record(&[0], params.root_extent, params.root_size, true, time::iso_record_date(params.unix_time));
    put_bytes(&mut out, 156, &root);
    put_identifier(&mut out, 190, 128, ""); // volume set identifier
    put_identifier(&mut out, 318, 128, ""); // publisher
    put_identifier(&mut out, 446, 128, ""); // data preparer
    put_identifier(&mut out, 574, 128, params.application_id);
    put_identifier(&mut out, 702, 37, ""); // copyright file
    put_identifier(&mut out, 739, 37, ""); // abstract file
    put_identifier(&mut out, 776, 37, ""); // bibliographic file
    let date = time::iso_volume_date(params.unix_time);
    put_bytes(&mut out, 813, &date); // creation
    put_bytes(&mut out, 830, &date); // modification
    put_bytes(&mut out, 847, b"0000000000000000\0"); // expiration: not specified
    put_bytes(&mut out, 864, b"0000000000000000\0"); // effective: not specified
    put_u8(&mut out, 881, 1); // file structure version
    out
}

/// The volume descriptor set terminator (ECMA-119 8.3).
pub(crate) fn terminator() -> [u8; SECTOR_SIZE] {
    let mut out = [0u8; SECTOR_SIZE];
    put_u8(&mut out, 0, 255);
    put_bytes(&mut out, 1, b"CD001");
    put_u8(&mut out, 6, 1);
    out
}

/// A path table (ECMA-119 9.4), little-endian (type L) or big-endian (type M).
pub(crate) fn path_table(entries: &[PathEntry], big_endian: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for entry in entries {
        let name = entry.name.get(..entry.name.len().min(255)).unwrap_or_default();
        let mut record = vec![0u8; (8 + name.len()).next_multiple_of(2)];
        put_u8(&mut record, 0, u8::try_from(name.len()).unwrap_or(u8::MAX));
        if big_endian {
            put_bytes(&mut record, 2, &entry.extent.to_be_bytes());
            put_bytes(&mut record, 6, &entry.parent.to_be_bytes());
        } else {
            put_bytes(&mut record, 2, &entry.extent.to_le_bytes());
            put_bytes(&mut record, 6, &entry.parent.to_le_bytes());
        }
        put_bytes(&mut record, 8, name);
        out.extend_from_slice(&record);
    }
    out
}

/// A directory's records (ECMA-119 6.8.1, 9.1): itself, its parent, then `entries` sorted by name;
/// no record crosses a sector, and the last sector is padded with zeros.
pub(crate) fn directory_records(this: (u32, u64), parent: (u32, u64), entries: &[DirEntry], date: [u8; 7]) -> Vec<u8> {
    let mut sorted = entries.to_vec();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = Vec::new();
    push_record(&mut out, &directory_record(&[0], this.0, this.1, true, date));
    push_record(&mut out, &directory_record(&[1], parent.0, parent.1, true, date));
    for entry in sorted {
        push_record(&mut out, &directory_record(&identifier(&entry.name, entry.is_dir), entry.extent, entry.size, entry.is_dir, date));
    }
    out.resize(out.len().next_multiple_of(SECTOR_SIZE), 0);
    out
}

/// The identifier a record holds (ECMA-119 7.5, 7.6): a directory's name as it is; a file's name
/// with SEPARATOR 1, which is recorded also when the extension is empty, SEPARATOR 2 and version 1.
fn identifier(name: &str, is_dir: bool) -> Vec<u8> {
    if is_dir {
        name.as_bytes().to_vec()
    } else if name.contains('.') {
        format!("{name};1").into_bytes()
    } else {
        format!("{name}.;1").into_bytes()
    }
}

/// One directory record (ECMA-119 9.1) naming `identifier`.
fn directory_record(identifier: &[u8], extent: u32, size: u64, is_dir: bool, date: [u8; 7]) -> Vec<u8> {
    let name = identifier.get(..identifier.len().min(221)).unwrap_or_default();
    let len = (33 + name.len()).next_multiple_of(2);
    let mut buf = vec![0u8; len];
    put_u8(&mut buf, 0, u8::try_from(len).unwrap_or(u8::MAX));
    put_both_u32(&mut buf, 2, extent);
    put_both_u32(&mut buf, 10, u32::try_from(size).unwrap_or(u32::MAX));
    put_bytes(&mut buf, 18, &date);
    put_u8(&mut buf, 25, if is_dir { 0x02 } else { 0 });
    put_both_u16(&mut buf, 28, 1); // volume sequence number
    put_u8(&mut buf, 32, u8::try_from(name.len()).unwrap_or(u8::MAX));
    put_bytes(&mut buf, 33, name);
    buf
}

/// Appends `record`, first padding to the next sector when it would cross one (ECMA-119 6.8.1.1).
fn push_record(out: &mut Vec<u8>, record: &[u8]) {
    let used = out.len() % SECTOR_SIZE;
    if used + record.len() > SECTOR_SIZE {
        out.resize(out.len() + (SECTOR_SIZE - used), 0);
    }
    out.extend_from_slice(record);
}

/// A field of `len` characters: `text` in d-characters, padded with spaces (ECMA-119 7.4.3.2).
fn put_identifier(buf: &mut [u8], offset: usize, len: usize, text: &str) {
    let mut field = vec![b' '; len];
    for (slot, ch) in field.iter_mut().zip(d_characters(text, len).bytes()) {
        *slot = ch;
    }
    put_bytes(buf, offset, &field);
}

/// A both-byte-order 16-bit field (ECMA-119 7.2.3).
fn put_both_u16(buf: &mut [u8], offset: usize, value: u16) {
    put_bytes(buf, offset, &value.to_le_bytes());
    put_bytes(buf, offset + 2, &value.to_be_bytes());
}

/// A both-byte-order 32-bit field (ECMA-119 7.3.3).
fn put_both_u32(buf: &mut [u8], offset: usize, value: u32) {
    put_bytes(buf, offset, &value.to_le_bytes());
    put_bytes(buf, offset + 4, &value.to_be_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn level1_names_keep_eight_and_three_d_characters() {
        assert_eq!(level1_file_name("Manual of the disc.pdf"), "MANUAL_O.PDF");
        assert_eq!(level1_file_name("archive.tar.gz"), "ARCHIVE_.GZ");
        assert_eq!(level1_file_name(".profile"), "FILE.PRO");
        assert_eq!(level1_dir_name("\u{65E5}\u{672C}"), "__");
    }

    #[test]
    fn a_file_without_an_extension_keeps_its_full_stop() {
        assert_eq!(identifier("README", false), b"README.;1");
        assert_eq!(identifier("A.TXT", false), b"A.TXT;1");
        assert_eq!(identifier("DOCS", true), b"DOCS");
    }
}
