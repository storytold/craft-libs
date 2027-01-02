//! What the next call does after an install or a removal that stopped between two of its steps, also when
//! the manifest was lost and started again since, and that it takes no lock of the store into a callback.

use std::sync::mpsc::{Receiver, channel};

use super::*;
use crate::language_packs::tests::{InjectFailure, IoFailure};

const INSTALL_RECORD: &str = ".install.json";

/// Takes the store's manifest away, or damages it.
fn lose_manifest(store: &FontStore, damaged: Option<&str>) {
    let manifest = store.dir.join(MANIFEST);
    match damaged {
        None => std::fs::remove_file(manifest).unwrap(),
        Some(text) => std::fs::write(manifest, text).unwrap(),
    }
}

/// The sha256 of each file in the folder `dir`, by name.
fn contents(dir: &Path) -> Vec<(String, String)> {
    entries(dir).into_iter().map(|name| (sha256_hex(&std::fs::read(dir.join(&name)).unwrap()), name)).map(|(sha, name)| (name, sha)).collect()
}

/// A manifest that was started again doesn't list the family either, which is no proof that it was removed.
#[test]
fn a_manifest_that_was_started_again_deletes_no_font() {
    for (round, damaged) in [None, Some("{")].into_iter().enumerate() {
        for source in [SOURCE, "an-index"] {
            let mut f = Fixture::new();
            f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
            f.add_indexed("an-index", "Indexed");
            let family = f.store.installed().into_iter().find(|family| family.source == source).unwrap();
            let held = contents(&f.folder(&family));
            assert_eq!(held.len(), family.files.len());
            // Saved or not: the new manifest doesn't tell the two apart.
            for store in interrupted(&f.root, &mut f.store, |store| store.remove_family(source, &family.family)) {
                lose_manifest(&store, damaged);
                store.install_own_family(APP, &[&font("Other Sans", "Regular", 500)]).unwrap();
                drop(store.lock().unwrap());
                assert_eq!(contents(&store.dir.join(&family.dir)), held, "{source}, {round}");
                assert_eq!(store.installed().into_iter().map(|family| family.family).collect::<Vec<_>>(), ["Other Sans"]);
                assert_no_stages(&store);
            }
        }
    }
}

/// The new manifest lists the family again, but only the style that wasn't removed.
#[test]
fn a_manifest_that_was_started_again_with_one_style_deletes_no_other() {
    for whole_family in [false, true] {
        let mut f = Fixture::new();
        let (file, _) = f.add_indexed("an-index", "Indexed");
        let mut manifest = f.store.read_manifest();
        let bytes = font("Indexed", "Bold", 700);
        std::fs::write(file.with_file_name("Bold.ttf"), &bytes).unwrap();
        let regular = manifest.families[0].files[0].clone();
        let bold = InstalledFile { name: "Bold.ttf".into(), size: bytes.len() as u64, sha256: sha256_hex(&bytes), ..regular.clone() };
        manifest.families[0].files = vec![bold.clone(), regular];
        f.store.write_manifest(&manifest).unwrap();
        let held = contents(file.parent().unwrap());
        assert_eq!(held.len(), 2);

        let [store, _] = interrupted(&f.root, &mut f.store, |store| {
            if whole_family {
                store.remove_family("an-index", "Indexed")
            } else {
                store.remove_files("an-index", "Indexed", &["Indexed.ttf".to_owned()])
            }
        });
        lose_manifest(&store, None);
        manifest.families[0].files = vec![bold];
        store.write_manifest(&manifest).unwrap();
        drop(store.lock().unwrap());
        assert_eq!(contents(&store.dir.join("indexed")), held, "whole_family: {whole_family}");
        assert_no_stages(&store);
    }
}

/// The app installs the family again before the next call looks at the removal: the fonts in its folder are the
/// same ones, so those in the temporary folder can go.
#[test]
fn fonts_that_were_installed_again_after_the_manifest_was_lost_leave_no_folder() {
    let mut f = Fixture::new();
    let styles = [font("My Sans", "Regular", 600), font("My Sans", "Bold", 500)];
    let styles = styles.each_ref().map(Vec::as_slice);
    let family = f.install(&styles);
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    lose_manifest(&store, None);
    assert_eq!(store.install_own_family(APP, &styles).unwrap(), family);
    drop(store.lock().unwrap());
    assert_eq!(store.verify(), []);
    assert_eq!(entries(&store.dir.join(&family.dir)), names(&family));
    assert_no_stages(&store);
}

/// The place of each file is taken, so the first removal waits while a second one takes the family out.
#[test]
fn a_family_that_a_later_call_removed_does_not_come_back() {
    for installs_again in [false, true] {
        let mut f = Fixture::new();
        let bytes = font("My Sans", "Regular", 600);
        let family = f.install(&[&bytes]);
        let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
        let folder = store.dir.join(&family.dir);
        std::fs::write(folder.join(&family.files[0].name), b"mine").unwrap();
        store.remove_family(SOURCE, "My Sans").unwrap();
        assert_eq!(entries(&store.dir.join(REMOVING)).len(), 1, "the first removal still waits");
        assert!(!folder.exists());
        if installs_again {
            assert_eq!(store.install_own_family(APP, &[&bytes]).unwrap(), family);
        }
        drop(store.lock().unwrap());
        assert_eq!(entries(&folder).len(), usize::from(installs_again));
        assert_eq!(store.verify(), []);
        assert_no_stages(&store);
    }
}

/// The manifest is in place without the family, but not flushed, so a power loss can bring the earlier one back. The
/// fonts stay until it is flushed, and go back when the earlier one is there again.
#[test]
fn removed_fonts_stay_until_the_manifest_is_flushed() {
    for comes_back in [false, true] {
        let f = Fixture::new();
        let family = f.install(&[&font("My Sans", "Regular", 600)]);
        let (manifest, held) = (f.store.dir.join(MANIFEST), contents(&f.folder(&family)));
        let before = std::fs::read(&manifest).unwrap();
        let failure = InjectFailure::new(IoFailure::FolderFlush);
        f.store.remove_family(SOURCE, "My Sans").unwrap();
        let stage = stage_of(&f.store);
        for _ in 0..2 {
            let (record, fonts): (Vec<_>, Vec<_>) = contents(&stage).into_iter().partition(|(name, _)| name == ".removal.json");
            assert_eq!((record.len(), fonts), (1, held.clone()), "comes_back: {comes_back}");
            drop(f.store.lock().unwrap());
        }
        drop(failure);
        if comes_back {
            std::fs::write(&manifest, &before).unwrap();
        }
        drop(f.store.lock().unwrap());
        assert_eq!(f.store.installed_family(SOURCE, "My Sans"), comes_back.then(|| family.clone()));
        assert_eq!(contents(&f.folder(&family)), if comes_back { held } else { Vec::new() });
        assert_no_stages(&f.store);
    }
}

/// A removal of two fonts waits, as another program has the place of one, and a later call removes that one. The font that
/// waits is deleted only once the manifest which says that is flushed.
#[test]
fn a_font_that_a_later_call_removed_stays_until_the_manifest_is_flushed() {
    let mut f = Fixture::new();
    let fonts = ["Regular", "Bold", "Light"].map(|style| font("My Sans", style, 600));
    let family = f.install(&[&fonts[0], &fonts[1], &fonts[2]]);
    let all = names(&family);
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_files(SOURCE, "My Sans", &all[..2]));
    let folder = store.dir.join(&family.dir);
    std::fs::write(folder.join(&all[0]), b"mine").unwrap();
    store.remove_files(SOURCE, "My Sans", &all[..1]).unwrap();
    let waiting = stage_of(&store).join(&all[0]);
    let failure = InjectFailure::new(IoFailure::FolderFlush);
    drop(store.lock().unwrap());
    assert_eq!(sha256_hex(&std::fs::read(&waiting).unwrap()), family.files[0].sha256);
    drop(failure);
    drop(store.lock().unwrap());
    assert_eq!(entries(&folder), all[1..]);
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// The app replaces the build that a waiting removal took out: the earlier build is no font of the family any
/// more.
#[test]
fn a_build_that_the_app_replaced_does_not_come_back() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let folder = store.dir.join(&family.dir);
    std::fs::write(folder.join(&family.files[0].name), b"mine").unwrap();
    let newer = store.install_own_family(APP, &[&font("My Sans", "Regular", 700)]).unwrap();
    assert_eq!(entries(&store.dir.join(REMOVING)).len(), 1, "the removal still waits");
    assert_eq!(entries(&folder), names(&newer));
    drop(store.lock().unwrap());
    assert_eq!(entries(&folder), names(&newer));
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// [`interrupted`] for the removal of the styles `files` of My Sans, or of the whole family, whose copies the
/// OS user font folder still has.
fn interrupted_with_copies(f: &mut Fixture, files: Option<&[String]>) -> [FontStore; 2] {
    let (os_fonts, aside) = (f.root.join("os-fonts"), f.root.join("os-fonts-aside"));
    copy_store(&os_fonts, &aside);
    let stores = interrupted(&f.root, &mut f.store, |store| match files {
        Some(files) => store.remove_files(SOURCE, "My Sans", files),
        None => store.remove_family(SOURCE, "My Sans"),
    });
    copy_store(&aside, &os_fonts);
    stores
}

