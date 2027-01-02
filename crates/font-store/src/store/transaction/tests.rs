use super::super::folder::go_on;
use super::*;

/// A folder deleted when dropped.
struct Root(PathBuf);

impl Drop for Root {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A folder that can't be opened now can still hold the font that an install moved out.
#[cfg(unix)]
#[test]
fn a_temporary_folder_that_cannot_be_opened_is_not_swept() {
    use std::os::unix::fs::PermissionsExt;
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-unopened-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let stage = Stage::new(&root.0).unwrap();
    let (path, name) = (root.0.join(STAGING), Path::new(stage.dir.file_name().unwrap()));
    let staging = open_or_create_folder(&path).unwrap();
    assert!(!is_waiting(&staging, name), "it has no record");
    let set_mode = |mode| std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o000);
    if std::fs::metadata(&stage.dir).is_ok() {
        set_mode(0o755);
        eprintln!("SKIPPED: file modes do not limit root");
        return;
    }
    let is_kept = is_waiting(&staging, name);
    set_mode(0o755);
    assert!(is_kept);
    assert!(!is_waiting(&staging, Path::new("1-1")), "it is gone");
}

/// The record of a failed removal can't be deleted or looked at, so a file beside its folder says that the files stay.
/// Nothing does where the record goes.
#[cfg(unix)]
#[test]
fn a_failed_removal_whose_record_cannot_be_reached_is_marked() {
    use std::os::unix::fs::PermissionsExt;
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-unreached-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    for is_reached in [true, false] {
        let stage = Stage::in_dir(&root.0).unwrap();
        let record = stage.dir.join(".removal.json");
        std::fs::write(&record, b"{}").unwrap();
        let opened = open_stage(&stage.dir).unwrap();
        let set_mode = |mode| std::fs::set_permissions(&stage.dir, std::fs::Permissions::from_mode(mode)).unwrap();
        if !is_reached {
            set_mode(0o000);
            if std::fs::metadata(&record).is_ok() {
                set_mode(0o700);
                eprintln!("SKIPPED: file modes do not limit root");
                return;
            }
        }
        forget_failed(&opened, &stage.dir);
        set_mode(0o700);
        assert_eq!((record.exists(), stage.dir.with_extension("kept").exists()), (!is_reached, !is_reached));
    }
}

/// A new font can't move to the temporary folder, where a folder has its name.
#[test]
fn a_new_font_that_cannot_move_out_is_deleted_only_while_it_is_the_stores() {
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-transaction-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let family = root.0.join("family");
    std::fs::create_dir_all(&family).unwrap();
    let stage = Stage::new(&root.0).unwrap();
    let staged = ["A.ttf", "B.ttf"].map(|name| stage.write(name, b"new").unwrap());
    let mut commit = Commit::apply(Folder::ByPath(family.clone()), &stage, &staged, &go_on).unwrap();
    commit.note_new_files();
    for name in ["A.ttf.new", "B.ttf.new"] {
        std::fs::create_dir(stage.dir.join(name)).unwrap();
        std::fs::write(stage.dir.join(name).join("in the way"), b"").unwrap();
    }

    assert_eq!(commit.take_new_out(&commit.moved[0], &|| {}, &|| {}), None);
    assert!(!family.join("A.ttf").exists());

    // Another program replaces the font after the move failed.
    let theirs = family.join("B.ttf");
    let replace = || {
        std::fs::remove_file(&theirs).unwrap();
        std::fs::write(&theirs, b"mine").unwrap();
    };
    assert_eq!(commit.take_new_out(&commit.moved[1], &|| {}, &replace), None);
    assert_eq!(std::fs::read(&theirs).unwrap(), b"mine");
}

/// The record of an install that replaces its second font says when each of its fonts was written, also of the first one,
/// which is in the folder by then.
#[test]
fn the_record_of_an_install_says_when_its_fonts_were_written() {
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-written-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let family = root.0.join("family");
    std::fs::create_dir_all(&family).unwrap();
    std::fs::write(family.join("B.ttf"), b"old").unwrap();
    let stage = Stage::new(&root.0).unwrap();
    let staged = ["A.ttf", "B.ttf", "C.ttf"].map(|name| stage.write(name, b"new").unwrap());
    for (file, day) in staged.iter().zip(1..) {
        let written = SystemTime::UNIX_EPOCH + Duration::from_secs(day * 86_400);
        std::fs::File::options().write(true).open(&file.path).unwrap().set_modified(written).unwrap();
    }
    let _commit = Commit::apply(Folder::ByPath(family), &stage, &staged, &go_on).unwrap();
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(stage.dir.join(".install.json")).unwrap()).unwrap();
    let days = [0, 1, 2].map(|i| record["files"][i]["written"]["secs_since_epoch"].as_u64().map(|secs| secs / 86_400));
    assert_eq!(days, [Some(1), Some(2), Some(3)]);
}

