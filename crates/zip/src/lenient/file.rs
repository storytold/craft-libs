//! One entry read straight from a ZIP file without loading the file: only its end records, its
//! central directory and that entry's bytes are read. For archives too big to hold in memory just
//! to look at one small entry (a JAR's manifest).

use crate::lenient::bytes::Reader;
use crate::lenient::{self as zip, ZipError};
use std::io::{Read, Seek, SeekFrom};

/// Most central directory read (some hundreds of thousands of entries); a bigger one is refused.
const MAX_DIRECTORY: u64 = 16 << 20;
/// The ZIP64 end record as `zip::parse` reads it, without any extensible data after it.
const ZIP64_RECORD: u64 = 56;

/// The entry named `name` (not a folder), decompressed to at most `max_bytes` and checked against
/// its CRC-32. `None`: the archive has no such entry.
pub fn read_named_entry(file: &mut (impl Read + Seek), name: &str, max_bytes: u64) -> Result<Option<Vec<u8>>, ZipError> {
    let (directory, prefix, _) = read_directory(file, MAX_DIRECTORY)?;
    let archive = zip::parse(&directory, usize::MAX)?;
    let Some(mut entry) = archive.entries.into_iter().find(|e| e.name == name && !e.is_dir) else { return Ok(None) };
    if entry.compressed_size > max_bytes.saturating_add(1 << 16) {
        return Err(ZipError::TooLarge(max_bytes));
    }
    let at = entry.local_header_offset.checked_add(prefix).ok_or(ZipError::Corrupt("local header offset".into()))?;
    let header = read_at(file, at, 30)?;
    let fields = Reader::new(&header);
    let name_len = u64::from(fields.u16_le(26).ok_or(ZipError::Truncated("local header"))?);
    let extra_len = u64::from(fields.u16_le(28).ok_or(ZipError::Truncated("local header"))?);
    let local_len = (30 + name_len + extra_len).checked_add(entry.compressed_size).ok_or(ZipError::Corrupt("entry size".into()))?;
    let local = read_at(file, at, local_len)?;
    entry.local_header_offset = 0;
    zip::read_entry(&local, &entry, max_bytes).map(Some)
}

/// The original bytes and absolute offset of one central record, before name decoding.
#[derive(Debug, PartialEq, Eq)]
pub struct DirectoryRecordName {
    pub name: Vec<u8>,
    pub offset: u64,
}

/// List original central records in order, retaining repeats and reading only bounded metadata.
pub fn directory_record_names(
    file: &mut (impl Read + Seek),
    max_directory_bytes: u64,
    max_entries: usize,
) -> Result<Vec<DirectoryRecordName>, ZipError> {
    let (directory, _, start) = read_directory(file, max_directory_bytes.min(MAX_DIRECTORY))?;
    let mut names = Vec::new();
    let archive = zip::parse_directory(&directory, max_entries, None, Some(&mut names))?;
    if archive.truncated || u64::try_from(names.len()).ok() != Some(archive.declared_entries) {
        return Err(ZipError::Truncated("directory entries"));
    }
    names
        .into_iter()
        .map(|(relative, name)| {
            let offset = u64::try_from(relative)
                .ok()
                .and_then(|relative| start.checked_add(relative))
                .ok_or_else(|| ZipError::Corrupt("directory record offset overflows".into()))?;
            Ok(DirectoryRecordName { name, offset })
        })
        .collect()
}

fn read_directory(file: &mut (impl Read + Seek), max_directory_bytes: u64) -> Result<(Vec<u8>, u64, u64), ZipError> {
    let len = file.seek(SeekFrom::End(0)).map_err(io)?;
    let tail_start = len.saturating_sub(zip::EOCD_SEARCH as u64);
    let tail = read_at(file, tail_start, len - tail_start)?;
    let eocd = zip::find_eocd(&tail).ok_or(ZipError::NotZip)?;
    let mut end = tail.get(eocd..).ok_or(ZipError::Truncated("end record"))?.to_vec();
    let r = Reader::new(&end);
    let field = |at| r.u16_le(at).ok_or(ZipError::Truncated("end record"));
    let (size, classic_offset) = (r.u32_le(12).ok_or(ZipError::Truncated("end record"))?, r.u32_le(16).ok_or(ZipError::Truncated("end record"))?);
    let classic = ClassicEnd { disk: field(4)?, directory_disk: field(6)?, disk_entries: field(8)?, total: field(10)?, size, offset: classic_offset };
    // Any of these saturated makes `zip::parse` read the ZIP64 records, as below.
    let saturated = [classic.disk, classic.directory_disk, classic.disk_entries, classic.total].contains(&0xffff)
        || size == 0xffff_ffff
        || classic_offset == 0xffff_ffff;
    let end_at = tail_start + eocd as u64;
    // A ZIP64 archive puts its own end record and a locator between the directory and the classic
    // end record, whether or not the classic fields are saturated.
    let locator_at = end_at.checked_sub(20);
    let locator = match locator_at {
        Some(at) => read_at(file, at, 20)?,
        None => Vec::new(),
    };
    // Its stated offset doesn't count a prepended stub; the record then sits before the
    // locator, with any extensible data between it and the locator, so recovery searches a
    // bounded window before the locator as `zip::parse` does. A locator signature with no
    // record in either place is other data (an entry's comment). Saturated fields keep the
    // declared-then-adjacent candidates, as before.
    let locator_ok = Reader::new(&locator).u32_le(4) == Some(0) && Reader::new(&locator).u32_le(16) == Some(1);
    let mut zip64 = None;
    let mut validated = None;
    if let (Some(at), true) = (locator_at, locator.starts_with(b"PK\x06\x07")) {
        let offset = Reader::new(&locator).u64_le(8).ok_or(ZipError::Truncated("zip64 locator"))?;
        if saturated {
            let mut candidates = vec![offset];
            let adjacent = at.saturating_sub(ZIP64_RECORD);
            if adjacent != offset {
                candidates.push(adjacent);
            }
            candidates.retain(|&at| read_at(file, at, 4).is_ok_and(|sig| sig == b"PK\x06\x06"));
            if let Some(record_at) = candidates.into_iter().next() {
                let record = read_at(file, record_at, ZIP64_RECORD)?;
                let rr = Reader::new(&record);
                let z_size = rr.u64_le(40).ok_or(ZipError::Truncated("zip64 record"))?;
                let z_offset = rr.u64_le(48).ok_or(ZipError::Truncated("zip64 record"))?;
                zip64 = Some((record_at, z_size, z_offset, Some((record, locator))));
            }
        } else if locator_ok {
            let (record_at, directory) = unsaturated_zip64_record(file, at, offset, classic, max_directory_bytes);
            validated = directory;
            if let Some(record_at) = record_at {
                zip64 = Some((record_at, u64::from(size), u64::from(classic_offset), None));
            }
        }
    }
    let (directory_end, size, offset, zip64) = match zip64 {
        Some((record_at, size, offset, records)) => (record_at, size, offset, records),
        None => (end_at, u64::from(size), u64::from(classic_offset), None),
    };
    if size > max_directory_bytes {
        return Err(ZipError::TooLarge(max_directory_bytes));
    }
    // The directory ends where the end records start; anything before its stated offset is a
    // prepended stub, as `zip::parse` allows.
    let start = directory_end.checked_sub(size).ok_or(ZipError::Corrupt("directory starts before the file".into()))?;
    let prefix = start.checked_sub(offset).ok_or(ZipError::Corrupt("directory sits before its stated offset".into()))?;
    // The directory and its end records alone, their offsets rewritten for that buffer. The
    // ZIP64 records go along only when the classic fields need them, as `zip::parse` reads them.
    // The bytes already read to validate the chosen interpretation are the directory;
    // a bounded source is not charged for reading them again.
    let mut directory = match validated {
        Some(bytes) if bytes.len() as u64 == size => bytes,
        _ => read_at(file, start, size)?,
    };
    if let Some((mut record, mut locator)) = zip64 {
        put(&mut record, 4, &(ZIP64_RECORD - 12).to_le_bytes())?;
        put(&mut record, 48, &0u64.to_le_bytes())?;
        put(&mut locator, 8, &size.to_le_bytes())?;
        directory.extend_from_slice(&record);
        directory.extend_from_slice(&locator);
    }
    // A saturated classic offset stays so: `zip::parse` then takes the rewritten ZIP64 one.
    if classic_offset != 0xffff_ffff {
        put(&mut end, 16, &[0; 4])?;
    }
    directory.extend_from_slice(&end);
    Ok((directory, prefix, start))
}