/// The removal stops after the manifest is saved and before the copies in the OS user font folder go.
#[test]
fn the_next_call_withdraws_the_copies_that_a_saved_removal_left() {
    for whole_family in [true, false] {
        let mut f = Fixture::new();
        let family = f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
        let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
        assert_eq!(copies.len(), 2);
        let first = std::slice::from_ref(&family.files[0].name);
        let [unsaved, saved] = interrupted_with_copies(&mut f, (!whole_family).then_some(first));
        let there = || copies.iter().map(|copy| copy.is_file()).collect::<Vec<_>>();

        let unsaved = unsaved.with_os_fonts(Fixture::os_fonts(&f.root));
        drop(unsaved.lock().unwrap());
        assert_eq!(there(), [true, true], "the removal is undone");
        assert_eq!(unsaved.available_files(SOURCE, "My Sans"), copies);

        // The copies are the user's to withdraw, and only where the app can change the folder.
        let agent = FontStore::new(saved.dir.clone(), Caller::Agent).with_os_fonts(Fixture::os_fonts(&f.root));
        for waiting in [&agent, &saved] {
            drop(waiting.lock().unwrap());
            assert_eq!(there(), [true, true]);
            assert_eq!(entries(&saved.dir.join(REMOVING)).len(), 1);
        }
        let saved = saved.with_os_fonts(Fixture::os_fonts(&f.root));
        drop(saved.lock().unwrap());
        assert_eq!(there(), [false, !whole_family]);
        assert_eq!(saved.available_files(SOURCE, "My Sans"), copies[if whole_family { 2 } else { 1 }..]);
        assert_eq!(saved.verify(), []);
        assert_no_stages(&saved);
    }
}

/// The call that tries the removal again finds it finished as it takes the lock, which is what was asked for.
#[test]
fn a_removal_that_is_tried_again_succeeds_once() {
    for by_name in [false, true] {
        let mut f = Fixture::new();
        let family = f.install(&[&font("My Sans", "Regular", 600)]);
        let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
        let [_, saved] = interrupted_with_copies(&mut f, None);
        let saved = saved.with_os_fonts(Fixture::os_fonts(&f.root));
        let remove = |files: &[String]| if by_name { saved.remove_files(SOURCE, "My Sans", files) } else { saved.remove_family(SOURCE, "My Sans") };
        remove(&names(&family)).unwrap();
        assert_eq!(copies.iter().map(|copy| copy.is_file()).collect::<Vec<_>>(), [false]);
        assert!(matches!(remove(&names(&family)), Err(Error::NotInstalled(name)) if name == "My Sans"));
        assert_no_stages(&saved);
    }
}

/// The copies are those of the installed family then, whoever installed it.
#[test]
fn the_copies_of_a_family_that_was_installed_again_stay() {
    let mut f = Fixture::new();
    let bytes = font("My Sans", "Regular", 600);
    let family = f.install(&[&bytes]);
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    let [_, saved] = interrupted_with_copies(&mut f, None);
    let agent = FontStore::new(saved.dir.clone(), Caller::Agent).with_os_fonts(Fixture::os_fonts(&f.root));
    assert_eq!(agent.install_own_family(APP, &[&bytes]).unwrap().files, family.files);
    assert_eq!(entries(&saved.dir.join(REMOVING)).len(), 1);

    let saved = saved.with_os_fonts(Fixture::os_fonts(&f.root));
    drop(saved.lock().unwrap());
    assert_eq!(copies.iter().map(|copy| copy.is_file()).collect::<Vec<_>>(), [true]);
    assert_eq!(saved.available_files(SOURCE, "My Sans"), copies);
    assert_eq!(saved.verify(), []);
    assert_no_stages(&saved);
}

/// A catalog that hasn't scanned yet, and whether the store in `dir` could be locked as the first scan told a
/// waiting callback that it was ready. The callback only tries, so that a lock that is held fails the test.
fn unscanned_catalog(root: &Path, dir: &Path) -> (Arc<Catalog>, Receiver<bool>) {
    let env = FontEnv { os: Os::Unix, root: root.join("system"), font_store: Some(dir.to_path_buf()), ..Default::default() };
    let catalog = Arc::new(Catalog::new(env).with_font_service(false));
    let (sender, receiver) = channel();
    let lock = dir.join(".lock");
    catalog.notify_when_ready(move || sender.send(craft_atomic::open_lock_file(&lock).unwrap().try_lock().is_ok()).unwrap());
    (catalog, receiver)
}

#[test]
fn a_callback_of_the_first_scan_can_lock_the_store() {
    let mut f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 600)]);
    let (catalog, could_lock) = unscanned_catalog(&f.root, &f.store.dir);
    let store = FontStore::new(f.store.dir.clone(), Caller::User).with_catalog(catalog).with_os_fonts(Fixture::os_fonts(&f.root));
    assert_eq!(store.make_available(SOURCE, "My Sans").unwrap().len(), 1);
    assert_eq!(could_lock.try_iter().collect::<Vec<_>>(), [true], "as copies are made");

    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let (catalog, could_lock) = unscanned_catalog(&f.root, &store.dir);
    let store = store.with_catalog(catalog.clone());
    drop(store.lock().unwrap());
    assert_eq!(could_lock.try_iter().collect::<Vec<_>>(), [true], "as a removal is undone");
    assert!(catalog.by_postscript_name("MySans-Regular").is_some());
}

/// The app's copies are asked for and canceled at once, before the catalog has scanned.
#[test]
fn a_canceled_call_starts_no_first_scan() {
    let f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 600)]);
    assert_eq!(f.store.make_available(SOURCE, "My Sans").unwrap().len(), 1);
    let (catalog, could_lock) = unscanned_catalog(&f.root, &f.store.dir);
    let store = FontStore::new(f.store.dir.clone(), Caller::User).with_catalog(catalog.clone()).with_os_fonts(Fixture::os_fonts(&f.root));
    let cancel = Cancel::new();
    cancel.cancel();
    assert!(matches!(store.reshare(SOURCE, "My Sans", Some(&cancel)), Err(Error::Cancelled)));
    assert!(!catalog.is_ready());
    assert_eq!(could_lock.try_iter().collect::<Vec<_>>(), [false; 0]);
}

/// Where a withdrawal moves `copy` before it deletes it.
fn aside_of(copy: &Path) -> PathBuf {
    copy.with_file_name(format!(".craft-{}.removing", copy.file_name().unwrap().to_string_lossy()))
}

