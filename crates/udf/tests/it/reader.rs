//! Images other writers could make, or damage could leave: what the readers take and what they
//! refuse.

use super::support::*;
use craft_udf::Error;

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