/// The classic end record's fields, for agreement checks against a ZIP64 record.
#[derive(Clone, Copy)]
struct ClassicEnd {
    disk: u16,
    directory_disk: u16,
    disk_entries: u16,
    total: u16,
    size: u32,
    offset: u32,
}

/// The unsaturated ZIP64 record to adopt, if any: the declared offset first, then the
/// recovery window before the locator, newest first. Unsaturated classic fields must agree
/// with a real record after the directory it describes, as `zip::parse` requires: disk
/// numbers, entry counts and bounds alike, and the directory where adoption implies it sits
/// must walk record by record to end at the record. One that disagrees, or lies inside that
/// directory (a comment shaped like it), is other data, and a declared offset shifted by a
/// stub onto a signature inside entry data fails the same way, so the window is tried next.
/// Classic bounds are logical (a prepended stub excluded) while the record offset is
/// physical, so comparing the two is not enough after a stub.
///
/// A readable classic directory is authoritative and no candidate is adopted over it, as
/// in `zip::parse`. If the bulk window read fails, the adjacent record before the
/// locator is still tried on its own. Otherwise the window is read once and every
/// candidate in it is checked
/// from those bytes; only a declared record outside the window costs its own read.
/// Agreeing candidates' directories are read as one union (at most the directory size plus
/// the window), however many decoys agree, so acceptance does not depend on candidate
/// order and no candidate costs a seek. The walks run in memory over that union with each
/// distinct record position stepped from once, however many candidates imply overlapping
/// directories. If the union read fails where a candidate's own directory would not, each
/// agreeing directory is retried alone. The directory bytes read for the chosen
/// interpretation (the classic one when it wins or no candidate is adopted, the adopted
/// candidate's otherwise) are returned with the record offset, so the caller does not
/// read the same directory again.
fn unsaturated_zip64_record(
    file: &mut (impl Read + Seek),
    locator_at: u64,
    declared: u64,
    classic: ClassicEnd,
    max_directory_bytes: u64,
) -> (Option<u64>, Option<Vec<u8>>) {
    if locator_at < ZIP64_RECORD {
        return (None, None);
    }
    let first = locator_at.saturating_sub(zip::ZIP64_RECOVERY_SEARCH as u64);
    let window = read_at(file, first, locator_at - first).ok();
    let in_window =
        |record_at: u64| window.is_some() && record_at >= first && record_at.checked_add(ZIP64_RECORD).is_some_and(|end| end <= locator_at);
    let window_candidates: Vec<u64> = match &window {
        Some(window) => window
            .windows(4)
            .enumerate()
            .rev()
            .filter(|(relative, signature)| *signature == b"PK\x06\x06" && first + *relative as u64 <= locator_at - ZIP64_RECORD)
            .map(|(relative, _)| first + relative as u64)
            .filter(|&candidate| candidate != declared)
            .collect(),
        // The bulk read failed somewhere in the window; the adjacent record may still
        // be readable alone, as in the saturated path.
        None => {
            let adjacent = locator_at - ZIP64_RECORD;
            if adjacent == declared { Vec::new() } else { vec![adjacent] }
        }
    };
    let mut agreeing = Vec::new();
    for record_at in std::iter::once(declared).chain(window_candidates) {
        let owned;
        let record: &[u8] = if in_window(record_at) {
            let Ok(at) = usize::try_from(record_at - first) else { continue };
            match window.as_deref().and_then(|window| window.get(at..at.saturating_add(ZIP64_RECORD as usize))) {
                Some(record) => record,
                None => continue,
            }
        } else {
            match read_at(file, record_at, ZIP64_RECORD) {
                Ok(record) => {
                    owned = record;
                    &owned
                }
                Err(_) => continue,
            }
        };
        if !record.starts_with(b"PK\x06\x06") {
            continue;
        }
        let rr = Reader::new(record);
        // A recovered candidate that is neither the declared offset nor right before the
        // locator must frame its extensible data exactly, ending at the locator, as in
        // `zip::parse` recovery. The payload extent must not overflow, declared or not, as
        // `zip::parse` requires.
        let extent_ok = record_at == declared
            || record_at.checked_add(ZIP64_RECORD) == Some(locator_at)
            || rr.u64_le(4).is_some_and(|payload| record_at.checked_add(12).and_then(|start| start.checked_add(payload)) == Some(locator_at));
        if record_at.checked_add(ZIP64_RECORD).is_some_and(|end| end <= locator_at)
            && rr.u64_le(4).is_some_and(|payload| payload >= 44 && record_at.checked_add(12).and_then(|start| start.checked_add(payload)).is_some())
            && extent_ok
            && rr.u32_le(16) == Some(u32::from(classic.disk))
            && rr.u32_le(20) == Some(u32::from(classic.directory_disk))
            && rr.u64_le(24) == Some(u64::from(classic.disk_entries))
            && rr.u64_le(32) == Some(u64::from(classic.total))
            && rr.u64_le(40) == Some(u64::from(classic.size))
            && rr.u64_le(48) == Some(u64::from(classic.offset))
            && u64::from(classic.offset).checked_add(u64::from(classic.size)).is_some_and(|end| end <= record_at)
        {
            agreeing.push(record_at);
        }
    }
    if classic.total == 0 {
        return (agreeing.first().copied(), None);
    }
    if agreeing.is_empty() {
        return (None, None);
    }
    let size = u64::from(classic.size);
    if size > max_directory_bytes {
        return (None, None);
    }
    let total = u64::from(classic.total);
    let mut walker = zip::DirectoryWalker::new(locator_at.saturating_add(20));
    // A readable classic directory wins over every candidate, as in `zip::parse`; a
    // classic directory that cannot be read does not block a genuine record.
    let classic_bytes = (locator_at + 20).checked_sub(size).and_then(|start| read_at(file, start, size).ok().map(|bytes| (start, bytes)));
    if let Some((start, bytes)) = &classic_bytes
        && walker.walks_with_trailing(bytes, *start, *start, locator_at.saturating_add(20), total)
    {
        return (None, classic_bytes.map(|(_, bytes)| bytes));
    }
    // The union of the agreeing window candidates' directories, read once when first needed.
    let mut union: Option<Option<(u64, Vec<u8>)>> = None;
    for record_at in agreeing.iter().copied() {
        let Some(start) = record_at.checked_sub(size) else { continue };
        let directory = if in_window(record_at) {
            let union = union.get_or_insert_with(|| {
                let starts = agreeing.iter().filter(|&&at| in_window(at)).filter_map(|&at| at.checked_sub(size));
                let union_start = starts.min()?;
                let union_end = agreeing.iter().filter(|&&at| in_window(at)).max().copied()?;
                read_at(file, union_start, union_end - union_start).ok().map(|bytes| (union_start, bytes))
            });
            union.as_ref().and_then(|(union_start, bytes)| {
                let at = usize::try_from(start.checked_sub(*union_start)?).ok()?;
                bytes.get(at..at.checked_add(usize::try_from(size).ok()?)?).map(<[u8]>::to_vec)
            })
        } else {
            read_at(file, start, size).ok()
        };
        if let Some(directory) = directory
            && walker.walks_to_end(&directory, start, start, record_at, total)
        {
            return (Some(record_at), Some(directory));
        }
    }
    // The union widened into a range the source cannot read; a candidate's own directory
    // may still be readable, so retry each agreeing directory alone before refusing all.
    if matches!(union, Some(None)) {
        for record_at in agreeing.iter().copied().filter(|&at| in_window(at)) {
            let Some(start) = record_at.checked_sub(size) else { continue };
            if let Ok(directory) = read_at(file, start, size)
                && walker.walks_to_end(&directory, start, start, record_at, total)
            {
                return (Some(record_at), Some(directory));
            }
        }
    }
    (None, classic_bytes.map(|(_, bytes)| bytes))
}

