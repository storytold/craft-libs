//! Linux POSIX access ACLs: a replaced file's ACL is kept on its replacement. macOS access control lists: a private file
//! does not keep the entries it gets from its folder.

use std::fs::File;
use std::io;
use std::path::Path;

/// The extended attribute that holds a file's access ACL.
#[cfg(target_os = "linux")]
const ACCESS_ACL: &str = "system.posix_acl_access";
/// The largest access ACL read from a replaced file.
#[cfg(target_os = "linux")]
const MAX_ACL_BYTES: usize = 64 * 1024;

/// ACL entry tags whose permissions belong to the file's group: its owning group and the mask.
#[cfg(target_os = "linux")]
const GROUP_OBJ: u16 = 0x04;
#[cfg(target_os = "linux")]
const MASK: u16 = 0x10;

/// Drop the access ACL a stage that replaces a file (`replaces`) inherited from its folder's
/// default ACL, before the stage gets its final mode: that mode's group bits become the ACL's mask
/// and would let in the people the default ACL names. [`keep_access_acl`] gives the stage the
/// replaced file's own ACL afterward. A new file keeps the ACL it inherited, as any new file does.
#[cfg(target_os = "linux")]
pub(crate) fn drop_inherited_acl(stage: &File, replaces: bool) -> io::Result<()> {
    use rustix::io::Errno;
    if !replaces {
        return Ok(());
    }
    match rustix::fs::fremovexattr(stage, ACCESS_ACL) {
        Err(e) if e != Errno::NODATA && e != Errno::NOTSUP => Err(e.into()),
        _ => Ok(()),
    }
}

/// Give the stage, once its group is set and before its mode is restored, the access ACL of the
/// regular file it replaces (`replaced`: its resolved path and metadata). Setting the ACL also
/// sets the stage's mode from it, so the two come from the same reading. When the stage could not be put in the
/// replaced file's group, the ACL's group and mask entries are cleared first: the owning group
/// gets nothing, and the named entries keep only what they deny. The ACL is read from the file
/// whose metadata the save took; a file put at the path meanwhile refuses the save. An ACL that
/// can't be read or set refuses the save too, leaving the old file in place. A volume without ACLs
/// (`ENOTSUP`) has nothing to keep.
#[cfg(target_os = "linux")]
pub(crate) fn keep_access_acl(stage: &File, replaced: Option<(&Path, &std::fs::Metadata)>) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;

    let Some((target, meta)) = replaced else { return Ok(()) };
    let Some(acl) = read_access_acl(target, meta)? else { return Ok(()) };
    set_access_acl(stage, acl, meta.gid())
}

/// [`keep_access_acl`] for a stage in the open folder `dir`: the replaced file is the entry `name`
/// in that folder, which `old` describes, opened through `dir` without looking any path up again,
/// and its ACL is read from that open file. It is opened for reading, or for writing (without
/// truncating) when it can't be read: the save already required write access to it. `shown`
/// names the file in errors. A mode that changed since `old` was taken refuses the save.
#[cfg(target_os = "linux")]
pub(crate) fn keep_access_acl_at(
    stage: &File,
    dir: &rustix::fd::OwnedFd,
    name: &std::ffi::OsStr,
    old: &rustix::fs::Stat,
    shown: &Path,
) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags, fgetxattr, fstat, openat};
    use rustix::io::Errno;

    let flags = OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let source = match openat(dir, name, flags | OFlags::RDONLY, Mode::empty()) {
        Err(e) if e == Errno::ACCESS => openat(dir, name, flags | OFlags::WRONLY, Mode::empty())?,
        opened => opened?,
    };
    let st = fstat(&source)?;
    if (st.st_dev, st.st_ino) != (old.st_dev, old.st_ino) {
        return Err(io::Error::other(format!("{} was replaced while saving", shown.display())));
    }
    let mut buf = vec![0u8; MAX_ACL_BYTES];
    let read = fgetxattr(&source, ACCESS_ACL, &mut buf[..]);
    if fstat(&source)?.st_mode & 0o7777 != old.st_mode & 0o7777 {
        return Err(io::Error::other(format!("the permissions of {} changed while saving", shown.display())));
    }
    match read {
        Ok(n) => {
            buf.truncate(n);
            set_access_acl(stage, buf, old.st_gid)
        }
        Err(e) if e == Errno::NODATA || e == Errno::NOTSUP => Ok(()),
        Err(e) => Err(e.into()),
    }
}

