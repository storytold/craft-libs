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
