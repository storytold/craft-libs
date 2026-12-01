//! Files longer than one allocation descriptor holds, written with a small extent size so the test
//! does not need a file of a gigabyte.

use crate::{Data, Entry, ImageFile, Source, WriteOptions, bridge, list_iso9660, list_udf, udf250};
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