/// Copies the folder `from` with what is in it and when that was written.
fn copy_folder(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let copy = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_folder(&entry.path(), &copy);
        } else {
            std::fs::copy(entry.path(), &copy).unwrap();
            let written = entry.metadata().unwrap().modified().unwrap();
            std::fs::File::options().write(true).open(copy).unwrap().set_modified(written).unwrap();
        }
    }
}

/// A font that replaced nothing moves out only with a record that names it. Without one it is deleted where it is.
#[test]
fn a_failed_install_records_its_fonts_before_it_takes_them_out() {
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-recorded-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let family = root.0.join("family");
    std::fs::create_dir_all(&family).unwrap();
    let stage = Stage::new(&root.0).unwrap();
    let staged = ["A.ttf", "B.ttf"].map(|name| stage.write(name, b"new").unwrap());
    let mut commit = Commit::apply(Folder::ByPath(family.clone()), &stage, &staged, &go_on).unwrap();
    let record = stage.dir.join(".install.json");
    assert!(!record.exists(), "nothing was replaced");
    assert_eq!(commit.take_new_out(&commit.moved[0], &|| {}, &|| {}), None);
    assert!(!family.join("A.ttf").exists());
    assert!(!stage.dir.join("A.ttf.new").exists());

    assert!(commit.put_all_back().is_none());
    assert!(!family.join("B.ttf").exists());
    let record: serde_json::Value = serde_json::from_slice(&std::fs::read(record).unwrap()).unwrap();
    let names = [&record["files"][0]["name"], &record["files"][1]["name"], &record["files"][2]["name"]];
    assert_eq!(names, [&serde_json::json!("A.ttf"), &serde_json::json!("B.ttf"), &serde_json::Value::Null]);
}

/// An install that fails and is cut short takes out another program's copy of its new font, which had replaced one. The
/// copy goes back, and the replaced font stays for the user. Both wait while a removal can't be read.
#[test]
fn a_replaced_font_is_kept_when_a_copy_of_the_new_one_has_its_place() {
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-copied-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let (running, family) = (root.0.join("running"), root.0.join("running/family"));
    std::fs::create_dir_all(&family).unwrap();
    let font = family.join("A.ttf");
    std::fs::write(&font, b"old").unwrap();
    let stage = Stage::new(&running).unwrap();
    let staged = [stage.write("A.ttf", b"new").unwrap()];
    let commit = Commit::apply(Folder::ByPath(family), &stage, &staged, &go_on).unwrap();
    let copy = || {
        std::fs::remove_file(&font).unwrap();
        std::fs::write(&font, b"new").unwrap();
        std::fs::File::options().write(true).open(&font).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
    };
    commit.take_new_out(&commit.moved[0], &copy, &|| {}).unwrap();

    let store = FontStore::new(root.0.join("stopped"), crate::store::Caller::User);
    copy_folder(&running, &store.dir);
    let (font, old) = (store.dir.join("family/A.ttf"), store.dir.join(STAGING).join(stage.dir.file_name().unwrap()).join("A.ttf.old"));
    let removal = store.dir.join(REMOVING).join(stage.dir.file_name().unwrap());
    std::fs::create_dir_all(&removal).unwrap();
    std::fs::write(removal.join(".removal.json"), b"damaged").unwrap();
    std::fs::write(removal.join("Other.ttf"), b"font").unwrap();
    for _ in 0..2 {
        drop(store.lock().unwrap());
        assert!(!font.exists(), "the copy waits");
        assert_eq!(std::fs::read(old.with_extension("new")).unwrap(), b"new");
        assert_eq!(std::fs::read(&old).unwrap(), b"old");
    }
    std::fs::remove_dir_all(&removal).unwrap();
    for _ in 0..2 {
        drop(store.lock().unwrap());
        assert_eq!(std::fs::read(&font).unwrap(), b"new");
        assert_eq!(std::fs::metadata(&font).unwrap().modified().unwrap(), SystemTime::UNIX_EPOCH, "it is the copy");
        assert_eq!(std::fs::read(&old).unwrap(), b"old");
    }
    let staging = open_or_create_folder(&store.dir.join(STAGING)).unwrap();
    assert!(is_waiting(&staging, Path::new(stage.dir.file_name().unwrap())), "the sweep passes over it");
}