/// A withdrawal fails once a copy is gone, or with every copy in its place: only the first one changes what the
/// catalog lists. It is the user's own, or that of a removal which had stopped.
#[test]
fn the_fonts_are_scanned_again_when_a_failed_withdrawal_deleted_a_copy() {
    let ledger_name = super::super::super::super::os_fonts::LEDGER;
    for is_partial in [false, true] {
        for is_recovery in [false, true] {
            let case = format!("is_partial: {is_partial}, is_recovery: {is_recovery}");
            let mut f = Fixture::new();
            f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
            let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
            assert_eq!(copies.len(), 2);
            let dir = if is_recovery { interrupted_with_copies(&mut f, None)[1].dir.clone() } else { f.store.dir.clone() };
            let mut store = FontStore::new(dir, Caller::User).with_catalog(f.catalog.clone()).with_os_fonts(Fixture::os_fonts(&f.root));
            let first = aside_of(&copies[0]);
            store.before_write = Some(Box::new(move |path| {
                if path.ends_with(ledger_name) {
                    if is_partial {
                        std::fs::remove_file(&first).unwrap();
                    }
                    // A folder in its place, so that the ledger can't be saved.
                    std::fs::rename(path, path.with_extension("saved")).unwrap();
                    std::fs::create_dir(path).unwrap();
                }
            }));
            // Only a scan after this lists it.
            let fonts = f.root.join("system/usr/share/fonts");
            std::fs::create_dir_all(&fonts).unwrap();
            std::fs::write(fonts.join("Late.ttf"), font("Late", "Regular", 500)).unwrap();
            if is_recovery {
                drop(store.lock().unwrap());
                assert_eq!(entries(&store.dir.join(REMOVING)).len(), 1, "{case}");
            } else {
                assert!(matches!(store.withdraw(SOURCE, "My Sans"), Err(Error::Io { .. })), "{case}");
            }
            assert!(store.dir.join(ledger_name).is_dir(), "{case}");
            assert_eq!(copies.iter().map(|copy| copy.is_file()).collect::<Vec<_>>(), [!is_partial, true], "{case}");
            assert_eq!(f.listed("Late-Regular").is_some(), is_partial, "{case}");
        }
    }
}

/// Taking the lock withdraws the copies, but the ledger can't be saved without them, or after that.
#[cfg(unix)]
#[test]
fn a_removal_that_is_tried_again_needs_no_ledger_for_copies_that_are_gone() {
    use std::os::unix::fs::PermissionsExt;
    let ledger_name = super::super::super::super::os_fonts::LEDGER;
    for whole_family in [true, false] {
        let mut f = Fixture::new();
        let family = f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
        let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
        assert_eq!(copies.len(), 2);
        let first = std::slice::from_ref(&family.files[0].name);
        let [_, saved] = interrupted_with_copies(&mut f, (!whole_family).then_some(first));
        let mut saved = saved.with_os_fonts(Fixture::os_fonts(&f.root));
        // The ledger is a link into a folder that can be made read-only: it reads, but a write fails.
        let (ledger, elsewhere) = (saved.dir.join(ledger_name), f.root.join("elsewhere"));
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::rename(&ledger, elsewhere.join(ledger_name)).unwrap();
        std::os::unix::fs::symlink(elsewhere.join(ledger_name), &ledger).unwrap();
        let set_mode = |dir: &Path, mode| std::fs::set_permissions(dir, std::fs::Permissions::from_mode(mode)).unwrap();
        set_mode(&elsewhere, 0o555);
        let is_root = std::fs::write(elsewhere.join("probe"), b"").is_ok();
        set_mode(&elsewhere, 0o755);
        if is_root {
            return; // Modes don't hold root back.
        }
        let (saves, held) = (AtomicUsize::new(0), elsewhere.clone());
        saved.before_write = Some(Box::new(move |path| {
            if path.ends_with(ledger_name) && saves.fetch_add(1, Ordering::Relaxed) == 1 {
                set_mode(&held, 0o555);
            }
        }));
        let removed = if whole_family { saved.remove_family(SOURCE, "My Sans") } else { saved.remove_files(SOURCE, "My Sans", first) };
        let is_read_only = std::fs::metadata(&elsewhere).unwrap().permissions().mode() & 0o777 == 0o555;
        set_mode(&elsewhere, 0o755);
        removed.unwrap();
        assert!(is_read_only, "the second save failed");
        assert_eq!(copies.iter().map(|copy| copy.is_file()).collect::<Vec<_>>(), [false, !whole_family]);
        assert_no_stages(&saved);
    }
}

/// Leaves the store as an install does that replaces the first file of `family` and stops before the new one
/// is in.
fn stop_install(store: &FontStore, family: &InstalledFamily) {
    let (folder, name) = (store.dir.join(&family.dir), &family.files[0].name);
    let (staging, aside) = (store.dir.join(STAGING), store.dir.with_extension("aside"));
    let stage = Stage::new(&store.dir).unwrap();
    let staged = [stage.write(name, b"new").unwrap()];
    let held = if family.source == SOURCE { Folder::hold(&folder).unwrap() } else { Folder::ByPath(folder.clone()) };
    let commit = Commit::apply(held, &stage, &staged, &go_on).unwrap();
    copy_store(&staging, &aside);
    drop(commit.keep());
    drop(stage);
    std::fs::remove_file(folder.join(name)).unwrap();
    copy_store(&aside, &staging);
    std::fs::remove_dir_all(aside).unwrap();
}

/// The names of the replaced files in the temporary folders of the store's installs.
fn replaced(store: &FontStore) -> Vec<String> {
    let staging = store.dir.join(STAGING);
    entries(&staging).iter().flat_map(|stage| entries(&staging.join(stage))).filter(|name| name.ends_with(".old")).collect()
}

/// A store with a family of an app and one of an index, and the one of `source`, whose first file an install
/// that stopped had moved out and can't put back: another program's file is in its place.
fn blocked_install(source: &str) -> (Fixture, InstalledFamily) {
    let f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 600)]);
    f.add_indexed("an-index", "Indexed");
    let family = f.store.installed().into_iter().find(|family| family.source == source).unwrap();
    stop_install(&f.store, &family);
    std::fs::write(f.folder(&family).join(&family.files[0].name), b"mine").unwrap();
    drop(f.store.lock().unwrap());
    assert_eq!(replaced(&f.store), [format!("{}.old", family.files[0].name)]);
    (f, family)
}

/// The user removes the family then: the replaced file goes with it, and only once the removal is saved.
#[test]
fn a_replaced_font_does_not_go_back_after_its_family_was_removed() {
    for (source, by_name) in [(SOURCE, false), (SOURCE, true), ("an-index", false), ("an-index", true)] {
        let case = format!("{source}, by_name: {by_name}");
        let (mut f, family) = blocked_install(source);
        let old = [format!("{}.old", family.files[0].name)];
        let [unsaved, saved] = interrupted(&f.root, &mut f.store, |store| {
            if by_name { store.remove_files(source, &family.family, &names(&family)) } else { store.remove_family(source, &family.family) }
        });
        assert_eq!(replaced(&f.store), [""; 0], "{case}");
        drop(f.store.lock().unwrap());
        assert!(!f.folder(&family).exists(), "{case}");

        // Without the manifest nothing tells whether the removal was saved, so the file waits too.
        let (manifest, away) = (saved.dir.join(MANIFEST), f.root.join("manifest-away"));
        std::fs::rename(&manifest, &away).unwrap();
        drop(saved.lock().unwrap());
        assert_eq!(replaced(&saved), old, "{case}");
        std::fs::rename(&away, &manifest).unwrap();
        for _ in 0..2 {
            drop(saved.lock().unwrap());
            assert_eq!(replaced(&saved), [""; 0], "{case}");
            assert_eq!(entries(&saved.dir.join(&family.dir)), [""; 0], "{case}");
        }

        let first = unsaved.dir.join(&family.dir).join(&family.files[0].name);
        drop(unsaved.lock().unwrap());
        assert_eq!(std::fs::read(&first).unwrap(), b"mine", "{case}");
        assert_eq!(replaced(&unsaved), old, "{case}");
        std::fs::remove_file(&first).unwrap();
        drop(unsaved.lock().unwrap());
        assert_eq!(unsaved.verify(), [], "{case}");
        assert_eq!(replaced(&unsaved), [""; 0], "{case}");
    }
}

/// The removal is saved, but its record can't be read for a while: only a font that the manifest lists goes back
/// then.
#[cfg(unix)]
#[test]
fn a_replaced_font_waits_while_the_removal_that_took_it_cannot_be_read() {
    let (mut f, family) = blocked_install(SOURCE);
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let [_, saved] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let indexed = saved.installed_family("an-index", "Indexed").unwrap();
    stop_install(&saved, &indexed);
    let old = format!("{}.old", family.files[0].name);
    let record = stage_of(&saved).join(".removal.json");
    set_mode(&record, 0o000);
    drop(saved.lock().unwrap());
    set_mode(&record, 0o600);
    assert_eq!(replaced(&saved), [old]);
    assert_eq!(entries(&saved.dir.join(&family.dir)), [""; 0]);
    assert_eq!(saved.verify(), [], "the other family's font is back");

    drop(saved.lock().unwrap());
    assert_eq!(replaced(&saved), [""; 0]);
    assert_eq!(entries(&saved.dir.join(&family.dir)), [""; 0]);
}

