//! Files longer than one allocation descriptor holds, written with a small extent size so the test
//! does not need a file of a gigabyte.

use crate::{Data, Entry, Error, ImageFile, SECTOR_SIZE, Source, WriteOptions, bridge, desc, list_iso9660, list_udf, udf250};
use std::io::Cursor;

/// Small extents: two blocks each.
const EXTENT: u64 = 4096;

fn bytes(len: usize, salt: u8) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(salt)).collect()
}

/// The first `entry.size` bytes of the entry's extents.
fn read(image: &[u8], entry: &Entry) -> Vec<u8> {
    let Data::Extents(extents) = &entry.data else {
        panic!("{} has embedded data", entry.path);
    };
    let mut out = Vec::new();
    for extent in extents {
        let start = extent.sector as usize * crate::SECTOR_SIZE;
        out.extend_from_slice(&image[start..start + extent.length as usize]);
    }
    out.truncate(entry.size as usize);
    out
}

fn extent_count(entry: &Entry) -> usize {
    match &entry.data {
        Data::Extents(extents) => extents.len(),
        Data::Embedded(_) => 0,
    }
}

#[test]
fn a_file_longer_than_one_extent_reads_back_whole_from_both_writers() {
    let long = bytes(10_000, 1);
    let first_long = bytes(9_000, 2);
    let files = vec![ImageFile::new("docs/long.bin", Source::Bytes(long.clone())), ImageFile::new("short.txt", Source::Bytes(b"short".to_vec()))];
    let options = WriteOptions::new("LONG");

    let first = crate::dvd::video_ts(vec![("VIDEO_TS.IFO".into(), Source::Bytes(first_long.clone()))], &[]);
    let mut image = Vec::new();
    bridge::write(&mut image, Some(&first), &files, &options, EXTENT).unwrap();
    let udf = list_udf(&mut Cursor::new(&image)).unwrap();
    let iso = list_iso9660(&mut Cursor::new(&image)).unwrap();
    for (path, iso_path, want) in [("docs/long.bin", "DOCS/LONG.BIN", &long), ("VIDEO_TS/VIDEO_TS.IFO", "VIDEO_TS/VIDEO_TS.IFO", &first_long)] {
        let entry = udf.iter().find(|e| e.path == path).unwrap();
        assert!(extent_count(entry) > 1, "{path} is in {} extents", extent_count(entry));
        assert_eq!(&read(&image, entry), want, "{path} through UDF");
        // ISO 9660 has the same bytes in one extent: the UDF extents are contiguous.
        let iso_entry = iso.iter().find(|e| e.path == iso_path).unwrap();
        assert_eq!(&read(&image, iso_entry), want, "{path} through ISO 9660");
    }

    let mut image = Vec::new();
    udf250::write(&mut image, &files, &[], &options, EXTENT).unwrap();
    let udf = list_udf(&mut Cursor::new(&image)).unwrap();
    let entry = udf.iter().find(|e| e.path == "docs/long.bin").unwrap();
    assert!(extent_count(entry) > 1);
    assert_eq!(read(&image, entry), long);
}

/// The sectors of the extended file entries of the one file of `size` bytes: in the metadata, then
/// in its mirror.
fn entry_sectors(image: &[u8], size: u64) -> Vec<usize> {
    let is_entry = |s: &[u8]| s[..2] == 266u16.to_le_bytes() && s[56..64] == size.to_le_bytes();
    image.chunks(SECTOR_SIZE).enumerate().filter(|(_, s)| is_entry(s)).map(|(n, _)| n).collect()
}

/// Ends the allocation descriptors of the entry in `sector` one early, its tag made right again.
fn drop_last_extent(image: &mut [u8], sector: usize) {
    let entry = &mut image[sector * SECTOR_SIZE..][..SECTOR_SIZE];
    let u16_at = |at: usize| u16::from_le_bytes([entry[at], entry[at + 1]]);
    let u32_at = |at: usize| u32::from_le_bytes([entry[at], entry[at + 1], entry[at + 2], entry[at + 3]]);
    let ad_size = if u16_at(34) & 7 == 0 { 8 } else { 16 };
    let last = 216 + u32_at(208) as usize + u32_at(212) as usize - ad_size;
    let (version, crc_len, location) = (u16_at(2), usize::from(u16_at(10)), u32_at(12));
    entry[last..last + 4].fill(0);
    desc::finish_tag(entry, 266, version, location, crc_len);
}

/// A file of several extents whose entry in the metadata names fewer bytes than its size is read
/// from the metadata's mirror, whole; with the mirror's entry cut too, it is refused.
#[test]
fn a_long_file_whose_entry_lost_an_extent_is_read_from_the_mirror() {
    let long = bytes(10_000, 1);
    let files = [ImageFile::new("docs/long.bin", Source::Bytes(long.clone()))];
    let mut image = Vec::new();
    udf250::write(&mut image, &files, &[], &WriteOptions::new("LONG"), EXTENT).unwrap();
    let before = list_udf(&mut Cursor::new(&image)).unwrap();
    let sectors = entry_sectors(&image, 10_000);
    let [main, mirror] = sectors[..] else { panic!("entries in sectors {sectors:?}") };

    drop_last_extent(&mut image, main);
    let listed = list_udf(&mut Cursor::new(&image)).unwrap();
    let file = |entries: &[Entry]| entries.iter().find(|e| e.path == "docs/long.bin").unwrap().clone();
    assert!(extent_count(&file(&listed)) > 1);
    assert_eq!(file(&listed), file(&before));
    assert_eq!(read(&image, &file(&listed)), long);

    drop_last_extent(&mut image, mirror);
    let result = list_udf(&mut Cursor::new(&image));
    assert!(matches!(result, Err(Error::Invalid(_))), "{result:?}");
}

/// An image that ends inside the last extent of a file of several is refused, through every file
/// system that names the file; a mirror cannot help, as it names the same extents.
#[test]
fn an_image_that_ends_inside_the_last_extent_of_a_file_is_refused() {
    let files = [ImageFile::new("long.bin", Source::Bytes(bytes(10_000, 1)))];
    let options = WriteOptions::new("LONG");
    let (mut dvd, mut bluray) = (Vec::new(), Vec::new());
    bridge::write(&mut dvd, None, &files, &options, EXTENT).unwrap();
    udf250::write(&mut bluray, &files, &[], &options, EXTENT).unwrap();
    let iso = list_iso9660(&mut Cursor::new(&dvd)).unwrap();
    for (image, name) in [(&mut dvd, "UDF 1.02"), (&mut bluray, "UDF 2.50")] {
        let listed = list_udf(&mut Cursor::new(&*image)).unwrap();
        let Data::Extents(extents) = &listed.iter().find(|e| e.path == "long.bin").unwrap().data else { panic!("{name}: embedded data") };
        assert!(extents.len() > 1, "{name}");
        let last = extents.last().unwrap().sector as usize;
        image.truncate(last * SECTOR_SIZE);
        let result = list_udf(&mut Cursor::new(&*image));
        assert!(matches!(result, Err(Error::Invalid(_))), "{name}: {result:?}");
    }
    assert!(iso.iter().any(|e| e.path == "LONG.BIN"));
    let result = list_iso9660(&mut Cursor::new(&dvd));
    assert!(matches!(result, Err(Error::Invalid(_))), "ISO 9660: {result:?}");
}
