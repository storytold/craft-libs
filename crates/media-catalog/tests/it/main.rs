#![cfg(any(unix, windows))]

use std::fs;
use std::path::{Path, PathBuf};

use craft_audio::{AudioBuffer, BwfInfo, EncodeFormat, EncodeOptions, encode};
use craft_media::mxf::{OpAtomPcm, PackageIds, write_opatom_pcm};
use craft_media_catalog::{Availability, BwfUmid, Catalog, Error, Identity, Match, MediaKind, ScanMode};
use tempfile::TempDir;

fn mxf(path: &Path, ids: &PackageIds, sample: i32) {
    let opts = OpAtomPcm { sample_rate: 48_000, bits: 24, channels: 1, edit_rate: None, ids: ids.clone(), timecode: None };
    fs::write(path, write_opatom_pcm(&opts, &[sample; 2400]).unwrap()).unwrap();
}

struct Folders {
    temp: TempDir,
    roots: [PathBuf; 2],
    db: PathBuf,
}

impl Folders {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let roots = [temp.path().join("Shuttle"), temp.path().join("Mix stage")];
        for root in &roots {
            fs::create_dir(root).unwrap();
        }
        let db = temp.path().join("inventory.sqlite");
        Self { temp, roots, db }
    }
}

#[test]
fn moved_mxf_survives_a_cold_rebuild_with_the_wrong_channel_at_its_old_name() {
    let dirs = Folders::new();
    let take = PackageIds::from_seed("master", "boom");
    let other = PackageIds { material: take.material, ..PackageIds::from_seed("lav file", "lav") };
    assert_ne!(take.file.0, other.file.0);
    let uid = Identity::MxfFilePackage(take.file.0);
    let old = dirs.roots[0].join("take.mxf");
    let moved = dirs.roots[1].join("new name without an extension");
    mxf(&old, &take, 12);
    let bytes = fs::read(&old).unwrap();

    let mut catalog = Catalog::open(&dirs.db).unwrap();
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    assert_eq!(catalog.lookup(uid).unwrap().candidates[0].path, old);
    fs::rename(&old, &moved).unwrap();
    mxf(&old, &other, 29);
    assert_eq!(catalog.lookup(uid).unwrap().candidates[0].availability, Availability::Stale);
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    assert_eq!(catalog.lookup(uid).unwrap().candidates[0].path, moved);
    drop(catalog);

    fs::remove_file(&dirs.db).unwrap();
    let mut rebuilt = Catalog::open(&dirs.db).unwrap();
    rebuilt.scan(&dirs.roots, ScanMode::Rebuild, || false).unwrap();
    drop(rebuilt);
    let mut reopened = Catalog::open(&dirs.db).unwrap();
    let found = reopened.lookup(uid).unwrap();
    assert_eq!(found.outcome, Match::Unique);
    let [only] = found.candidates.as_slice() else { panic!("expected only the boom") };
    assert_eq!((&only.root, &only.path), (&dirs.roots[1], &moved));
    assert_eq!(only.media.material_package_umid, Some(take.material.0));
    assert_eq!(only.media.kind, MediaKind::Audio);
    assert_eq!(only.blake3, *blake3::hash(&bytes).as_bytes());
    assert_eq!(reopened.lookup(Identity::MxfFilePackage(other.file.0)).unwrap().candidates[0].path, old);
    assert_eq!(reopened.lookup(Identity::MxfFilePackage(take.material.0)).unwrap().outcome, Match::Missing);
    let warm = reopened.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    assert_eq!((warm.probed, warm.reused), (0, 2));
    assert_eq!(fs::read(moved).unwrap(), bytes);
}

#[test]
fn inferred_mono_is_readable_but_cannot_identify_catalog_audio() {
    let dirs = Folders::new();
    let path = dirs.roots[0].join("sound.mxf");
    let package = PackageIds::from_seed("sound", "mono");
    mxf(&path, &package, 37);
    let original = fs::read(&path).unwrap();
    assert!(Catalog::identify(&path).unwrap().is_some());
    // Hide the channel-count item, then independently the descriptor reference.
    for tag in [[0x3d, 0x07, 0, 4], [0x47, 0x01, 0, 16]] {
        let mut bytes = original.clone();
        let offsets: Vec<_> = bytes.windows(tag.len()).enumerate().filter(|(_, data)| *data == tag).map(|(i, _)| i).collect();
        assert!(!offsets.is_empty());
        for offset in offsets {
            bytes[offset..offset + 2].copy_from_slice(&[0x7f, 0xfe]);
        }
        let file = craft_media::mxf::open(&bytes).unwrap();
        let [track] = file.tracks.as_slice() else { panic!("expected stored sound") };
        assert_eq!(track.sound.as_ref().unwrap().channels, 1);
        assert!(!track.chunks.is_empty());
        fs::write(&path, bytes).unwrap();
        assert!(Catalog::identify(&path).unwrap().is_none());
    }
}