/// The record of a removal that was saved is damaged, and the removed fonts are still there: only a font that the
/// manifest lists goes back. An emptied record is a deleted one, and holds nothing back.
#[test]
fn a_replaced_font_waits_while_the_record_of_the_removal_that_took_it_is_damaged() {
    let (mut f, family) = blocked_install(SOURCE);
    let [_, saved] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let indexed = saved.installed_family("an-index", "Indexed").unwrap();
    stop_install(&saved, &indexed);
    let old = format!("{}.old", family.files[0].name);
    let record = stage_of(&saved).join(".removal.json");
    std::fs::write(&record, b"{\"source\":").unwrap();
    for _ in 0..2 {
        drop(saved.lock().unwrap());
        assert_eq!(replaced(&saved), [old.as_str()]);
        assert_eq!(entries(&saved.dir.join(&family.dir)), [""; 0]);
        assert_eq!(saved.verify(), [], "the other family's font is back");
    }

    std::fs::write(&record, b"").unwrap();
    drop(saved.lock().unwrap());
    assert_eq!(replaced(&saved), [""; 0]);
    assert_eq!(entries(&saved.dir.join(&family.dir)), names(&family)[..1]);
}

/// A removal stopped while it wrote its record, so it took nothing out: the replaced font goes back, also without
/// a manifest.
#[test]
fn a_replaced_font_goes_back_past_a_removal_that_took_nothing_out() {
    let (f, family) = blocked_install(SOURCE);
    let first = f.folder(&family).join(&family.files[0].name);
    std::fs::remove_file(&first).unwrap();
    let stage = Stage::in_dir(&f.store.dir.join(REMOVING)).unwrap().keep_for_recovery();
    std::fs::write(stage.dir.join(".removal.json"), b"{\"source\":").unwrap();
    lose_manifest(&f.store, None);
    drop(f.store.lock().unwrap());
    assert_eq!(sha256_hex(&std::fs::read(&first).unwrap()), family.files[0].sha256);
    assert_eq!(replaced(&f.store), [""; 0]);
}

/// Adds the first part of a line to the record of the only install in the store, as a call that stopped does.
fn cut_line_short(store: &FontStore) -> PathBuf {
    add_to_record(store, b"\n")
}

/// Adds `bytes` at the end of the record of the only install in the store, and gives its temporary folder.
fn add_to_record(store: &FontStore, bytes: &[u8]) -> PathBuf {
    let staging = store.dir.join(STAGING);
    let stages = entries(&staging);
    assert_eq!(stages.len(), 1);
    let stage = staging.join(&stages[0]);
    let mut record = std::fs::OpenOptions::new().append(true).open(stage.join(INSTALL_RECORD)).unwrap();
    std::io::Write::write_all(&mut record, bytes).unwrap();
    stage
}

/// Only spaces can be left of a line that was cut short. Anything else after the record means that it is damaged, so
/// the replaced font neither goes back nor goes, whatever the lines before say.
#[test]
fn a_replaced_font_stays_when_the_end_of_its_record_is_damaged() {
    let tails: [&[u8]; 7] = [b"\nX", b"\nX\r", b"\n\r\nX", b"\n\r\r", b"\n\t ", b"\n \r", b"\n\0"];
    for tail in tails {
        let f = Fixture::new();
        let family = f.install(&[&font("My Sans", "Regular", 600)]);
        stop_install(&f.store, &family);
        let old = add_to_record(&f.store, tail).join(format!("{}.old", family.files[0].name));
        for start in 1..=2 {
            drop(f.store.lock().unwrap());
            #[cfg(unix)]
            sweep_as_old(&f.store);
            assert_eq!(std::fs::read(&old).ok().map(|there| sha256_hex(&there)).as_ref(), Some(&family.files[0].sha256), "{tail:?}, start {start}");
            assert!(!f.folder(&family).join(&family.files[0].name).exists(), "{tail:?}, start {start}");
        }
    }
}

/// A part of a line in an install's record says nothing, and the rest of the record still counts.
#[test]
fn a_replaced_font_goes_back_after_a_line_of_its_record_was_cut_short() {
    let (f, family) = blocked_install(SOURCE);
    cut_line_short(&f.store);
    std::fs::remove_file(f.folder(&family).join(&family.files[0].name)).unwrap();
    drop(f.store.lock().unwrap());
    assert_eq!(f.store.verify(), []);
    assert_eq!(replaced(&f.store), [""; 0]);
}

/// A later install is through, but the file that the earlier one had moved out can't be deleted: it doesn't go
/// back, and goes once that is possible.
#[cfg(unix)]
#[test]
fn a_replaced_font_that_cannot_be_deleted_does_not_go_back_after_a_later_install() {
    for source in [SOURCE, "an-index"] {
        let (f, family) = blocked_install(source);
        if is_superuser(&f) {
            return; // Modes don't hold root back.
        }
        let (old, first) = (format!("{}.old", family.files[0].name), f.folder(&family).join(&family.files[0].name));
        let stage = cut_line_short(&f.store);
        set_mode(&stage, 0o500);
        install_again(&f, &family);
        let _ = std::fs::remove_file(&first);
        for _ in 0..2 {
            drop(f.store.lock().unwrap());
            assert_eq!(replaced(&f.store), [old.as_str()], "{source}");
            assert!(!first.exists(), "{source}");
        }

        // With the file gone, the record that can't be deleted is emptied.
        set_mode(&stage, 0o700);
        std::fs::remove_file(stage.join(&old)).unwrap();
        set_mode(&stage, 0o500);
        drop(f.store.lock().unwrap());
        assert_eq!(std::fs::metadata(stage.join(INSTALL_RECORD)).unwrap().len(), 0, "{source}");
        set_mode(&stage, 0o700);
    }
}

/// The same once the file can be deleted: the next call deletes it, also when a file has the place of the family's
/// folder. An app with an earlier version of the crate can read the record until then.
#[cfg(unix)]
#[test]
fn a_replaced_font_is_deleted_once_that_is_possible() {
    let (f, family) = blocked_install(SOURCE);
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let stage = cut_line_short(&f.store);
    set_mode(&stage, 0o500);
    install_again(&f, &family);
    set_mode(&stage, 0o700);
    assert_eq!(entries(&stage), [INSTALL_RECORD.to_owned(), format!("{}.old", family.files[0].name)]);
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(stage.join(INSTALL_RECORD)).unwrap()).unwrap();
    assert_eq!(record["files"][0]["name"], family.files[0].name.as_str());

    let (folder, away) = (f.folder(&family), f.root.join("away"));
    std::fs::rename(&folder, &away).unwrap();
    std::fs::write(&folder, b"mine").unwrap();
    drop(f.store.lock().unwrap());
    assert_eq!(entries(&stage), [INSTALL_RECORD]);
    std::fs::remove_file(&folder).unwrap();
    std::fs::rename(&away, &folder).unwrap();
    drop(f.store.lock().unwrap());
    assert_eq!(entries(&stage), [""; 0]);
    assert!(!folder.join(&family.files[0].name).exists());
}

/// The folder of removals is renamed as the removal is saved, so nothing in it says later that the replaced font
/// went too: it is deleted at once.
#[cfg(unix)]
#[test]
fn a_replaced_font_does_not_go_back_after_the_folder_of_removals_moved() {
    let (mut f, family) = blocked_install(SOURCE);
    let (removing, moved) = (f.store.dir.join(REMOVING), f.root.join("moved"));
    f.store.before_write = Some(Box::new(move |path| {
        if path.ends_with(MANIFEST) {
            std::fs::rename(&removing, &moved).unwrap();
        }
    }));
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    f.store.before_write = None;
    assert_eq!(replaced(&f.store), [""; 0]);
    drop(f.store.lock().unwrap());
    assert!(!f.folder(&family).join(&family.files[0].name).exists());
}

