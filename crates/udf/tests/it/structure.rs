//! The descriptors as the specifications lay them out, checked with code apart from the crate's.

use super::support::*;
use craft_udf::{Data, Source, dvd};

fn sample_bridge() -> (Vec<u8>, craft_udf::Report) {
    let video =
        dvd::video_ts(vec![("VIDEO_TS.IFO".into(), Source::Bytes(pattern(4096, 1))), ("VIDEO_TS.BUP".into(), Source::Bytes(pattern(4096, 1)))], &[]);
    let content: Vec<_> = (0..40).map(|i| file(&format!("Folder {}/File number {i}.txt", i % 3), &pattern(100 + i, i as u8))).collect();
    bridge(Some(&video), &content)
}

fn sample_udf250() -> (Vec<u8>, craft_udf::Report) {
    let files: Vec<_> = (0..60).map(|i| file(&format!("BDMV/CLIPINF/{i:05}.clpi"), &pattern(100 + i, i as u8))).collect();
    udf250(&files, &["BDMV/AUXDATA"])
}

/// Checks the tag of `sector` against `id`, and that it records `location`.
fn assert_tag(image: &[u8], sector_no: usize, id: u16, version: u16, location: u32) {
    let found = tag(sector(image, sector_no), 0);
    assert_eq!(found, Some((id, version, location)), "sector {sector_no}");
}

#[test]
fn every_volume_descriptor_has_a_sound_tag_at_its_own_sector() {
    for (name, (image, report), version, vds) in
        [("bridge", sample_bridge(), 2, [1u16, 4, 5, 6, 7, 8]), ("udf 2.50", sample_udf250(), 3, [1, 4, 5, 6, 7, 8])]
    {
        let last = report.sectors as usize - 1;
        for start in [32, 48] {
            for (i, id) in vds.iter().enumerate() {
                assert_tag(&image, start + i, *id, version, (start + i) as u32);
            }
        }
        assert_tag(&image, 64, 9, version, 64);
        assert_tag(&image, 65, 8, version, 65);
        assert_tag(&image, 256, 2, version, 256);
        assert_tag(&image, last, 2, version, last as u32);
        // Both anchors point at the same sequences.
        assert_eq!(sector(&image, 256)[16..32], sector(&image, last)[16..32], "{name}");
        // The partition ends just before the last anchor.
        let pd = sector(&image, 34);
        assert_eq!((le32(pd, 188) + le32(pd, 192)) as usize, last, "{name}");
    }
}

/// The volume descriptors of the sequence at `start`, by volume descriptor sequence number, in the
/// canonical form of ECMA-167 3/8.4.2.3 (pointers left out; tag checksum, CRC, CRC length and
/// location zero). Two descriptors with one number must be the same (3/8.4.1).
fn canonical_sequence(image: &[u8], start: usize) -> std::collections::BTreeMap<u32, Vec<u8>> {
    let mut out = std::collections::BTreeMap::new();
    for at in start.. {
        let buf = sector(image, at);
        let (id, _, _) = tag(buf, 0).unwrap_or_else(|| panic!("sector {at} has no sound tag"));
        match id {
            8 => break,
            3 => continue,
            _ => {}
        }
        let mut canonical = buf.to_vec();
        canonical[4] = 0;
        canonical[8..16].fill(0);
        let number = le32(buf, 16);
        if let Some(other) = out.insert(number, canonical.clone()) {
            assert!(other == canonical, "two different descriptors of the sequence at {start} are numbered {number}");
        }
    }
    out
}

#[test]
fn each_volume_descriptor_has_its_own_sequence_number_and_the_reserve_matches_the_main() {
    for (name, (image, _)) in [("bridge", sample_bridge()), ("udf 2.50", sample_udf250())] {
        let (main, reserve) = (canonical_sequence(&image, 32), canonical_sequence(&image, 48));
        // Primary, implementation use, partition, logical volume, unallocated space.
        assert_eq!(main.len(), 5, "{name}");
        assert!(main == reserve, "{name}: the reserve sequence is not equivalent to the main one");
    }
}

#[test]
fn every_directory_lists_its_identifiers_by_name() {
    // The bridge's root holds VIDEO_TS and the tree's folders, whose names sort before it.
    let (image, _) = sample_bridge();
    let start = le32(sector(&image, 34), 188) as usize;
    let mut dirs = vec![le32(sector(&image, start), 404) as usize];
    let mut checked = 0;
    while let Some(fe_lbn) = dirs.pop() {
        let fe = sector(&image, start + fe_lbn);
        let (len, lbn) = (le32(fe, 176) as usize, le32(fe, 180) as usize);
        let stream = &image[(start + lbn) * SECTOR..(start + lbn) * SECTOR + len];
        let found = fids(stream);
        // The parent identifier first, then the others by name.
        assert_eq!(stream[found[0].0 + 18] & 0x08, 0x08, "directory at block {fe_lbn}");
        let names: Vec<&[u8]> = found[1..].iter().map(|(_, _, name)| name.as_slice()).collect();
        assert!(names.is_sorted(), "directory at block {fe_lbn}: {names:?}");
        for (offset, _, _) in &found[1..] {
            if stream[offset + 18] & 0x02 != 0 {
                dirs.push(le32(stream, offset + 24) as usize);
            }
        }
        checked += 1;
    }
    // The root, VIDEO_TS and three folders.
    assert_eq!(checked, 5);
}

