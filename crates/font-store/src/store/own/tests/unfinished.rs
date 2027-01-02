//! Removals whose process ended before they were through, of an app's family and an index's.

use super::super::super::{MANIFEST, REMOVING, STAGING};
#[cfg(unix)]
use super::super::super::{Manifest, WHOLE};
use super::*;

mod steps;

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
fn stage_of(store: &FontStore) -> PathBuf {
    let stages = entries(&store.dir.join(REMOVING));
    assert_eq!(stages.len(), 1);
    store.dir.join(REMOVING).join(&stages[0])
}

/// What a removal takes out of an index's family.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Out {
    File,
    Folder,
    #[cfg(unix)]
    Link,
}

/// What became of the family's place after the removal stopped.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    AsItWas,
    /// The folder above the family's is gone.
    FolderAboveGone,
    /// Something else is there.
    Taken,
    /// The folder above the family's is a link to the temporary folder.
    LeadsToTheStage,
}

/// The family's folder has the name that a whole folder gets in the temporary folder, so that both are
/// one path when the folder above it leads there.
#[test]
fn a_removal_that_stopped_is_undone_whatever_became_of_its_place() {
    let outs = [
        Out::File,
        Out::Folder,
        #[cfg(unix)]
        Out::Link,
    ];
    for out in outs {
        for place in [Place::AsItWas, Place::FolderAboveGone, Place::Taken, Place::LeadsToTheStage] {
            let case = format!("{out:?}, {place:?}");
            let mut f = Fixture::new();
            let (file, bytes) = f.add_indexed("an-index", "Indexed");
            let mut manifest = f.store.read_manifest();
            manifest.families[0].dir = "source/removed".into();
            f.store.write_manifest(&manifest).unwrap();
            let folder = f.store.dir.join("source/removed");
            std::fs::create_dir(f.store.dir.join("source")).unwrap();
            std::fs::rename(file.parent().unwrap(), &folder).unwrap();
            #[cfg(unix)]
            if out == Out::Link {
                std::fs::rename(&folder, f.root.join("elsewhere")).unwrap();
                std::os::unix::fs::symlink(f.root.join("elsewhere"), &folder).unwrap();
            }
            let [store, _] = interrupted(&f.root, &mut f.store, |store| match out {
                Out::File => store.remove_files("an-index", "Indexed", &["Indexed.ttf".to_owned()]),
                _ => store.remove_family("an-index", "Indexed"),
            });

            let (stage, above) = (stage_of(&store), store.dir.join("source"));
            let (folder, file) = (above.join("removed"), above.join("removed/Indexed.ttf"));
            let staged = entries(&stage);
            assert_eq!(staged.len(), 2, "{case}: the record and what was taken out");
            match place {
                Place::AsItWas => {}
                Place::FolderAboveGone => std::fs::remove_dir_all(&above).unwrap(),
                Place::Taken => {
                    std::fs::create_dir_all(&folder).unwrap();
                    std::fs::write(&file, b"mine").unwrap();
                }
                Place::LeadsToTheStage => {
                    std::fs::remove_dir_all(&above).unwrap();
                    #[cfg(unix)]
                    std::os::unix::fs::symlink(&stage, &above).unwrap();
                    // Not every Windows account may make a link.
                    #[cfg(windows)]
                    if let Err(e) = std::os::windows::fs::symlink_dir(&stage, &above) {
                        eprintln!("SKIPPED: this account cannot make a link to a folder: {e}");
                        continue;
                    }
                }
            }
            drop(store.lock().unwrap());
            if matches!(place, Place::Taken | Place::LeadsToTheStage) {
                assert_eq!(entries(&stage), staged, "{case}: nothing moves or goes");
                if place == Place::Taken {
                    assert_eq!(std::fs::read(&file).unwrap(), b"mine", "{case}");
                    std::fs::remove_dir_all(&folder).unwrap();
                } else {
                    // On Windows a link to a folder is deleted as a folder is.
                    std::fs::remove_file(&above).or_else(|_| std::fs::remove_dir(&above)).unwrap();
                }
                drop(store.lock().unwrap());
            }
            assert_eq!(std::fs::read(&file).ok().map(|back| sha256_hex(&back)), Some(sha256_hex(&bytes)), "{case}");
            #[cfg(unix)]
            assert_eq!(super::super::is_link(&folder), out == Out::Link, "{case}");
            assert_eq!(store.verify(), [], "{case}");
            assert_no_stages(&store);
        }
    }
}