/// A family of an app whose first font an install that stopped had moved out, with another program's file in its
/// place, and its removal: the copy in the OS user font folder can't go, and then the manifest can't be saved as it
/// was. `before` gets the store's folder right before that. Returns the family and the copy.
fn removal_that_cannot_go_back(f: &mut Fixture, before: impl Fn(&Path) + Send + Sync + 'static) -> (InstalledFamily, PathBuf) {
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    let copy = f.store.make_available(SOURCE, "My Sans").unwrap().remove(0);
    stop_install(&f.store, &family);
    let first = f.folder(&family).join(&family.files[0].name);
    std::fs::write(&first, b"mine").unwrap();
    std::fs::create_dir_all(aside_of(&copy).join("in the way")).unwrap();
    let (dir, saves) = (f.store.dir.clone(), AtomicUsize::new(0));
    let manifest = dir.join(MANIFEST);
    f.store.before_write = Some(Box::new({
        let manifest = manifest.clone();
        move |path| {
            if path == manifest && saves.fetch_add(1, Ordering::Relaxed) == 1 {
                before(&dir);
                std::fs::rename(path, path.with_extension("saved")).unwrap();
                std::fs::create_dir(path).unwrap();
            }
        }
    }));
    assert!(matches!(f.store.remove_family(SOURCE, "My Sans"), Err(Error::Io { .. })));
    f.store.before_write = None;
    std::fs::remove_dir(&manifest).unwrap();
    std::fs::rename(manifest.with_extension("saved"), &manifest).unwrap();
    (family, copy)
}

/// The replaced font can't move to the removed ones, as its name is taken there: it stays where it is for the user,
/// also when the app installs the family again.
#[test]
fn a_replaced_font_that_cannot_move_to_the_removed_ones_is_kept_where_it_is() {
    let mut f = Fixture::new();
    let (family, copy) = removal_that_cannot_go_back(&mut f, |dir| {
        let (staging, removing) = (dir.join(STAGING), dir.join(REMOVING));
        let install = staging.join(&entries(&staging)[0]);
        let old = entries(&install).into_iter().find(|name| name.ends_with(".old")).unwrap();
        std::fs::write(removing.join(&entries(&removing)[0]).join(old), b"taken").unwrap();
    });
    let staging = f.store.dir.join(STAGING);
    let old = staging.join(&entries(&staging)[0]).join(format!("{}.old", family.files[0].name));
    let first = f.folder(&family).join(&family.files[0].name);
    let assert_kept = || {
        drop(f.store.lock().unwrap());
        assert_eq!(sha256_hex(&std::fs::read(&old).unwrap()), family.files[0].sha256);
        assert!(!first.exists());
    };
    assert_kept();
    #[cfg(unix)]
    sweep_as_old(&f.store);
    assert_kept();
    std::fs::remove_dir_all(aside_of(&copy)).unwrap();
    f.install(&[&font("My Sans", "Regular", 700)]);
    assert_kept();

    // Once the user took it, the temporary folder has no use.
    std::fs::remove_file(&old).unwrap();
    drop(f.store.lock().unwrap());
    assert_eq!(entries(old.parent().unwrap()), [""; 0]);
}

/// The replaced font can't move to the removed ones, and the record of the removal, which names it, can't be deleted
/// or emptied: no later call finishes that removal, so its files stay for the user, and so does the font.
#[cfg(unix)]
#[test]
fn a_replaced_font_that_is_kept_outlives_the_removal_that_named_it() {
    let mut f = Fixture::new();
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let (family, copy) = removal_that_cannot_go_back(&mut f, |dir| {
        let removing = dir.join(REMOVING);
        let stage = removing.join(&entries(&removing)[0]);
        set_mode(&stage.join(".removal.json"), 0o400);
        set_mode(&stage, 0o500);
    });
    let (name, removing) = (format!("{}.old", family.files[0].name), f.store.dir.join(REMOVING));
    let [stage, mark] = <[String; 2]>::try_from(entries(&removing)).unwrap();
    assert_eq!(mark, format!("{stage}.kept"));
    let removal = removing.join(stage);
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(removal.join(".removal.json")).unwrap()).unwrap();
    assert_eq!(record["waiting"][0]["name"], family.files[0].name.as_str());
    let staging = f.store.dir.join(STAGING);
    let old = staging.join(&entries(&staging)[0]).join(&name);
    let first = &family.files[0].name;
    let assert_kept = |old: &Path| {
        drop(f.store.lock().unwrap());
        assert_eq!(sha256_hex(&std::fs::read(old).unwrap()), family.files[0].sha256);
        assert_eq!(std::fs::read(removal.join(first)).unwrap(), b"mine");
        assert!(!f.folder(&family).join(first).exists());
    };
    std::fs::remove_dir_all(aside_of(&copy)).unwrap();
    assert_kept(&old);
    assert_kept(&old);
    assert!(copy.exists(), "the removal isn't tried again");

    // The record goes once it can, and the font moves to the files that it was kept with.
    set_mode(&removal, 0o700);
    set_mode(&removal.join(".removal.json"), 0o600);
    assert_kept(&removal.join(&name));
    assert_eq!(entries(&removal), [first.as_str(), name.as_str()]);
    assert_eq!(entries(&removing).len(), 1, "no mark is left beside the folder");
    assert_kept(&removal.join(&name));
}

/// The only temporary folder of an install in the store at `dir`, and that of a removal.
#[cfg(unix)]
fn only_stages(dir: &Path) -> [PathBuf; 2] {
    [STAGING, REMOVING].map(|stages| {
        let names = entries(&dir.join(stages));
        assert_eq!(names.len(), 1, "{stages}");
        dir.join(stages).join(&names[0])
    })
}

/// The replaced font can't move to the removed ones, and the record of its install can't be changed: the font gets
/// another name, and neither a later install nor a sweep deletes it.
#[cfg(unix)]
#[test]
fn a_replaced_font_that_no_record_keeps_gets_another_name() {
    let mut f = Fixture::new();
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let (family, copy) = removal_that_cannot_go_back(&mut f, |dir| {
        let [install, removal] = only_stages(dir);
        set_mode(&install.join(INSTALL_RECORD), 0o400);
        set_mode(&removal, 0o500);
    });
    let [install, removal] = only_stages(&f.store.dir);
    set_mode(&removal, 0o700);
    let kept = install.join(format!("{}.old.kept", family.files[0].name));
    let assert_kept = || {
        drop(f.store.lock().unwrap());
        sweep_as_old(&f.store);
        assert_eq!(sha256_hex(&std::fs::read(&kept).unwrap()), family.files[0].sha256);
        assert_eq!(replaced(&f.store), [""; 0]);
        assert!(!f.folder(&family).join(&family.files[0].name).exists());
    };
    assert_kept();
    std::fs::remove_dir_all(aside_of(&copy)).unwrap();
    f.install(&[&font("My Sans", "Regular", 700)]);
    assert_kept();

    // Once the user took it, a sweep deletes the folder.
    std::fs::remove_file(&kept).unwrap();
    drop(f.store.lock().unwrap());
    sweep_as_old(&f.store);
    assert_eq!(entries(&f.store.dir.join(STAGING)), [""; 0]);
}

/// The first name of the replaced font of `family` in the temporary folder of the install that stopped, and the name
/// that keeps it there without a record.
fn kept_names(store: &FontStore, family: &InstalledFamily) -> [PathBuf; 2] {
    let staging = store.dir.join(STAGING);
    let install = staging.join(&entries(&staging)[0]);
    [".old", ".old.kept"].map(|ending| install.join(format!("{}{ending}", family.files[0].name)))
}

/// The font got its other name, but its first one is still there, as when the app stopped between the two steps. It
/// doesn't go back, whatever is in its place, and only the other name stays, also at the calls after that.
#[cfg(unix)]
#[test]
fn a_replaced_font_that_has_the_name_that_keeps_it_does_not_go_back() {
    for there in [None, Some(b"mine".as_slice()), Some(b"new".as_slice())] {
        let f = Fixture::new();
        let family = f.install(&[&font("My Sans", "Regular", 600)]);
        stop_install(&f.store, &family);
        let [old, kept] = kept_names(&f.store, &family);
        std::fs::hard_link(&old, &kept).unwrap();
        let first = f.folder(&family).join(&family.files[0].name);
        if let Some(bytes) = there {
            std::fs::write(&first, bytes).unwrap();
        }
        for start in 1..=3 {
            drop(f.store.lock().unwrap());
            sweep_as_old(&f.store);
            assert_eq!(std::fs::read(&first).ok().as_deref(), there, "start {start}");
            assert_eq!(entries(kept.parent().unwrap()), [format!("{}.old.kept", family.files[0].name)], "{there:?}, start {start}");
            assert_eq!(sha256_hex(&std::fs::read(&kept).unwrap()), family.files[0].sha256, "{there:?}, start {start}");
        }
    }
}