#[test]
fn extended_file_entries_record_no_parent() {
    // Every entry uses strategy 4, for which UDF 2.50 2.3.5.3 leaves the parent ICB location all
    // zero bytes: the metadata file and mirror, and every directory and file in both copies.
    let (image, _) = sample_udf250();
    let mut entries = 0;
    for at in 0..image.len() / SECTOR {
        let buf = sector(&image, at);
        if tag(buf, 0).is_some_and(|(id, _, _)| id == 266) {
            assert_eq!(le16(buf, 20), 4, "strategy of the entry at sector {at}");
            assert_eq!(buf[28..34], [0; 6], "parent of the entry at sector {at}");
            entries += 1;
        }
    }
    // The metadata file and mirror, then 4 directories and 60 files twice.
    assert_eq!(entries, 2 + 2 * (4 + 60));
}

#[test]
fn descriptors_in_the_partition_record_their_block_in_it() {
    let (image, _) = sample_bridge();
    let start = le32(sector(&image, 34), 188) as usize;
    assert_tag(&image, start, 256, 2, 0);
    let fsd = sector(&image, start);
    let root_fe = le32(fsd, 404) as usize;
    // Every directory: its file entry at its block, and every identifier recording the block that
    // holds its first byte.
    let mut dirs = vec![root_fe];
    let mut seen = 0;
    while let Some(fe_lbn) = dirs.pop() {
        let fe = sector(&image, start + fe_lbn);
        assert_eq!(tag(fe, 0).map(|t| (t.0, t.2)), Some((261, fe_lbn as u32)), "file entry at block {fe_lbn}");
        assert_eq!(fe[27], 4);
        let (len, lbn) = (le32(fe, 176) as usize, le32(fe, 180) as usize);
        let stream = &image[(start + lbn) * SECTOR..(start + lbn) * SECTOR + len];
        for (offset, location, name) in fids(stream) {
            assert_eq!(location as usize, lbn + offset / SECTOR, "identifier at {offset} of the directory at block {fe_lbn}");
            let child = le32(stream, offset + 24) as usize;
            let child_fe = sector(&image, start + child);
            assert_eq!(tag(child_fe, 0).map(|t| (t.0, t.2)), Some((261, child as u32)), "entry of {name:?}");
            if stream[offset + 18] & 0x0A == 0x02 {
                dirs.push(child);
            }
            seen += 1;
        }
    }
    // 2 video files, 40 files and 4 directories, each with a parent identifier for 5 directories.
    assert_eq!(seen, 2 + 40 + 4 + 5);
}

#[test]
fn the_volume_and_integrity_descriptors_count_what_the_image_holds() {
    let (image, report) = sample_bridge();
    let udf = list_udf(&image);
    let (files, dirs) = (udf.iter().filter(|e| !e.is_dir).count(), udf.iter().filter(|e| e.is_dir).count());
    let lvid = sector(&image, 64);
    // The root is a directory the listing does not name.
    assert_eq!((le32(lvid, 120) as usize, le32(lvid, 124) as usize), (files, dirs + 1));
    let pvd = sector(&image, 16);
    assert_eq!((le32(pvd, 80), be32(pvd, 84)), (report.sectors, report.sectors));
    // Both path tables start with the root directory the volume descriptor records.
    let root = le32(pvd, 158);
    assert_eq!(le32(sector(&image, le32(pvd, 140) as usize), 2), root);
    assert_eq!(be32(sector(&image, be32(pvd, 148) as usize), 2), root);

    let (image, _) = sample_udf250();
    let udf = list_udf(&image);
    let (files, dirs) = (udf.iter().filter(|e| !e.is_dir).count(), udf.iter().filter(|e| e.is_dir).count());
    let lvid = sector(&image, 64);
    assert_eq!((le32(lvid, 128) as usize, le32(lvid, 132) as usize), (files, dirs + 1));
}

#[test]
fn the_metadata_partition_and_its_mirror_hold_the_same_descriptors() {
    let (image, _) = sample_udf250();
    let start = le32(sector(&image, 34), 188) as usize;
    // The metadata file's and the mirror's extended file entries, at blocks 0 and 1.
    let (meta, mirror) = (sector(&image, start), sector(&image, start + 1));
    assert_eq!((tag(meta, 0).map(|t| t.0), meta[27]), (Some(266), 250));
    assert_eq!((tag(mirror, 0).map(|t| t.0), mirror[27]), (Some(266), 251));
    let extent = |fe: &[u8]| (le32(fe, 216) as usize, le32(fe, 220) as usize);
    let ((len, at), (mirror_len, mirror_at)) = (extent(meta), extent(mirror));
    assert_eq!(len, mirror_len);
    let copy = |at: usize| &image[(start + at) * SECTOR..(start + at) * SECTOR + len];
    assert_eq!(copy(at), copy(mirror_at));
    // The file set descriptor opens the metadata partition at its block 0.
    assert_tag(&image, start + at, 256, 3, 0);
    // Every file's data is outside both copies.
    for entry in list_udf(&image).iter().filter(|e| !e.is_dir) {
        let Data::Extents(extents) = &entry.data else { panic!("embedded") };
        for e in extents {
            assert!(e.sector as usize >= start + mirror_at + len / SECTOR, "{}", entry.path);
        }
    }
}
