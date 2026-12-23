//! A save applies the limits its reader applies: what it writes opens again, and what a reader
//! would refuse is refused before the bundle is published.

use std::path::PathBuf;

use craft_pcraft_bundle::{
    DirectoryBundle, DirectoryBundleWriter, Error, Limits, ObjectKind, ZipBundle, ZipBundleWriter, decode_frame, decode_object, encode_object,
    hash_content,
};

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
