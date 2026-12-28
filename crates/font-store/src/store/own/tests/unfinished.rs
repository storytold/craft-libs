//! Removals whose process ended before they were through, of an app's family and an index's.

#[cfg(unix)]
use super::super::super::WHOLE;
use super::super::super::{MANIFEST, REMOVING, STAGING};
use super::*;

/// Copies the store, but not its lock file, which Windows doesn't let another handle read.
fn copy_store(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (path, copy) = (entry.path(), to.join(entry.file_name()));
        if entry.file_type().unwrap().is_dir() {
            copy_store(&path, &copy);
            continue;
        }
        #[cfg(unix)]
        if entry.file_type().unwrap().is_symlink() {
            std::os::unix::fs::symlink(std::fs::read_link(&path).unwrap(), &copy).unwrap();
            continue;
        }
        if entry.file_name() != ".lock" {
            std::fs::copy(&path, &copy).unwrap();
        }
    }
}

/// Runs `remove`, and returns copies of the store as a process leaves it that ends right before the
/// removal saves the manifest, and right after.
fn interrupted(root: &Path, store: &mut FontStore, remove: impl Fn(&FontStore) -> Result<(), Error>) -> [FontStore; 2] {
    let dir = store.dir.clone();
    let [unsaved, saved] = ["unsaved", "saved"].map(|name| root.join(name));
    store.before_write = Some(Box::new({
        let (dir, copies) = (dir.clone(), [unsaved.clone(), saved.clone()]);
        move |path| {
            if path.file_name().is_some_and(|name| name == MANIFEST) {
                copies.iter().for_each(|copy| copy_store(&dir, copy));
            }
        }
    }));
    remove(store).unwrap();
    store.before_write = None;
    std::fs::copy(dir.join(MANIFEST), saved.join(MANIFEST)).unwrap();
    [unsaved, saved].map(|dir| FontStore::new(dir, Caller::User))
}

/// Nothing is left in the store's temporary folders.
fn assert_no_stages(store: &FontStore) {
    for staged in [STAGING, REMOVING] {
        assert_eq!(entries(&store.dir.join(staged)), [""; 0], "{staged}");
    }
}

/// The family is whole again before the removal was saved, and gone with every file after.
fn assert_settles([unsaved, saved]: [FontStore; 2], family: &InstalledFamily, held: &[String], left: Option<&InstalledFamily>) {
    assert_ne!(unsaved.verify(), [], "the files are out");
    drop(unsaved.lock().unwrap());
    assert_eq!(unsaved.installed_family(&family.source, &family.family).as_ref(), Some(family));
    assert_eq!(unsaved.verify(), []);
    assert_eq!(entries(&unsaved.dir.join(&family.dir)), held);
    assert_no_stages(&unsaved);

    assert_eq!(entries(&saved.dir.join(REMOVING)).len(), 1, "the files are still on the disk");
    drop(saved.lock().unwrap());
    assert_eq!(saved.installed_family(&family.source, &family.family).as_ref(), left);
    assert_eq!(entries(&saved.dir.join(&family.dir)), left.map(names).unwrap_or_default());
    assert_no_stages(&saved);
}

#[test]
fn the_next_call_undoes_or_finishes_an_interrupted_removal_of_an_apps_family() {
    let mut f = Fixture::new();
    let old_bytes = font("My Sans", "Regular", 500);
    let old = f.install(&[&old_bytes]);
    let family = f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
    // A file an earlier build left goes with the family too.
    std::fs::write(f.folder(&family).join(&old.files[0].name), old_bytes).unwrap();
    let held = entries(&f.folder(&family));
    assert_eq!(held.len(), 3);
    let stores = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    assert_settles(stores, &family, &held, None);
}

#[test]
fn the_next_call_undoes_or_finishes_an_interrupted_removal_of_one_style() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
    let held = entries(&f.folder(&family));
    let gone = family.files[0].name.clone();
    let stores = interrupted(&f.root, &mut f.store, |store| store.remove_files(SOURCE, "My Sans", std::slice::from_ref(&gone)));
    let mut left = family.clone();
    left.files.remove(0);
    assert_settles(stores, &family, &held, Some(&left));
}