/// A removal that stopped before its record was whole had taken nothing out yet. A folder with
/// something else in it stays.
#[test]
fn a_removal_that_stopped_before_its_record_was_whole_leaves_no_folder() {
    let f = Fixture::new();
    f.add_indexed("an-index", "Indexed");
    let removing = f.store.dir.join(REMOVING);
    let stages: [(&str, &[&str]); 4] = [("1-1", &[]), ("1-2", &[".removal.json"]), ("1-3", &[".removal.json", "Kept.ttf"]), ("1-4", &["Kept.ttf"])];
    for (stage, files) in stages {
        std::fs::create_dir_all(removing.join(stage)).unwrap();
        for file in files {
            std::fs::write(removing.join(stage).join(file), b"{\"source\":").unwrap();
        }
    }
    drop(f.store.lock().unwrap());
    assert_eq!(entries(&removing), ["1-3", "1-4"]);
    assert_eq!(entries(&removing.join("1-3")), [".removal.json", "Kept.ttf"]);
    assert_eq!(f.store.verify(), []);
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

/// Sets the permissions of the folder at `path`.
#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
}

/// Whether this user can write in the folder at `path` whatever its permissions are, as the superuser can.
#[cfg(unix)]
fn writes_anyway(path: &Path) -> bool {
    std::fs::write(path.join("probe"), b"").and_then(|()| std::fs::remove_file(path.join("probe"))).is_ok()
}

/// The record outlives files that can't be deleted yet, so the next call tries again. That is so for a
/// removal that stopped and for one that didn't, and nothing goes back into a family that was installed
/// again in the meantime.
#[cfg(unix)]
#[test]
fn files_that_cant_be_deleted_yet_are_deleted_by_a_later_call() {
    for is_interrupted in [true, false] {
        let mut f = Fixture::new();
        let (file, _) = f.add_indexed("an-index", "Indexed");
        let family = f.store.installed_family("an-index", "Indexed").unwrap();
        let inner = file.with_file_name("inner");
        std::fs::create_dir(&inner).unwrap();
        std::fs::write(inner.join("Old.ttf"), b"old").unwrap();
        let store = if is_interrupted {
            let [_, saved] = interrupted(&f.root, &mut f.store, |store| store.remove_family("an-index", "Indexed"));
            set_mode(&stage_of(&saved).join(WHOLE).join("inner"), 0o500);
            saved
        } else {
            set_mode(&inner, 0o500);
            f.store.remove_family("an-index", "Indexed").unwrap();
            FontStore::new(f.store.dir.clone(), Caller::User)
        };
        drop(store.lock().unwrap());
        // The superuser deletes the files all the same.
        let inner = entries(&store.dir.join(REMOVING)).first().map(|id| store.dir.join(REMOVING).join(id).join(WHOLE).join("inner"));
        let is_superuser = {
            let probe = f.root.join("probed");
            std::fs::create_dir(&probe).unwrap();
            set_mode(&probe, 0o500);
            writes_anyway(&probe)
        };
        assert_eq!(inner.is_some(), !is_superuser, "is_interrupted: {is_interrupted}");
        assert_eq!(entries(&store.dir.join(STAGING)), [""; 0]);
        if let Some(inner) = &inner {
            assert_eq!(entries(inner), ["Old.ttf"]);
        }

        let folder = store.dir.join("indexed");
        let mut manifest = store.read_manifest();
        assert_eq!(manifest.families, []);
        manifest.families.push(family);
        store.write_manifest(&manifest).unwrap();
        drop(store.lock().unwrap());
        assert!(!folder.exists(), "what was removed doesn't come back");

        if let Some(inner) = &inner {
            set_mode(inner, 0o700);
        }
        drop(store.lock().unwrap());
        assert_no_stages(&store);
        assert!(!folder.exists());
    }
}

