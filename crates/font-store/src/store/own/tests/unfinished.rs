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

/// An index's family goes out as its whole folder. Only the files that a later call removed are taken
/// out of it: other files stay, and so does a folder with a removed file's name.
#[test]
fn a_file_that_a_later_call_removed_is_not_in_the_folder_that_comes_back() {
    let mut f = Fixture::new();
    let (file, _) = f.add_indexed("an-index", "Indexed");
    let folder = file.parent().unwrap();
    let mut manifest = f.store.read_manifest();
    let files = &mut manifest.families[0].files;
    let bytes = font("Indexed", "Bold", 700);
    for name in ["Bold.ttf", "Folder.ttf"] {
        let (path, size, sha256) = (format!("indexed/{name}"), bytes.len() as u64, sha256_hex(&bytes));
        files.push(InstalledFile { name: name.into(), path, size, sha256, ..files[0].clone() });
    }
    f.store.write_manifest(&manifest).unwrap();
    std::fs::write(folder.join("Bold.ttf"), &bytes).unwrap();
    std::fs::create_dir(folder.join("Folder.ttf")).unwrap();
    std::fs::write(folder.join("notes.txt"), b"mine").unwrap();

    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family("an-index", "Indexed"));
    let folder = store.dir.join("indexed");
    // The place is taken, so the folder can't go back before the files are removed.
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("other.txt"), b"mine").unwrap();
    store.remove_files("an-index", "Indexed", &["Indexed.ttf".to_owned(), "Folder.ttf".to_owned()]).unwrap();
    std::fs::remove_dir_all(&folder).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(entries(&folder), ["Bold.ttf", "Folder.ttf", "notes.txt"]);
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// An earlier build has another name than the listed file, and goes with it.
#[test]
fn an_earlier_build_of_a_style_that_a_later_call_removed_does_not_come_back() {
    let mut f = Fixture::new();
    let old_bytes = font("My Sans", "Regular", 500);
    let old = f.install(&[&old_bytes]).files.remove(0).name;
    let family = f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
    std::fs::write(f.folder(&family).join(&old), old_bytes).unwrap();
    let (regular, bold): (Vec<String>, Vec<String>) = names(&family).into_iter().partition(|name| same_face(name, &old));
    assert_eq!((regular.len(), bold.len()), (1, 1));
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let folder = store.dir.join(&family.dir);
    for name in [&old, &regular[0], &bold[0]] {
        std::fs::write(folder.join(name), b"mine").unwrap();
    }
    store.remove_files(SOURCE, "My Sans", &regular).unwrap();
    for name in [&old, &bold[0]] {
        std::fs::remove_file(folder.join(name)).unwrap();
    }
    drop(store.lock().unwrap());
    assert_eq!(entries(&folder), bold);
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// The folder of an app's family is held, and the one of an index's is found by its path.
#[test]
fn files_go_back_into_a_family_folder_that_is_gone() {
    let mut f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
    f.add_indexed("an-index", "Indexed");
    for (source, name) in [(SOURCE, "My Sans"), ("an-index", "Indexed")] {
        let family = f.store.installed_family(source, name).unwrap();
        let [store, _] = interrupted(&f.root.join(name), &mut f.store, |store| store.remove_files(source, name, &names(&family)));
        let folder = store.dir.join(&family.dir);
        std::fs::remove_dir(&folder).unwrap();
        drop(store.lock().unwrap());
        assert_eq!(entries(&folder), names(&family));
        assert_eq!(store.verify(), []);
        assert_no_stages(&store);
    }
}

/// A link that leads to the file in the temporary folder is not a second name for it, and neither is
/// that file's own name in a folder that is a link to the temporary one.
#[cfg(unix)]
#[test]
fn a_link_to_a_file_in_the_temporary_folder_does_not_delete_it() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let name = &family.files[0].name;
    let (staged, link) = (stage_of(&store).join(name), store.dir.join(&family.dir).join(name));
    std::os::unix::fs::symlink(&staged, &link).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(sha256_hex(&std::fs::read(&staged).unwrap()), family.files[0].sha256);
    assert_eq!(std::fs::read_link(&link).unwrap(), staged);

    let (_, bytes) = f.add_indexed("an-index", "Indexed");
    let removed = ["Indexed.ttf".to_owned()];
    let [store, _] = interrupted(&f.root.join("index"), &mut f.store, |store| store.remove_files("an-index", "Indexed", &removed));
    let (stage, folder) = (stage_of(&store), store.dir.join("indexed"));
    std::fs::remove_dir(&folder).unwrap();
    std::os::unix::fs::symlink(&stage, &folder).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(std::fs::read(stage.join("Indexed.ttf")).unwrap(), bytes);
}

/// In a folder that is a link to the temporary one, a file's name is the staged name itself, also when
/// the file has another name elsewhere or is a link.
#[cfg(unix)]
#[test]
fn a_family_folder_that_leads_to_the_temporary_one_deletes_nothing_there() {
    for is_link in [false, true] {
        let mut f = Fixture::new();
        let (file, bytes) = f.add_indexed("an-index", "Indexed");
        let elsewhere = f.root.join("elsewhere.ttf");
        if is_link {
            std::fs::rename(&file, &elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
        }
        let removed = ["Indexed.ttf".to_owned()];
        let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_files("an-index", "Indexed", &removed));
        let (stage, folder) = (stage_of(&store), store.dir.join("indexed"));
        let staged = stage.join("Indexed.ttf");
        assert_eq!(super::super::is_link(&staged), is_link);
        if !is_link {
            std::fs::hard_link(&staged, &elsewhere).unwrap();
        }
        std::fs::remove_dir(&folder).unwrap();
        std::os::unix::fs::symlink(&stage, &folder).unwrap();
        drop(store.lock().unwrap());
        assert_eq!(std::fs::read(&staged).ok(), Some(bytes), "is_link: {is_link}");

        std::fs::remove_file(&folder).unwrap();
        drop(store.lock().unwrap());
        assert_eq!(store.verify(), []);
        assert_no_stages(&store);
    }
}

