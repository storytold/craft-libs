//! [`crate::atomic_write_checked`] on Unix: every step goes through the folder that was checked.
//!
//! The folder that holds the file is opened once. The check is called with the path that open
//! folder has, joined with the file's name, and the temporary file, the rename and the folder flush
//! all use that open folder, so none of them looks the folder's path up again. A folder replaced
//! by another one (or by a link to another one) after it is opened does not receive the file. A
//! folder that moved after it was opened is checked at its new path right before the rename.

use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use rustix::fs::{AtFlags, FileType, Mode, OFlags};

use super::{Check, permissions_error, read_only_error, rename_error, resolve_links, sync_file, temp_name, write_error};

/// See [`crate::atomic_write_checked`].
pub(crate) fn replace_checked(path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>, check: Check<'_>) -> io::Result<()> {
    // A path written as a folder (`draft.txt/`, `draft.txt/.`) is not a file path: `file_name`
    // would drop the slash and write `draft.txt`.
    // The same for the path a link at the name leads to.
    let target = resolve_links(path)?;
    for p in [path, target.as_path()] {
        let spelled = std::os::unix::ffi::OsStrExt::as_bytes(p.as_os_str());
        if spelled.ends_with(b"/") || spelled.ends_with(b"/.") || spelled == b"." {
            return Err(not_a_file_path(path));
        }
    }
    let name = target.file_name().ok_or_else(|| not_a_file_path(path))?.to_os_string();
    let parent = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let dir = open_folder(parent).map_err(|e| write_error(e, path, parent, false))?;
    let real = opened_folder_path(&dir, parent)?;
    let name = stored_name(&dir, &name);
    check(&real.join(&name))?;

    let existing = rustix::fs::statat(&dir, &name, AtFlags::SYMLINK_NOFOLLOW).ok();
    let existed = existing.is_some();
    if existing.as_ref().is_some_and(|s| FileType::from_raw_mode(s.st_mode) == FileType::RegularFile) {
        // A rename replaces a file the user can't write, so refuse, as writing it in place would.
        // `O_NONBLOCK`: whatever was put at the name since does not make the open wait.
        let flags = OFlags::WRONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        rustix::fs::openat(&dir, &name, flags, Mode::empty()).map(drop).map_err(|e| read_only_error(e.into(), path))?;
    }

    let (tmp, mut file) = create_stage(&dir, &name, existed).map_err(|e| write_error(e, path, &real, existed))?;
    let staged = rustix::fs::fstat(&file).ok().map(|s| (s.st_dev, s.st_ino));
    let remove_tmp = || {
        // Best effort: the temporary file is all there is to clean up. The name is removed only when it
        // still holds the file this save created, so a file put there before this check stays. A file put
        // there between this check and the removal is still removed: no call removes a name only when it
        // holds a given file.
        let at_name = rustix::fs::statat(&dir, &tmp, AtFlags::SYMLINK_NOFOLLOW).ok().map(|s| (s.st_dev, s.st_ino));
        if staged.is_some() && at_name == staged {
            let _ = rustix::fs::unlinkat(&dir, &tmp, AtFlags::empty());
        }
    };
    // The private handle keeps the original stage open until cleanup finishes, even if `fill` replaces `file`.
    // A handle that can't be made fails the save before anything is written. The stage it just created
    // is removed under the same check, while `file` still holds it open.
    let stage_handle = match file.try_clone() {
        Ok(handle) => handle,
        Err(e) => {
            remove_tmp();
            drop(file);
            return Err(write_error(e, path, &real, existed));
        }
    };
    let written = fill(&mut file)
        .map_err(|e| {
            // An error of the caller's callback is not the folder's, as in the other writes.
            if e.get_ref().is_some_and(|inner| inner.is::<super::BytesError>()) {
                write_error(e, path, &real, existed)
            } else {
                super::fill_error(e, path, existed)
            }
        })
        .and_then(|()| super::acl::drop_inherited_acl(&file, existed).map_err(|e| super::attributes_error(e, path)))
        .and_then(|()| keep_permissions_at(&dir, &name, &file, &real.join(&name), path))
        .and_then(|()| {
            #[cfg(target_os = "macos")]
            keep_attributes_at(&dir, &name, &file).map_err(|e| super::attributes_error(e, path))?;
            sync_file(&file).map_err(|e| write_error(e, path, &real, existed))
        });
    let approved = match written.and_then(|()| still_allowed(&dir, &real, &name, &target, check)) {
        Ok(approved) => approved,
        Err(e) => {
            remove_tmp();
            return Err(e);
        }
    };
    if let Err(e) = rustix::fs::renameat(&dir, &tmp, &dir, &approved) {
        remove_tmp();
        return Err(rename_error(e.into(), path, existed));
    }
    #[cfg(target_os = "linux")]
    {
        let folder = folder_now(&dir, &real);
        let host = super::portal::host_path_at(&dir, &folder, &approved);
        let target = folder.join(&approved);
        check_portal_publication(&dir, path, &target, &approved, staged, host)?;
    }
    // The stage's handles are closed before the folder flush opens the folder again.
    drop(file);
    drop(stage_handle);
    // The new bytes are in place and stay there; a failed folder flush is reported, as in the other
    // writes.
    flushed(flush_folder(&dir), path)
}

