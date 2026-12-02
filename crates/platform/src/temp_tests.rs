//! `craft_platform::temp`.
#![allow(clippy::unwrap_used, reason = "tests fail by panicking")]

use crate::temp::*;

#[test]
fn same_name_gets_distinct_private_folders_and_drop_removes_them() {
    let (first, second) = {
        let mut files = TempFiles::default();
        let first = files.create("craft-temp-owned-test", "preview.pdf").unwrap();
        let second = files.create("craft-temp-owned-test", "preview.pdf").unwrap();
        assert_ne!(first.parent(), second.parent(), "identical names have independent lifetimes");
        assert_eq!(first.file_name(), second.file_name());
        for path in [&first, &second] {
            assert!(is_private_dir(&std::fs::symlink_metadata(path.parent().unwrap()).unwrap()));
            std::fs::write(path, b"preview").unwrap();
        }
        (first, second)
    };
    assert!(!first.parent().unwrap().exists());
    assert!(!second.parent().unwrap().exists());
}

#[test]
fn cleanup_removes_every_owned_folder() {
    let mut files = TempFiles::default();
    let paths = [files.create("craft-temp-cleanup-test", "first.pdf").unwrap(), files.create("craft-temp-cleanup-test", "second.pdf").unwrap()];
    for path in &paths {
        std::fs::write(path, b"preview").unwrap();
    }
    files.cleanup();
    for path in &paths {
        assert!(!path.parent().unwrap().exists(), "cleanup removes every owned folder and its content");
    }
    let next = files.create("craft-temp-cleanup-test", "next.pdf").unwrap();
    assert!(next.parent().unwrap().is_dir(), "cleanup leaves the owner reusable");
}

// TempDir is mode 0700 on Unix, its files 0600, and the folder and its files are gone after drop
// unless kept.
#[test]
fn private_dir_is_owner_only_and_removed_on_drop() {
    let dir = TempDir::new("craft-temp-test").unwrap();
    let path = dir.path().to_path_buf();
    assert!(is_private_dir(&std::fs::symlink_metadata(&path).unwrap()));
    let (file_path, _file) = dir.create("a.txt").unwrap();
    assert_eq!(file_path.file_name(), Some(std::ffi::OsStr::new("a.txt")), "the created path is the plain name, as asked");
    assert_eq!(file_path.parent(), Some(path.as_path()), "the file is created inside the private folder");
    assert!(std::fs::symlink_metadata(&file_path).is_ok(), "the file exists on disk on every platform");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o700);
        assert_eq!(std::fs::metadata(&file_path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    assert!(dir.create("a.txt").is_err(), "an existing name is refused");
    assert!(dir.create("../b.txt").is_err(), "a name with a separator is refused");
    drop(dir);
    assert!(!path.exists());

    let kept = TempDir::new("craft-temp-test").unwrap().keep();
    assert!(kept.is_dir());
    std::fs::remove_dir_all(kept).unwrap();
}