#[test]
fn identical_copies_conflicts_disconnect_reconnect_and_remove_designation() {
    let dirs = Folders::new();
    let take = PackageIds::from_seed("master", "boom");
    let uid = Identity::MxfFilePackage(take.file.0);
    let a = dirs.roots[0].join("a.mxf");
    let b = dirs.roots[1].join("b.mxf");
    mxf(&a, &take, 12);
    fs::copy(&a, &b).unwrap();
    let mut catalog = Catalog::open(&dirs.db).unwrap();
    catalog.scan(&dirs.roots, ScanMode::Rebuild, || false).unwrap();
    assert_eq!(catalog.lookup(uid).unwrap().outcome, Match::IdenticalCopies);

    let parked = dirs.temp.path().join("detached");
    fs::rename(&dirs.roots[0], &parked).unwrap();
    let scan = catalog.scan(&dirs.roots, ScanMode::Rebuild, || false).unwrap();
    assert_eq!(scan.offline_roots, [dirs.roots[0].clone()]);
    let result = catalog.lookup(uid).unwrap();
    assert_eq!(result.outcome, Match::Unique);
    assert!(result.candidates.iter().any(|c| c.path == a && c.availability == Availability::Offline));
    mxf(&b, &take, 535);
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    assert_eq!(catalog.lookup(uid).unwrap().outcome, Match::Conflict);
    fs::rename(&parked, &dirs.roots[0]).unwrap();
    let both = catalog.lookup(uid).unwrap();
    assert_eq!(both.outcome, Match::Conflict);
    assert!(both.candidates.iter().all(|c| c.availability == Availability::Verified));
    catalog.scan(&dirs.roots[1..], ScanMode::Incremental, || false).unwrap();
    assert_eq!(catalog.lookup(uid).unwrap().outcome, Match::Unique);
}

#[test]
fn cancellation_in_the_second_root_rolls_back_the_first_root_and_retries() {
    let dirs = Folders::new();
    let take = PackageIds::from_seed("master", "fader");
    let uid = Identity::MxfFilePackage(take.file.0);
    let old = dirs.roots[0].join("a");
    let moved = dirs.roots[1].join("b");
    mxf(&old, &take, 37);
    let mut catalog = Catalog::open(&dirs.db).unwrap();
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    fs::rename(&old, &moved).unwrap();
    let mut calls = 0;
    let interrupted = catalog.scan(&dirs.roots, ScanMode::Rebuild, || {
        calls += 1;
        calls == 3
    });
    assert!(matches!(interrupted, Err(Error::Cancelled)));
    drop(catalog);
    let mut reopened = Catalog::open(&dirs.db).unwrap();
    let before_retry = reopened.lookup(uid).unwrap();
    assert_eq!(before_retry.candidates[0].path, old);
    assert_eq!(before_retry.outcome, Match::Unverified);
    reopened.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    let after_retry = reopened.lookup(uid).unwrap();
    assert_eq!(after_retry.outcome, Match::Unique);
    assert_eq!(after_retry.candidates[0].path, moved);
}