#[test]
fn the_next_call_undoes_or_finishes_an_interrupted_removal_of_an_indexs_family() {
    let mut f = Fixture::new();
    f.add_indexed("an-index", "Indexed");
    let family = f.store.installed_family("an-index", "Indexed").unwrap();
    let held = entries(&f.folder(&family));
    let stores = interrupted(&f.root, &mut f.store, |store| store.remove_family("an-index", "Indexed"));
    assert_settles(stores, &family, &held, None);
}

#[test]
fn an_undone_removal_replaces_nothing_and_is_tried_again() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let folder = store.dir.join(&family.dir);
    let (taken, free) = (folder.join(&family.files[0].name), folder.join(&family.files[1].name));
    std::fs::write(&taken, b"mine").unwrap();

    drop(store.lock().unwrap());
    assert_eq!(std::fs::read(&taken).unwrap(), b"mine");
    assert_eq!(sha256_hex(&std::fs::read(&free).unwrap()), family.files[1].sha256, "the other file is back");
    assert_eq!(entries(&store.dir.join(REMOVING)).len(), 1);

    std::fs::remove_file(&taken).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// The only temporary folder of a removal in the store.
#[cfg(unix)]
fn stage_of(store: &FontStore) -> PathBuf {
    let stages = entries(&store.dir.join(REMOVING));
    assert_eq!(stages.len(), 1);
    store.dir.join(REMOVING).join(&stages[0])
}

#[test]
fn a_file_that_a_later_call_removed_does_not_come_back() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let folder = store.dir.join(&family.dir);
    let (first, second) = (&family.files[0].name, &family.files[1].name);
    // Both places are taken, so the first file can't go back before it is removed.
    for name in [first, second] {
        std::fs::write(folder.join(name), b"mine").unwrap();
    }
    store.remove_files(SOURCE, "My Sans", std::slice::from_ref(first)).unwrap();
    std::fs::remove_file(folder.join(second)).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(entries(&folder), [second.as_str()]);
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// On Unix a file moves back by a second name for it, and then loses the first.
#[cfg(unix)]
#[test]
fn a_file_with_both_names_loses_the_one_in_the_temporary_folder() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let name = &family.files[0].name;
    std::fs::hard_link(stage_of(&store).join(name), store.dir.join(&family.dir).join(name)).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// A folder moves back onto an empty one, which a move that was cut short leaves.
#[test]
fn a_folder_moves_back_onto_an_empty_one() {
    let mut f = Fixture::new();
    f.add_indexed("an-index", "Indexed");
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family("an-index", "Indexed"));
    std::fs::create_dir(store.dir.join("indexed")).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// The link itself moves, and what it leads to is never touched.
#[cfg(unix)]
#[test]
fn the_next_call_undoes_or_finishes_an_interrupted_removal_of_a_link() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    let elsewhere = f.root.join("elsewhere");
    std::fs::rename(f.folder(&family), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, f.folder(&family)).unwrap();
    let held = entries(&elsewhere);
    let stores = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    for (store, is_back) in stores.iter().zip([true, false]) {
        let link = store.dir.join(&family.dir);
        assert!(!super::super::is_link(&link) && super::super::is_link(&stage_of(store).join(WHOLE)));
        drop(store.lock().unwrap());
        assert_eq!(super::super::is_link(&link), is_back);
        assert_no_stages(store);
        assert_eq!(entries(&elsewhere), held);
    }
}

/// A move back that was cut short leaves the same link in its place. Anything else there stays.
#[cfg(unix)]
#[test]
fn a_link_moves_back_over_nothing_but_itself() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    let elsewhere = f.root.join("elsewhere");
    std::fs::rename(f.folder(&family), &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, f.folder(&family)).unwrap();
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let link = store.dir.join(&family.dir);
    std::fs::create_dir(&link).unwrap();
    drop(store.lock().unwrap());
    assert!(!super::super::is_link(&link) && link.is_dir());
    assert!(super::super::is_link(&stage_of(&store).join(WHOLE)));

    std::fs::remove_dir(&link).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(std::fs::read_link(&link).unwrap(), elsewhere);
    assert_no_stages(&store);
}