/// Overwrite `bytes` at `at` in a record read from the file.
fn put(record: &mut [u8], at: usize, bytes: &[u8]) -> Result<(), ZipError> {
    record.get_mut(at..at + bytes.len()).ok_or(ZipError::Truncated("end record"))?.copy_from_slice(bytes);
    Ok(())
}

/// Exactly `len` bytes from `at`; a file that ends sooner is truncated.
fn read_at(file: &mut (impl Read + Seek), at: u64, len: u64) -> Result<Vec<u8>, ZipError> {
    file.seek(SeekFrom::Start(at)).map_err(io)?;
    let mut out = Vec::new();
    file.take(len).read_to_end(&mut out).map_err(io)?;
    if (out.len() as u64) < len {
        return Err(ZipError::Truncated("file"));
    }
    Ok(out)
}

fn io(e: std::io::Error) -> ZipError {
    ZipError::Corrupt(format!("couldn't read it: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const MANIFEST: &[u8] = b"Manifest-Version: 1.0\r\nMain-Class: app.Main\r\n\r\n";

    fn read(bytes: &[u8], name: &str) -> Result<Option<Vec<u8>>, ZipError> {
        read_named_entry(&mut Cursor::new(bytes.to_vec()), name, 1 << 20)
    }

    #[test]
    fn directory_listing_preserves_repeated_names_and_enforces_limits() {
        let bytes = crate::lenient::testkit::zip_stored(&[("notes.txt", b"first"), ("notes.txt", b"second"), ("index.txt", b"index")]);
        let strict = crate::SeekableArchive::open(
            Cursor::new(&bytes),
            crate::SeekableLimits { max_entries: 3, max_metadata_bytes: 4096, max_total_bytes: 64 },
        )
        .unwrap();
        assert!(strict.has_duplicate_names());
        assert_eq!(strict.len(), 2);
        let records = directory_record_names(&mut Cursor::new(&bytes), 4096, 3).unwrap();
        assert_eq!(records.iter().map(|r| r.name.as_slice()).collect::<Vec<_>>(), [b"notes.txt".as_slice(), b"notes.txt", b"index.txt"]);
        assert_eq!(strict.index_for_central_record(records[2].offset), Some(1));
        assert!(matches!(directory_record_names(&mut Cursor::new(&bytes), 8, 3), Err(ZipError::TooLarge(8))));
        assert!(directory_record_names(&mut Cursor::new(&bytes), 4096, 2).is_err());
    }

    #[test]
    fn unicode_path_alias_does_not_replace_the_original_record_name() {
        use std::io::Write;
        let raw = "catalog.lrcat";
        let alias = "Café.lrcat";
        let mut extra = vec![1];
        extra.extend_from_slice(&zip::crc32(raw.as_bytes()).to_le_bytes());
        extra.extend_from_slice(alias.as_bytes());
        let mut opts = ::zip::write::FullFileOptions::default().compression_method(::zip::CompressionMethod::Stored);
        opts.add_extra_field(0x7075, extra, false).unwrap();
        let mut writer = ::zip::ZipWriter::new(Cursor::new(Vec::new()));
        writer.start_file(raw, opts).unwrap();
        writer.write_all(b"catalog").unwrap();
        let bytes = writer.finish().unwrap().into_inner();
        let records = directory_record_names(&mut Cursor::new(&bytes), 4096, 1).unwrap();
        assert_eq!(records[0].name, raw.as_bytes());
        assert_eq!(read(&bytes, alias).unwrap().as_deref(), Some(b"catalog".as_slice()));
        let mut strict = crate::SeekableArchive::open(
            Cursor::new(&bytes),
            crate::SeekableLimits { max_entries: 1, max_metadata_bytes: 4096, max_total_bytes: 64 },
        )
        .unwrap();
        assert_eq!(strict.entry_name(0).unwrap().as_deref(), Some(alias));
        assert_eq!(strict.index_for_central_record(records[0].offset), Some(0));
    }

    /// The same archive with a ZIP64 end record and locator before its classic end record, whose
    /// fields at these offsets are saturated (entry counts and disk numbers 2 bytes, others 4).
    fn as_zip64(archive: &[u8], saturate: &[usize]) -> Vec<u8> {
        let end = archive.len() - 22;
        let r = Reader::new(archive);
        let (entries, size, offset) =
            (u64::from(r.u16_le(end + 10).unwrap()), u64::from(r.u32_le(end + 12).unwrap()), u64::from(r.u32_le(end + 16).unwrap()));
        let mut out = archive[..end].to_vec();
        let record_at = out.len() as u64;
        out.extend_from_slice(b"PK\x06\x06");
        out.extend_from_slice(&44u64.to_le_bytes());
        out.extend_from_slice(&[45, 0, 45, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        for v in [entries, entries, size, offset] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out.extend_from_slice(b"PK\x06\x07\0\0\0\0");
        out.extend_from_slice(&record_at.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        let mut classic = archive[end..].to_vec();
        for &at in saturate {
            let width = if at < 12 { 2 } else { 4 };
            classic[at..at + width].fill(0xff);
        }
        out.extend_from_slice(&classic);
        out
    }

    #[test]
    fn an_entry_is_read_from_the_directory_without_the_whole_file() {
        let filler = vec![7u8; 200_000];
        let archive = crate::lenient::testkit::zip_stored(&[("app/Big.class", &filler), ("META-INF/MANIFEST.MF", MANIFEST), ("META-INF/", b"")]);
        assert_eq!(read(&archive, "META-INF/MANIFEST.MF").unwrap().as_deref(), Some(MANIFEST));
        assert_eq!(read(&archive, "META-INF/MISSING").unwrap(), None);
        assert_eq!(read(&archive, "META-INF/").unwrap(), None, "a folder isn't an entry to read");

        let mut stubbed = b"#!/bin/sh\nexec java -jar \"$0\" \"$@\"\n".to_vec();
        stubbed.extend_from_slice(&archive);
        assert_eq!(read(&stubbed, "META-INF/MANIFEST.MF").unwrap().as_deref(), Some(MANIFEST), "a launcher stub before the archive");

        assert_eq!(read(b"not a zip", "META-INF/MANIFEST.MF"), Err(ZipError::NotZip));
        assert!(read(&archive[..archive.len() - 30], "META-INF/MANIFEST.MF").is_err(), "a cut-off file");
        assert_eq!(read_named_entry(&mut Cursor::new(archive), "app/Big.class", 1000), Err(ZipError::TooLarge(1000)));
    }

    #[test]
    fn a_directory_bigger_than_the_searched_tail_is_read() {
        let names: Vec<String> = (0..3000).map(|i| format!("com/example/generated/Class{i:05}.class")).collect();
        let mut files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        files.push(("META-INF/MANIFEST.MF", MANIFEST));
        let archive = crate::lenient::testkit::zip_stored(&files);
        assert_eq!(read(&archive, "META-INF/MANIFEST.MF").unwrap().as_deref(), Some(MANIFEST));
    }

    /// A one-entry archive whose entry is deflated, as `jar` writes a manifest.
    fn zip_deflated(name: &str, body: &[u8]) -> Vec<u8> {
        let packed = miniz_oxide::deflate::compress_to_vec(body, 6);
        let fixed = |out: &mut Vec<u8>| {
            out.extend_from_slice(&[20, 0, 0, 0, 8, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&zip::crc32(body).to_le_bytes());
            out.extend_from_slice(&(packed.len() as u32).to_le_bytes());
            out.extend_from_slice(&(body.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&[0, 0]);
        };
        let mut out = b"PK\x03\x04".to_vec();
        fixed(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&packed);
        let directory_at = out.len() as u32;
        out.extend_from_slice(b"PK\x01\x02\x14\0");
        fixed(&mut out);
        out.extend_from_slice(&[0; 14]);
        out.extend_from_slice(name.as_bytes());
        let directory_len = out.len() as u32 - directory_at;
        out.extend_from_slice(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
        out.extend_from_slice(&directory_len.to_le_bytes());
        out.extend_from_slice(&directory_at.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out
    }

    #[test]
    fn a_deflated_entry_and_a_comment_that_looks_like_an_end_record() {
        let deflated = zip_deflated("META-INF/MANIFEST.MF", MANIFEST);
        assert_eq!(read(&deflated, "META-INF/MANIFEST.MF").unwrap().as_deref(), Some(MANIFEST));

        let mut commented = crate::lenient::testkit::zip_stored(&[("META-INF/MANIFEST.MF", MANIFEST)]);
        let comment = b"built by PK\x05\x06 tools";
        let at = commented.len() - 2;
        commented[at..].copy_from_slice(&(comment.len() as u16).to_le_bytes());
        commented.extend_from_slice(comment);
        assert_eq!(read(&commented, "META-INF/MANIFEST.MF").unwrap().as_deref(), Some(MANIFEST));
    }

    /// The last entry's comment ends like a ZIP64 record and locator, saying the directory is huge;
    /// the classic fields disagree with it and win, as they do for `zip::parse`.
    #[test]
    fn a_comment_shaped_like_zip64_records_is_not_read_as_them() {
        let mut archive = crate::lenient::testkit::zip_stored(&[("META-INF/MANIFEST.MF", MANIFEST)]);
        let end = archive.len() - 22;
        let last = archive.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        let mut fake = b"PK\x06\x06".to_vec();
        fake.extend_from_slice(&44u64.to_le_bytes());
        fake.extend_from_slice(&[0; 28]);
        fake.extend_from_slice(&(MAX_DIRECTORY + 1).to_le_bytes());
        fake.extend_from_slice(&0u64.to_le_bytes());
        fake.extend_from_slice(b"PK\x06\x07\0\0\0\0");
        fake.extend_from_slice(&0u64.to_le_bytes());
        fake.extend_from_slice(&1u32.to_le_bytes());
        archive[last + 32..last + 34].copy_from_slice(&(fake.len() as u16).to_le_bytes());
        let size = Reader::new(&archive).u32_le(end + 12).unwrap() + fake.len() as u32;
        archive[end + 12..end + 16].copy_from_slice(&size.to_le_bytes());
        archive.splice(end..end, fake);
        assert!(zip::parse(&archive, 10).is_ok(), "precondition: a valid archive");
        assert_eq!(read(&archive, "META-INF/MANIFEST.MF").unwrap().as_deref(), Some(MANIFEST));
    }

    /// The in-memory parser reads the same unsaturated ZIP64 shape the seekable reader does:
    /// ZIP64 end records present, classic fields holding the real small values.
    #[test]
    fn zip64_records_without_saturated_classic_fields_parse_in_memory() {
        let archive = crate::lenient::testkit::zip_stored(&[("app/Main.class", b"x"), ("META-INF/MANIFEST.MF", MANIFEST)]);
        let zip64 = as_zip64(&archive, &[]);
        let parsed = zip::parse(&zip64, 10).unwrap();
        assert!(parsed.zip64);
        assert_eq!(parsed.prefix_bytes, 0);
        assert_eq!(parsed.entries.len(), 2);
        assert_eq!(zip::read_entry(&zip64, &parsed.entries[1], 1 << 20).unwrap(), MANIFEST);
        let mut stubbed = b"#!/bin/sh\n".to_vec();
        stubbed.extend_from_slice(&zip64);
        let parsed = zip::parse(&stubbed, 10).unwrap();
        assert_eq!(parsed.prefix_bytes, 10);
        assert_eq!(zip::read_entry(&stubbed, &parsed.entries[1], 1 << 20).unwrap(), MANIFEST);
    }

    /// The same comment shape, but agreeing with every classic field: the "record" lies inside
    /// the directory it claims to describe, so the classic record still wins.
    #[test]
    fn a_comment_shaped_like_agreeing_zip64_records_is_not_read_as_them() {
        let mut archive = crate::lenient::testkit::zip_stored(&[("META-INF/MANIFEST.MF", MANIFEST)]);
        let end = archive.len() - 22;
        let last = archive.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        let offset = Reader::new(&archive).u32_le(end + 16).unwrap();
        let size = Reader::new(&archive).u32_le(end + 12).unwrap() + 76;
        let mut fake = b"PK\x06\x06".to_vec();
        fake.extend_from_slice(&44u64.to_le_bytes());
        fake.extend_from_slice(&[0; 12]);
        fake.extend_from_slice(&1u64.to_le_bytes());
        fake.extend_from_slice(&1u64.to_le_bytes());
        fake.extend_from_slice(&u64::from(size).to_le_bytes());
        fake.extend_from_slice(&u64::from(offset).to_le_bytes());
        fake.extend_from_slice(b"PK\x06\x07\0\0\0\0");
        fake.extend_from_slice(&(end as u64).to_le_bytes());
        fake.extend_from_slice(&1u32.to_le_bytes());
        archive[last + 32..last + 34].copy_from_slice(&(fake.len() as u16).to_le_bytes());
        archive[end + 12..end + 16].copy_from_slice(&size.to_le_bytes());
        archive.splice(end..end, fake);
        let parsed = zip::parse(&archive, 10).unwrap();
        assert!(!parsed.zip64);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(zip::read_entry(&archive, &parsed.entries[0], 1 << 20).unwrap(), MANIFEST);
        assert_eq!(read(&archive, "META-INF/MANIFEST.MF").unwrap().as_deref(), Some(MANIFEST));
    }

    /// The agreeing comment shape after a prepended stub, its locator declaring the fake
    /// record at its physical offset: logical classic bounds end before that offset, so only
    /// checking where the directory would sit keeps the classic record winning.
    #[test]
    fn an_agreeing_comment_shaped_zip64_pair_after_a_stub_is_not_read_as_them() {
        let data = [0u8; 100];
        let mut archive = crate::lenient::testkit::zip_stored(&[("a.bin", &data)]);
        let end = archive.len() - 22;
        let last = archive.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        let offset = Reader::new(&archive).u32_le(end + 16).unwrap();
        let size = Reader::new(&archive).u32_le(end + 12).unwrap() + 76;
        let mut fake = b"PK\x06\x06".to_vec();
        fake.extend_from_slice(&44u64.to_le_bytes());
        fake.extend_from_slice(&[0; 12]);
        fake.extend_from_slice(&1u64.to_le_bytes());
        fake.extend_from_slice(&1u64.to_le_bytes());
        fake.extend_from_slice(&u64::from(size).to_le_bytes());
        fake.extend_from_slice(&u64::from(offset).to_le_bytes());
        fake.extend_from_slice(b"PK\x06\x07\0\0\0\0");
        fake.extend_from_slice(&(end as u64 + 100).to_le_bytes());
        fake.extend_from_slice(&1u32.to_le_bytes());
        archive[last + 32..last + 34].copy_from_slice(&(fake.len() as u16).to_le_bytes());
        archive[end + 12..end + 16].copy_from_slice(&size.to_le_bytes());
        archive.splice(end..end, fake);
        let mut stubbed = vec![0u8; 100];
        stubbed.extend_from_slice(&archive);
        let parsed = zip::parse(&stubbed, 10).unwrap();
        assert!(!parsed.zip64);
        assert_eq!(parsed.prefix_bytes, 100);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(zip::read_entry(&stubbed, &parsed.entries[0], 1 << 20).unwrap(), data);
        assert_eq!(read(&stubbed, "a.bin").unwrap().as_deref(), Some(&data[..]));
    }

    /// A stub shifts the ZIP64 record, so the locator offset (written without the stub) can
    /// land on a record signature inside entry data. That candidate fails validation, so
    /// recovery must still find the real record before the locator.
    #[test]
    fn a_stubbed_zip64_record_is_recovered_past_a_payload_signature_at_the_declared_offset() {
        let mut data = [0u8; 200];
        // The locator declares the record at its unstubbed offset; after a 100-byte stub that
        // physical offset sits inside this entry data (200 - 49 bytes in).
        data[151..155].copy_from_slice(b"PK\x06\x06");
        let archive = crate::lenient::testkit::zip_stored(&[("a.bin", &data)]);
        let zip64 = as_zip64(&archive, &[]);
        let mut stubbed = vec![0u8; 100];
        stubbed.extend_from_slice(&zip64);
        let parsed = zip::parse(&stubbed, 10).unwrap();
        assert!(parsed.zip64);
        assert_eq!(parsed.prefix_bytes, 100);
        assert_eq!(zip::read_entry(&stubbed, &parsed.entries[0], 1 << 20).unwrap(), data);
        assert_eq!(read(&stubbed, "a.bin").unwrap().as_deref(), Some(&data[..]));
    }

    /// The same stubbed recovery when the ZIP64 record carries extensible data, so it does
    /// not sit right before the locator: recovery must search before the locator, as the
    /// in-memory parser does, not only try the adjacent fixed-size position.
    #[test]
    fn a_stubbed_zip64_record_with_extensible_data_is_recovered_past_a_payload_signature() {
        let mut data = [0u8; 200];
        data[151..155].copy_from_slice(b"PK\x06\x06");
        let archive = crate::lenient::testkit::zip_stored(&[("a.bin", &data)]);
        let mut zip64 = as_zip64(&archive, &[]);
        let record = zip64.len() - 22 - 20 - 56;
        zip64[record + 4..record + 12].copy_from_slice(&64u64.to_le_bytes());
        zip64.splice(record + 56..record + 56, [0u8; 20]);
        let mut stubbed = vec![0u8; 100];
        stubbed.extend_from_slice(&zip64);
        let parsed = zip::parse(&stubbed, 10).unwrap();
        assert!(parsed.zip64);
        assert_eq!(parsed.prefix_bytes, 100);
        assert_eq!(zip::read_entry(&stubbed, &parsed.entries[0], 1 << 20).unwrap(), data);
        assert_eq!(read(&stubbed, "a.bin").unwrap().as_deref(), Some(&data[..]));
    }

    /// An agreeing comment-shaped ZIP64 pair after a stub, where a central-directory
    /// signature inside the entry data sits where the fake record says the directory starts.
    /// The fake directory does not walk to the fake record, so the classic record wins.
    #[test]
    fn a_payload_directory_signature_does_not_displace_the_classic_directory() {
        let mut data = [0u8; 200];
        data[124..128].copy_from_slice(b"PK\x01\x02");
        let mut archive = crate::lenient::testkit::zip_stored(&[("a.bin", &data)]);
        let end = archive.len() - 22;
        let last = archive.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        let offset = Reader::new(&archive).u32_le(end + 16).unwrap();
        let size = Reader::new(&archive).u32_le(end + 12).unwrap() + 76;
        let mut fake = b"PK\x06\x06".to_vec();
        fake.extend_from_slice(&44u64.to_le_bytes());
        fake.extend_from_slice(&[0; 12]);
        fake.extend_from_slice(&1u64.to_le_bytes());
        fake.extend_from_slice(&1u64.to_le_bytes());
        fake.extend_from_slice(&u64::from(size).to_le_bytes());
        fake.extend_from_slice(&u64::from(offset).to_le_bytes());
        fake.extend_from_slice(b"PK\x06\x07\0\0\0\0");
        fake.extend_from_slice(&(end as u64 + 100).to_le_bytes());
        fake.extend_from_slice(&1u32.to_le_bytes());
        archive[last + 32..last + 34].copy_from_slice(&(fake.len() as u16).to_le_bytes());
        archive[end + 12..end + 16].copy_from_slice(&size.to_le_bytes());
        archive.splice(end..end, fake);
        let mut stubbed = vec![0u8; 100];
        stubbed.extend_from_slice(&archive);
        let parsed = zip::parse(&stubbed, 10).unwrap();
        assert!(!parsed.zip64);
        assert_eq!(parsed.prefix_bytes, 100);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.entries[0].name, "a.bin");
        assert_eq!(zip::read_entry(&stubbed, &parsed.entries[0], 1 << 20).unwrap(), data);
        assert_eq!(read(&stubbed, "a.bin").unwrap().as_deref(), Some(&data[..]));
    }

    /// An unsaturated ZIP64 record whose entry counts disagree with the classic record is
    /// not adopted by either reader, as a saturated one would be refused for it.
    #[test]
    fn unsaturated_zip64_counts_disagreeing_with_the_classic_record_are_not_adopted() {
        let archive = crate::lenient::testkit::zip_stored(&[("META-INF/MANIFEST.MF", MANIFEST)]);
        let mut zip64 = as_zip64(&archive, &[]);
        let record = zip64.len() - 22 - 20 - 56;
        zip64[record + 24..record + 32].copy_from_slice(&2u64.to_le_bytes());
        zip64[record + 32..record + 40].copy_from_slice(&2u64.to_le_bytes());
        assert!(zip::parse(&zip64, 10).is_err());
        assert!(read(&zip64, "META-INF/MANIFEST.MF").is_err());
    }

    /// Many fake ZIP64 records in the recovery window, each agreeing with every classic
    /// field and framing its extensible data exactly to the locator, must not each make
    /// the reader re-read the whole candidate directory: total validation reads stay a
    /// small multiple of the directory size, not one directory per fake.
    #[test]
    fn agreeing_fake_zip64_records_do_not_each_reread_the_directory() {
        struct Counting {
            inner: Cursor<Vec<u8>>,
            read: u64,
        }
        impl Read for Counting {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.inner.read(buf)?;
                self.read += n as u64;
                Ok(n)
            }
        }
        impl Seek for Counting {
            fn seek(&mut self, at: SeekFrom) -> std::io::Result<u64> {
                self.inner.seek(at)
            }
        }
        let size = 1u64 << 20;
        let fakes = 1000u64;
        let locator_at = size + fakes * ZIP64_RECORD;
        let mut bytes = vec![0u8; locator_at as usize];
        for i in 1..=fakes {
            let at = (locator_at - i * ZIP64_RECORD) as usize;
            bytes[at..at + 4].copy_from_slice(b"PK\x06\x06");
            let payload = locator_at - at as u64 - 12;
            bytes[at + 4..at + 12].copy_from_slice(&payload.to_le_bytes());
            bytes[at + 24..at + 32].copy_from_slice(&1u64.to_le_bytes());
            bytes[at + 32..at + 40].copy_from_slice(&1u64.to_le_bytes());
            bytes[at + 40..at + 48].copy_from_slice(&size.to_le_bytes());
        }
        bytes.extend_from_slice(b"PK\x06\x07\0\0\0\0");
        bytes.extend_from_slice(&0u64.to_le_bytes());
        bytes.extend_from_slice(&1u32.to_le_bytes());
        bytes.extend_from_slice(b"PK\x05\x06\0\0\0\0\x01\0\x01\0");
        bytes.extend_from_slice(&(size as u32).to_le_bytes());
        bytes.extend_from_slice(&0u32.to_le_bytes());
        bytes.extend_from_slice(&[0, 0]);
        let mut counting = Counting { inner: Cursor::new(bytes), read: 0 };
        assert!(read_named_entry(&mut counting, "a.bin", 1 << 20).is_err());
        assert!(counting.read < 8 * size, "read {} bytes validating fakes", counting.read);
    }

    /// A ZIP64 record with `payload` and the given directory fields, as a fake in extensible data.
    fn fake_record(payload: u64, entries: u64, size: u64, offset: u64) -> Vec<u8> {
        let mut fake = b"PK\x06\x06".to_vec();
        fake.extend_from_slice(&payload.to_le_bytes());
        fake.extend_from_slice(&[0; 12]);
        fake.extend_from_slice(&entries.to_le_bytes());
        fake.extend_from_slice(&entries.to_le_bytes());
        fake.extend_from_slice(&size.to_le_bytes());
        fake.extend_from_slice(&offset.to_le_bytes());
        fake
    }

    /// The ZIP64 archive with `extension` spliced between its record and locator.
    fn with_extension(mut zip64: Vec<u8>, extension: &[u8]) -> Vec<u8> {
        let record = zip64.len() - 22 - 20 - 56;
        zip64[record + 4..record + 12].copy_from_slice(&(44 + extension.len() as u64).to_le_bytes());
        zip64.splice(record + 56..record + 56, extension.iter().copied());
        zip64
    }

    /// A central-directory digital signature after the entries is part of the directory size;
    /// both readers adopt the ZIP64 record after it. Other trailing bytes are not a signature.
    #[test]
    fn a_digital_signature_before_the_zip64_record_is_part_of_the_directory() {
        let archive = crate::lenient::testkit::zip_stored(&[("a.bin", b"x")]);
        for trailing in [b"PK\x05\x05\x01\x00x".as_slice(), b"PK\x05\x05\x02\x00x".as_slice(), b"junkjunk".as_slice()] {
            let mut zip64 = as_zip64(&archive, &[]);
            let record = zip64.len() - 22 - 20 - 56;
            let size = Reader::new(&zip64).u32_le(zip64.len() - 22 + 12).unwrap() + trailing.len() as u32;
            zip64.splice(record..record, trailing.iter().copied());
            let locator = zip64.len() - 22 - 20;
            zip64[locator + 8..locator + 16].copy_from_slice(&((record + trailing.len()) as u64).to_le_bytes());
            zip64[record + trailing.len() + 40..record + trailing.len() + 48].copy_from_slice(&u64::from(size).to_le_bytes());
            let end = zip64.len() - 22;
            zip64[end + 12..end + 16].copy_from_slice(&size.to_le_bytes());
            if trailing == b"PK\x05\x05\x01\x00x" {
                let parsed = zip::parse(&zip64, 10).unwrap();
                assert!(parsed.zip64);
                assert_eq!(parsed.entries.len(), 1);
                assert_eq!(read(&zip64, "a.bin").unwrap().as_deref(), Some(b"x".as_slice()));
            } else {
                assert!(zip::parse(&zip64, 10).is_err(), "trailing {trailing:?}");
                assert!(read(&zip64, "a.bin").is_err(), "trailing {trailing:?}");
            }
        }
    }

    /// Recovery in memory must continue past an agreeing fake in the genuine record's
    /// extensible data whose implied directory does not walk, as the seekable reader does.
    #[test]
    fn in_memory_recovery_continues_past_an_agreeing_fake_in_the_extension() {
        let archive = crate::lenient::testkit::zip_stored(&[("0123456789", b""), ("abcde", b"")]);
        let zip64 = as_zip64(&archive, &[]);
        let end = archive.len() - 22;
        let size = u64::from(Reader::new(&archive).u32_le(end + 12).unwrap());
        let offset = u64::from(Reader::new(&archive).u32_le(end + 16).unwrap());
        let zip64 = with_extension(zip64, &fake_record(44, 2, size, offset));
        let mut stubbed = vec![0u8; 100];
        stubbed.extend_from_slice(&zip64);
        let parsed = zip::parse(&stubbed, 10).unwrap();
        assert!(parsed.zip64);
        assert_eq!(parsed.entries.len(), 2);
        assert_eq!(read(&stubbed, "abcde").unwrap().as_deref(), Some(b"".as_slice()));
    }

    /// Four agreeing decoys nearer the locator than the genuine record must not spend the
    /// validation allowance so the genuine record is refused.
    #[test]
    fn agreeing_decoys_before_the_genuine_record_do_not_refuse_it() {
        let data = [0u8; 200];
        let archive = crate::lenient::testkit::zip_stored(&[("a.bin", &data)]);
        let end = archive.len() - 22;
        let size = u64::from(Reader::new(&archive).u32_le(end + 12).unwrap());
        let offset = u64::from(Reader::new(&archive).u32_le(end + 16).unwrap());
        let mut extension = Vec::new();
        for i in 1..=4u64 {
            extension.extend_from_slice(&fake_record(280 - 56 * i - 12, 1, size, offset));
        }
        let zip64 = with_extension(as_zip64(&archive, &[]), &extension);
        let mut stubbed = vec![0u8; 100];
        stubbed.extend_from_slice(&zip64);
        let parsed = zip::parse(&stubbed, 10).unwrap();
        assert!(parsed.zip64);
        assert_eq!(read(&stubbed, "a.bin").unwrap().as_deref(), Some(&data[..]));
    }

    /// Candidate records in the recovery window are checked from the window already read:
    /// hundreds of fakes do not each cost a seek and a read.
    #[test]
    fn recovery_candidates_do_not_each_cost_a_seek_and_read() {
        struct Counting {
            inner: Cursor<Vec<u8>>,
            seeks: u64,
        }
        impl Read for Counting {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                self.inner.read(buf)
            }
        }
        impl Seek for Counting {
            fn seek(&mut self, at: SeekFrom) -> std::io::Result<u64> {
                self.seeks += 1;
                self.inner.seek(at)
            }
        }
        let data = [0u8; 200];
        let archive = crate::lenient::testkit::zip_stored(&[("a.bin", &data)]);
        let end = archive.len() - 22;
        let size = u64::from(Reader::new(&archive).u32_le(end + 12).unwrap());
        let offset = u64::from(Reader::new(&archive).u32_le(end + 16).unwrap());
        let mut extension = Vec::new();
        for _ in 0..200 {
            extension.extend_from_slice(&fake_record(44, 999, size, offset));
        }
        let zip64 = with_extension(as_zip64(&archive, &[]), &extension);
        let mut stubbed = vec![0u8; 100];
        stubbed.extend_from_slice(&zip64);
        let mut counting = Counting { inner: Cursor::new(stubbed), seeks: 0 };
        assert_eq!(read_named_entry(&mut counting, "a.bin", 1 << 20).unwrap().as_deref(), Some(&data[..]));
        assert!(counting.seeks < 20, "{} seeks validating candidates", counting.seeks);
    }

    /// A declared ZIP64 record whose payload extent overflows is not adopted by either reader.
    #[test]
    fn a_zip64_payload_extent_that_overflows_is_not_adopted() {
        let archive = crate::lenient::testkit::zip_stored(&[("a.bin", b"x")]);
        let mut zip64 = as_zip64(&archive, &[]);
        let record = zip64.len() - 22 - 20 - 56;
        zip64[record + 4..record + 12].copy_from_slice(&u64::MAX.to_le_bytes());
        assert!(zip::parse(&zip64, 10).is_err());
        assert!(read(&zip64, "a.bin").is_err());
    }

    /// A readable classic directory wins over an agreeing ZIP64 pair inside its last entry's
    /// comment, even when the directory the fake record implies also walks exactly to it:
    /// after a stub the logical classic bounds end before the fake record, so only checking
    /// the classic directory first keeps the comment from displacing it.
    #[test]
    fn a_readable_classic_directory_wins_over_an_agreeing_zip64_pair_in_its_comment() {
        let data = b"classic data";
        let archive = crate::lenient::testkit::zip_stored(&[("classic.bin", data)]);
        let end = archive.len() - 22;
        let offset = Reader::new(&archive).u32_le(end + 16).unwrap() as usize;
        let classic_header = archive[offset..offset + 46].to_vec();
        // Classic directory: one entry, name 11, comment 76 (fake record + locator), size 133.
        // Fake directory: one entry of the same size starting 76 bytes earlier, its name
        // holding the classic header and name, walking exactly to the fake record.
        let size = 133u64;
        let mut fake_header = classic_header.clone();
        fake_header[28..30].copy_from_slice(&87u16.to_le_bytes());
        let mut classic = classic_header;
        classic[32..34].copy_from_slice(&76u16.to_le_bytes());
        let mut out = archive[..offset].to_vec();
        out.extend_from_slice(&fake_header);
        out.extend_from_slice(&[b'f'; 30]);
        out.extend_from_slice(&classic);
        out.extend_from_slice(b"classic.bin");
        let stub = 100usize;
        let fake_at = out.len() as u64 + stub as u64;
        out.extend_from_slice(&fake_record(44, 1, size, offset as u64 + 76));
        out.extend_from_slice(b"PK\x06\x07\0\0\0\0");
        out.extend_from_slice(&fake_at.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        let mut eocd = archive[end..].to_vec();
        eocd[12..16].copy_from_slice(&(size as u32).to_le_bytes());
        eocd[16..20].copy_from_slice(&((offset + 76) as u32).to_le_bytes());
        out.extend_from_slice(&eocd);
        let mut stubbed = vec![0u8; stub];
        stubbed.extend_from_slice(&out);
        let parsed = zip::parse(&stubbed, 10).unwrap();
        assert!(!parsed.zip64, "classic directory is readable, so it wins");
        assert_eq!(parsed.prefix_bytes, stub as u64);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.entries[0].name, "classic.bin");
        assert_eq!(zip::read_entry(&stubbed, &parsed.entries[0], 1 << 20).unwrap(), data);
        assert_eq!(read(&stubbed, "classic.bin").unwrap().as_deref(), Some(&data[..]));
    }

    /// A source that fails reads covering a range only the widened union read touches must
    /// not refuse the genuine record: its own directory, read alone, is readable.
    #[test]
    fn a_failing_union_read_retries_the_genuine_directory_alone() {
        struct Failing {
            inner: Cursor<Vec<u8>>,
            pos: u64,
            fail: (u64, u64),
        }
        impl Read for Failing {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.pos < self.fail.1 && self.pos + buf.len() as u64 > self.fail.0 {
                    return Err(std::io::Error::other("failing range"));
                }
                let n = self.inner.read(buf)?;
                self.pos += n as u64;
                Ok(n)
            }
        }
        impl Seek for Failing {
            fn seek(&mut self, at: SeekFrom) -> std::io::Result<u64> {
                self.pos = self.inner.seek(at)?;
                Ok(self.pos)
            }
        }
        let names: Vec<String> = (0..2000).map(|i| format!("f{i:04}")).collect();
        let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        let mut archive = crate::lenient::testkit::zip_stored(&files);
        // A 60000-byte comment on the last entry, holding an agreeing fake record; the
        // genuine ZIP64 record follows the directory. A stub makes the logical classic
        // bounds end before the fake, so it agrees and widens the union read far left.
        let end = archive.len() - 22;
        let last = archive.windows(4).rposition(|w| w == b"PK\x01\x02").unwrap();
        archive[last + 32..last + 34].copy_from_slice(&60000u16.to_le_bytes());
        let size = Reader::new(&archive).u32_le(end + 12).unwrap() as u64 + 60000;
        let offset = Reader::new(&archive).u32_le(end + 16).unwrap() as u64;
        archive[end + 12..end + 16].copy_from_slice(&(size as u32).to_le_bytes());
        archive.splice(end..end, vec![0u8; 60000]);
        let zip64 = as_zip64(&archive, &[]);
        let record_at = (zip64.len() - 22 - 20 - 56) as u64;
        let locator_at = record_at + 56;
        let comment_at = record_at - 60000;
        let fake_at = comment_at + 100;
        let mut zip64 = zip64;
        let fake = fake_record(locator_at - fake_at - 12, 2000, size, offset);
        zip64[fake_at as usize..fake_at as usize + 56].copy_from_slice(&fake);
        let stub = 70000u64;
        let mut stubbed = vec![0u8; stub as usize];
        stubbed.extend_from_slice(&zip64);
        // Only the union read covers the fake's implied directory start.
        let union_start = stub + fake_at - size;
        let mut failing = Failing { inner: Cursor::new(stubbed), pos: 0, fail: (union_start, union_start + 1) };
        assert_eq!(read_named_entry(&mut failing, "f0000", 1 << 20).unwrap().as_deref(), Some(&b"x"[..]));
    }

    /// ZIP64 end records are read with any classic fields saturated or none (`zip -fz` saturates
    /// only the offset), after a stub too.
    #[test]
    fn zip64_archives_are_read_in_parts() {
        let archive = crate::lenient::testkit::zip_stored(&[("app/Main.class", b"x"), ("META-INF/MANIFEST.MF", MANIFEST)]);
        for saturate in [&[][..], &[8, 10, 12, 16], &[16], &[12], &[10], &[4]] {
            let zip64 = as_zip64(&archive, saturate);
            assert_eq!(read(&zip64, "META-INF/MANIFEST.MF").unwrap().as_deref(), Some(MANIFEST), "saturated {saturate:?}");
            let mut stubbed = b"#!/bin/sh\n".to_vec();
            stubbed.extend_from_slice(&zip64);
            assert_eq!(read(&stubbed, "META-INF/MANIFEST.MF").unwrap().as_deref(), Some(MANIFEST), "saturated {saturate:?}, after a stub");
        }
    }
    /// A stubbed unsaturated ZIP64 archive whose bulk recovery-window read fails on a byte
    /// only that read touches: the adjacent physical record is still readable and adopted.
    #[test]
    fn a_failing_recovery_window_read_still_tries_the_adjacent_zip64_record() {
        struct Failing {
            inner: Cursor<Vec<u8>>,
            pos: u64,
            fail: (u64, u64),
        }
        impl Read for Failing {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                if self.pos < self.fail.1 && self.pos + buf.len() as u64 > self.fail.0 {
                    return Err(std::io::Error::other("failing range"));
                }
                let n = self.inner.read(buf)?;
                self.pos += n as u64;
                Ok(n)
            }
        }
        impl Seek for Failing {
            fn seek(&mut self, at: SeekFrom) -> std::io::Result<u64> {
                self.pos = self.inner.seek(at)?;
                Ok(self.pos)
            }
        }
        let data = [7u8; 200];
        let archive = crate::lenient::testkit::zip_stored(&[("a.bin", &data)]);
        let zip64 = as_zip64(&archive, &[]);
        let mut stubbed = vec![0u8; 70000];
        stubbed.extend_from_slice(&zip64);
        let locator_at = (stubbed.len() - 22 - 20) as u64;
        // The tail read starts 21 bytes after the recovery window, so this byte is
        // touched only by the bulk window read.
        let window_first = locator_at - zip::ZIP64_RECOVERY_SEARCH as u64;
        let mut failing = Failing { inner: Cursor::new(stubbed), pos: 0, fail: (window_first, window_first + 1) };
        assert_eq!(read_named_entry(&mut failing, "a.bin", 1 << 20).unwrap().as_deref(), Some(&data[..]));
    }

    /// The readable-classic construction: a classic entry whose comment (or trailing
    /// bytes) holds an agreeing ZIP64 pair, the implied ZIP64 directory also walking
    /// exactly.  puts another central record after the counted classic entry;
    /// / make the classic entry itself unreadable at entry level.
    fn classic_vs_agreeing_zip64(trailing: bool, disk: bool, bad_extra: bool) -> Vec<u8> {
        let data = b"classic data";
        let archive = crate::lenient::testkit::zip_stored(&[("classic.bin", data)]);
        let end = archive.len() - 22;
        let offset = Reader::new(&archive).u32_le(end + 16).unwrap() as usize;
        let classic_header = archive[offset..offset + 46].to_vec();
        let size = if trailing { 184u64 } else { 133 };
        let mut fake_header = classic_header.clone();
        fake_header[28..30].copy_from_slice(&((size - 46) as u16).to_le_bytes());
        let mut classic = classic_header.clone();
        classic[32..34].copy_from_slice(&(if trailing { 0u16 } else { 76 }).to_le_bytes());
        if disk {
            classic[34..36].copy_from_slice(&1u16.to_le_bytes());
        }
        if bad_extra {
            classic[30..32].copy_from_slice(&4u16.to_le_bytes());
            classic[32..34].copy_from_slice(&72u16.to_le_bytes());
        }
        let mut out = archive[..offset].to_vec();
        out.extend_from_slice(&fake_header);
        out.extend_from_slice(&[102u8; 30]);
        out.extend_from_slice(&classic);
        out.extend_from_slice(b"classic.bin");
        if trailing {
            let mut trail = classic_header;
            trail[28..30].copy_from_slice(&5u16.to_le_bytes());
            out.extend_from_slice(&trail);
            out.extend_from_slice(b"trail");
        }
        let stub = 100usize;
        let fake_at = out.len() as u64 + stub as u64;
        out.extend_from_slice(&fake_record(44, 1, size, offset as u64 + 76));
        out.extend_from_slice(b"PK\x06\x07\0\0\0\0");
        out.extend_from_slice(&fake_at.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        let mut eocd = archive[end..].to_vec();
        eocd[12..16].copy_from_slice(&(size as u32).to_le_bytes());
        eocd[16..20].copy_from_slice(&((offset + 76) as u32).to_le_bytes());
        out.extend_from_slice(&eocd);
        let mut stubbed = vec![0u8; stub];
        stubbed.extend_from_slice(&out);
        stubbed
    }

    /// Classic precedence needs a readable classic entry, not only framing: a classic
    /// entry with an unsupported disk or malformed extra fields does not discard the
    /// genuine ZIP64 record whose directory does parse.
    #[test]
    fn an_unreadable_classic_entry_does_not_discard_the_zip64_record() {
        for (disk, bad_extra) in [(true, false), (false, true)] {
            let bytes = classic_vs_agreeing_zip64(false, disk, bad_extra);
            let parsed = zip::parse(&bytes, 10).unwrap();
            assert!(parsed.zip64, "disk {disk} bad_extra {bad_extra}");
            assert_eq!(parsed.entries.len(), 1);
            assert_eq!(read(&bytes, "classic.bin").unwrap(), None, "disk {disk} bad_extra {bad_extra}");
        }
    }

    /// Trailing bytes after the counted classic entries may hold another central
    /// record; the listing ignores them, so the classic directory stays authoritative.
    #[test]
    fn a_trailing_central_record_after_the_counted_classic_entry_is_ignored() {
        let bytes = classic_vs_agreeing_zip64(true, false, false);
        let parsed = zip::parse(&bytes, 10).unwrap();
        assert!(!parsed.zip64);
        assert_eq!(parsed.entries.len(), 1);
        assert_eq!(parsed.entries[0].name, "classic.bin");
        assert_eq!(zip::read_entry(&bytes, &parsed.entries[0], 1 << 20).unwrap(), b"classic data");
        assert_eq!(read(&bytes, "classic.bin").unwrap().as_deref(), Some(b"classic data".as_slice()));
    }

    /// The directory validated while choosing between the classic and ZIP64 records is
    /// the directory handed back: a bounded source whose allowance covers the tail,
    /// recovery window and both directory interpretations is not charged a third
    /// directory read for the same bytes.
    #[test]
    fn a_validated_directory_is_not_read_again() {
        let names: Vec<String> = (0..2000).map(|i| format!("f{i:04}")).collect();
        let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b"x"[..])).collect();
        let archive = crate::lenient::testkit::zip_stored(&files);
        let size = u64::from(Reader::new(&archive).u32_le(archive.len() - 22 + 12).unwrap());
        let zip64 = as_zip64(&archive, &[]);
        let (mut bounded, _indexing) = crate::MetadataReader::new(Cursor::new(zip64), size + 70_000).unwrap();
        let records = directory_record_names(&mut bounded, MAX_DIRECTORY, 2000).unwrap();
        assert_eq!(records.len(), 2000);
        assert_eq!(records[0].name, b"f0000");
    }

    /// Absolute walk positions past 4 GiB stay distinct, as on a 32-bit target where
    /// they do not fit `usize`.
    #[test]
    fn directory_walks_past_four_gibibytes() {
        let mut record = vec![0u8; 47];
        record[..4].copy_from_slice(b"PK\x01\x02");
        record[28..30].copy_from_slice(&1u16.to_le_bytes());
        record[46] = b'a';
        let base = (1u64 << 32) + 100;
        let mut walker = zip::DirectoryWalker::new(base + 47);
        assert!(walker.walks_to_end(&record, base, base, base + 47, 1));
        assert!(walker.walks_with_trailing(&record, base, base, base + 47, 1));
        assert!(!walker.walks_to_end(&record, base, base, base + 46, 1));
    }
}