/// The temporary folder itself can't be changed as the removal ends: not the record in it either.
#[cfg(unix)]
#[test]
fn what_a_removal_cant_delete_as_it_ends_is_deleted_by_a_later_call() {
    for is_link in [true, false] {
        let mut f = Fixture::new();
        let family = f.install(&[&font("My Sans", "Regular", 600)]);
        let elsewhere = f.root.join("elsewhere");
        if is_link {
            std::fs::rename(f.folder(&family), &elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, f.folder(&family)).unwrap();
        }
        let removing = f.store.dir.join(REMOVING);
        f.store.before_write = Some(Box::new({
            let removing = removing.clone();
            move |path| {
                if path.file_name().is_some_and(|name| name == MANIFEST) {
                    set_mode(&removing.join(&entries(&removing)[0]), 0o500);
                }
            }
        }));
        f.store.remove_family(SOURCE, "My Sans").unwrap();
        f.store.before_write = None;
        assert_eq!(f.store.installed(), []);
        // The family is installed again before the removed files can go, by an app that doesn't know the list of
        // saved removals: the record says so as well.
        f.store.write_manifest(&Manifest { version: 1, families: vec![family.clone()], ..Manifest::default() }).unwrap();
        drop(f.store.lock().unwrap());
        if let Some(id) = entries(&removing).first() {
            let stage = removing.join(id);
            assert!(!writes_anyway(&stage));
            let name = if is_link { WHOLE } else { family.files[0].name.as_str() };
            assert!(entries(&stage).iter().any(|left| left == name), "is_link: {is_link}");
            set_mode(&stage, 0o700);
        }
        drop(f.store.lock().unwrap());
        assert_no_stages(&f.store);
        assert!(!f.folder(&family).exists(), "is_link: {is_link}: what was removed doesn't come back");
        if is_link {
            assert_eq!(entries(&elsewhere), names(&family));
        }
    }
}

/// Whether this user can change what its permissions forbid, as the superuser can.
#[cfg(unix)]
fn is_superuser(f: &Fixture) -> bool {
    let probe = f.root.join("probed");
    std::fs::create_dir_all(&probe).unwrap();
    set_mode(&probe, 0o500);
    writes_anyway(&probe)
}

/// Removes the family `name` of `source` while its temporary folder has the permissions `stage` and the record in
/// it `record`, both from right before the manifest is saved. Returns the temporary folder.
#[cfg(unix)]
fn remove_with_modes(f: &mut Fixture, (source, name): (&str, &str), stage: u32, record: u32) -> PathBuf {
    let removing = f.store.dir.join(REMOVING);
    f.store.before_write = Some(Box::new({
        let removing = removing.clone();
        move |path| {
            if path.file_name().is_some_and(|name| name == MANIFEST) {
                let dir = removing.join(&entries(&removing)[0]);
                set_mode(&dir.join(".removal.json"), record);
                set_mode(&dir, stage);
            }
        }
    }));
    f.store.remove_family(source, name).unwrap();
    f.store.before_write = None;
    if is_superuser(f) { removing.join("gone") } else { stage_of(&f.store) }
}

/// What a saved removal couldn't delete can't list a family again, so a withdrawal doesn't look into it.
#[cfg(unix)]
#[test]
fn a_withdrawal_passes_over_a_removal_that_was_saved() {
    let mut f = Fixture::new();
    install_with_system_fonts(&f);
    f.add_indexed("an-index", "Indexed");
    let stage = remove_with_modes(&mut f, ("an-index", "Indexed"), 0o500, 0o600);
    if !is_superuser(&f) {
        set_mode(&stage, 0o000);
    }
    assert_eq!(f.store.withdraw(SOURCE, "My Sans").unwrap(), Vec::<PathBuf>::new());
    assert!(!f.store.is_available(SOURCE, "My Sans"));
    if !is_superuser(&f) {
        set_mode(&stage, 0o700);
    }
    drop(f.store.lock().unwrap());
    assert_no_stages(&f.store);
}

