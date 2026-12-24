//! A save applies the limits its reader applies: what it writes opens again, and what a reader
//! would refuse is refused before the bundle is published.

use std::path::PathBuf;

use craft_pcraft_bundle::{
    DirectoryBundle, DirectoryBundleWriter, Error, Limits, ObjectKind, ZipBundle, ZipBundleWriter, decode_frame, decode_object, encode_object,
    hash_content,
};
use craft_pcraft_format::{COMPOSITE, THUMB};

const OBJECT: usize = 64 << 10;

/// Room for one object of [`OBJECT`] bytes and for two of them in all.
fn limits() -> Limits {
    Limits {
        max_object_bytes: OBJECT as u64,
        max_decoded_object_bytes: OBJECT as u64,
        max_total_bytes: 2 * OBJECT as u64,
        max_manifest_bytes: 16,
        ..Limits::default()
    }
}

/// A bundle of highly compressible objects, one per length, so only decoded sizes near a limit.
fn bundle(limits: Limits, lengths: &[usize]) -> (ZipBundleWriter, Vec<String>) {
    let mut writer = ZipBundleWriter::with_limits(limits);
    writer.set_manifest(b"{}".to_vec()).unwrap();
    let paths = (1u8..).zip(lengths).map(|(byte, len)| {
        let object = encode_object(ObjectKind::Blob, &vec![byte; *len]);
        writer.stage_compressed_object(&object.path, object.compressed).unwrap();
        object.path
    });
    let paths = paths.collect();
    (writer, paths)
}

fn temp(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("craft-bundle-{name}-{}", std::process::id()))
}

fn refused<T>(result: Result<T, Error>) -> bool {
    matches!(result, Err(Error::LimitExceeded { .. }))
}

#[test]
fn a_save_within_the_readers_limits_opens_again() {
    let root = temp("within");
    let lengths = [OBJECT, OBJECT];
    let (writer, paths) = bundle(limits(), &lengths);
    let zip = writer.finish().unwrap();
    bundle(limits(), &lengths).0.save_directory(&root).unwrap();
    let mut from_zip = ZipBundle::open(&zip, limits()).unwrap();
    let from_directory = DirectoryBundle::open(&root, limits()).unwrap();
    for path in paths {
        assert_eq!(from_zip.object(&path).unwrap().len(), OBJECT);
        assert_eq!(from_directory.object(&path).unwrap().len(), OBJECT);
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[test]
fn a_save_past_a_readers_limit_is_refused_and_publishes_nothing() {
    let root = temp("past");
    let save = |lengths: &[usize], manifest: &[u8]| {
        let writer = || {
            let mut writer = bundle(limits(), lengths).0;
            writer.set_manifest(manifest.to_vec()).unwrap();
            writer
        };
        refused(writer().finish()) && refused(writer().save_directory(&root))
    };
    assert!(save(&[OBJECT + 1], b"{}"), "one object");
    assert!(save(&[OBJECT, OBJECT, 1], b"{}"), "all objects together");
    assert!(save(&[], &[b' '; 17]), "the manifest");
    assert!(!root.join("manifest.json").exists());
    // Only a ZIP reader limits the number of entries.
    let two_entries = Limits { max_entries: 2, ..limits() };
    assert!(bundle(two_entries, &[1]).0.finish().is_ok());
    assert!(matches!(bundle(two_entries, &[1, 2]).0.finish(), Err(Error::Zip(_))), "the number of entries");
    std::fs::remove_dir_all(root).unwrap();
}

/// A ZIP reader counts the stored bytes of all entries, previews included; a directory reader reads
/// each file on its own.
#[test]
fn only_a_zip_save_is_held_to_the_stored_total() {
    let root = temp("stored");
    let with_previews = || {
        let mut writer = bundle(limits(), &[1]).0;
        writer.set_preview(THUMB, vec![0; OBJECT]).unwrap();
        writer.set_preview(COMPOSITE, vec![0; OBJECT]).unwrap();
        writer
    };
    assert!(refused(with_previews().finish()));
    with_previews().save_directory(&root).unwrap();
    let saved = DirectoryBundle::open(&root, limits()).unwrap();
    assert!([THUMB, COMPOSITE].iter().all(|path| saved.preview(path).unwrap().is_some()));
    std::fs::remove_dir_all(root).unwrap();
}

/// An incremental save skips decoding the objects it already verified, and still counts them.
#[test]
fn reused_objects_count_towards_the_total() {
    let root = temp("reused");
    let mut writer = DirectoryBundleWriter::default();
    writer.set_reverify_budget(0);
    writer.save_directory(&root, bundle(limits(), &[OBJECT, OBJECT]).0).unwrap();
    assert_eq!(writer.save_directory(&root, bundle(limits(), &[OBJECT, OBJECT]).0).unwrap().reused, 2);
    assert!(refused(writer.save_directory(&root, bundle(limits(), &[OBJECT, OBJECT, 1]).0)));
    std::fs::remove_dir_all(root).unwrap();
}

/// The same content can be on disk in a frame that opens only under looser limits: stored larger,
/// or asking for a larger window. A save under tighter limits writes its own frame instead.
#[test]
fn a_stored_object_that_no_longer_fits_is_replaced() {
    let root = temp("replaced");
    // One uncompressed block, with a window of 2^(10 + exponent) bytes.
    let raw = |content: &[u8], exponent: u8| {
        let block = u32::try_from(content.len()).unwrap() << 3 | 1;
        [&[0x28, 0xB5, 0x2F, 0xFD, 0x00, exponent << 3], &block.to_le_bytes()[..3], content].concat()
    };
    for (len, exponent) in [(OBJECT, 7), (16, 14)] {
        for same_writer in [true, false] {
            let object = encode_object(ObjectKind::Blob, &vec![1; len]);
            let mut loose = ZipBundleWriter::default();
            loose.set_manifest(b"{}".to_vec()).unwrap();
            loose.stage_compressed_object(&object.path, raw(&vec![1; len], exponent)).unwrap();
            let mut writer = DirectoryBundleWriter::default();
            writer.set_reverify_budget(0);
            writer.save_directory(&root, loose).unwrap();
            assert!(refused(DirectoryBundle::open(&root, limits()).unwrap().object(&object.path)));

            if !same_writer {
                writer = DirectoryBundleWriter::default();
            }
            writer.save_directory(&root, bundle(limits(), &[len]).0).unwrap();
            assert_eq!(DirectoryBundle::open(&root, limits()).unwrap().object(&object.path).unwrap().len(), len);
            std::fs::remove_dir_all(&root).unwrap();
        }
    }
}

/// A few bytes can declare a window of gigabytes. The size an object may have does not raise what
/// the decoder sets aside for the window.
#[test]
fn a_huge_zstd_window_is_refused_however_large_an_object_may_be() {
    // Magic, a header with only a window descriptor (2^(10 + exponent) bytes), an empty last raw block.
    let frame = |exponent: u8| [0x28, 0xB5, 0x2F, 0xFD, 0x00, exponent << 3, 0x01, 0x00, 0x00];
    let path = format!("blobs/{}.zst", hash_content(b""));
    let limit = 16 << 30;
    let max = usize::try_from(limit).unwrap_or(usize::MAX);
    let (common, huge) = (frame(13), frame(20)); // 8 MiB and 1 GiB
    assert!(decode_object(&path, &common, limit).unwrap().is_empty());
    assert!(refused(decode_object(&path, &huge, limit)));
    assert!(refused(decode_frame(&huge, max, None, "blob")));
}