/// The first name can't be deleted for a while, and the record can't say so: the font doesn't go back meanwhile.
#[cfg(unix)]
#[test]
fn a_replaced_font_with_a_first_name_that_cannot_go_yet_does_not_go_back() {
    let f = Fixture::new();
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    stop_install(&f.store, &family);
    let [old, kept] = kept_names(&f.store, &family);
    std::fs::hard_link(&old, &kept).unwrap();
    let install = kept.parent().unwrap();
    set_mode(&install.join(INSTALL_RECORD), 0o400);
    set_mode(install, 0o500);
    let (first, name) = (f.folder(&family).join(&family.files[0].name), &family.files[0].name);
    for _ in 0..2 {
        drop(f.store.lock().unwrap());
        assert_eq!(entries(install), [INSTALL_RECORD.to_owned(), format!("{name}.old"), format!("{name}.old.kept")]);
        assert!(!first.exists());
    }
    set_mode(install, 0o700);
    drop(f.store.lock().unwrap());
    assert_eq!(entries(install), [format!("{name}.old.kept")]);
    assert_eq!(sha256_hex(&std::fs::read(&kept).unwrap()), family.files[0].sha256);
    assert!(!first.exists());
}

/// A file that isn't the replaced font has the name that would keep it: neither is deleted or put back, also once the
/// user took one of them, and also when the record says that the replaced font is to be deleted.
#[test]
fn a_replaced_font_stays_beside_another_file_with_the_name_that_keeps_it() {
    for line in [b"".as_slice(), b"\n\r"] {
        let f = Fixture::new();
        let family = f.install(&[&font("My Sans", "Regular", 600)]);
        stop_install(&f.store, &family);
        add_to_record(&f.store, line);
        let [old, kept] = kept_names(&f.store, &family);
        std::fs::write(&kept, b"other").unwrap();
        let assert_kept = || {
            for start in 1..=3 {
                drop(f.store.lock().unwrap());
                #[cfg(unix)]
                sweep_as_old(&f.store);
                let there = std::fs::read(&old).ok().map(|there| sha256_hex(&there));
                assert_eq!(there.as_ref(), Some(&family.files[0].sha256), "{line:?}, start {start}");
                assert!(!f.folder(&family).join(&family.files[0].name).exists(), "{line:?}, start {start}");
            }
        };
        assert_kept();
        assert_eq!(std::fs::read(&kept).unwrap(), b"other", "{line:?}");
        std::fs::remove_file(&kept).unwrap();
        assert_kept();
    }
}

/// The record can't say that the font beside such a file stays: the removal of its family deletes neither of them. Once
/// the user took the other file, the font goes as the removal asked, and not back.
#[cfg(unix)]
#[test]
fn a_removal_deletes_no_replaced_font_beside_another_file_with_the_name_that_keeps_it() {
    let f = Fixture::new();
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    stop_install(&f.store, &family);
    let [old, kept] = kept_names(&f.store, &family);
    std::fs::write(&kept, b"other").unwrap();
    set_mode(&kept.parent().unwrap().join(INSTALL_RECORD), 0o400);
    f.store.remove_family(SOURCE, "My Sans").unwrap();
    for start in 1..=3 {
        drop(f.store.lock().unwrap());
        assert_eq!(sha256_hex(&std::fs::read(&old).unwrap()), family.files[0].sha256, "start {start}");
        assert_eq!(std::fs::read(&kept).unwrap(), b"other", "start {start}");
        assert!(!f.folder(&family).join(&family.files[0].name).exists(), "start {start}");
    }
    std::fs::remove_file(&kept).unwrap();
    drop(f.store.lock().unwrap());
    assert!(!f.folder(&family).join(&family.files[0].name).exists());
    assert_eq!(replaced(&f.store), [""; 0]);
    assert_eq!(entries(&f.store.dir.join(REMOVING)), [""; 0]);
}

/// The font has both names as a removal fails, its first one can't be deleted, and the record can't say that the font
/// is kept: it doesn't go back from the first name once the user took the other one.
#[cfg(unix)]
#[test]
fn a_replaced_font_does_not_go_back_after_the_user_took_the_name_that_kept_it() {
    let mut f = Fixture::new();
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let (family, _) = removal_that_cannot_go_back(&mut f, |dir| {
        let [install, removal] = only_stages(dir);
        let old = entries(&install).into_iter().find(|name| name.ends_with(".old")).unwrap();
        std::fs::hard_link(install.join(&old), install.join(format!("{old}.kept"))).unwrap();
        set_mode(&install.join(INSTALL_RECORD), 0o400);
        set_mode(&install, 0o500);
        std::fs::write(removal.join(old), b"taken").unwrap();
    });
    let [old, kept] = kept_names(&f.store, &family);
    assert!(old.exists());
    set_mode(kept.parent().unwrap(), 0o700);
    std::fs::remove_file(&kept).unwrap();
    for start in 1..=2 {
        drop(f.store.lock().unwrap());
        assert!(!f.folder(&family).join(&family.files[0].name).exists(), "start {start}");
        assert_eq!(sha256_hex(&std::fs::read(&kept).unwrap()), family.files[0].sha256, "start {start}");
    }
}

/// The font has both names already as a removal fails that would give it the second one: it is kept, so the removal
/// needs no record any more.
#[cfg(unix)]
#[test]
fn a_replaced_font_that_has_the_name_that_keeps_it_needs_no_other_one() {
    let mut f = Fixture::new();
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let (family, _) = removal_that_cannot_go_back(&mut f, |dir| {
        let [install, removal] = only_stages(dir);
        let old = entries(&install).into_iter().find(|name| name.ends_with(".old")).unwrap();
        std::fs::hard_link(install.join(&old), install.join(format!("{old}.kept"))).unwrap();
        set_mode(&install.join(INSTALL_RECORD), 0o400);
        std::fs::write(removal.join(old), b"taken").unwrap();
    });
    let [_, removal] = only_stages(&f.store.dir);
    let name = &family.files[0].name;
    assert_eq!(entries(&removal), [name.clone(), format!("{name}.old")]);
    drop(f.store.lock().unwrap());
    let [old, kept] = kept_names(&f.store, &family);
    assert!(!old.exists());
    assert_eq!(sha256_hex(&std::fs::read(&kept).unwrap()), family.files[0].sha256);
}

/// Nothing in the temporary folder of the install can be changed as the removal fails: neither a later install nor a
/// later removal of the family deletes the replaced font, and it moves to the removed ones once that is possible. The
/// removal's record, or its whole temporary folder, can be read only, too.
#[cfg(unix)]
#[test]
fn a_replaced_font_that_cannot_be_kept_yet_is_kept_by_a_later_call() {
    for (record, stage) in [(0o600, 0o700), (0o400, 0o700), (0o400, 0o500)] {
        let mut f = Fixture::new();
        if is_superuser(&f) {
            return; // Modes don't hold root back.
        }
        let (family, copy) = removal_that_cannot_go_back(&mut f, move |dir| {
            let [install, removal] = only_stages(dir);
            set_mode(&install.join(INSTALL_RECORD), 0o400);
            set_mode(&install, 0o500);
            // Else the font gets a second name there.
            let old = entries(&install).into_iter().find(|name| name.ends_with(".old")).unwrap();
            std::fs::write(removal.join(old), b"taken").unwrap();
            set_mode(&removal.join(".removal.json"), record);
            set_mode(&removal, stage);
        });
        let (staging, removing) = (f.store.dir.join(STAGING), f.store.dir.join(REMOVING));
        let (install, removal) = (staging.join(&entries(&staging)[0]), removing.join(&entries(&removing)[0]));
        let (first, old) = (family.files[0].name.as_str(), format!("{}.old", family.files[0].name));
        std::fs::remove_dir_all(aside_of(&copy)).unwrap();
        for _ in 0..2 {
            drop(f.store.lock().unwrap());
            assert_eq!(entries(&removal), [".removal.json", first, old.as_str()], "record: {record:o}");
            assert!(copy.exists(), "record: {record:o}, the removal isn't tried again");
        }
        f.install(&[&font("My Sans", "Regular", 700)]);
        f.store.remove_family(SOURCE, "My Sans").unwrap();
        assert_eq!(sha256_hex(&std::fs::read(install.join(&old)).unwrap()), family.files[0].sha256, "record: {record:o}");

        set_mode(&install, 0o700);
        set_mode(&install.join(INSTALL_RECORD), 0o600);
        set_mode(&removal, 0o700);
        std::fs::remove_file(removal.join(&old)).unwrap();
        for _ in 0..2 {
            drop(f.store.lock().unwrap());
            assert_eq!(entries(&removing).len(), 1, "record: {record:o}");
            assert_eq!(entries(&removal), [first, old.as_str()], "record: {record:o}");
            assert_eq!(sha256_hex(&std::fs::read(removal.join(&old)).unwrap()), family.files[0].sha256, "record: {record:o}");
            assert_eq!(std::fs::read(removal.join(first)).unwrap(), b"mine", "record: {record:o}");
            assert_eq!(replaced(&f.store), [""; 0], "record: {record:o}");
            assert!(!f.folder(&family).join(first).exists(), "record: {record:o}");
        }
    }
}