/// Set `acl` on the stage. When the stage is not in `gid`, the group it replaces, the ACL's group
/// and mask entries are cleared first.
#[cfg(target_os = "linux")]
fn set_access_acl(stage: &File, mut acl: Vec<u8>, gid: u32) -> io::Result<()> {
    use rustix::fs::XattrFlags;
    use std::os::unix::fs::MetadataExt;

    if stage.metadata()?.gid() != gid {
        // Entries follow a 4-byte header: a 2-byte tag, 2-byte permissions and a 4-byte id each.
        for [t0, t1, p0, p1, ..] in acl.get_mut(4..).unwrap_or_default().as_chunks_mut::<8>().0 {
            let tag = u16::from_le_bytes([*t0, *t1]);
            if tag == GROUP_OBJ || tag == MASK {
                *p0 = 0;
                *p1 = 0;
            }
        }
    }
    rustix::fs::fsetxattr(stage, ACCESS_ACL, &acl, XattrFlags::empty())?;
    Ok(())
}

/// The access ACL of the file at `target`, which must still be the file `meta` describes; `None`
/// when it has none or its volume keeps none. The ACL is read through the `/proc` link of an
/// `O_PATH` descriptor, which needs no read permission on the file. Without `/proc` (a chroot) it
/// is read by path ([`read_by_path`]). Once the ACL is read, the file's mode is compared with
/// `meta`'s, which the stage gets: a mode that changed since the save took `meta` refuses the save.
#[cfg(target_os = "linux")]
fn read_access_acl(target: &Path, meta: &std::fs::Metadata) -> io::Result<Option<Vec<u8>>> {
    use std::os::unix::fs::MetadataExt;

    let source = open_verified(target, meta)?;
    read_from(target, &source, meta.mode())
}

