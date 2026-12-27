//! Images other writers could make, or damage could leave: what the readers take and what they
//! refuse.

use super::support::*;
use craft_udf::{Error, ReadLimits};
use std::io::{Cursor, Read, Seek, SeekFrom};

/// A bridge image with a file large enough to hold sector N - 256, and its UDF listing.
fn bridge_with_big_file() -> (Vec<u8>, Vec<craft_udf::Entry>) {
    let (image, _) = bridge(None, &[file("README.TXT", b"read me"), file("big.bin", &pattern(1 << 20, 1)), file("odd.bin", &pattern(777, 2))]);
    let listed = list_udf(&image);
    (image, listed)
}

fn sector_mut(image: &mut [u8], n: usize) -> &mut [u8] {
    &mut image[n * SECTOR..(n + 1) * SECTOR]
}

/// The first sector of the partition, from the main partition descriptor.
fn partition_start(image: &[u8]) -> usize {
    le32(sector(image, 34), 188) as usize
}

fn put32(buf: &mut [u8], at: usize, value: u32) {
    buf[at..at + 4].copy_from_slice(&value.to_le_bytes());
}

#[test]
fn a_main_sequence_without_the_partition_its_map_names_gives_way_to_the_reserve() {
    let (mut image, before) = bridge_with_big_file();
    sector_mut(&mut image, 34).fill(0);
    assert_eq!(list_udf(&image), before);
}

#[test]
fn the_partition_descriptor_with_the_highest_sequence_number_prevails() {
    let (mut image, before) = bridge_with_big_file();
    // A later descriptor of partition 0 (sequence number 10) in place of the terminator, and the
    // first one (sequence number 2) moved one sector off.
    let mut later = sector(&image, 34).to_vec();
    put32(&mut later, 16, 10);
    put32(&mut later, 12, 37);
    fix_tag(&mut later, 0);
    sector_mut(&mut image, 37).copy_from_slice(&later);
    let first = sector_mut(&mut image, 34);
    let start = le32(first, 188);
    put32(first, 188, start + 1);
    fix_tag(first, 0);
    assert_eq!(list_udf(&image), before);
}

#[test]
fn an_anchor_256_sectors_before_the_last_one_is_found() {
    let (mut image, before) = bridge_with_big_file();
    let last = image.len() / SECTOR - 1;
    let big = find(&before, "big.bin").first_sector().unwrap() as usize;
    assert!((big..big + 512).contains(&(last - 256)), "N - 256 lies in big.bin's data");
    let mut anchor = sector(&image, 256).to_vec();
    put32(&mut anchor, 12, (last - 256) as u32);
    fix_tag(&mut anchor, 0);
    sector_mut(&mut image, last - 256).copy_from_slice(&anchor);
    sector_mut(&mut image, 256).fill(0);
    sector_mut(&mut image, last).fill(0);
    assert_eq!(paths(&list_udf(&image)), paths(&before));
}

#[test]
fn an_extent_past_the_end_of_the_image_is_refused() {
    let (mut image, before) = bridge_with_big_file();
    // The image ends in big.bin's data; every descriptor is still there.
    let big = find(&before, "big.bin").first_sector().unwrap() as usize;
    image.truncate((big + 10) * SECTOR);
    let result = craft_udf::list_udf(&mut std::io::Cursor::new(&image));
    assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
}

#[test]
fn an_entry_whose_extents_are_shorter_than_its_size_is_refused() {
    let (mut image, _) = bridge_with_big_file();
    let start = partition_start(&image);
    // odd.bin's file entry: the only one with an information length of 777.
    let fe = (start..image.len() / SECTOR)
        .find(|&s| tag(sector(&image, s), 0).is_some_and(|t| t.0 == 261) && u64::from_le_bytes(sector(&image, s)[56..64].try_into().unwrap()) == 777)
        .unwrap();
    let entry = sector_mut(&mut image, fe);
    entry[56..64].copy_from_slice(&(777u64 + 4096).to_le_bytes());
    fix_tag(entry, 0);
    let result = craft_udf::list_udf(&mut std::io::Cursor::new(&image));
    assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
}

fn bluray() -> (Vec<u8>, Vec<craft_udf::Entry>) {
    let files = [file("BDMV/index.bdmv", &pattern(300, 1)), file("BDMV/STREAM/00001.m2ts", &pattern(5000, 2))];
    let (image, _) = udf250(&files, &["BDMV/AUXDATA"]);
    let listed = list_udf(&image);
    (image, listed)
}