/// Clean up through the checked folder, only while the name identifies the staged file.
#[cfg(target_os = "linux")]
pub(crate) fn check_portal_publication(
    dir: &OwnedFd,
    path: &Path,
    target: &Path,
    name: &OsStr,
    staged: Option<super::FolderIdentity>,
    host: Option<PathBuf>,
) -> io::Result<()> {
    super::portal::check(path, target, host, || {
        let named = rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if staged != Some((named.st_dev, named.st_ino)) || FileType::from_raw_mode(named.st_mode) != FileType::RegularFile {
            return Err(io::Error::other("the destination changed after publication"));
        }
        rustix::fs::unlinkat(dir, name, AtFlags::empty()).map_err(Into::into)
    })
}

/// Flush the open folder `dir`. It is opened for reading here: the folder handle may allow name
/// lookups only. A folder that can be searched but not read can't be opened to flush it, so it
/// counts as a folder this file system can't flush (`Unsupported`), as in the other writes.
fn flush_folder(dir: &OwnedFd) -> io::Result<()> {
    let folder = match rustix::fs::openat(dir, ".", OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty()) {
        Ok(folder) => folder,
        // Looking `.` up needs search permission on the folder, so a folder whose access was
        // taken away after the rename is still a failed flush.
        Err(e) if e == rustix::io::Errno::ACCESS && rustix::fs::statat(dir, ".", AtFlags::empty()).is_ok() => {
            return Err(io::Error::new(io::ErrorKind::Unsupported, io::Error::from(e)));
        }
        Err(e) => return Err(e.into()),
    };
    match rustix::fs::fsync(&folder) {
        // Some file systems can't flush a folder at all.
        Err(e) if e == rustix::io::Errno::INVAL || e == rustix::io::Errno::NOTSUP => {
            Err(io::Error::new(io::ErrorKind::Unsupported, io::Error::from(e)))
        }
        flushed => flushed.map_err(io::Error::from),
    }
}

/// The result of the folder flush after `path` was put in place: a folder that can't be flushed
/// on this file system (`Unsupported`, `InvalidInput`) counts as flushed, and any other failure is
/// reported as [`super::NotFlushed`], with the file already written.
fn flushed(result: io::Result<()>, path: &Path) -> io::Result<()> {
    match result {
        Err(e) if !matches!(e.kind(), io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput) => Err(super::written_error(e, path)),
        _ => Ok(()),
    }
}

fn not_a_file_path(path: &Path) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not a file path", path.display()))
}