#[test]
fn tagged_wave_keeps_its_full_identity_untagged_wave_is_untouched_and_nested_roots_count_once() {
    let dirs = Folders::new();
    let root = &dirs.roots[0];
    let sub = root.join("recorder");
    fs::create_dir(&sub).unwrap();
    let mut id = BwfUmid::from_material_uuid([9; 16]);
    id.identifier[12] = 0x33;
    id.source_pack = [17; 32];
    let audio = AudioBuffer::new(48_000, 1, 64);
    let opts = EncodeOptions::new(EncodeFormat::Wav);
    let untagged = encode(&audio, &opts).unwrap();
    fs::write(root.join("external.wav"), &untagged).unwrap();
    let path = sub.join("take.WAV");
    fs::write(&path, encode(&audio, &opts.with_bwf(BwfInfo::default().with_umid(id))).unwrap()).unwrap();
    let mut catalog = Catalog::open(root.join("index.sqlite")).unwrap();
    let roots = [root.clone(), sub.clone()];
    catalog.scan(&roots, ScanMode::Rebuild, || false).unwrap();
    let found = catalog.lookup(Identity::BroadcastWave(id)).unwrap();
    assert_eq!(found.outcome, Match::Unique);
    assert_eq!((&found.candidates[0].root, &found.candidates[0].path), (&sub, &path));
    assert_eq!(catalog.lookup(Identity::MxfFilePackage(id.identifier)).unwrap().outcome, Match::Missing);
    id.source_pack[0] ^= 1;
    assert_eq!(catalog.lookup(Identity::BroadcastWave(id)).unwrap().outcome, Match::Missing);
    assert_eq!(fs::read(root.join("external.wav")).unwrap(), untagged);
    catalog.scan(&dirs.roots[..1], ScanMode::Incremental, || false).unwrap();
    id.source_pack[0] ^= 1;
    assert_eq!(&catalog.lookup(Identity::BroadcastWave(id)).unwrap().candidates[0].root, root);
}

#[test]
fn op_atom_picture_keeps_its_file_and_material_roles_offline() {
    use craft_media::mxf::{FrameInfo, MxfWriter, Pattern, PictureCoding, PictureDesc, Rational, WriterConfig};

    let dirs = Folders::new();
    let package = PackageIds::from_seed("picture", "V1");
    let mut cfg = WriterConfig::new(Pattern::OpAtom, Rational::new(24, 1), package.clone());
    cfg.picture = Some(PictureDesc::new(PictureCoding::ProRes { profile: 3 }, 64, 36));
    let mut writer = MxfWriter::new(std::io::Cursor::new(Vec::new()), cfg).unwrap();
    writer.push_picture(&[0, 0, 0, 9, b'i', b'c', b'p', b'f', 0], FrameInfo::intra()).unwrap();
    fs::write(dirs.roots[0].join("picture"), writer.finish().unwrap().into_inner()).unwrap();
    let mut catalog = Catalog::open(&dirs.db).unwrap();
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    fs::rename(&dirs.roots[0], dirs.temp.path().join("unmounted")).unwrap();
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    let result = catalog.lookup(Identity::MxfFilePackage(package.file.0)).unwrap();
    assert_eq!(result.outcome, Match::Offline);
    let media = &result.candidates[0].media;
    assert_eq!(media.kind, MediaKind::Picture);
    assert_eq!(media.codec, "Apple ProRes");
    assert_eq!(media.material_package_umid, Some(package.material.0));
}

/// Model a previous scan of `root` on a mounted volume. The mountpoint is now an ordinary
/// directory on its parent's device. The test needs no mount privileges.
#[cfg(unix)]
fn was_mounted(db: &Path, root: &Path) {
    use std::os::unix::ffi::OsStrExt;

    let mount = fs::canonicalize(root).unwrap();
    rusqlite::Connection::open(db)
        .unwrap()
        .execute("INSERT OR REPLACE INTO mounts VALUES(?,?)", [root.as_os_str().as_bytes(), mount.as_os_str().as_bytes()])
        .unwrap();
}

#[cfg(unix)]
#[test]
fn an_empty_mountpoint_after_disconnect_keeps_the_last_inventory() {
    let dirs = Folders::new();
    let take = PackageIds::from_seed("mounted disk", "mono");
    let file = dirs.roots[0].join("take.mxf");
    mxf(&file, &take, 1);
    let mut catalog = Catalog::open(&dirs.db).unwrap();
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    was_mounted(&dirs.db, &dirs.roots[0]);
    fs::remove_file(file).unwrap();
    let report = catalog.scan(&dirs.roots, ScanMode::Rebuild, || false).unwrap();
    assert_eq!(report.offline_roots, [dirs.roots[0].clone()]);
    let result = catalog.lookup(Identity::MxfFilePackage(take.file.0)).unwrap();
    assert_eq!(result.outcome, Match::Offline);
    assert_eq!(result.candidates.len(), 1);
}

