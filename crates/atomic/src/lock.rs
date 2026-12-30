//! A per-destination lock that writers hold from their first check through the rename.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};

/// The lock on one destination file, taken with [`WriteLock::hold`]; dropping it unlocks.
///
/// Writers that take the lock on the same destination run one after the other, so a writer's
/// check before its rename sees what the writer before it renamed. [`crate::atomic_write_checked_locked`]
/// holds it around [`crate::atomic_write_checked`].
///
/// Limits:
/// - It is advisory: it covers writers that take this lock in the same `locks_dir`, which in
///   practice means one app's processes under one user account on one machine. It does not cover
///   other programs, other users, or other machines writing to a network share.
/// - A destination is named by the file the write replaces, found as the write finds it: links
///   followed (a dangling link names the missing file it points to), then the canonical path (for
///   a file not created yet, its canonical folder joined with its name). So a link and the file it
///   names share a lock, also before that file exists. Two spellings that differ only in case on a
///   case-insensitive volume may not, for a file not created yet.
/// - A writer names the destination when it takes the lock. If the folder moves while that writer
///   still writes into it (its check approved the new place), a writer that starts after the move
///   names the destination by the new path and takes another lock, so the two are not serialised.
/// - A thread that already holds the lock on a destination and asks for it again waits forever.
///
/// The lock files are empty, named by the SHA-256 of the canonical path, and never deleted:
/// deleting one while another writer waits on it would let a third writer lock a new file of the
/// same name.
#[derive(Debug)]
pub struct WriteLock {
    _file: File,
}

impl WriteLock {
    /// Wait until no other writer holds the lock on `path`, then hold it. `locks_dir` is the
    /// folder for the lock files, created when missing; an app passes a folder of its own.
    ///
    /// Fails when `locks_dir` cannot be created or written, when the folder that holds `path`
    /// cannot be resolved, and where the system has no file locks ([`io::ErrorKind::Unsupported`],
    /// as on `wasm32`).
    pub fn hold(locks_dir: &Path, path: &Path) -> io::Result<WriteLock> {
        std::fs::create_dir_all(locks_dir)?;
        let file = open_lock_file(&locks_dir.join(lock_name(&canonical(path)?)))?;
        file.lock()?;
        Ok(WriteLock { _file: file })
    }
}

/// Opens the lock file at `path` to write, creating it when missing and keeping what is in it.
///
/// Fails with [`io::ErrorKind::InvalidInput`] when the name holds a symbolic link (also one that leads to no file)
/// or something other than a file, so a lock is never taken on, and nothing is written to, the file a link names.
/// Links among the folders of `path` are followed. A named pipe at `path` is not waited for. A hard link is opened
/// like any file: a caller that changes its lock file asks [`is_only_name`] first.
///
/// On a system other than Windows and Unix, the name is checked before the open instead of by it.
pub fn open_lock_file(path: &Path) -> io::Result<File> {
    open_lock_file_with(OpenOptions::new().write(true), path)
}

/// [`open_lock_file`] with the access, the permissions of a new file (Unix `mode`) and the sharing (Windows
/// `share_mode`) of `options`, which must allow writing. The call sets the creation options and replaces the custom flags.
pub fn open_lock_file_with(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    let not_a_file = || std::fs::symlink_metadata(path).is_ok_and(|m| !m.is_file());
    let refused = || io::Error::new(io::ErrorKind::InvalidInput, "a link or something other than a file has the lock file's name");
    options.create(true).create_new(false).truncate(false);
    #[cfg(unix)]
    {
        use rustix::fs::OFlags;
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT: a link at the name is opened itself, and refused below.
        options.custom_flags(0x0020_0000);
    }
    #[cfg(not(any(windows, unix)))]
    if not_a_file() {
        return Err(refused());
    }
    let file = options.open(path).map_err(|e| if not_a_file() { refused() } else { e })?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(refused()) }
}

/// Opens the lock file at `path` with the access of `options` to see whether somebody holds its lock. The file is not
/// created, and what is in it is kept.
///
/// A symbolic link is followed, since an earlier version can hold a lock through one. Fails with
/// [`io::ErrorKind::NotFound`] when there is no file, and with [`io::ErrorKind::InvalidInput`] when something other
/// than a file is there. On Unix the open does not wait for a named pipe, also one put there just before it. The call
/// sets the creation options and, on Unix, replaces the custom flags.
pub fn open_existing_lock_file(options: &mut OpenOptions, path: &Path) -> io::Result<File> {
    let not_a_file = || std::fs::metadata(path).is_ok_and(|m| !m.is_file());
    let refused = || io::Error::new(io::ErrorKind::InvalidInput, "something other than a file has the lock file's name");
    // Opening a device can change something, so one that is there is not opened. The open below still does not wait, and
    // the opened file is checked, since the name can lead to something else by then.
    if not_a_file() {
        return Err(refused());
    }
    options.create(false).create_new(false).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed());
    }
    let file = options.open(path).map_err(|e| if not_a_file() { refused() } else { e })?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(refused()) }
}

/// Whether the open `file` is the regular file at `path` and has no other name (hard link), so that a change to it
/// reaches no file that another name leads to. `false` when that cannot be read. On a system other than Unix and
/// Windows, only whether regular files are at the name and open.
pub fn is_only_name(path: &Path, file: &File) -> bool {
    crate::still_at_name(path, file).is_ok()
}

/// Whether `path` leads to the open `file`, through links or not. `false` when that cannot be read. On a system other
/// than Unix and Windows, only whether regular files are at the name and open.
///
/// Where a lock file is deleted once nobody needs it, a process can lock a file that was deleted after it opened it,
/// while another one locks a new file of the same name. So whoever takes such a lock asks this after the lock is taken,
/// opens the file again when the answer is `false`, and deletes the file only while it holds the lock.
pub fn is_named_by(path: &Path, file: &File) -> bool {
    same_file(path, file).unwrap_or(false)
}

fn same_file(path: &Path, file: &File) -> io::Result<bool> {
    let (named, opened) = (std::fs::metadata(path)?, file.metadata()?);
    if !named.is_file() || !opened.is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Ok((named.dev(), named.ino()) == (opened.dev(), opened.ino()))
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // No access right is needed to read the identity.
        let named = OpenOptions::new().access_mode(0).open(path)?;
        let named = winapi_util::file::information(winapi_util::HandleRef::from_file(&named))?;
        let opened = winapi_util::file::information(winapi_util::HandleRef::from_file(file))?;
        let id = |i: &winapi_util::file::Information| (i.volume_serial_number(), i.file_index());
        Ok(crate::same_file_id(id(&named), id(&opened)))
    }
    #[cfg(not(any(unix, windows)))]
    Ok(true)
}

fn lock_name(canonical: &Path) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write;
    let mut name = String::with_capacity(64 + ".lock".len());
    for b in Sha256::digest(canonical.as_os_str().as_encoded_bytes()) {
        let _ = write!(name, "{b:02x}");
    }
    name.push_str(".lock");
    name
}

/// The canonical path of the file a write of `path` replaces ([`crate::resolve_links`]); for a
/// file not created yet, its canonical folder joined with its name, so the first write of a file
/// and every later one, through a link or not, take the same lock.
fn canonical(path: &Path) -> io::Result<PathBuf> {
    let path = &crate::resolve_links(path)?;
    if let Ok(found) = std::fs::canonicalize(path) {
        return Ok(found);
    }
    let name = path.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "the path names no file"))?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    Ok(std::fs::canonicalize(parent)?.join(name))
}
