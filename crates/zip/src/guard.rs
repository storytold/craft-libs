//! A bytes-only check of a ZIP archive's declared entry count before the `zip` crate opens it.
//!
//! `zip::ZipArchive::new` reserves room for, and parses, as many central directory headers as the
//! end record declares before its caller can look at `len()`. A ZIP64 end record can declare
//! millions of entries for a file of a few hundred megabytes (only 46 bytes each have to fit), and
//! each parsed entry costs several times that in memory. Here the end records are found the way
//! `zip` finds them (APPNOTE.TXT §4.3.14 to §4.3.16), and a package declaring more than the
//! reader's limit is refused before `zip` parses anything. Anything else that is wrong is left for
//! `zip` to report.

use std::io::{Read, Seek, SeekFrom};

use crate::Error;

const EOCD: &[u8; 4] = b"PK\x05\x06";
const EOCD64_LOCATOR: &[u8; 4] = b"PK\x06\x07";
const EOCD64: &[u8; 4] = b"PK\x06\x06";
const CENTRAL_HEADER: &[u8; 4] = b"PK\x01\x02";

/// End records looked at, at most. A package has one; a few more can turn up inside stored data.
const MAX_END_RECORDS: usize = 16;

/// Refuse `bytes` when the end record `zip` would use declares more than `max_entries` entries.
///
/// `zip` searches the file backwards for an end of central directory record. A ZIP64 one points
/// through its locator at the ZIP64 end record, which `zip` looks for from the locator's offset
/// on: every such record there is checked, and as `zip` may fall back to an earlier end record
/// when one doesn't parse, the search goes on. A plain one is used when it declares no entries, or
/// a central directory header lies between its directory offset and itself: it is the last one
/// looked at.
pub fn check_entry_count(bytes: &[u8], max_entries: u64) -> Result<(), Error> {
    let u16_at = |at: usize| bytes.get(at..at.checked_add(2)?).map(|b| u16::from_le_bytes([b[0], b[1]]));
    let u32_at = |at: usize| bytes.get(at..at.checked_add(4)?).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]));
    let u64_at = |at: usize| bytes.get(at..at.checked_add(8)?).and_then(|b| <[u8; 8]>::try_from(b).ok()).map(u64::from_le_bytes);
    let refuse =
        |n: u64| -> Result<(), Error> { if n > max_entries { Err(Error::TooManyEntries { declared: n, limit: max_entries }) } else { Ok(()) } };
    let mut end = bytes.len();
    let mut seen = 0;
    while let Some(at) = bytes.get(..end).and_then(|b| b.windows(4).rposition(|w| w == EOCD)) {
        end = at;
        seen += 1;
        if seen > MAX_END_RECORDS {
            return Err(Error::TooManyEndRecords(MAX_END_RECORDS));
        }
        // `zip` skips a record whose comment runs past the end of the file.
        let Some(comment) = u16_at(at + 20) else { continue };
        if at + 22 + usize::from(comment) > bytes.len() {
            continue;
        }
        let (Some(on_disk), Some(total), Some(cd_offset)) = (u16_at(at + 8), u16_at(at + 10), u32_at(at + 16)) else { continue };
        let zip64 = total == u16::MAX || u32_at(at + 12) == Some(u32::MAX) || cd_offset == u32::MAX;
        if zip64
            && let Some(locator) = at.checked_sub(20)
            && bytes.get(locator..locator + 4) == Some(EOCD64_LOCATOR.as_slice())
        {
            let (Some(eocd64), Some(disks)) = (u64_at(locator + 8), u32_at(locator + 16)) else { continue };
            let Some(from) = usize::try_from(eocd64).ok().filter(|&f| f < locator) else { continue };
            if disks > 1 {
                continue;
            }
            let records = bytes.get(from..locator).unwrap_or_default().windows(4).enumerate().filter(|(_, w)| *w == EOCD64);
            for (i, _) in records {
                let p = from + i;
                refuse(u64_at(p + 24).unwrap_or(0).max(u64_at(p + 32).unwrap_or(0)))?;
            }
            continue;
        }
        if total == 0 {
            return Ok(());
        }
        let cd = cd_offset as usize;
        if cd < at && bytes.get(cd..at).is_some_and(|b| b.windows(4).any(|w| w == CENTRAL_HEADER)) {
            return refuse(u64::from(on_disk.max(total)));
        }
    }
    Ok(())
}

