//! Writing the report file.

// lightcraft: crates/ui-egui/src/bug_report.rs (`write_new_report`)

use std::io;
use std::path::{Path, PathBuf};

use craft_atomic::{NewFilePermissions, WriteOptions};

/// Files with the same name before [`write_new`] gives up.
const MOST: usize = 999;

/// The name of a report file without its extension: `VectorCraft report 2026-12-30 14-03`.
pub fn file_stem(app: &str, when: &str) -> String {
    let name = format!("{app} report {when}");
    name.chars().map(|c| if refused(c) { '-' } else { c }).collect()
}

/// Characters that a file name cannot have on every system.
fn refused(c: char) -> bool {
    c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
}

/// Writes a new file `<stem>.<extension>` into `folder`, or `<stem> 2.<extension>` and so on when the name is taken, and
/// returns its path. A symbolic link counts as a taken name. The file is created with private permissions.
/// A name that is empty or has a folder separator is an error.
pub fn write_new(folder: &Path, stem: &str, extension: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    if stem.is_empty() || extension.is_empty() || stem.contains(refused) || extension.contains(refused) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "not a name for a report file"));
    }
    let options = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
    for n in 1..=MOST {
        let name = if n == 1 { format!("{stem}.{extension}") } else { format!("{stem} {n}.{extension}") };
        let path = folder.join(name);
        match options.write_new_no_follow(&path, bytes) {
            Ok(()) => return Ok(path),
            // The whole file is there. Only its folder could not be written to the disk at once.
            Err(e) if craft_atomic::written_but_not_flushed(&e) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "every name for the report file is taken"))
}

#[cfg(test)]
mod tests {
    use super::{MOST, file_stem, io, write_new};

    #[cfg(unix)]
    #[test]
    fn a_dangling_link_takes_a_name() {
        let folder = tempfile::tempdir().unwrap();
        let link = folder.path().join("report.txt");
        let target = folder.path().join("missing.txt");
        std::os::unix::fs::symlink(&target, &link).unwrap();

        let report = write_new(folder.path(), "report", "txt", b"report").unwrap();
        assert_eq!(report, folder.path().join("report 2.txt"));
        assert_eq!(std::fs::read_link(link).unwrap(), target);
        assert!(!target.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_report_is_created_with_private_permissions() {
        use std::os::unix::fs::PermissionsExt as _;

        let folder = tempfile::tempdir().unwrap();
        let ordinary = folder.path().join("ordinary.txt");
        std::fs::write(&ordinary, b"ordinary").unwrap();
        let report = write_new(folder.path(), "report", "txt", b"report").unwrap();
        let mode = |path: &std::path::Path| path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&report), mode(&ordinary) & 0o600);
    }

    #[test]
    fn a_report_never_replaces_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let stem = file_stem("VectorCraft", "2026-12-30 14:03");
        let first = write_new(folder.path(), &stem, "txt", b"one").unwrap();
        let second = write_new(folder.path(), &stem, "txt", b"two").unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&first).unwrap(), b"one");
        assert_eq!(std::fs::read(&second).unwrap(), b"two");
        assert_eq!(first.parent(), Some(folder.path()), "a sign in the date starts no folder");
        assert!(write_new(&folder.path().join("missing"), &stem, "txt", b"x").is_err());
        for (stem, extension) in [("../report", "txt"), ("report", "x/y"), ("", "txt")] {
            let error = write_new(folder.path(), stem, extension, b"x").unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{stem}.{extension}");
        }
    }

    #[test]
    fn every_taken_name_leaves_all_the_files_in_place() {
        let folder = tempfile::tempdir().unwrap();
        let names = std::iter::once("report.txt".to_owned()).chain((2..=MOST).map(|n| format!("report {n}.txt")));
        let paths: Vec<_> = names.map(|name| folder.path().join(name)).collect();
        for (n, path) in paths.iter().enumerate() {
            std::fs::write(path, n.to_string()).unwrap();
        }
        let error = write_new(folder.path(), "report", "txt", b"new report").unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read_dir(folder.path()).unwrap().count(), paths.len());
        for (n, path) in paths.iter().enumerate() {
            assert_eq!(std::fs::read_to_string(path).unwrap(), n.to_string());
        }
    }
}