#[test]
fn a_damaged_metadata_partition_is_read_from_its_mirror() {
    let (mut image, before) = bluray();
    // The file set descriptor opens the metadata, at block 32 of the partition.
    let fsd = partition_start(&image) + 32;
    sector_mut(&mut image, fsd)[100] ^= 0xFF;
    let after = list_udf(&image);
    // The same tree; the directories' identifiers are now the mirror's copies.
    assert_eq!(paths(&after), paths(&before));
    let files = |listed: &[craft_udf::Entry]| listed.iter().filter(|e| !e.is_dir).cloned().collect::<Vec<_>>();
    assert_eq!(files(&after), files(&before));
    let dirs_at = |listed: &[craft_udf::Entry]| listed.iter().filter(|e| e.is_dir).map(|e| e.first_sector()).collect::<Vec<_>>();
    assert_ne!(dirs_at(&after), dirs_at(&before));
}

#[test]
fn metadata_the_reader_does_not_read_is_read_from_its_mirror() {
    let (mut image, before) = bluray();
    // The root's entry in the metadata (not in the mirror) claims extended allocation descriptors.
    let metadata = partition_start(&image) + 32;
    let root = metadata + le32(sector(&image, metadata), 404) as usize;
    let entry = sector_mut(&mut image, root);
    entry[34] = (entry[34] & !7) | 2;
    fix_tag(entry, 0);
    assert_eq!(paths(&list_udf(&image)), paths(&before));
}

#[test]
fn an_unrecorded_range_of_the_metadata_file_is_skipped() {
    let (mut image, before) = bluray();
    let start = partition_start(&image);
    // Both metadata entries get a second, unallocated extent (type 2) after their recorded one.
    for block in [start, start + 1] {
        let entry = sector_mut(&mut image, block);
        put32(entry, 212, 16);
        put32(entry, 224, (2 << 30) | (32 * 2048));
        put32(entry, 228, 0);
        let crc_len = u16::from_le_bytes([entry[10], entry[11]]) + 8;
        entry[10..12].copy_from_slice(&crc_len.to_le_bytes());
        fix_tag(entry, 0);
    }
    assert_eq!(list_udf(&image), before);
}

/// The first sector of the metadata (`which` 0) or of its mirror (1): the first extent of the
/// extended file entry in that block of the partition.
fn metadata_copy(image: &[u8], which: usize) -> usize {
    let start = partition_start(image);
    start + le32(sector(image, start + which), 220) as usize
}

/// The sector of 00001.m2ts's extended file entry in the metadata (`which` 0) or its mirror (1).
fn m2ts_entry(image: &[u8], which: usize) -> usize {
    (metadata_copy(image, which)..image.len() / SECTOR)
        .find(|&s| tag(sector(image, s), 0).is_some_and(|t| t.0 == 266) && u64::from_le_bytes(sector(image, s)[56..64].try_into().unwrap()) == 5000)
        .unwrap()
}

/// An image whose sectors `bad` cannot be read.
struct Unreadable<'a> {
    image: Cursor<&'a [u8]>,
    bad: &'a [usize],
}

impl Read for Unreadable<'_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let at = self.image.position() as usize;
        if self.bad.iter().any(|&s| at < (s + 1) * SECTOR && s * SECTOR < at + buf.len()) {
            return Err(std::io::Error::other("unreadable sector"));
        }
        self.image.read(buf)
    }
}

impl Seek for Unreadable<'_> {
    fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
        self.image.seek(to)
    }
}

fn list_unreadable(image: &[u8], bad: &[usize]) -> Result<Vec<craft_udf::Entry>, Error> {
    craft_udf::list_udf(&mut Unreadable { image: Cursor::new(image), bad })
}

#[test]
fn metadata_that_cannot_be_read_is_read_from_its_mirror() {
    let (image, before) = bluray();
    // The metadata's first block holds the file set descriptor.
    let listed = list_unreadable(&image, &[metadata_copy(&image, 0)]).unwrap();
    assert_eq!(paths(&listed), paths(&before));
}

#[test]
fn a_second_copy_that_cannot_be_read_reports_the_read_failure_not_the_main_copys_damage() {
    let is_io = |result: Result<Vec<craft_udf::Entry>, Error>| matches!(result, Err(Error::Io { .. }));
    // The main volume descriptor sequence has no descriptor of its partition; the reserve one
    // (from sector 48) cannot be read.
    let (mut image, _) = bridge_with_big_file();
    sector_mut(&mut image, 34).fill(0);
    assert!(is_io(list_unreadable(&image, &[48])));
    // The metadata file's entry is damaged; the mirror's cannot be read.
    let (mut image, _) = bluray();
    let start = partition_start(&image);
    sector_mut(&mut image, start)[100] ^= 0xFF;
    assert!(is_io(list_unreadable(&image, &[start + 1])));
    // The file set descriptor in the metadata is damaged; the mirror's cannot be read.
    let (mut image, _) = bluray();
    let fsd = metadata_copy(&image, 0);
    sector_mut(&mut image, fsd)[100] ^= 0xFF;
    assert!(is_io(list_unreadable(&image, &[metadata_copy(&image, 1)])));
}