/// The record can't be marked as the removal ends, and nothing can be deleted. The manifest tells all the same
/// that the removal was saved, so an earlier build doesn't go back into the family that is installed again.
#[cfg(unix)]
#[test]
fn a_saved_removal_whose_record_cant_be_marked_stays_saved() {
    let mut f = Fixture::new();
    let (old_bytes, bytes) = (font("My Sans", "Regular", 500), font("My Sans", "Regular", 600));
    let old = f.install(&[&old_bytes]);
    let family = f.install(&[&bytes]);
    std::fs::write(f.folder(&family).join(&old.files[0].name), old_bytes).unwrap();
    let stage = remove_with_modes(&mut f, (SOURCE, "My Sans"), 0o500, 0o400);

    assert_eq!(f.install(&[&bytes]).files, family.files);
    drop(f.store.lock().unwrap());
    assert_eq!(entries(&f.folder(&family)), names(&family), "the earlier build doesn't come back");
    if !is_superuser(&f) {
        assert_eq!(entries(&stage).len(), 3, "the record and both files are still there");
        set_mode(&stage, 0o700);
    }
    drop(f.store.lock().unwrap());
    assert_no_stages(&f.store);
    assert_eq!(entries(&f.folder(&family)), names(&family));
    assert_eq!(f.store.verify(), []);
    // The next write leaves out the folder that is gone.
    f.store.write_manifest(&f.store.read_manifest()).unwrap();
    assert_eq!(f.store.read_manifest().removed, [""; 0]);
}

/// A removal that was saved waits for the manifest too, also when its record says that it was saved.
#[cfg(unix)]
#[test]
fn a_saved_removal_waits_for_a_manifest_that_can_be_read() {
    let mut f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 600)]);
    let stage = remove_with_modes(&mut f, (SOURCE, "My Sans"), 0o500, 0o600);
    if !is_superuser(&f) {
        assert!(std::fs::read(stage.join(".removal.json")).unwrap().ends_with(b"\n"), "the record is marked");
        set_mode(&stage, 0o700);
        let left = entries(&stage);
        assert_eq!(left.len(), 2);
        let (manifest, aside) = (f.store.dir.join(MANIFEST), f.store.dir.join("aside"));
        std::fs::rename(&manifest, &aside).unwrap();
        for unreadable in [None, Some("{")] {
            if let Some(text) = unreadable {
                std::fs::write(&manifest, text).unwrap();
            }
            drop(f.store.lock().unwrap());
            assert_eq!(entries(&stage), left, "{unreadable:?}: nothing goes");
        }
        std::fs::rename(&aside, &manifest).unwrap();
    }
    drop(f.store.lock().unwrap());
    assert_no_stages(&f.store);
    assert_eq!(f.store.installed(), []);
}

/// A new removal takes no name that the manifest still lists for a saved one, or it would count as saved before it
/// is.
#[test]
fn a_new_removal_takes_no_name_of_a_saved_one() {
    let mut f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 600)]);
    f.add_indexed("an-index", "Indexed");
    f.store.remove_family("an-index", "Indexed").unwrap();
    let saved = f.store.read_manifest().removed;
    assert_eq!(saved.len(), 1);
    let (process, number) = saved[0].split_once('-').unwrap();
    let mut manifest = f.store.read_manifest();
    // The names that this process gives next, as if an earlier process of that number had used them. Every
    // folder has to be there as the list is written, or the write leaves it out.
    let next: Vec<String> = (1..500).map(|step| format!("{process}-{}", number.parse::<u64>().unwrap() + step)).collect();
    let removing = f.store.dir.join(REMOVING);
    next.iter().for_each(|id| std::fs::create_dir_all(removing.join(id)).unwrap());
    // Half of them are of removals whose files a later call removed.
    let (removed, dropped) = next.split_at(next.len() / 2);
    manifest.removed.extend(removed.iter().cloned());
    manifest.dropped.extend(dropped.iter().map(|id| (id.clone(), ["A.ttf".to_owned()].into())));
    f.store.write_manifest(&manifest).unwrap();
    next.iter().for_each(|id| std::fs::remove_dir(removing.join(id)).unwrap());

    let [unsaved, _] = interrupted(&f.root, &mut f.store, |store| store.remove_family(SOURCE, "My Sans"));
    let stage = stage_of(&unsaved);
    assert!(!next.iter().any(|id| stage.ends_with(id)), "{}", stage.display());
    drop(unsaved.lock().unwrap());
    assert_eq!(unsaved.verify(), []);
    assert_no_stages(&unsaved);
}