/// A failed removal keeps its files for recovery, also when its record can't be deleted.
#[cfg(unix)]
#[test]
fn a_kept_backup_whose_record_cant_be_deleted_is_left_alone() {
    use std::os::unix::fs::PermissionsExt;
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600)]);
    let name = &family.files[0].name;
    let (dir, taken) = (f.store.dir.clone(), f.folder(&family).join(name));
    let (manifest, aside) = (dir.join(MANIFEST), dir.join("aside"));
    f.store.before_write = Some(Box::new({
        let (dir, taken, manifest, aside) = (dir.clone(), taken.clone(), manifest.clone(), aside.clone());
        move |path| {
            if path == manifest {
                // Folders stop the manifest and the file on its way back.
                std::fs::rename(&manifest, &aside).unwrap();
                std::fs::create_dir(&manifest).unwrap();
                std::fs::create_dir(&taken).unwrap();
                let removing = dir.join(REMOVING);
                let stage = removing.join(&entries(&removing)[0]);
                std::fs::set_permissions(stage, std::fs::Permissions::from_mode(0o500)).unwrap();
            }
        }
    }));
    let error = f.store.remove_family(SOURCE, "My Sans").unwrap_err().to_string();
    f.store.before_write = None;
    let stage = stage_of(&f.store);
    assert!(error.contains(&stage.display().to_string()), "{error}");
    // The superuser deletes the record all the same.
    if std::fs::write(stage.join("probe"), b"").is_ok() {
        std::fs::remove_file(stage.join("probe")).unwrap();
    } else {
        let kept = entries(&stage).into_iter().filter(|kept| kept != name);
        let sizes: Vec<u64> = kept.map(|record| std::fs::metadata(stage.join(record)).unwrap().len()).collect();
        assert_eq!(sizes, [0], "the record is still there, and empty");
    }
    std::fs::set_permissions(&stage, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::remove_dir(&manifest).unwrap();
    std::fs::rename(&aside, &manifest).unwrap();
    std::fs::remove_dir(&taken).unwrap();

    drop(f.store.lock().unwrap());
    assert!(!taken.exists());
    assert_eq!(sha256_hex(&std::fs::read(stage.join(name)).unwrap()), family.files[0].sha256);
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

/// A link in the place of a file moves back too, and a new link with its target can be its second name.
#[cfg(unix)]
#[test]
fn a_link_in_the_place_of_a_file_loses_the_one_in_the_temporary_folder() {
    let mut f = Fixture::new();
    let (file, _) = f.add_indexed("an-index", "Indexed");
    let elsewhere = f.root.join("elsewhere.ttf");
    std::fs::rename(&file, &elsewhere).unwrap();
    std::os::unix::fs::symlink(&elsewhere, &file).unwrap();
    let removed = ["Indexed.ttf".to_owned()];
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_files("an-index", "Indexed", &removed));
    let link = store.dir.join("indexed/Indexed.ttf");
    assert_eq!(std::fs::read_link(stage_of(&store).join("Indexed.ttf")).unwrap(), elsewhere);
    std::os::unix::fs::symlink(&elsewhere, &link).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(std::fs::read_link(&link).unwrap(), elsewhere);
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
    assert_eq!(files_in_ledger(&store), [second.as_str()]);
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// The store files of the only family in the ledger.
fn files_in_ledger(store: &FontStore) -> Vec<serde_json::Value> {
    ledger(store)["families"][0]["files"].as_array().unwrap().iter().map(|f| f["store_file"].clone()).collect()
}

/// The same for a link in the place of the family's folder. The files that it leads to stay, and so do
/// those in a folder that took the link's place: neither are the store's.
#[cfg(unix)]
#[test]
fn a_link_comes_back_with_all_its_files_after_a_later_call_removed_one() {
    for is_link in [true, false] {
        let f = Fixture::new();
        let family = install_with_system_fonts(&f);
        let elsewhere = f.root.join("elsewhere");
        std::fs::rename(f.folder(&family), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, f.folder(&family)).unwrap();
        let held = entries(&elsewhere);
        assert_eq!(held.len(), 2);
        let [store, _] = interrupted(&f.root, &mut f.agent(), |agent| agent.remove_family(SOURCE, "My Sans"));
        let (folder, staged) = (store.dir.join(&family.dir), stage_of(&store).join(WHOLE));
        if !is_link {
            std::fs::remove_file(&staged).unwrap();
            copy_store(&elsewhere, &staged);
        }
        // The place is taken, so nothing can go back before the file is removed.
        std::fs::create_dir(&folder).unwrap();
        std::fs::write(folder.join("other.txt"), b"mine").unwrap();
        store.remove_files(SOURCE, "My Sans", std::slice::from_ref(&family.files[0].name)).unwrap();
        std::fs::remove_dir_all(&folder).unwrap();
        drop(store.lock().unwrap());
        assert_eq!(super::super::is_link(&folder), is_link);
        assert_eq!(entries(&folder), held, "is_link: {is_link}");
        assert_eq!(files_in_ledger(&store), [family.files[1].name.as_str()]);
        assert_no_stages(&store);
    }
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