#[test]
fn a_listing_from_the_mirror_spends_from_the_budget_of_the_one_it_replaces() {
    let (clean, before) = bluray();
    let list = |image: &[u8], max_metadata_bytes| {
        craft_udf::list_udf_with(&mut Cursor::new(image), &ReadLimits { max_metadata_bytes, ..ReadLimits::default() })
    };
    // The smallest budget the undamaged image lists with.
    let (mut short, mut budget) = (0u64, 1 << 20);
    while short + 1 < budget {
        let mid = (short + budget) / 2;
        if list(&clean, mid).is_ok() { budget = mid } else { short = mid }
    }
    // 00001.m2ts's entry in the metadata is damaged, so the first pass has read the directories
    // above it when the second starts from the mirror.
    let mut image = clean.clone();
    let entry = m2ts_entry(&image, 0);
    sector_mut(&mut image, entry)[100] ^= 0xFF;
    assert!(matches!(list(&image, budget), Err(Error::LimitExceeded(_))));
    assert_eq!(paths(&list(&image, 2 * budget).unwrap()), paths(&before));
    // With the metadata file's entry damaged, the first pass is already the mirror's: damage there
    // is reported as such, not read a second time.
    let mut image = clean;
    let start = partition_start(&image);
    sector_mut(&mut image, start)[100] ^= 0xFF;
    let entry = m2ts_entry(&image, 1);
    sector_mut(&mut image, entry)[100] ^= 0xFF;
    assert!(matches!(list(&image, budget), Err(Error::Invalid(_))));
}

/// A bridge image of two adjacent one-sector files, and where their records are in the root.
fn two_files() -> (Vec<u8>, usize, usize) {
    let (image, _) = bridge(None, &[file("A.DAT", &pattern(2048, 1)), file("B.DAT", &pattern(2048, 2))]);
    let root = &image[259 * SECTOR..260 * SECTOR];
    let at = |name: &[u8]| 259 * SECTOR + root.windows(name.len()).position(|w| w == name).unwrap() - 33;
    let (a, b) = (at(b"A.DAT;1"), at(b"B.DAT;1"));
    (image, a, b)
}

fn list_iso_result(image: &[u8]) -> Result<Vec<craft_udf::Entry>, Error> {
    craft_udf::list_iso9660(&mut std::io::Cursor::new(image))
}

#[test]
fn iso9660_data_starts_after_the_extended_attribute_record() {
    let (mut image, _, b) = two_files();
    let data = le32(&image, b + 2);
    // The extent now starts one block earlier, with a one-block extended attribute record.
    image[b + 1] = 1;
    image[b + 2..b + 6].copy_from_slice(&(data - 1).to_le_bytes());
    image[b + 6..b + 10].copy_from_slice(&(data - 1).to_be_bytes());
    assert_eq!(find(&list_iso(&image), "B.DAT").first_sector(), Some(u64::from(data)));
}

#[test]
fn iso9660_records_whose_data_the_reader_would_misplace_are_refused() {
    // Logical blocks of 1024 bytes.
    let (mut image, _, _) = two_files();
    image[16 * SECTOR + 128..16 * SECTOR + 132].copy_from_slice(&[0x00, 0x04, 0x04, 0x00]);
    assert!(matches!(list_iso_result(&image), Err(Error::Unsupported(_))));
    // A file recorded in interleaved mode.
    let (mut image, _, b) = two_files();
    image[b + 26] = 1;
    image[b + 27] = 1;
    assert!(matches!(list_iso_result(&image), Err(Error::Unsupported(_))));
    // A volume set of two: a record on this volume reads, one on the other volume is refused.
    let (mut image, _, b) = two_files();
    image[16 * SECTOR + 120..16 * SECTOR + 124].copy_from_slice(&[2, 0, 0, 2]);
    assert!(list_iso_result(&image).is_ok());
    image[b + 28..b + 32].copy_from_slice(&[2, 0, 0, 2]);
    assert!(matches!(list_iso_result(&image), Err(Error::Unsupported(_))));
}

