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
    // Any of these saturated makes `zip::parse` read the ZIP64 records, as below.
    let saturated = [field(4)?, field(6)?, field(8)?, field(10)?].contains(&0xffff) || size == 0xffff_ffff || classic_offset == 0xffff_ffff;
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
    let mut declared = None;
    let candidates = match (locator_at, locator.starts_with(b"PK\x06\x07")) {
        (Some(at), true) => {
            let offset = Reader::new(&locator).u64_le(8).ok_or(ZipError::Truncated("zip64 locator"))?;
            declared = Some(offset);
            let mut candidates = vec![offset];
            if saturated {
                let adjacent = at.saturating_sub(ZIP64_RECORD);
                if adjacent != offset {
                    candidates.push(adjacent);
                }
            } else if let Some(last) = at.checked_sub(ZIP64_RECORD) {
                let first = at.saturating_sub(zip::ZIP64_RECOVERY_SEARCH as u64);
                if let Ok(window) = read_at(file, first, at - first) {
                    candidates.extend(
                        window
                            .windows(4)
                            .enumerate()
                            .rev()
                            .filter(|(relative, signature)| *signature == b"PK\x06\x06" && first + *relative as u64 <= last)
                            .map(|(relative, _)| first + relative as u64)
                            .filter(|&candidate| candidate != offset),
                    );
                }
            }
            // Window candidates already carry the signature; only the others need checking.
            candidates.retain(|&at| (!saturated && Some(at) != declared) || read_at(file, at, 4).is_ok_and(|sig| sig == b"PK\x06\x06"));
            candidates
        }
        _ => Vec::new(),
    };
    // Unsaturated classic fields must agree with a real ZIP64 record after the directory it
    // describes, as `zip::parse` requires: disk numbers, entry counts and bounds alike. One
    // that disagrees, or lies inside that directory (a comment shaped like it), is other data,
    // and a declared offset shifted by a stub onto a signature inside entry data fails the
    // same way, so the recovery window before the locator is tried next. Classic bounds are logical
    // (a prepended stub excluded) while the record offset is physical, so also walk the
    // directory where adoption implies it sits, ending at the record.
    let locator_ok = Reader::new(&locator).u32_le(4) == Some(0) && Reader::new(&locator).u32_le(16) == Some(1);
    // Every candidate that reaches the directory walk agrees with the classic size, so
    // each walk re-reads that many bytes; a crafted file can plant over a thousand such
    // agreeing fakes in the recovery window. Cap the total directory bytes read while
    // validating candidates at a small multiple of the directory itself: a declared
    // fake, a nearer fake or two, and the real record still fit, and past the cap the
    // classic record wins as it does for any candidate that fails validation.
    let mut validation_budget = u64::from(size).saturating_mul(4);
    let mut zip64 = None;
    for record_at in candidates {
        let record = match read_at(file, record_at, ZIP64_RECORD) {
            Ok(record) => record,
            Err(error) if saturated => return Err(error),
            Err(_) => continue,
        };
        let rr = Reader::new(&record);
        let z_size = rr.u64_le(40).ok_or(ZipError::Truncated("zip64 record"))?;
        let z_offset = rr.u64_le(48).ok_or(ZipError::Truncated("zip64 record"))?;
        if saturated {
            zip64 = Some((record_at, z_size, z_offset, record));
            break;
        }
        let total = u64::from(field(10)?);
        // A recovered candidate that is neither the declared offset nor right before the
        // locator must frame its extensible data exactly, ending at the locator, as in
        // `zip::parse` recovery; the cheap field checks run before reading the directory.
        let extent_ok = Some(record_at) == declared
            || locator_at.is_some_and(|at| {
                record_at.checked_add(ZIP64_RECORD) == Some(at)
                    || rr.u64_le(4).is_some_and(|payload| record_at.checked_add(12).and_then(|start| start.checked_add(payload)) == Some(at))
            });
        let mut directory_ok = || {
            if total == 0 {
                return true;
            }
            if z_size > max_directory_bytes || z_size > validation_budget {
                return false;
            }
            validation_budget -= z_size;
            record_at
                .checked_sub(z_size)
                .and_then(|at| read_at(file, at, z_size).ok())
                .is_some_and(|directory| zip::directory_walks_to_end(&directory, 0, directory.len(), total))
        };
        if locator_ok
            && locator_at.is_some_and(|at| record_at.checked_add(ZIP64_RECORD).is_some_and(|end| end <= at))
            && rr.u64_le(4).is_some_and(|payload| payload >= 44)
            && extent_ok
            && rr.u32_le(16) == Some(u32::from(field(4)?))
            && rr.u32_le(20) == Some(u32::from(field(6)?))
            && rr.u64_le(24) == Some(u64::from(field(8)?))
            && rr.u64_le(32) == Some(total)
            && z_size == u64::from(size)
            && z_offset == u64::from(classic_offset)
            && u64::from(classic_offset).checked_add(u64::from(size)).is_some_and(|end| end <= record_at)
            && directory_ok()
        {
            zip64 = Some((record_at, z_size, z_offset, record));
            break;
        }
    }
    let (directory_end, size, offset, zip64) = match zip64 {
        Some((record_at, size, offset, record)) => (record_at, size, offset, saturated.then_some((record, locator))),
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
    let mut directory = read_at(file, start, size)?;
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
}