/// The files are back, but neither their second names in the temporary folder nor the ledger's backup can be
/// deleted there. The record stays, so that a later call clears the folder.
#[cfg(unix)]
#[test]
fn what_an_undone_removal_cant_clear_is_cleared_by_a_later_call() {
    use super::super::super::LEDGER_BACKUP;
    // With a backup that can be emptied, only the files' second names are left.
    for (has_files, backup) in [(true, 0o600), (true, 0o400), (false, 0o400)] {
        let f = Fixture::new();
        let family = install_with_system_fonts(&f);
        let before = ledger(&f.store);
        if !has_files {
            // A folder in the place of a file stays, so the removal takes out no file at all.
            for name in names(&family) {
                let file = f.folder(&family).join(name);
                std::fs::remove_file(&file).unwrap();
                std::fs::create_dir(&file).unwrap();
            }
        }
        let [store, _] = interrupted(&f.root, &mut f.agent(), |agent| agent.remove_family(SOURCE, "My Sans"));
        let stage = stage_of(&store);
        set_mode(&stage.join(LEDGER_BACKUP), backup);
        set_mode(&stage, 0o500);
        drop(store.lock().unwrap());
        assert_eq!(entries(&store.dir.join(&family.dir)), names(&family), "has_files: {has_files}");
        assert_eq!(ledger(&store), before, "has_files: {has_files}: the family is available again");
        if !is_superuser(&f) {
            assert!(std::fs::metadata(stage.join(".removal.json")).unwrap().len() > 0, "has_files: {has_files}: the record stays");
            set_mode(&stage, 0o700);
        }
        drop(store.lock().unwrap());
        assert_eq!(ledger(&store), before, "has_files: {has_files}");
        assert_no_stages(&store);
    }
}

/// Where only the temporary folder can't be changed, the ledger's backup and the record are emptied, and a later
/// call deletes them with the folder.
#[cfg(unix)]
#[test]
fn an_emptied_backup_goes_with_its_folder() {
    let f = Fixture::new();
    install_with_system_fonts(&f);
    let before = ledger(&f.store);
    let [store, _] = interrupted(&f.root, &mut f.agent(), |agent| agent.remove_family(SOURCE, "My Sans"));
    let stage = stage_of(&store);
    // The files are gone from the temporary folder, so only the ledger is left to restore.
    for file in names(&store.read_manifest().families[0]) {
        std::fs::rename(stage.join(&file), store.dir.join(&store.read_manifest().families[0].dir).join(&file)).unwrap();
    }
    set_mode(&stage, 0o500);
    drop(store.lock().unwrap());
    assert_eq!(ledger(&store), before);
    if !is_superuser(&f) {
        let sizes: Vec<u64> = entries(&stage).iter().map(|left| std::fs::metadata(stage.join(left)).unwrap().len()).collect();
        assert_eq!(sizes, [0, 0], "the backup and the record are empty");
        set_mode(&stage, 0o700);
    }
    drop(store.lock().unwrap());
    assert_no_stages(&store);
}

