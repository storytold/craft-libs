//! Tests for the portable install.

use super::*;
use craft_ui::testing::trial;
use std::io::Write;

/// Validation of the installed copy is part of the transaction, while a backup still exists.
#[trial]
fn a_self_update_that_fails_validation_puts_the_previous_files_back() {
    let dir = tempfile::tempdir().unwrap();
    let staging = dir.path().join("launcher-update");
    let folder = dir.path().join("ArtCraft Launcher");
    std::fs::create_dir_all(&folder).unwrap();
    let exe = folder.join("artcraft-launcher.exe");
    std::fs::write(&exe, "old launcher").unwrap();
    let zip = archive(dir.path(), "update.zip", &[("launcher/artcraft-launcher.exe", b"new launcher"), ("launcher/README.md", b"new readme")]);
    let checked = std::cell::Cell::new(false);
    let sha256 = crate::http::sha256_file(&zip).unwrap();
    let error = unpack_over(&zip, &sha256, &staging, &folder, std::ffi::OsStr::new("artcraft-launcher.exe"), &|file| {
        if file == exe {
            assert_eq!(std::fs::read(file).unwrap(), b"new launcher");
            assert!(folder.join("README.md").is_file());
            checked.set(true);
            Err("installed launcher failed validation".into())
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert_eq!(error, "installed launcher failed validation");
    assert!(checked.get());
    assert_eq!(std::fs::read(&exe).unwrap(), b"old launcher");
    assert!(!folder.join("README.md").exists());
    assert!(!staging.exists());
}

fn archive(root: &Path, name: &str, files: &[(&str, &[u8])]) -> PathBuf {
    let path = root.join(name);
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    for (name, content) in files {
        if name.ends_with('/') {
            zip.add_directory(*name, zip::write::SimpleFileOptions::default()).unwrap();
        } else {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(content).unwrap();
        }
    }
    zip.finish().unwrap();
    path
}

/// A ZIP that isn't the checked one any more, or that another program can still write, leaves the
/// installed copy as it was.
#[trial]
fn a_portable_zip_changed_after_its_check_is_not_installed() {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(&dir.path().join("launcher"));
    let apps = dir.path().join("apps");
    let app = App::by_id("photocraft").unwrap();
    let zip = archive(dir.path(), "app.zip", &[("photocraft.exe", b"first"), ("notes.txt", b"first notes")]);
    let checked = |sha256| Checked { file: zip.clone(), sha256, size: std::fs::metadata(&zip).unwrap().len() };
    let install =
        |download: &Checked, previous: Option<&Record>| install(app, download, "1.0.0", previous, &paths, Some(&apps), false, &mut |_| Ok(()));

    let first = checked(crate::http::sha256_file(&zip).unwrap());
    let record = install(&first, None).unwrap();
    let notes = apps.join("photocraft").join("notes.txt");
    assert_eq!(std::fs::read(&notes).unwrap(), b"first notes");

    archive(dir.path(), "app.zip", &[("photocraft.exe", b"first"), ("notes.txt", b"other notes")]);
    assert_eq!(install(&first, Some(&record)).unwrap_err(), crate::install::CHANGED_ERROR);
    let second = checked(crate::http::sha256_file(&zip).unwrap());
    let writer = std::fs::OpenOptions::new().write(true).open(&zip).unwrap();
    let error = install(&second, Some(&record)).unwrap_err();
    assert!(error.contains("couldn't read"), "{error}");
    drop(writer);
    assert_eq!(std::fs::read(&notes).unwrap(), b"first notes");

    install(&second, Some(&record)).unwrap();
    assert_eq!(std::fs::read(&notes).unwrap(), b"other notes");
}

#[trial]
fn stale_junction_record_cannot_remove_files_after_retargeting() {
    use std::process::Command;

    fn junction(link: &Path, target: &Path) {
        let status = Command::new("cmd.exe").args(["/C", "mklink", "/J"]).arg(link).arg(target).status().unwrap();
        assert!(status.success());
    }

    let dir = tempfile::tempdir().unwrap();
    let first = dir.path().join("first");
    let second = dir.path().join("second");
    let link = dir.path().join("Apps junction");
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    junction(&link, &first);
    let alias_root = link.join("photocraft");
    std::fs::create_dir(&alias_root).unwrap();
    std::fs::write(alias_root.join("photocraft.exe"), b"old program").unwrap();
    let record = Record {
        version: "0.5.0".into(),
        kind: PackageKind::PortableZip,
        path: alias_root.join("photocraft.exe"),
        installed_at: 0,
        files: vec![alias_root.join("photocraft.exe")],
        needs_root: false,
    };
    std::process::Command::new("cmd.exe").args(["/C", "rmdir"]).arg(&link).status().unwrap();
    junction(&link, &second);
    let foreign_root = link.join("photocraft");
    std::fs::create_dir(&foreign_root).unwrap();
    std::fs::write(foreign_root.join("photocraft.exe"), b"foreign program").unwrap();
    assert!(remove(App::by_id("photocraft").unwrap(), &record).is_err());
    assert_eq!(std::fs::read(foreign_root.join("photocraft.exe")).unwrap(), b"foreign program");
}

/// Some writers mark an empty file as deflated and store nothing for it, not even an empty DEFLATE stream.
#[trial]
fn an_empty_file_without_data_is_unpacked() {
    let dir = tempfile::tempdir().unwrap();
    let unpack = |folder: &str, crc| {
        let zip = dir.path().join(format!("{folder}.zip"));
        std::fs::write(&zip, craft_zip::deflated_entry_without_data_sample("data/empty.txt", crc)).unwrap();
        let output = dir.path().join(folder);
        std::fs::create_dir(&output).unwrap();
        extract(std::fs::File::open(&zip).unwrap(), &output)
    };
    let empty = Path::new("data").join("empty.txt");
    assert_eq!(unpack("valid", 0), Ok((vec![empty.clone()], vec![empty.clone()])));
    assert_eq!(std::fs::read(dir.path().join("valid").join(&empty)).unwrap(), b"");
    // A checksum that is not the one of no bytes.
    assert!(unpack("damaged", 1).is_err());
}

/// ZIP 9 strips a drive prefix from enclosed paths; the original name must still be rejected.
#[trial]
fn rejects_drive_prefixed_names_before_writing_files() {
    let dir = tempfile::tempdir().unwrap();
    let zip = archive(dir.path(), "drive.zip", &[("c:escape.exe", b"bad".as_slice())]);
    let output = dir.path().join("output");
    std::fs::create_dir(&output).unwrap();
    assert!(extract(std::fs::File::open(&zip).unwrap(), &output).is_err());
    assert_eq!(std::fs::read_dir(&output).unwrap().count(), 0);
}

#[trial]
fn rejects_traversal_and_case_collisions() {
    let dir = tempfile::tempdir().unwrap();
    for (name, files) in [
        ("traversal.zip", vec![("../escape.exe", b"bad".as_slice())]),
        ("colon.zip", vec![("data:stream", b"bad".as_slice())]),
        ("duplicate.zip", vec![("PhotoCraft.exe", b"one".as_slice()), ("photocraft.exe", b"two".as_slice())]),
    ] {
        let zip = archive(dir.path(), name, &files);
        let output = dir.path().join(name.replace('.', "-"));
        std::fs::create_dir(&output).unwrap();
        assert!(extract(std::fs::File::open(&zip).unwrap(), &output).is_err(), "{name}");
    }
    assert!(!dir.path().join("escape.exe").exists());
    assert!(validate_directory(Path::new("relative/folder")).is_err());
    assert!(validate_directory(&dir.path().join("../escape")).is_err());
}
