//! Private folders on Linux and the other Unix systems, by the mode alone. No function here reads or edits an access
//! list itself. A mode without bits for the group also ends what a POSIX access list allows to other users, but an NFSv4
//! access list, such as ZFS on FreeBSD keeps, can go on allowing it: the volume's `aclmode` property says what a change
//! of the mode does to the list, and `passthrough` keeps the entries of named users
//! (<https://man.freebsd.org/cgi/man.cgi?query=zfsprops&sektion=7>).

use std::io;
#[cfg(any(target_os = "linux", target_os = "android"))]
use std::os::fd::AsRawFd as _;
#[cfg(any(target_os = "linux", target_os = "android"))]
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
use std::path::Path;

#[cfg(not(any(target_os = "linux", target_os = "android")))]
use rustix::fs::AtFlags;
use rustix::fs::Mode;
#[cfg(any(target_os = "linux", target_os = "android"))]
use rustix::fs::OFlags;

/// Create the folder `dir` with mode `0700`. A volume that keeps no modes (exFAT, FAT32) gives an ordinary folder. Entries
/// that an NFSv4 access list of the folder above gives to new folders (ZFS on FreeBSD) are not looked at and can still let
/// other users in.
pub fn create_private_dir_where_kept(dir: &Path) -> io::Result<()> {
    std::fs::DirBuilder::new().mode(0o700).create(dir)
}

/// [`create_private_dir_where_kept`] for `dir` and each folder above it that does not exist yet, as
/// [`std::fs::create_dir_all`] creates them. A folder that exists keeps its mode.
pub fn create_private_dir_all_where_kept(dir: &Path) -> io::Result<()> {
    super::create_dir_all_with(dir, create_private_dir_where_kept)
}

/// Make the existing file or folder `path`, which the current user must own, private to that user by its mode: `0700` for
/// a folder and for a file that its owner can run, and `0600` for another file. On a volume that keeps no modes (exFAT,
/// FAT32) it stays as it is. A link is an error of kind [`io::ErrorKind::InvalidInput`].
///
/// Only the mode is set, and the volume decides what that does to an access list. On a volume with NFSv4 access lists an
/// entry that lets a named user in can stay, and the call still succeeds, as on ZFS on FreeBSD with the property
/// `aclmode=passthrough`.
///
/// On Linux the file or folder that was looked at is the one that changes, also when another program puts something else
/// at `path` meanwhile. The other systems follow no link that is put there.
pub fn restrict_to_owner_where_kept(path: &Path) -> io::Result<()> {
    restrict_with(path, || ())
}

/// [`restrict_to_owner_where_kept`] with `between` called after the look at `path` and before the change.
fn restrict_with(path: &Path, between: impl FnOnce()) -> io::Result<()> {
    // Holds what `path` names, and a link itself. It needs no permission to read, and does not wait for a pipe.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let held = std::fs::File::from(rustix::fs::open(path, OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?);
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let meta = held.metadata()?;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_symlink() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "it is a link"));
    }
    let now = meta.permissions().mode();
    let mode = if meta.is_dir() || now & 0o100 != 0 { 0o700 } else { 0o600 };
    if now & 0o777 == mode {
        return Ok(());
    }
    between();
    // `fchmod` refuses a file that is held in this way, and this path leads to it.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    let changed = match std::fs::set_permissions(format!("/proc/self/fd/{}", held.as_raw_fd()), std::fs::Permissions::from_mode(mode)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => change_opened(path, &meta, mode),
        changed => changed,
    };
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    let changed = rustix::fs::chmodat(rustix::fs::CWD, path, Mode::from_raw_mode(mode as _), AtFlags::SYMLINK_NOFOLLOW).map_err(io::Error::from);
    changed.or_else(|refused| {
        // A volume with FAT32 refuses this, and every volume does for a file of another user.
        let folder = if meta.is_dir() { Some(path) } else { path.parent() };
        let kept = refused.kind() != io::ErrorKind::PermissionDenied || folder.is_none_or(|folder| keeps_modes(folder).unwrap_or(true));
        if kept { Err(refused) } else { Ok(()) }
    })
}

/// Sets the mode of the file or folder that `meta` describes and `path` names, on a system without `/proc`. It has to be
/// readable. An error when `path` names another one now.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn change_opened(path: &Path, meta: &std::fs::Metadata, mode: u32) -> io::Result<()> {
    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let file = std::fs::File::from(rustix::fs::open(path, flags, Mode::empty())?);
    let now = file.metadata()?;
    if (now.dev(), now.ino()) != (meta.dev(), meta.ino()) {
        return Err(io::Error::other("another file took its place"));
    }
    file.set_permissions(std::fs::Permissions::from_mode(mode))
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

    #[test]
    fn a_link_that_takes_the_place_of_the_file_changes_nothing_else() {
        let root = craft_testkit::temp::TempDir::new("private-swap").unwrap();
        let [file, moved, other] = ["file", "moved", "other"].map(|name| root.path().join(name));
        for path in [&file, &other] {
            std::fs::write(path, "a").unwrap();
            open_to_others(path, 0o644);
        }
        let swap = || {
            std::fs::rename(&file, &moved).unwrap();
            std::os::unix::fs::symlink(&other, &file).unwrap();
        };
        let changed = restrict_with(&file, swap);
        assert_eq!(mode(&other), 0o644);
        if cfg!(any(target_os = "linux", target_os = "android")) {
            changed.unwrap();
            assert_eq!(mode(&moved), 0o600);
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn without_proc_only_the_file_that_was_looked_at_changes() {
        let root = craft_testkit::temp::TempDir::new("private-opened").unwrap();
        let [file, other] = ["file", "other"].map(|name| root.path().join(name));
        for path in [&file, &other] {
            std::fs::write(path, "a").unwrap();
            open_to_others(path, 0o644);
        }
        let meta = std::fs::symlink_metadata(&file).unwrap();
        assert!(change_opened(&other, &meta, 0o600).is_err());
        change_opened(&file, &meta, 0o600).unwrap();
        assert_eq!([mode(&file), mode(&other)], [0o600, 0o644]);
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    #[test]
    fn a_file_that_nobody_can_read_and_a_pipe_become_private() {
        let root = craft_testkit::temp::TempDir::new("private-closed").unwrap();
        let [closed, pipe] = ["closed", "pipe"].map(|name| root.path().join(name));
        std::fs::write(&closed, "a").unwrap();
        rustix::fs::mknodat(rustix::fs::CWD, &pipe, rustix::fs::FileType::Fifo, Mode::from_raw_mode(0o600), 0).unwrap();
        for path in [&closed, &pipe] {
            open_to_others(path, 0o044);
            restrict_to_owner_where_kept(path).unwrap();
            assert_eq!(mode(path), 0o600, "{}", path.display());
        }
    }
}