/// The copy is out of the ledger then, so only this error can name it. A file in the place of the folder of the
/// temporary folders keeps it from being read, also for an administrator.
#[test]
fn a_withdrawal_that_fails_after_the_copies_went_names_those_left_in_place() {
    let f = Fixture::new();
    f.install(&[&font("My Sans", "Regular", 600)]);
    let copies = f.store.make_available(SOURCE, "My Sans").unwrap();
    assert_eq!(copies.len(), 1);
    std::fs::write(&copies[0], b"mine").unwrap();
    let removing = f.store.dir.join(REMOVING);
    if removing.exists() {
        std::fs::remove_dir(&removing).unwrap();
    }
    std::fs::write(&removing, b"").unwrap();

    match f.store.withdraw(SOURCE, "My Sans") {
        Err(Error::Io { what, .. }) => assert!(what.contains(&copies[0].display().to_string()), "{what}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(std::fs::read(&copies[0]).unwrap(), b"mine");
    std::fs::remove_file(&removing).unwrap();
    assert_eq!(f.store.withdraw(SOURCE, "My Sans").unwrap(), Vec::<PathBuf>::new());
}

/// What keeps a withdrawal from reaching the backup of the ledger.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, PartialEq)]
enum Closed {
    Removing,
    Stage,
    Record,
    Backup,
}

/// A withdrawal that can't keep an unfinished removal from listing the family again says so, and the next one
/// makes up for it.
#[cfg(unix)]
#[test]
fn a_withdrawal_that_cant_reach_the_ledgers_backup_is_an_error() {
    use super::super::super::LEDGER_BACKUP;
    for closed in [Closed::Removing, Closed::Stage, Closed::Record, Closed::Backup] {
        let f = Fixture::new();
        let family = install_with_system_fonts(&f);
        let [store, _] = interrupted(&f.root, &mut f.agent(), |agent| agent.remove_family(SOURCE, "My Sans"));
        let store = store.with_os_fonts(Fixture::os_fonts(&f.root));
        // The place of a file is taken, so the removal can't be undone yet.
        let taken = store.dir.join(&family.dir).join(&family.files[0].name);
        std::fs::write(&taken, b"mine").unwrap();
        let (removing, stage) = (store.dir.join(REMOVING), stage_of(&store));
        let (path, open) = match closed {
            Closed::Removing => (removing, 0o700),
            Closed::Stage => (stage.clone(), 0o700),
            Closed::Record => (stage.join(".removal.json"), 0o600),
            Closed::Backup => (stage.join(LEDGER_BACKUP), 0o600),
        };
        if closed == Closed::Backup {
            set_mode(&path, 0o400);
            set_mode(&stage, 0o500);
        } else {
            set_mode(&path, 0o000);
        }
        let withdrawn = store.withdraw(SOURCE, "My Sans");
        if is_superuser(&f) {
            assert_eq!(withdrawn.unwrap(), Vec::<PathBuf>::new(), "{closed:?}");
        } else {
            assert!(matches!(withdrawn, Err(Error::Io { .. })), "{closed:?}: {withdrawn:?}");
        }
        assert!(!store.is_available(SOURCE, "My Sans"), "{closed:?}: the family is withdrawn");
        if closed == Closed::Backup {
            set_mode(&stage, 0o700);
        }
        if path.exists() {
            set_mode(&path, open);
        }

        assert_eq!(store.withdraw(SOURCE, "My Sans").unwrap(), Vec::<PathBuf>::new(), "{closed:?}");
        std::fs::remove_file(&taken).unwrap();
        drop(store.lock().unwrap());
        assert_eq!(store.verify(), [], "{closed:?}");
        assert_no_stages(&store);
        assert!(!store.is_available(SOURCE, "My Sans"), "{closed:?}: it stays withdrawn");
    }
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

/// A caller can name files that nobody has, however many. The record has to stay small enough to read.
#[test]
fn names_that_the_store_doesnt_know_dont_keep_a_removal_from_being_undone() {
    let mut f = Fixture::new();
    let family = f.install(&[&font("My Sans", "Regular", 600), &font("My Sans", "Bold", 500)]);
    let unknown = "a".repeat(usize::try_from(super::super::super::MAX_MANIFEST_BYTES).unwrap());
    let files = [family.files[0].name.clone(), unknown];
    let [store, _] = interrupted(&f.root, &mut f.store, |store| store.remove_files(SOURCE, "My Sans", &files));
    assert_eq!(store.verify().len(), 1);
    drop(store.lock().unwrap());
    assert_eq!(store.verify(), []);
    assert_no_stages(&store);
}

/// A withdrawal that fails leaves the family available, so what the agent took out of the ledger is still
/// listed again.
#[test]
fn a_withdrawal_that_fails_keeps_what_goes_back_into_the_ledger() {
    let f = Fixture::new();
    let family = install_with_system_fonts(&f);
    let [store, _] = interrupted(&f.root, &mut f.agent(), |agent| agent.remove_family(SOURCE, "My Sans"));
    let mut store = store.with_os_fonts(Fixture::os_fonts(&f.root));
    let taken = store.dir.join(&family.dir).join(&family.files[0].name);
    std::fs::write(&taken, b"mine").unwrap();
    let (path, aside) = (store.dir.join(super::super::super::os_fonts::LEDGER), store.dir.join("aside"));
    store.before_write = Some(Box::new({
        let (path, aside) = (path.clone(), aside.clone());
        move |written| {
            if written == path {
                // A folder stops the ledger.
                std::fs::rename(&path, &aside).unwrap();
                std::fs::create_dir(&path).unwrap();
            }
        }
    }));
    assert!(matches!(store.withdraw(SOURCE, "My Sans"), Err(Error::Io { .. })));
    store.before_write = None;
    std::fs::remove_dir(&path).unwrap();
    std::fs::rename(&aside, &path).unwrap();
    std::fs::remove_file(&taken).unwrap();
    drop(store.lock().unwrap());
    assert_eq!(files_in_ledger(&store), names(&family));
    assert_no_stages(&store);
}

/// The system has only the first style, so the other one has a copy, which is the user's to take out. The
/// removal of the first one waits for its place, and lists again no more than it took out itself.
#[test]
fn the_ledger_does_not_list_a_style_again_that_the_user_withdrew() {
    for withdraws_family in [false, true] {
        let f = Fixture::new();
        let (regular, bold) = (font("My Sans", "Regular", 600), font("My Sans", "Bold", 500));
        let family = f.install(&[&regular, &bold]);
        let system = f.root.join("system/usr/share/fonts");
        std::fs::create_dir_all(&system).unwrap();
        std::fs::write(system.join("MySans.ttf"), &regular).unwrap();
        assert_eq!(f.store.make_available(SOURCE, "My Sans").unwrap().len(), 1);
        let sha256 = sha256_hex(&regular);
        let (first, second): (Vec<String>, Vec<String>) =
            names(&family).into_iter().partition(|name| family.files.iter().any(|f| f.name == *name && f.sha256 == sha256));
        let [store, _] = interrupted(&f.root, &mut f.agent(), |agent| agent.remove_files(SOURCE, "My Sans", &first));
        assert_eq!(files_in_ledger(&store), [second[0].as_str()]);

        let store = store.with_os_fonts(Fixture::os_fonts(&f.root));
        let taken = store.dir.join(&family.dir).join(&first[0]);
        std::fs::write(&taken, b"mine").unwrap();
        if withdraws_family {
            assert_eq!(store.withdraw(SOURCE, "My Sans").unwrap(), Vec::<PathBuf>::new());
        } else {
            store.remove_files(SOURCE, "My Sans", &second).unwrap();
        }
        assert_eq!(ledger(&store)["families"], serde_json::json!([]));
        std::fs::remove_file(&taken).unwrap();
        drop(store.lock().unwrap());
        assert_eq!(store.verify(), []);
        assert_no_stages(&store);
        assert_eq!(store.is_available(SOURCE, "My Sans"), !withdraws_family);
        if !withdraws_family {
            assert_eq!(files_in_ledger(&store), [first[0].as_str()]);
        }
    }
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