/// The access ACL of the file `source` holds open (an `O_PATH` descriptor), which `target` names;
/// `mode` is the mode the save took for it. See [`read_access_acl`].
#[cfg(target_os = "linux")]
fn read_from(target: &Path, source: &rustix::fd::OwnedFd, mode: u32) -> io::Result<Option<Vec<u8>>> {
    use rustix::fs::{fstat, getxattr};
    use rustix::io::Errno;
    use std::os::fd::AsRawFd;

    let mut buf = vec![0u8; MAX_ACL_BYTES];
    let named = format!("/proc/self/fd/{}", source.as_raw_fd());
    let read = match getxattr(named.as_str(), ACCESS_ACL, &mut buf[..]) {
        Err(e) if e == Errno::NOENT => read_by_path(target, source, &mut buf)?,
        read => read,
    };
    if fstat(source)?.st_mode & 0o7777 != mode & 0o7777 {
        return Err(io::Error::other(format!("the permissions of {} changed while saving", target.display())));
    }
    match read {
        Ok(n) => {
            buf.truncate(n);
            Ok(Some(buf))
        }
        Err(e) if e == Errno::NODATA || e == Errno::NOTSUP => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// Read the access ACL of `target` into `buf` by path, for a system without `/proc`, and check
/// that it came from the file `source` holds open. The path must name that file after the read,
/// and the file's change time must not move during the read: moving the file away and back
/// changes it. Neither check opens anything at the path, and neither needs read permission.
#[cfg(target_os = "linux")]
fn read_by_path(target: &Path, source: &rustix::fd::OwnedFd, buf: &mut [u8]) -> io::Result<rustix::io::Result<usize>> {
    read_by_path_with(target, source, buf, |target, buf| rustix::fs::lgetxattr(target, ACCESS_ACL, buf))
}

/// [`read_by_path`] with the attribute read supplied by the caller, so a test can change the file
/// during the read.
#[cfg(target_os = "linux")]
fn read_by_path_with(
    target: &Path,
    source: &rustix::fd::OwnedFd,
    buf: &mut [u8],
    read_xattr: impl FnOnce(&Path, &mut [u8]) -> rustix::io::Result<usize>,
) -> io::Result<rustix::io::Result<usize>> {
    use rustix::fs::{fstat, lstat};

    let replaced = || io::Error::other(format!("{} was replaced while saving", target.display()));
    let before = fstat(source)?;
    let read = read_xattr(target, buf);
    let now = lstat(target)?;
    let after = fstat(source)?;
    if (now.st_dev, now.st_ino) != (before.st_dev, before.st_ino) || (after.st_ctime, after.st_ctime_nsec) != (before.st_ctime, before.st_ctime_nsec)
    {
        return Err(replaced());
    }
    Ok(read)
}

/// Open `target` as an `O_PATH` descriptor, without following a symlink, and check that it is
/// still the file `meta` describes.
#[cfg(target_os = "linux")]
fn open_verified(target: &Path, meta: &std::fs::Metadata) -> io::Result<rustix::fd::OwnedFd> {
    use rustix::fs::{Mode, OFlags, fstat, open};
    use std::os::unix::fs::MetadataExt;

    let fd = open(target, OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::empty())?;
    let st = fstat(&fd)?;
    if st.st_dev != meta.dev() || st.st_ino != meta.ino() {
        return Err(io::Error::other(format!("{} was replaced while saving", target.display())));
    }
    Ok(fd)
}

/// The new, empty private file `file`, which `path` names seen from the open folder `dir`, or one that replaces it when
/// its folder gave it an access control list. The entries of a list count besides the mode bits, so the accounts they
/// name could read a file with mode `0600`. On failure `file` is removed.
#[cfg(target_os = "macos")]
pub(crate) fn without_folder_entries(dir: std::os::fd::BorrowedFd<'_>, path: &Path, file: File) -> io::Result<File> {
    craft_owner_only::replace_if_listed(dir, path, file)
        .map_err(|e| io::Error::new(e.kind(), format!("no new file without the access control list of its folder can be made: {e}")))
}

/// Whether `path` has an access control list, or it can't be told (macOS).
pub(crate) fn may_have_entries(path: &Path) -> bool {
    #[cfg(target_os = "macos")]
    return craft_owner_only::has_access_list(path).unwrap_or(true);
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
        false
    }
}

/// Other systems keep no POSIX access ACL apart from the file's mode.
#[cfg(not(target_os = "linux"))]
pub(crate) fn drop_inherited_acl(_: &File, _: bool) -> io::Result<()> {
    Ok(())
}

/// Other systems keep no POSIX access ACL apart from the file's mode.
#[cfg(not(target_os = "linux"))]
pub(crate) fn keep_access_acl(_: &File, _: Option<(&Path, &std::fs::Metadata)>) -> io::Result<()> {
    Ok(())
}

/// Other systems keep no POSIX access ACL apart from the file's mode.
#[cfg(any(target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
pub(crate) fn keep_access_acl_at(_: &File, _: &std::os::fd::OwnedFd, _: &std::ffi::OsStr, _: &rustix::fs::Stat, _: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use crate::atomic_write;
    use rustix::fs::{XattrFlags, getxattr, setxattr};
    use rustix::io::Errno;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    const ACCESS: &str = "system.posix_acl_access";
    const DEFAULT: &str = "system.posix_acl_default";
    const NO_ID: u32 = u32::MAX;
    /// The `nobody` user.
    const NOBODY: u32 = 65534;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new() -> std::io::Result<Self> {
            static N: AtomicU64 = AtomicU64::new(0);
            let path = std::env::temp_dir().join(format!("craft-acl-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
            std::fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// An ACL in the kernel's extended attribute form: version 2, then tag, permissions and id per
    /// entry.
    fn acl(entries: &[(u16, u16, u32)]) -> Vec<u8> {
        let mut acl = 2u32.to_le_bytes().to_vec();
        for &(tag, perm, id) in entries {
            acl.extend(tag.to_le_bytes());
            acl.extend(perm.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        acl
    }

    /// Set the ACL attribute `name` on `path`; `false`, and a line about it, when its file system keeps no ACLs.
    fn set_acl(path: &Path, name: &str, value: &[u8]) -> Result<bool, Errno> {
        match setxattr(path, name, value, XattrFlags::empty()) {
            Ok(()) => Ok(true),
            Err(e) if e == Errno::NOTSUP => {
                eprintln!("SKIPPED: the file system of {} keeps no ACLs", path.display());
                Ok(false)
            }
            Err(e) => Err(e),
        }
    }

    fn read(path: &Path, name: &str) -> Result<Vec<u8>, Errno> {
        let mut buf = vec![0u8; 4096];
        let n = getxattr(path, name, &mut buf[..])?;
        buf.truncate(n);
        Ok(buf)
    }

    /// A replaced file that lets `nobody` read it keeps that entry. (Skipped on a file system
    /// without ACLs.)
    #[test]
    fn a_replacement_keeps_the_old_files_access_acl() {
        let d = TempDir::new().unwrap();
        let f = d.0.join("doc.txt");
        std::fs::write(&f, b"old").unwrap();
        let kept = acl(&[(0x01, 6, NO_ID), (0x02, 4, NOBODY), (0x04, 4, NO_ID), (0x10, 4, NO_ID), (0x20, 0, NO_ID)]);
        if !set_acl(&f, ACCESS, &kept).unwrap() {
            return;
        }
        atomic_write(&f, b"new").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert_eq!(read(&f, ACCESS), Ok(kept), "the access ACL is kept");
    }

    #[test]
    fn a_private_replacement_drops_the_old_files_access_acl() {
        use std::io::Write as _;
        use std::os::unix::fs::PermissionsExt as _;

        let d = TempDir::new().unwrap();
        let f = d.0.join("doc.txt");
        let shared = acl(&[(0x01, 6, NO_ID), (0x02, 4, NOBODY), (0x04, 4, NO_ID), (0x10, 4, NO_ID), (0x20, 0, NO_ID)]);
        let private = crate::WriteOptions::default().with_private_replacement(true);
        for checked in [false, true] {
            std::fs::write(&f, b"old").unwrap();
            if !set_acl(&f, ACCESS, &shared).unwrap() {
                return;
            }
            if checked {
                private.atomic_write_checked(&f, |w| w.write_all(b"new"), |_| Ok(())).unwrap();
            } else {
                private.atomic_write(&f, b"new").unwrap();
            }
            assert_eq!(read(&f, ACCESS), Err(Errno::NODATA), "checked: {checked}");
            assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o7777, 0o600, "checked: {checked}");
        }
    }

    /// An ACL read after the replaced file's mode changed is refused, since the stage would get
    /// the older mode with the newer ACL. (Skipped on a file system without ACLs.)
    #[test]
    fn an_acl_read_after_the_mode_changed_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let d = TempDir::new().unwrap();
        let f = d.0.join("doc.txt");
        std::fs::write(&f, b"old").unwrap();
        let kept = acl(&[(0x01, 6, NO_ID), (0x02, 4, NOBODY), (0x04, 4, NO_ID), (0x10, 4, NO_ID), (0x20, 0, NO_ID)]);
        if !set_acl(&f, ACCESS, &kept).unwrap() {
            return;
        }
        let meta = std::fs::metadata(&f).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(super::read_access_acl(&f, &meta).is_err(), "a changed mode refuses the save");
        let now = std::fs::metadata(&f).unwrap();
        assert!(super::read_access_acl(&f, &now).is_ok(), "an unchanged mode reads the ACL");
    }

    /// Without `/proc`, the ACL is read by path from the replaced file, and a different file at
    /// the path is refused. (Skipped on a file system without ACLs.)
    #[test]
    fn the_read_without_proc_comes_from_the_replaced_file() {
        let d = TempDir::new().unwrap();
        let f = d.0.join("doc.txt");
        std::fs::write(&f, b"old").unwrap();
        let kept = acl(&[(0x01, 6, NO_ID), (0x02, 4, NOBODY), (0x04, 4, NO_ID), (0x10, 4, NO_ID), (0x20, 0, NO_ID)]);
        if !set_acl(&f, ACCESS, &kept).unwrap() {
            return;
        }
        let meta = std::fs::metadata(&f).unwrap();
        let source = super::open_verified(&f, &meta).unwrap();
        let mut buf = vec![0u8; 4096];
        let n = super::read_by_path(&f, &source, &mut buf).unwrap().unwrap();
        assert_eq!(buf[..n], kept[..]);
        let other = d.0.join("other.txt");
        std::fs::write(&other, b"other").unwrap();
        std::fs::rename(&other, &f).unwrap();
        assert!(super::read_by_path(&f, &source, &mut buf).is_err(), "another file at the path is refused");
    }

    /// A file moved away during the read and moved back keeps its device and inode at the path,
    /// and the read is refused because its change time moved. (Skipped on a file system without
    /// ACLs.)
    #[test]
    fn a_file_moved_away_and_back_during_the_read_is_refused() {
        use std::os::unix::fs::MetadataExt;
        let d = TempDir::new().unwrap();
        let f = d.0.join("doc.txt");
        std::fs::write(&f, b"old").unwrap();
        let kept = acl(&[(0x01, 6, NO_ID), (0x02, 4, NOBODY), (0x04, 4, NO_ID), (0x10, 4, NO_ID), (0x20, 0, NO_ID)]);
        if !set_acl(&f, ACCESS, &kept).unwrap() {
            return;
        }
        let meta = std::fs::metadata(&f).unwrap();
        let source = super::open_verified(&f, &meta).unwrap();
        let away = d.0.join("away.txt");
        let mut buf = vec![0u8; 4096];
        let result = super::read_by_path_with(&f, &source, &mut buf, |target, buf| {
            // A file system may give every move within one clock tick the same change time, so
            // the move repeats until the change time is seen to differ.
            let ctime = |m: &std::fs::Metadata| (m.ctime(), m.ctime_nsec());
            let start = ctime(&std::fs::symlink_metadata(target).unwrap());
            loop {
                std::fs::rename(target, &away).unwrap();
                std::fs::rename(&away, target).unwrap();
                if ctime(&std::fs::symlink_metadata(target).unwrap()) != start {
                    break;
                }
            }
            rustix::fs::lgetxattr(target, ACCESS, buf)
        });
        let now = std::fs::metadata(&f).unwrap();
        assert_eq!((now.dev(), now.ino()), (meta.dev(), meta.ino()), "the same file is back at the path");
        assert!(result.is_err(), "a change time that moved during the read is refused");
    }

    /// A replaced file that had no access ACL gets none from the folder's default ACL, whose named
    /// user the old file's group bits (the ACL's mask) would let in. (Skipped on a file system
    /// without ACLs.)
    #[test]
    fn a_replacement_takes_no_inherited_acl_the_old_file_lacked() {
        let d = TempDir::new().unwrap();
        let f = d.0.join("doc.txt");
        std::fs::write(&f, b"old").unwrap();
        match rustix::fs::removexattr(&f, ACCESS) {
            Ok(()) => {}
            Err(e) if e == Errno::NODATA || e == Errno::NOTSUP => {}
            Err(e) => panic!("cannot clear the old file's access ACL: {e}"),
        }
        assert!(matches!(read(&f, ACCESS), Err(Errno::NODATA | Errno::NOTSUP)), "the old file starts without an access ACL");
        let default = acl(&[(0x01, 6, NO_ID), (0x02, 6, NOBODY), (0x04, 4, NO_ID), (0x10, 6, NO_ID), (0x20, 4, NO_ID)]);
        if !set_acl(&d.0, DEFAULT, &default).unwrap() {
            return;
        }
        let probe = d.0.join("probe");
        std::fs::write(&probe, b"").unwrap();
        assert!(read(&probe, ACCESS).is_ok(), "a new file takes the default ACL");
        atomic_write(&f, b"new").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert_eq!(read(&f, ACCESS), Err(Errno::NODATA), "no ACL the old file lacked");
    }

    /// The checked write, which works through the open folder, also gives a `0640` replacement no
    /// ACL from the folder's default ACL. (Skipped on a file system without ACLs.)
    #[test]
    fn a_checked_replacement_takes_no_inherited_acl_the_old_file_lacked() {
        use std::os::unix::fs::PermissionsExt;
        let d = TempDir::new().unwrap();
        let f = d.0.join("doc.txt");
        std::fs::write(&f, b"old").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o640)).unwrap();
        match rustix::fs::removexattr(&f, ACCESS) {
            Ok(()) => {}
            Err(e) if e == Errno::NODATA || e == Errno::NOTSUP => {}
            Err(e) => panic!("cannot clear the old file's access ACL: {e}"),
        }
        let default = acl(&[(0x01, 6, NO_ID), (0x02, 6, NOBODY), (0x04, 4, NO_ID), (0x10, 6, NO_ID), (0x20, 4, NO_ID)]);
        if !set_acl(&d.0, DEFAULT, &default).unwrap() {
            return;
        }
        crate::atomic_write_checked(&f, |w| std::io::Write::write_all(w, b"new"), |_| Ok(())).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert_eq!(read(&f, ACCESS), Err(Errno::NODATA), "no ACL the old file lacked");
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o7777, 0o640);
    }

    /// The checked write keeps the replaced file's own access ACL. (Skipped on a file system
    /// without ACLs.)
    #[test]
    fn a_checked_replacement_keeps_the_old_files_access_acl() {
        let d = TempDir::new().unwrap();
        let f = d.0.join("doc.txt");
        std::fs::write(&f, b"old").unwrap();
        let kept = acl(&[(0x01, 6, NO_ID), (0x02, 4, NOBODY), (0x04, 4, NO_ID), (0x10, 4, NO_ID), (0x20, 0, NO_ID)]);
        if !set_acl(&f, ACCESS, &kept).unwrap() {
            return;
        }
        crate::atomic_write_checked(&f, |w| std::io::Write::write_all(w, b"new"), |_| Ok(())).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert_eq!(read(&f, ACCESS), Ok(kept), "the access ACL is kept");
    }
}