/// Like [`check_entry_count`], but reads only the trailing end records and any referenced ZIP64
/// end record from a seekable stream without buffering the archive in memory.
pub fn check_entry_count_seekable<R: Read + Seek>(reader: &mut R, max_entries: u64) -> Result<(), Error> {
    let io_err = |e: std::io::Error| Error::NotZip(e.to_string());
    let len = reader.seek(SeekFrom::End(0)).map_err(io_err)?;
    let tail_len = len.min(22 + u64::from(u16::MAX));
    let tail_start = len - tail_len;
    let tail_len_usize = usize::try_from(tail_len).map_err(|_| Error::NotZip("tail too large".into()))?;
    reader.seek(SeekFrom::Start(tail_start)).map_err(io_err)?;
    let mut tail = vec![0u8; tail_len_usize];
    reader.read_exact(&mut tail).map_err(io_err)?;

    let u16_at = |b: &[u8], at: usize| b.get(at..at.checked_add(2)?).map(|s| u16::from_le_bytes([s[0], s[1]]));
    let u32_at = |b: &[u8], at: usize| b.get(at..at.checked_add(4)?).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let u64_at = |b: &[u8], at: usize| b.get(at..at.checked_add(8)?).and_then(|s| <[u8; 8]>::try_from(s).ok()).map(u64::from_le_bytes);
    let refuse =
        |n: u64| -> Result<(), Error> { if n > max_entries { Err(Error::TooManyEntries { declared: n, limit: max_entries }) } else { Ok(()) } };

    let mut end = tail.len();
    let mut seen = 0;
    while let Some(at) = tail.get(..end).and_then(|b| b.windows(4).rposition(|w| w == EOCD)) {
        end = at;
        seen += 1;
        if seen > MAX_END_RECORDS {
            return Err(Error::TooManyEndRecords(MAX_END_RECORDS));
        }
        let Some(comment) = u16_at(&tail, at + 20) else { continue };
        if at + 22 + usize::from(comment) > tail.len() {
            continue;
        }
        let (Some(on_disk), Some(total), Some(cd_offset)) = (u16_at(&tail, at + 8), u16_at(&tail, at + 10), u32_at(&tail, at + 16)) else {
            continue;
        };
        let zip64 = total == u16::MAX || u32_at(&tail, at + 12) == Some(u32::MAX) || cd_offset == u32::MAX;
        if zip64
            && let Some(locator) = at.checked_sub(20)
            && tail.get(locator..locator + 4) == Some(EOCD64_LOCATOR.as_slice())
        {
            let (Some(eocd64), Some(disks)) = (u64_at(&tail, locator + 8), u32_at(&tail, locator + 16)) else { continue };
            let locator_pos = tail_start + locator as u64;
            if eocd64 >= locator_pos || disks > 1 {
                continue;
            }
            let span = (locator_pos - eocd64).min(65_536);
            let mut buf;
            let slice = if let Some(in_tail) = eocd64.checked_sub(tail_start).and_then(|o| usize::try_from(o).ok()) {
                tail.get(in_tail..locator).unwrap_or_default()
            } else {
                let span_usize = usize::try_from(span).unwrap_or(65_536);
                reader.seek(SeekFrom::Start(eocd64)).map_err(io_err)?;
                buf = vec![0u8; span_usize];
                reader.read_exact(&mut buf).map_err(io_err)?;
                &buf
            };
            for (i, _) in slice.windows(4).enumerate().filter(|(_, w)| *w == EOCD64) {
                refuse(u64_at(slice, i + 24).unwrap_or(0).max(u64_at(slice, i + 32).unwrap_or(0)))?;
            }
            continue;
        }
        if total == 0 {
            return Ok(());
        }
        let cd = u64::from(cd_offset);
        let at_pos = tail_start + at as u64;
        if cd < at_pos {
            let has_cd = if let Some(in_tail) = cd.checked_sub(tail_start).and_then(|o| usize::try_from(o).ok()) {
                tail.get(in_tail..at).is_some_and(|b| b.windows(4).any(|w| w == CENTRAL_HEADER))
            } else {
                let mut sig = [0u8; 4];
                reader.seek(SeekFrom::Start(cd)).map_err(io_err)?;
                reader.read_exact(&mut sig).is_ok() && &sig == CENTRAL_HEADER
            };
            if has_cd {
                return refuse(u64::from(on_disk.max(total)));
            }
        }
    }
    Ok(())
}

