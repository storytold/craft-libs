//! Private folders on Linux and the other Unix systems without the access lists of macOS: the mode is the whole answer.

use std::io;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::Path;

/// Create the folder `dir` with mode `0700`. A volume that keeps no modes (exFAT, FAT32) gives an ordinary folder.
pub fn create_private_dir_where_kept(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(dir)
}

/// [`create_private_dir_where_kept`] for `dir` and each folder above it that does not exist yet, as
/// [`std::fs::create_dir_all`] creates them. A folder that exists keeps its mode.
pub fn create_private_dir_all_where_kept(dir: &Path) -> io::Result<()> {
    super::create_dir_all_with(dir, create_private_dir_where_kept)
}

/// Make the existing file or folder `path`, which the current user must own, private to that user: mode `0700` for a
/// folder and for a file that its owner can run, and `0600` for another file. On a volume that keeps no modes (exFAT,
/// FAT32) it stays as it is. A link is an error of kind [`io::ErrorKind::InvalidInput`].
pub fn restrict_to_owner_where_kept(path: &Path) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_symlink() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "it is a link"));
    }
    let now = meta.permissions().mode();
    let mode = if meta.is_dir() || now & 0o100 != 0 { 0o700 } else { 0o600 };
    if now & 0o777 == mode {
        return Ok(());
    }
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).or_else(|refused| {
        // A volume with FAT32 refuses this, and every volume does for a file of another user.
        let folder = if meta.is_dir() { Some(path) } else { path.parent() };
        let kept = refused.kind() != io::ErrorKind::PermissionDenied || folder.is_none_or(|folder| keeps_modes(folder).unwrap_or(true));
        if kept { Err(refused) } else { Ok(()) }
    })
}

/// Whether a new folder in `folder` gets the mode that it was created with.
fn keeps_modes(folder: &Path) -> io::Result<bool> {
    let folder = if folder.as_os_str().is_empty() { Path::new(".") } else { folder };
    let new = folder.join(format!(".mode-{}", std::process::id()));
    create_private_dir_where_kept(&new)?;
    let meta = std::fs::symlink_metadata(&new);
    let _ = std::fs::remove_dir(&new);
    Ok(meta?.permissions().mode() & 0o077 == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn open_to_others(path: &Path, mode: u32) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn new_folders_are_private_and_an_existing_one_keeps_its_mode() {
        let root = craft_testkit::temp::TempDir::new("private-new").unwrap();
        let old = root.path().join("old");
        std::fs::create_dir(&old).unwrap();
        open_to_others(&old, 0o755);
        create_private_dir_all_where_kept(&old.join("a/b")).unwrap();
        assert_eq!([mode(&old), mode(&old.join("a")), mode(&old.join("a/b"))], [0o755, 0o700, 0o700]);
        assert!(keeps_modes(&old).unwrap());
        assert_eq!(std::fs::read_dir(&old).unwrap().count(), 1, "the check leaves nothing");
    }

    #[test]
    fn what_others_could_open_becomes_private_and_a_link_is_refused() {
        let root = craft_testkit::temp::TempDir::new("private-old").unwrap();
        let [folder, file, program, link] = ["folder", "file", "program", "link"].map(|name| root.path().join(name));
        std::fs::create_dir(&folder).unwrap();
        for (path, open) in [(&file, 0o644), (&program, 0o755)] {
            std::fs::write(path, "a").unwrap();
            open_to_others(path, open);
        }
        open_to_others(&folder, 0o755);
        std::os::unix::fs::symlink(&folder, &link).unwrap();
        assert_eq!(restrict_to_owner_where_kept(&link).unwrap_err().kind(), io::ErrorKind::InvalidInput);
        assert_eq!(mode(&folder), 0o755);
        for (path, private) in [(&folder, 0o700), (&file, 0o600), (&program, 0o700)] {
            restrict_to_owner_where_kept(path).unwrap();
            assert_eq!(mode(path), private, "{}", path.display());
        }
    }
}