#[cfg(unix)]
#[test]
fn a_folder_whose_mount_is_forgotten_is_scanned_as_it_is_and_the_others_stay_offline() {
    let dirs = Folders::new();
    let [on_drive, elsewhere, local] = ["on drive", "elsewhere", "local"].map(|seed| PackageIds::from_seed(seed, "mono"));
    let uid = |ids: &PackageIds| Identity::MxfFilePackage(ids.file.0);
    let take = dirs.roots[0].join("take.mxf");
    mxf(&take, &on_drive, 1);
    mxf(&dirs.roots[1].join("take.mxf"), &elsewhere, 2);
    let mut catalog = Catalog::open(&dirs.db).unwrap();
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    for root in &dirs.roots {
        was_mounted(&dirs.db, root);
    }
    fs::remove_file(&take).unwrap();
    let new = dirs.roots[0].join("new.mxf");
    mxf(&new, &local, 3);
    assert_eq!(catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap().offline_roots, dirs.roots);

    // A trailing separator names the same folder.
    catalog.forget_mount(&dirs.roots[0].join("")).unwrap();
    let report = catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    assert_eq!(report.offline_roots, [dirs.roots[1].clone()]);
    let found = catalog.lookup(uid(&local)).unwrap();
    assert_eq!((found.outcome, &found.candidates[0].path), (Match::Unique, &new));
    assert_eq!(catalog.lookup(uid(&on_drive)).unwrap().outcome, Match::Missing);
    assert_eq!(catalog.lookup(uid(&elsewhere)).unwrap().outcome, Match::Offline);
}

#[cfg(windows)]
#[test]
fn verification_reports_an_open_writer_until_its_handle_closes() {
    let dirs = Folders::new();
    let path = dirs.roots[0].join("sound.mxf");
    let package = PackageIds::from_seed("windows", "sound");
    mxf(&path, &package, 12);
    let uid = Identity::MxfFilePackage(package.file.0);
    let mut catalog = Catalog::open(&dirs.db).unwrap();
    catalog.scan(&dirs.roots, ScanMode::Rebuild, || false).unwrap();
    let writer = fs::OpenOptions::new().write(true).open(&path).unwrap();
    let busy = catalog.lookup(uid).unwrap();
    assert_eq!(busy.outcome, Match::Unverified);
    assert!(matches!(busy.candidates[0].availability, Availability::Unavailable(_)));
    drop(writer);
    assert_eq!(catalog.lookup(uid).unwrap().outcome, Match::Unique);
}

#[test]
fn legacy_mxf_lookup_survives_a_move_and_checks_both_orders_for_conflicts() {
    let dirs = Folders::new();
    let mut take = PackageIds::from_seed("legacy", "boom");
    take.file.0 = [6, 10, 43, 52, 1, 1, 1, 1, 1, 1, 15, 0, 19, 0, 0, 1, 1, 2, 3, 4, 5, 6, 7, 8, 6, 14, 43, 52, 127, 127, 1, 2];
    let mut other = take.clone();
    other.file.0[16..].rotate_left(8);
    let saved = Identity::MxfFilePackage(other.file.0);
    let raw = Identity::MxfFilePackage(take.file.0);
    let hint = dirs.roots[0].join("boom.mxf");
    let moved = dirs.roots[1].join("renamed.mxf");
    mxf(&hint, &take, 12);
    let mut catalog = Catalog::open(&dirs.db).unwrap();
    catalog.scan(&dirs.roots, ScanMode::Rebuild, || false).unwrap();
    drop(catalog);
    let mut catalog = Catalog::open(&dirs.db).unwrap();
    assert_eq!(catalog.inventory().unwrap()[0].0, raw);
    assert_eq!(catalog.lookup(saved).unwrap().outcome, Match::Unique);
    fs::rename(&hint, &moved).unwrap();
    let mut unrelated = take.clone();
    unrelated.file.0[15] ^= 1;
    mxf(&hint, &unrelated, 23);
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    let found = catalog.lookup(saved).unwrap();
    assert_eq!(found.outcome, Match::Unique);
    assert_eq!(found.candidates[0].path, moved);
    mxf(&dirs.roots[0].join("different.mxf"), &other, 42);
    catalog.scan(&dirs.roots, ScanMode::Incremental, || false).unwrap();
    for id in [raw, saved] {
        let found = catalog.lookup(id).unwrap();
        assert_eq!(found.outcome, Match::Conflict);
        assert_eq!(found.candidates.len(), 2);
    }
}