/// Another program puts its font in the place of a new one right before that one is taken out again, and the process ends
/// then. Its font goes back, also one with the same bytes, or stays for the user when something else has the place by now.
#[test]
fn a_font_of_another_program_that_went_out_with_a_failed_install_is_not_lost() {
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-theirs-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let (running, family) = (root.0.join("running"), root.0.join("running/family"));
    std::fs::create_dir_all(&family).unwrap();
    let stage = Stage::new(&running).unwrap();
    let staged = ["A.ttf", "B.ttf", "C.ttf"].map(|name| stage.write(name, b"new").unwrap());
    let mut commit = Commit::apply(Folder::ByPath(family.clone()), &stage, &staged, &go_on).unwrap();
    commit.note_new_files();
    let (theirs, same) = (family.join("A.ttf"), family.join("C.ttf"));
    let copy = || {
        std::fs::remove_file(&same).unwrap();
        std::fs::write(&same, b"new").unwrap();
        std::fs::File::options().write(true).open(&same).unwrap().set_modified(SystemTime::UNIX_EPOCH).unwrap();
    };
    commit.take_new_out(&commit.moved[2], &copy, &|| {}).unwrap();
    let replace = || {
        std::fs::remove_file(&theirs).unwrap();
        std::fs::write(&theirs, b"mine").unwrap();
    };
    let taken = commit.take_new_out(&commit.moved[0], &replace, &|| {}).unwrap();
    assert_eq!(std::fs::read(taken).unwrap(), b"mine");
    commit.take_new_out(&commit.moved[1], &|| {}, &|| {}).unwrap();

    for place in [None, Some("other")] {
        let store = FontStore::new(root.0.join(place.unwrap_or("free")), crate::store::Caller::User);
        copy_folder(&running, &store.dir);
        let first = store.dir.join("family/A.ttf");
        if let Some(other) = place {
            std::fs::write(&first, other).unwrap();
        }
        let (path, name) = (store.dir.join(STAGING), Path::new(stage.dir.file_name().unwrap()));
        for _ in 0..2 {
            drop(store.lock().unwrap());
            assert_eq!(std::fs::read_to_string(&first).unwrap(), place.unwrap_or("mine"));
            assert!(!store.dir.join("family/B.ttf").exists(), "the new font does not go back");
            assert_eq!(std::fs::read(store.dir.join("family/C.ttf")).unwrap(), b"new");
            let staging = open_or_create_folder(&path).unwrap();
            assert_eq!(is_waiting(&staging, name), place.is_some(), "{place:?}");
        }
        if place.is_some() {
            assert_eq!(std::fs::read(path.join(name).join("A.ttf.new.kept")).unwrap(), b"mine");
        }
    }
}

/// Another program's font goes back to the family, but its name in the temporary folder can't be deleted. The catalog is
/// told once that the fonts changed, not by each later call.
#[cfg(unix)]
#[test]
fn a_font_that_went_back_counts_when_its_staged_name_stays() {
    use std::os::unix::fs::PermissionsExt;
    let root = Root(std::env::temp_dir().join(format!("craft-font-store-both-names-{}", std::process::id())));
    let _ = std::fs::remove_dir_all(&root.0);
    let family = root.0.join("running/family");
    std::fs::create_dir_all(&family).unwrap();
    let stage = Stage::new(&root.0.join("running")).unwrap();
    let staged = [stage.write("A.ttf", b"new").unwrap()];
    let mut commit = Commit::apply(Folder::ByPath(family.clone()), &stage, &staged, &go_on).unwrap();
    commit.note_new_files();
    let replace = || {
        std::fs::remove_file(family.join("A.ttf")).unwrap();
        std::fs::write(family.join("A.ttf"), b"mine").unwrap();
    };
    commit.take_new_out(&commit.moved[0], &replace, &|| {}).unwrap();

    let store = FontStore::new(root.0.join("stopped"), crate::store::Caller::User);
    copy_folder(&root.0.join("running"), &store.dir);
    let stopped = store.dir.join(STAGING).join(stage.dir.file_name().unwrap());
    let set_mode = |mode| std::fs::set_permissions(&stopped, std::fs::Permissions::from_mode(mode)).unwrap();
    set_mode(0o500);
    if std::fs::write(stopped.join("probe"), b"").is_ok() {
        eprintln!("SKIPPED: file modes do not limit root");
        return;
    }
    let changed = [(); 2].map(|()| store.lock().unwrap().settled.changed);
    let is_staged = stopped.join("A.ttf.new").exists();
    set_mode(0o700);
    assert_eq!((changed, is_staged), ([true, false], true));
    assert_eq!(std::fs::read(store.dir.join("family/A.ttf")).unwrap(), b"mine");
    drop(store.lock().unwrap());
    assert!(!stopped.join("A.ttf.new").exists());
    assert_eq!(std::fs::read(store.dir.join("family/A.ttf")).unwrap(), b"mine");
}