/// A new temporary file beside `name` in `dir`, owner-only when it replaces a file. A name
/// something already has is skipped, never opened.
fn create_stage(dir: &OwnedFd, name: &OsStr, replacing: bool) -> io::Result<(OsString, File)> {
    let mode = if replacing { Mode::RUSR | Mode::WUSR } else { Mode::RUSR | Mode::WUSR | Mode::RGRP | Mode::WGRP | Mode::ROTH | Mode::WOTH };
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    for _ in 0..8 {
        let tmp = OsString::from(temp_name(&name.to_string_lossy()));
        match rustix::fs::openat(dir, &tmp, flags, mode) {
            Ok(fd) => return Ok((tmp, File::from(fd))),
            Err(e) if e == rustix::io::Errno::EXIST => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "could not create a temporary file"))
}

/// Right before the rename: the check again, with the path the open folder has now. A folder that
/// moved and is no longer allowed, or whose new path the system does not report, fails with an
/// error that names the file where the write started.
fn still_allowed(dir: &OwnedFd, real: &Path, name: &OsStr, target: &Path, check: Check<'_>) -> io::Result<OsString> {
    let moved = || io::Error::other(format!("{}: the folder moved while the file was written", target.display()));
    // The name the file is stored under now: it may have been renamed in letter case meanwhile.
    // Read first, so that a folder listing does not widen the gap between the path check and the
    // call to `check`.
    let name = stored_name(dir, name);
    let here = folder_now(dir, real);
    let open = rustix::fs::fstat(dir)?;
    // The path itself, not a link that leads to the folder from elsewhere.
    let same = |p: &Path| {
        std::fs::canonicalize(p).is_ok_and(|c| c == p) && rustix::fs::stat(p).is_ok_and(|s| (s.st_dev, s.st_ino) == (open.st_dev, open.st_ino))
    };
    if !same(&here) {
        return Err(moved());
    }
    let result = check(&here.join(&name));
    if here == real { result } else { result.map_err(|_| moved()) }?;
    // The folder may have moved while `check` ran.
    if !same(&here) {
        return Err(moved());
    }
    Ok(name)
}

/// The path folder `dir` has now, which `parent` named when it was opened: `parent` with its links
/// followed, when that is still the folder `dir` holds (the same device and inode). A folder
/// replaced in between is an error.
fn opened_folder_path(dir: &OwnedFd, parent: &Path) -> io::Result<PathBuf> {
    let real = std::fs::canonicalize(parent)?;
    let (open, now) = (rustix::fs::fstat(dir)?, rustix::fs::stat(&real)?);
    if (open.st_dev, open.st_ino) != (now.st_dev, now.st_ino) {
        return Err(io::Error::other(format!("{}: the folder changed while it was opened", parent.display())));
    }
    Ok(real)
}

/// The name the entry `name` in the open folder `dir` is stored under, read from the folder's
/// entries. On a volume that ignores letter case, `report.txt` can be stored as `Report.txt`, the
/// name a grant for that file was given. `name` itself when nothing is there, when the folder
/// keeps letter case apart for `name` (looked up directly, without listing the folder), when an
/// entry has exactly that name, when no entry differs from it in ASCII letter case alone, or when
/// the folder can't be listed.
fn stored_name(dir: &OwnedFd, name: &OsStr) -> OsString {
    use std::os::unix::ffi::OsStrExt;
    let lookup = |n: &OsStr| rustix::fs::statat(dir, n, AtFlags::SYMLINK_NOFOLLOW).ok().map(|s| (s.st_dev, s.st_ino));
    let Some(here) = lookup(name) else { return name.to_os_string() };
    // A spelling with every ASCII letter's case flipped. When it is not the same file, or `name`
    // has no letters, the folder does not fold letter case and the entry is `name` itself.
    let flipped: Vec<u8> = name.as_bytes().iter().map(|b| if b.is_ascii_alphabetic() { b ^ 0x20 } else { *b }).collect();
    if flipped == name.as_bytes() || lookup(OsStr::from_bytes(&flipped)) != Some(here) {
        return name.to_os_string();
    }
    let Ok(listed) = rustix::fs::openat(dir, ".", OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty()) else {
        return name.to_os_string();
    };
    let Ok(entries) = rustix::fs::Dir::read_from(&listed) else { return name.to_os_string() };
    let mut stored = None;
    for entry in entries.flatten() {
        let found = OsStr::from_bytes(entry.file_name().to_bytes());
        if found == name {
            return name.to_os_string();
        }
        // Only a spelling of `name` itself: another hard link to the same file is another entry,
        // which the rename does not replace.
        let spelling = found.as_bytes().eq_ignore_ascii_case(name.as_bytes());
        if stored.is_none() && spelling && lookup(found) == Some(here) {
            stored = Some(found.to_os_string());
        }
    }
    // The listing had no entry spelled `name`. `name` names the candidate only when it still finds
    // that file now: an entry `name` removed before the listing, beside a hard link spelled
    // differently, no longer resolves, and the rename must not replace that other link.
    match stored {
        Some(found) if lookup(name) == Some(here) => found,
        _ => name.to_os_string(),
    }
}