/// An archive of one entry, `name`, that is marked as deflated, declares no bytes and has no compressed data,
/// not even an empty DEFLATE stream. `crc` is the checksum it declares; that of no bytes is 0. For the tests of
/// this crate and, through the `test-support` feature, of the readers that use `zip` themselves.
///
/// # Panics
///
/// When `name` is longer than the 65,535 bytes that a ZIP header can declare.
#[cfg(any(test, feature = "test-support"))]
pub fn deflated_entry_without_data_sample(name: &str, crc: u32) -> Vec<u8> {
    assert!(name.len() <= usize::from(u16::MAX), "a ZIP entry name has at most 65,535 bytes, not {}", name.len());
    let name_len = u16::try_from(name.len()).unwrap_or(u16::MAX).to_le_bytes();
    // Bit 11 of the flags marks the name as UTF-8 (§4.4.4).
    let flags: u16 = if name.is_ascii() { 0 } else { 1 << 11 };
    // Version 20, the flags, method 8 (deflated), 1980-01-01 00:00; then the checksum and two sizes of 0.
    let shared = |f: &mut Vec<u8>| {
        f.extend_from_slice(&[20, 0]);
        f.extend_from_slice(&flags.to_le_bytes());
        f.extend_from_slice(&[8, 0, 0, 0, 0x21, 0]);
        f.extend_from_slice(&crc.to_le_bytes());
        f.extend_from_slice(&[0; 8]);
        f.extend_from_slice(&name_len);
    };
    // Local file header (APPNOTE.TXT §4.3.7).
    let mut f = b"PK\x03\x04".to_vec();
    shared(&mut f);
    f.extend_from_slice(&[0; 2]); // extra length
    f.extend_from_slice(name.as_bytes());
    let cd_at = f.len();
    // Its central header (§4.3.12).
    f.extend_from_slice(CENTRAL_HEADER);
    f.extend_from_slice(&[20, 0]); // version made by
    shared(&mut f);
    f.extend_from_slice(&[0; 16]); // extra, comment, disk, attributes, local header offset
    f.extend_from_slice(name.as_bytes());
    let cd_len = f.len() - cd_at;
    // End of central directory record (§4.3.16).
    f.extend_from_slice(EOCD);
    f.extend_from_slice(&[0, 0, 0, 0, 1, 0, 1, 0]); // disks, entries
    for number in [cd_len, cd_at] {
        f.extend_from_slice(&u32::try_from(number).unwrap_or(u32::MAX).to_le_bytes());
    }
    f.extend_from_slice(&[0; 2]); // comment length
    f
}