/// Neither temporary folder nor the folder of removals can be changed as the removal fails, so nothing says that the
/// replaced font is kept. The next call that can note it does so before it finishes the removal, which still names the font.
#[cfg(unix)]
#[test]
fn a_replaced_font_stays_when_nothing_could_say_that_it_is_kept() {
    for is_installed_again in [false, true] {
        let mut f = Fixture::new();
        if is_superuser(&f) {
            return; // Modes don't hold root back.
        }
        let (family, copy) = removal_that_cannot_go_back(&mut f, |dir| {
            let [install, removal] = only_stages(dir);
            for (stage, record) in [(install, INSTALL_RECORD), (removal, ".removal.json")] {
                set_mode(&stage.join(record), 0o400);
                set_mode(&stage, 0o500);
            }
            set_mode(&dir.join(REMOVING), 0o500);
        });
        let [install, removal] = only_stages(&f.store.dir);
        let old = install.join(format!("{}.old", family.files[0].name));
        std::fs::remove_dir_all(aside_of(&copy)).unwrap();
        drop(f.store.lock().unwrap());
        assert!(copy.exists(), "is_installed_again: {is_installed_again}, the removal waits");
        if is_installed_again {
            f.install(&[&font("My Sans", "Regular", 600)]);
        }

        set_mode(&f.store.dir.join(REMOVING), 0o700);
        for (stage, record) in [(&removal, ".removal.json"), (&install, INSTALL_RECORD)] {
            set_mode(stage, 0o700);
            set_mode(&stage.join(record), 0o600);
            for _ in 0..2 {
                drop(f.store.lock().unwrap());
                let kept = std::fs::read(&old).unwrap();
                assert_eq!(sha256_hex(&kept), family.files[0].sha256, "is_installed_again: {is_installed_again}, {record}");
            }
        }
        assert_eq!(copy.exists(), is_installed_again);
        assert_eq!(entries(&f.store.dir.join(REMOVING)), [""; 0], "is_installed_again: {is_installed_again}");
    }
}

/// The replaced font can't be deleted as its family is removed, and then the install's record can't be read for a
/// while: the font stays until the record says that it goes. Once it is gone, the removal needs no record.
#[cfg(unix)]
#[test]
fn a_replaced_font_waits_while_the_record_of_its_install_cannot_be_read() {
    for is_taken in [false, true] {
        let (f, family) = blocked_install(SOURCE);
        if is_superuser(&f) {
            return; // Modes don't hold root back.
        }
        let (old, staging) = (format!("{}.old", family.files[0].name), f.store.dir.join(STAGING));
        let install = staging.join(&entries(&staging)[0]);
        set_mode(&install, 0o500);
        f.store.remove_family(SOURCE, "My Sans").unwrap();
        set_mode(&install, 0o700);
        set_mode(&install.join(INSTALL_RECORD), 0o000);
        drop(f.store.lock().unwrap());
        assert_eq!(replaced(&f.store), [old.as_str()], "is_taken: {is_taken}");
        assert!(stage_of(&f.store).join(".removal.json").exists(), "is_taken: {is_taken}");

        if is_taken {
            std::fs::remove_file(install.join(&old)).unwrap();
        } else {
            set_mode(&install.join(INSTALL_RECORD), 0o600);
        }
        drop(f.store.lock().unwrap());
        assert_eq!(replaced(&f.store), [""; 0], "is_taken: {is_taken}");
        assert_eq!(entries(&f.store.dir.join(REMOVING)), [""; 0], "is_taken: {is_taken}");
    }
}

/// The record of the install is damaged, so nothing tells whether the replaced font is kept for the user: neither
/// the removal that names it nor a sweep of old folders deletes it.
#[test]
fn a_replaced_font_stays_when_the_record_of_its_install_is_damaged() {
    let (mut f, family) = blocked_install(SOURCE);
    let [_, saved] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let (old, staging) = (format!("{}.old", family.files[0].name), saved.dir.join(STAGING));
    let install = staging.join(&entries(&staging)[0]);
    std::fs::write(install.join(INSTALL_RECORD), b"{").unwrap();
    drop(saved.lock().unwrap());
    assert_eq!(entries(&saved.dir.join(REMOVING)), [""; 0]);
    #[cfg(unix)]
    sweep_as_old(&saved);
    assert_eq!(sha256_hex(&std::fs::read(install.join(&old)).unwrap()), family.files[0].sha256);

    // Once the user took it, a sweep deletes the folder.
    std::fs::remove_file(install.join(&old)).unwrap();
    #[cfg(unix)]
    {
        sweep_as_old(&saved);
        assert_eq!(entries(&staging), [""; 0]);
    }
}

/// The replaced font is with the removed ones, but its name in the install's temporary folder can't be deleted: it
/// doesn't go back from there.
#[cfg(unix)]
#[test]
fn a_replaced_font_with_a_second_name_is_kept_with_the_removed_ones() {
    let mut f = Fixture::new();
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let (family, _) = removal_that_cannot_go_back(&mut f, |dir| {
        let staging = dir.join(STAGING);
        set_mode(&staging.join(&entries(&staging)[0]), 0o500);
    });
    let (name, staging) = (format!("{}.old", family.files[0].name), f.store.dir.join(STAGING));
    let (install, kept) = (staging.join(&entries(&staging)[0]), stage_of(&f.store).join(&name));
    let assert_kept = |left: &[String]| {
        drop(f.store.lock().unwrap());
        assert_eq!(replaced(&f.store), left);
        assert_eq!(sha256_hex(&std::fs::read(&kept).unwrap()), family.files[0].sha256);
        assert!(!f.folder(&family).join(&family.files[0].name).exists());
    };
    assert_kept(std::slice::from_ref(&name));
    set_mode(&install, 0o700);
    assert_kept(&[]);
}

/// The same when the record can't say either that this name goes: the font doesn't go back, and the removal's record
/// stays until the install's record can say it.
#[cfg(unix)]
#[test]
fn a_replaced_font_with_a_second_name_that_nothing_can_note_does_not_go_back() {
    let mut f = Fixture::new();
    if is_superuser(&f) {
        return; // Modes don't hold root back.
    }
    let (family, _) = removal_that_cannot_go_back(&mut f, |dir| {
        let [install, _] = only_stages(dir);
        set_mode(&install.join(INSTALL_RECORD), 0o400);
        set_mode(&install, 0o500);
    });
    let [install, removal] = only_stages(&f.store.dir);
    let (first, old) = (family.files[0].name.as_str(), format!("{}.old", family.files[0].name));
    let assert_kept = |in_removal: &[&str]| {
        for start in 1..=2 {
            drop(f.store.lock().unwrap());
            assert!(!f.folder(&family).join(first).exists(), "start {start}");
            assert_eq!(entries(&removal), in_removal, "start {start}");
            assert_eq!(sha256_hex(&std::fs::read(removal.join(&old)).unwrap()), family.files[0].sha256, "start {start}");
        }
    };
    assert_kept(&[".removal.json", first, old.as_str()]);
    set_mode(&install, 0o700);
    set_mode(&install.join(INSTALL_RECORD), 0o600);
    assert_kept(&[first, old.as_str()]);
}

