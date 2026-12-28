//! What the next call does after an install or a removal that stopped between two of its steps, also when
//! the manifest was lost and started again since, and that it takes no lock of the store into a callback.

use std::sync::mpsc::{Receiver, channel};

use super::*;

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