/// The folder at `parent`, opened for looking names up in it. On Linux, Android and FreeBSD that
/// is `O_PATH`, and on Apple platforms `O_SEARCH`: neither needs permission to list the folder, so
/// a folder that can be written and searched but not listed still takes the file. Where the system
/// refuses `O_SEARCH`, the folder is opened for reading.
fn open_folder(parent: &Path) -> io::Result<OwnedFd> {
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd"))]
    let access = OFlags::PATH;
    #[cfg(target_vendor = "apple")]
    {
        // `O_EXEC`, which with `O_DIRECTORY` is `O_SEARCH` (<sys/fcntl.h>).
        let search = OFlags::from_bits_retain(0x4000_0000);
        match rustix::fs::open(parent, search | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty()) {
            Err(e) if e == rustix::io::Errno::INVAL => {}
            opened => return Ok(opened?),
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
    let access = OFlags::RDONLY;
    Ok(rustix::fs::open(parent, access | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty())?)
}

/// The path the open folder `dir` has now, which may differ from `opened`, its real path when it
/// was opened, after it moved. `opened` where the system does not say.
fn folder_now(dir: &OwnedFd, opened: &Path) -> PathBuf {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Ok(now) = std::fs::read_link(format!("/proc/self/fd/{}", std::os::fd::AsRawFd::as_raw_fd(dir)))
        && now.is_absolute()
    {
        return now;
    }
    #[cfg(target_vendor = "apple")]
    if let Ok(now) = rustix::fs::getpath(dir) {
        return PathBuf::from(<OsString as std::os::unix::ffi::OsStringExt>::from_vec(now.into_bytes()));
    }
    let _ = dir;
    opened.to_path_buf()
}

/// Give the stage the permissions and group of the plain file at `name` in `dir` as it is now,
/// after `fill`: a change made to them meanwhile is kept. The group bits are dropped when the
/// stage can't be put in that file's group. On Linux the stage then gets that file's access ACL
/// (read through `dir`; `shown` names the file in errors) before its mode is set, as in the other
/// writes. A new file keeps the mode it was created with. `path` is the caller's path, for errors.
fn keep_permissions_at(dir: &OwnedFd, name: &OsStr, stage: &File, shown: &Path, path: &Path) -> io::Result<()> {
    let old = match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(old) => old,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(permissions_error(e.into(), path)),
    };
    if FileType::from_raw_mode(old.st_mode) != FileType::RegularFile {
        return Ok(());
    }
    let mut mode = Mode::from_raw_mode(old.st_mode);
    let staged = rustix::fs::fstat(stage).map_err(|e| permissions_error(e.into(), path))?;
    if mode.intersects(Mode::RWXG)
        && staged.st_gid != old.st_gid
        && rustix::fs::fchown(stage, None, Some(rustix::fs::Gid::from_raw(old.st_gid))).is_err()
    {
        mode.remove(Mode::RWXG);
    }
    super::acl::keep_access_acl_at(stage, dir, name, &old, shown).map_err(|e| super::attributes_error(e, path))?;
    let mask = Mode::from_raw_mode(0o7777);
    // Read again: a group change can clear the set-user-ID and set-group-ID bits.
    let now = rustix::fs::fstat(stage).map_err(|e| permissions_error(e.into(), path))?;
    if Mode::from_raw_mode(now.st_mode) & mask == mode & mask {
        return Ok(());
    }
    rustix::fs::fchmod(stage, mode & mask).map_err(|e| permissions_error(e.into(), path))
}

#[cfg(target_os = "macos")]
fn keep_attributes_at(dir: &OwnedFd, name: &OsStr, stage: &File) -> io::Result<()> {
    use std::os::macos::fs::FileTimesExt;

    use rustix::io::Errno;

    // Only a plain file has attributes to keep; opening a socket fails with `EOPNOTSUPP`.
    match rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW) {
        Ok(s) if FileType::from_raw_mode(s.st_mode) == FileType::RegularFile => {}
        Ok(_) | Err(Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    }
    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let (source, readable) = match rustix::fs::openat(dir, name, flags | OFlags::RDONLY, Mode::empty()) {
        Ok(fd) => (File::from(fd), true),
        Err(Errno::NOENT | Errno::LOOP) => return Ok(()),
        Err(Errno::ACCESS) => {
            // O_EVTONLY opens a macOS file without requesting access to its data.
            let event_only = OFlags::from_bits_retain(0x8000);
            match rustix::fs::openat(dir, name, flags | event_only, Mode::empty()) {
                Ok(fd) => (File::from(fd), false),
                Err(Errno::NOENT | Errno::LOOP | Errno::ACCESS) => return Ok(()),
                Err(e) => return Err(e.into()),
            }
        }
        Err(e) => return Err(e.into()),
    };
    let meta = source.metadata()?;
    if !meta.is_file() {
        return Ok(());
    }
    let opened = rustix::fs::fstat(&source)?;
    let same_entry = || -> io::Result<()> {
        let now = rustix::fs::statat(dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
        if (now.st_dev, now.st_ino) != (opened.st_dev, opened.st_ino) {
            return Err(io::Error::other("the file moved while it was read"));
        }
        Ok(())
    };
    same_entry()?;
    if readable {
        super::copy_xattrs_from(&source, stage)?;
    } else {
        super::unreadable_attributes(|names| rustix::fs::flistxattr(&source, names))?;
    }
    if let Ok(created) = meta.created() {
        let _ = stage.set_times(std::fs::FileTimes::new().set_created(created));
    }
    same_entry()
}

#[cfg(test)]
mod flush_tests {
    use std::io;
    use std::path::Path;

    /// A folder flush that fails after the rename is reported as not flushed; one the file system
    /// can't do counts as flushed.
    #[test]
    fn a_failed_folder_flush_is_reported() {
        let path = Path::new("doc.txt");
        let e = super::flushed(Err(io::Error::from_raw_os_error(5)), path).unwrap_err();
        assert!(crate::written_but_not_flushed(&e), "EIO is reported as not flushed: {e}");
        assert!(super::flushed(Err(io::Error::new(io::ErrorKind::Unsupported, "no")), path).is_ok());
        assert!(super::flushed(Err(io::Error::new(io::ErrorKind::InvalidInput, "no")), path).is_ok());
        assert!(super::flushed(Ok(()), path).is_ok());
    }

    /// A folder that can be flushed is flushed through the open handle.
    #[test]
    fn an_open_folder_is_flushed() {
        use rustix::fs::{Mode, OFlags};
        let dir = rustix::fs::open(std::env::temp_dir(), OFlags::RDONLY | OFlags::DIRECTORY, Mode::empty()).unwrap();
        assert!(super::flush_folder(&dir).is_ok());
    }
}