/// The copy in the OS user font folder can't go, and then the manifest can't be saved as it was: the replaced
/// font is kept with the removed ones.
#[test]
fn a_replaced_font_is_kept_with_a_removal_that_cannot_go_back() {
    let mut f = Fixture::new();
    let (family, _) = removal_that_cannot_go_back(&mut f, |_| {});
    let first = f.folder(&family).join(&family.files[0].name);
    let old = stage_of(&f.store).join(format!("{}.old", family.files[0].name));
    for _ in 0..2 {
        assert_eq!(sha256_hex(&std::fs::read(&old).unwrap()), family.files[0].sha256);
        assert_eq!(replaced(&f.store), [""; 0]);
        assert!(!first.exists());
        drop(f.store.lock().unwrap());
    }
}

/// The install had moved out a folder with the font's name, which isn't the store's: the removal of the font
/// leaves it.
#[test]
fn a_replaced_folder_goes_back_after_the_font_was_removed() {
    let f = Fixture::new();
    let (first, _) = f.add_indexed("an-index", "Indexed");
    let family = f.store.installed_family("an-index", "Indexed").unwrap();
    std::fs::remove_file(&first).unwrap();
    std::fs::create_dir(&first).unwrap();
    std::fs::write(first.join("Mine.ttf"), b"mine").unwrap();
    stop_install(&f.store, &family);
    std::fs::write(&first, b"taken").unwrap();
    f.store.remove_files("an-index", "Indexed", &names(&family)).unwrap();
    assert!(!first.exists());
    assert_eq!(replaced(&f.store), ["Indexed.ttf.old"]);
    drop(f.store.lock().unwrap());
    assert_eq!(std::fs::read(first.join("Mine.ttf")).unwrap(), b"mine");
    assert_eq!(f.store.installed_family("an-index", "Indexed"), None);
}

/// Another program's file keeps a removal waiting, and an install that stops moves that file out: it goes back
/// before the removal is looked at again.
#[test]
fn a_file_that_an_install_moved_out_goes_back_before_a_removal_is_undone() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let first = store.dir.join(&family.dir).join(&family.files[0].name);
    std::fs::write(&first, b"mine").unwrap();
    stop_install(&store, &family);
    assert!(!first.exists());
    drop(store.lock().unwrap());
    assert_eq!(std::fs::read(&first).unwrap(), b"mine");
    assert_eq!(entries(&store.dir.join(REMOVING)).len(), 1, "the removal still waits");
    std::fs::remove_file(&first).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(store.verify(), []);
}

/// Installs a new build of the first font of `family`, which for an app's has another name.
fn install_again(f: &Fixture, family: &InstalledFamily) {
    if family.source == SOURCE {
        f.install(&[&font("My Sans", "Regular", 700)]);
        return;
    }
    let stage = Stage::new(&f.store.dir).unwrap();
    let staged = [stage.write(&family.files[0].name, b"newer").unwrap()];
    drop(Commit::apply(Folder::ByPath(f.folder(family)), &stage, &staged, &go_on).unwrap().keep());
}

/// The next install of the font is through: the file that the earlier one had moved out is no font of the
/// family any more, also when the app's new build has another name.
#[test]
fn a_replaced_font_does_not_go_back_after_a_later_install() {
    for source in [SOURCE, "an-index"] {
        let (f, family) = blocked_install(source);
        let first = f.folder(&family).join(&family.files[0].name);
        install_again(&f, &family);
        assert_eq!(replaced(&f.store), [""; 0], "{source}");
        let _ = std::fs::remove_file(&first);
        drop(f.store.lock().unwrap());
        assert!(!first.exists(), "{source}");
    }
}

/// Makes the only temporary folder of an install in the store old enough for a sweep, and sweeps. Windows
/// opens no folder to set its time.
#[cfg(unix)]
fn sweep_as_old(store: &FontStore) {
    let staging = store.dir.join(STAGING);
    let old = std::time::SystemTime::now() - 2 * super::super::super::super::STALE;
    std::fs::File::open(staging.join(&entries(&staging)[0])).unwrap().set_times(std::fs::FileTimes::new().set_modified(old)).unwrap();
    store.sweep_staging();
}

/// Both files were replaced, and another program took the place of the first one, which keeps the temporary
/// folder. The second one is settled all the same: it doesn't go back when the new file is removed later.
#[test]
fn a_replaced_font_does_not_go_back_after_the_new_one_was_removed() {
    let f = Fixture::new();
    let family = f.store.dir.join("family");
    std::fs::create_dir_all(family.join("C.ttf")).unwrap();
    std::fs::write(family.join("C.ttf/inner"), b"old").unwrap();
    for name in ["A.ttf", "B.ttf"] {
        std::fs::write(family.join(name), b"old").unwrap();
    }
    let stage = Stage::new(&f.store.dir).unwrap();
    let staged = ["A.ttf", "B.ttf", "C.ttf"].map(|name| stage.write(name, b"new").unwrap());
    let commit = Commit::apply(Folder::ByPath(family), &stage, &staged, &go_on).unwrap();
    copy_store(&f.store.dir, &f.root.join("stopped"));
    drop(commit.keep());

    let store = FontStore::new(f.root.join("stopped"), Caller::User);
    let (family, staging) = (store.dir.join("family"), store.dir.join(STAGING));
    std::fs::write(family.join("A.ttf"), b"mine").unwrap();
    drop(store.lock().unwrap());
    assert_eq!(entries(&staging.join(&entries(&staging)[0])), [INSTALL_RECORD, "A.ttf.old"]);
    for name in ["A.ttf", "B.ttf", "C.ttf"] {
        std::fs::remove_file(family.join(name)).unwrap();
    }
    drop(store.lock().unwrap());
    assert_eq!(entries(&family), ["A.ttf"]);
    assert_eq!(std::fs::read(family.join("A.ttf")).unwrap(), b"old");
}

/// The install of two files that replace others stops as the first one is out, as it is replaced, and as
/// another program put its own file there.
#[test]
fn a_font_that_an_install_moved_out_goes_back_unless_the_new_one_is_in() {
    for is_own in [false, true] {
        let f = Fixture::new();
        let family = f.store.dir.join("family");
        std::fs::create_dir(&family).unwrap();
        let stage = Stage::new(&f.store.dir).unwrap();
        let staged = ["A.ttf", "B.ttf"].map(|name| stage.write(name, b"new").unwrap());
        let folder = if is_own { Folder::hold(&family).unwrap() } else { Folder::ByPath(family.clone()) };
        let stops = [("out", None, "old"), ("replaced", Some("new"), "new"), ("taken", Some("mine"), "mine")];
        let copy = |from: &Path, _: &Path| {
            if *from == staged[0].path {
                // The files are there only once the install has begun.
                ["A.ttf", "B.ttf"].iter().for_each(|name| std::fs::write(family.join(name), b"old").unwrap());
            } else {
                stops.iter().for_each(|(name, ..)| copy_store(&f.store.dir, &f.root.join(name)));
            }
            Ok(())
        };
        drop(Commit::apply(folder, &stage, &staged, &copy).unwrap().keep());
        assert_eq!(entries(&stage.dir), ["A.ttf.old", "B.ttf.old"], "a finished install leaves no record");
        drop(stage);

        for (name, there, after) in stops {
            let case = format!("is_own: {is_own}, {name}");
            let store = FontStore::new(f.root.join(name), Caller::User);
            let (first, staging) = (store.dir.join("family/A.ttf"), store.dir.join(STAGING));
            assert_eq!(std::fs::read(&first).unwrap(), b"new", "{case}");
            match there {
                Some(text) => std::fs::write(&first, text).unwrap(),
                None => std::fs::remove_file(&first).unwrap(),
            }
            let stage = staging.join(&entries(&staging)[0]);
            #[cfg(unix)]
            sweep_as_old(&store);
            drop(store.lock().unwrap());
            assert_eq!(std::fs::read_to_string(&first).unwrap(), after, "{case}");
            assert_eq!(std::fs::read(store.dir.join("family/B.ttf")).unwrap(), b"old", "{case}");
            if name == "taken" {
                #[cfg(unix)]
                sweep_as_old(&store);
                assert_eq!(std::fs::read(stage.join("A.ttf.old")).unwrap(), b"old", "{case}");
                std::fs::remove_file(&first).unwrap();
                drop(store.lock().unwrap());
                assert_eq!(std::fs::read(&first).unwrap(), b"old", "{case}");
            }
            assert!(!stage.join(INSTALL_RECORD).exists(), "{case}");
            #[cfg(unix)]
            {
                sweep_as_old(&store);
                assert_eq!(entries(&staging), [""; 0], "{case}");
            }
        }
    }
}