#[test]
fn a_multi_extent_file_continues_only_with_a_record_of_the_same_identifier() {
    // A.DAT;1 says more of it follows; the next record is A.DAT;2, another version.
    let (mut image, a, b) = two_files();
    image[a + 25] |= 0x80;
    image[b + 33] = b'A';
    image[b + 33 + 6] = b'2';
    assert!(matches!(list_iso_result(&image), Err(Error::Invalid(_))));
}

/// A bridge image of two directories with a file each, and where the second's record is in the root.
fn two_directories() -> (Vec<u8>, usize, usize) {
    let (image, _) = bridge(None, &[file("ONE/A.DAT", &pattern(2048, 1)), file("TWO/B.DAT", &pattern(2048, 2))]);
    let root = &image[259 * SECTOR..260 * SECTOR];
    let at = |name: &[u8]| 259 * SECTOR + root.windows(name.len()).position(|w| w == name).unwrap() - 33;
    let (one, two) = (at(b"ONE"), at(b"TWO"));
    (image, one, two)
}

/// `TWO`'s record names `ONE`'s extent, which is listed once and not walked again.
fn directory_alias() -> (Vec<u8>, usize) {
    let (mut image, one, two) = two_directories();
    image.copy_within(one + 2..one + 18, two + 2);
    (image, two)
}

#[test]
fn iso9660_directory_extent_must_lie_in_the_image_even_when_it_was_walked() {
    let (mut image, two) = directory_alias();
    let listed = list_iso(&image);
    assert_eq!(paths(&listed), ["ONE", "ONE/A.DAT", "TWO"]);
    assert_eq!(find(&listed, "ONE").data, find(&listed, "TWO").data);
    // One byte more than the image holds from there.
    let start = le32(&image, two + 2) as usize * SECTOR;
    let size = (image.len() - start) as u32;
    let resize = |image: &mut [u8], size: u32| {
        image[two + 10..two + 14].copy_from_slice(&size.to_le_bytes());
        image[two + 14..two + 18].copy_from_slice(&size.to_be_bytes());
    };
    resize(&mut image, size);
    assert_eq!(find(&list_iso(&image), "TWO").size, u64::from(size));
    for size in [size + 1, u32::MAX] {
        resize(&mut image, size);
        let result = list_iso_result(&image);
        assert!(matches!(result, Err(Error::Invalid(_))), "{size}: {result:?}");
    }
}

#[test]
fn iso9660_directories_count_against_the_extent_limit() {
    let list = |image: &[u8], max_extents| {
        craft_udf::list_iso9660_with(&mut Cursor::new(image), &ReadLimits { max_extents, ..ReadLimits::default() }).map(|entries| entries.len())
    };
    // Two directories and two files; then two directories of one extent and its file.
    for (image, extents) in [(two_directories().0, 4), (directory_alias().0, 3)] {
        assert_eq!(list(&image, extents).unwrap(), extents);
        for fewer in 0..extents {
            let result = list(&image, fewer);
            assert!(matches!(result, Err(Error::LimitExceeded(_))), "{fewer} of {extents}: {result:?}");
        }
    }
}

#[test]
fn iso9660_multi_extent_file_whose_last_record_is_missing_is_refused() {
    let (mut image, a, b) = two_files();
    // The last record of the directory says that more of its file follows.
    image[b + 25] |= 0x80;
    let result = list_iso_result(&image);
    assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
    // Two records of one file, the last of them final.
    image[b + 25] &= !0x80;
    image[a + 25] |= 0x80;
    image[b + 33] = b'A';
    assert_eq!(find(&list_iso(&image), "A.DAT").size, 4096);
    // The final one empty, and past the end of the image.
    image[b + 10..b + 18].fill(0);
    assert_eq!(find(&list_iso(&image), "A.DAT").size, 2048);
    image[b + 2..b + 10].fill(0x7f);
    let result = list_iso_result(&image);
    assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
}

#[test]
fn an_empty_iso9660_file_lists_no_extent_and_counts_none() {
    let (image, _) = bridge(None, &[file("A.DAT", b"a"), file("EMPTY.DAT", b"")]);
    let list = |max_extents| craft_udf::list_iso9660_with(&mut Cursor::new(&image), &ReadLimits { max_extents, ..ReadLimits::default() });
    let listed = list(1).unwrap();
    assert_eq!(paths(&listed), ["A.DAT", "EMPTY.DAT"]);
    assert_eq!(find(&listed, "EMPTY.DAT").data, craft_udf::Data::Extents(Vec::new()));
    assert!(matches!(list(0), Err(Error::LimitExceeded(_))));
}