/// A package of one empty stored file, `a`, whose central directory lists it `entries` times (at
/// most as many as fit in 64 MiB) under a ZIP64 end record that declares them all: `zip`
/// parses and keeps every one of them before its caller can count them. Regression input for the
/// readers' tests: built only for tests, this crate's and (through the `test-support` feature,
/// which they turn on as a dev-dependency) the readers', never into an app.
#[cfg(any(test, feature = "test-support"))]
pub fn zip64_entry_count_sample(entries: u64) -> Vec<u8> {
    // Local file header (APPNOTE.TXT §4.3.7): version 10, stored, no data, name "a".
    let mut f = b"PK\x03\x04".to_vec();
    f.extend_from_slice(&[10, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]); // version, flags, method, time, date
    f.extend_from_slice(&[0; 12]); // crc, sizes
    f.extend_from_slice(&[1, 0, 0, 0]); // name and extra lengths
    f.push(b'a');
    let cd_at = f.len() as u64;
    // Its central header (§4.3.12), 47 bytes.
    let mut header = CENTRAL_HEADER.to_vec();
    header.extend_from_slice(&[10, 0, 10, 0, 0, 0, 0, 0, 0, 0, 0x21, 0]); // versions, flags, method, time, date
    header.extend_from_slice(&[0; 12]); // crc, sizes
    header.extend_from_slice(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // name, extra, comment, disk, attributes
    header.extend_from_slice(&[0; 4]); // local header offset
    header.push(b'a');
    let count = entries.min((64 << 20) / header.len() as u64);
    for _ in 0..count {
        f.extend_from_slice(&header);
    }
    let cd_len = f.len() as u64 - cd_at;
    let eocd64_at = f.len() as u64;
    // ZIP64 end of central directory record (§4.3.14), 56 bytes.
    f.extend_from_slice(EOCD64);
    f.extend_from_slice(&44u64.to_le_bytes()); // size of the rest of the record
    f.extend_from_slice(&[45, 0, 45, 0]); // versions
    f.extend_from_slice(&[0; 8]); // this disk, disk with the central directory
    f.extend_from_slice(&entries.to_le_bytes()); // entries on this disk
    f.extend_from_slice(&entries.to_le_bytes()); // entries
    f.extend_from_slice(&cd_len.to_le_bytes());
    f.extend_from_slice(&cd_at.to_le_bytes());
    // Its locator (§4.3.15), 20 bytes.
    f.extend_from_slice(EOCD64_LOCATOR);
    f.extend_from_slice(&0u32.to_le_bytes());
    f.extend_from_slice(&eocd64_at.to_le_bytes());
    f.extend_from_slice(&1u32.to_le_bytes());
    // End of central directory record (§4.3.16), 22 bytes, each count and offset "see ZIP64".
    f.extend_from_slice(EOCD);
    f.extend_from_slice(&[0; 4]);
    f.extend_from_slice(&[0xFF; 12]);
    f.extend_from_slice(&[0; 2]);
    f
}

#[cfg(test)]
mod tests {
    use super::{
        CENTRAL_HEADER, EOCD, check_entry_count as check, check_entry_count_seekable, deflated_entry_without_data_sample, zip64_entry_count_sample,
    };

    use crate::Error;

    /// A plain package's tail: one central header at 0, then an end record declaring `entries`.
    fn plain(entries: u16, comment: &[u8]) -> Vec<u8> {
        let mut f = CENTRAL_HEADER.to_vec();
        f.resize(46, 0);
        f.extend_from_slice(EOCD);
        f.extend_from_slice(&[0, 0, 0, 0]);
        f.extend_from_slice(&entries.to_le_bytes());
        f.extend_from_slice(&entries.to_le_bytes());
        f.extend_from_slice(&46u32.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(&(comment.len() as u16).to_le_bytes());
        f.extend_from_slice(comment);
        f
    }

    #[test]
    fn the_sample_of_an_entry_without_data_marks_a_name_that_is_not_ascii_as_utf8() {
        for (name, flags) in [("a.txt", [0, 0]), ("é/한글.txt", [0, 8])] {
            let sample = deflated_entry_without_data_sample(name, 0);
            let archive = zip::ZipArchive::new(std::io::Cursor::new(&sample)).unwrap();
            assert_eq!(archive.file_names().collect::<Result<Vec<_>, _>>().unwrap(), [name]);
            // The flags are 6 bytes into the local header and 8 into the central one, which follows the name.
            let central = 30 + name.len();
            assert_eq!([&sample[6..8], &sample[central + 8..central + 10]], [&flags, &flags], "{name}");
        }
    }

    #[test]
    fn a_zip64_end_record_declaring_too_many_entries_is_refused() {
        // `zip` would reserve and parse them all before the reader's cap.
        let sample = zip64_entry_count_sample(20_001);
        assert_eq!(check(&sample, 20_000), Err(Error::TooManyEntries { declared: 20_001, limit: 20_000 }));
        assert!(check(&zip64_entry_count_sample(5), 20_000).is_ok());
        // Junk before the package (a self-extracting stub) doesn't hide it.
        let mut prefixed = vec![0x55u8; 4096];
        prefixed.extend_from_slice(&sample);
        assert!(check(&prefixed, 20_000).is_err());
    }

    #[test]
    fn zip64_directory_size_sentinel_alone_cannot_bypass_the_count_limit() {
        let mut bytes = zip64_entry_count_sample(21);
        let eocd = bytes.len() - 22;
        // zip recognizes ZIP64 when only the directory size is a sentinel.
        bytes[eocd + 8..eocd + 12].copy_from_slice(&[1, 0, 1, 0]);
        bytes[eocd + 16..eocd + 20].copy_from_slice(&0u32.to_le_bytes());
        assert!(zip::ZipArchive::new(std::io::Cursor::new(&bytes)).is_ok());
        assert_eq!(check(&bytes, 20), Err(Error::TooManyEntries { declared: 21, limit: 20 }));
    }

    #[test]
    fn a_plain_end_record_is_checked_as_zip_reads_it() {
        assert!(check(&plain(3, b""), 20_000).is_ok());
        assert_eq!(check(&plain(30_000, b"a comment"), 20_000), Err(Error::TooManyEntries { declared: 30_000, limit: 20_000 }));
        // A record whose comment runs past the end is not the one `zip` uses.
        let mut cut = plain(30_000, b"");
        cut.truncate(cut.len() - 2);
        cut.extend_from_slice(&500u16.to_le_bytes());
        assert!(check(&cut, 20_000).is_ok());
        assert!(check(b"not a package", 20_000).is_ok());
        assert!(check(b"", 20_000).is_ok());
    }

    #[test]
    fn a_fake_end_record_after_the_real_one_does_not_hide_it() {
        // `zip` skips a last record with no central header before it and uses the one before.
        let mut f = zip64_entry_count_sample(1_000_000);
        f.extend_from_slice(EOCD);
        f.extend_from_slice(&[0, 0, 0, 0]);
        f.extend_from_slice(&7u16.to_le_bytes());
        f.extend_from_slice(&7u16.to_le_bytes());
        f.extend_from_slice(&0u32.to_le_bytes());
        f.extend_from_slice(&((f.len() - 12) as u32).to_le_bytes());
        f.extend_from_slice(&0u16.to_le_bytes());
        assert!(check(&f, 20_000).is_err());
    }

    #[test]
    fn many_end_records_are_refused() {
        // Each declares one entry and has no central header before it, so `zip` would try them all.
        let record = [0, 0, 0, 0, 1, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let f: Vec<u8> = (0..20).flat_map(|_| EOCD.iter().copied().chain(record)).collect();
        assert_eq!(check(&f, 20_000), Err(Error::TooManyEndRecords(16)));
    }

    #[test]
    fn seekable_entry_count_matches_in_memory_guard() {
        use std::io::Cursor;

        let sample = zip64_entry_count_sample(20_001);
        assert_eq!(check_entry_count_seekable(&mut Cursor::new(&sample), 20_000), Err(Error::TooManyEntries { declared: 20_001, limit: 20_000 }));
        assert!(check_entry_count_seekable(&mut Cursor::new(zip64_entry_count_sample(5)), 20_000).is_ok());

        let padded = plain(30_000, &vec![b'c'; 65_000]);
        assert_eq!(check_entry_count_seekable(&mut Cursor::new(&padded), 20_000), Err(Error::TooManyEntries { declared: 30_000, limit: 20_000 }));
    }
}