/// The record outlives files that can't be deleted yet, so the next call tries again.
#[cfg(unix)]
#[test]
fn files_that_cant_be_deleted_yet_are_deleted_by_a_later_call() {
    use std::os::unix::fs::PermissionsExt;
    let mut f = Fixture::new();
    f.add_indexed("an-index", "Indexed");
    let [_, store] = interrupted(&f.root, &mut f.store, |store| store.remove_family("an-index", "Indexed"));
    // With a link in the place of `.staging/` the files can't move there.
    let _ = std::fs::remove_dir_all(store.dir.join(STAGING));
    std::os::unix::fs::symlink(&f.root, store.dir.join(STAGING)).unwrap();
    let folder = stage_of(&store).join(WHOLE);
    let mode = |mode| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    if std::fs::write(folder.join("probe"), b"").is_ok() {
        // The superuser writes everywhere.
        std::fs::remove_file(folder.join("probe")).unwrap();
        mode(0o700);
        return;
    }
    drop(store.lock().unwrap());
    assert_eq!(entries(&folder), ["Indexed.ttf"]);
    mode(0o700);
    drop(store.lock().unwrap());
    assert_eq!(entries(&store.dir.join(REMOVING)), [""; 0]);
}

#[test]
fn an_interrupted_removal_waits_for_a_manifest_that_can_be_read() {
    let mut f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 600)]);
    let stores = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    for store in &stores {
        let (manifest, aside) = (store.dir.join(MANIFEST), store.dir.join("aside"));
        std::fs::rename(&manifest, &aside).unwrap();
        for unreadable in [None, Some("{")] {
            if let Some(text) = unreadable {
                std::fs::write(&manifest, text).unwrap();
            }
            drop(store.lock().unwrap());
            assert_eq!(entries(&store.dir.join(REMOVING)).len(), 1, "{unreadable:?}");
        }
        std::fs::rename(&aside, &manifest).unwrap();
        drop(store.lock().unwrap());
        assert_eq!(store.verify(), []);
        assert_no_stages(store);
    }
}

/// Installs My Sans, which the system has too, and makes it available: the ledger refers to the
/// system's files.
fn install_with_system_fonts(f: &Fixture) -> InstalledFamily {
    let styles = [font("My Sans", "Regular", 600), font("My Sans", "Bold", 500)];
    let family = f.install(&styles.each_ref().map(Vec::as_slice));
    let system = f.root.join("system/usr/share/fonts");
    std::fs::create_dir_all(&system).unwrap();
    for (i, bytes) in styles.iter().enumerate() {
        std::fs::write(system.join(format!("MySans-{i}.ttf")), bytes).unwrap();
    }
    assert_eq!(f.store.make_available(SOURCE, "My Sans").unwrap(), Vec::<PathBuf>::new(), "the system has the fonts");
    family
}

fn ledger(store: &FontStore) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(store.dir.join(super::super::super::os_fonts::LEDGER)).unwrap()).unwrap()
}

#[test]
fn the_ledger_does_not_list_a_file_again_that_a_later_call_removed() {
    let f = Fixture::new();
    let family = install_with_system_fonts(&f);
    let [store, _] = interrupted(&f.root, &mut f.agent(), |agent| agent.remove_family(SOURCE, "My Sans"));
    let folder = store.dir.join(&family.dir);
    let (first, second) = (&family.files[0].name, &family.files[1].name);
    for name in [first, second] {
        std::fs::write(folder.join(name), b"mine").unwrap();
    }
    store.remove_files(SOURCE, "My Sans", std::slice::from_ref(first)).unwrap();
    std::fs::remove_file(folder.join(second)).unwrap();
    drop(store.lock().unwrap());
    let listed = ledger(&store)["families"][0]["files"].as_array().unwrap().iter().map(|f| f["store_file"].clone()).collect::<Vec<_>>();
    assert_eq!(listed, [second.as_str()]);
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

#[test]
fn an_undone_removal_by_an_agent_lists_the_system_fonts_again() {
    let f = Fixture::new();
    let family = install_with_system_fonts(&f);
    let before = ledger(&f.store);
    // A folder in the place of a file stays, so the removal takes out no file at all.
    for name in names(&family) {
        let file = f.folder(&family).join(name);
        std::fs::remove_file(&file).unwrap();
        std::fs::create_dir(&file).unwrap();
    }
    let [unsaved, saved] = interrupted(&f.root, &mut f.agent(), |agent| agent.remove_family(SOURCE, "My Sans"));
    for (store, after) in [(&unsaved, &before), (&saved, &ledger(&f.store))] {
        assert_eq!(ledger(store)["families"], serde_json::json!([]));
        drop(store.lock().unwrap());
        assert_eq!(&ledger(store), after);
        assert_no_stages(store);
    }
}
