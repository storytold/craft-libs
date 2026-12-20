//! The Unix open. The file is opened from the root's descriptor, so no step of the lookup can leave
//! the root, and a directory swapped after the lookup starts is caught by the kernel, not by a
//! check made before the open.
//!
//! Linux asks the kernel to resolve beneath the root (`openat2` with `RESOLVE_BENEATH`). Other Unix
//! systems open each directory component with `O_NOFOLLOW`, so a link anywhere on the path is
//! refused instead of followed. That is stricter than Linux, which follows a link whose target stays
//! inside the root.

use std::fs::File;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::{Path, PathBuf};

#[cfg(not(target_os = "linux"))]
use rustix::fs::openat;
use rustix::fs::{FileType, Mode, OFlags, fstat, open};
#[cfg(target_os = "linux")]
use rustix::fs::{ResolveFlags, openat2};
use rustix::io::Errno;

use crate::{Access, Reason};

/// Opens the root directory, to be held for the life of the [`crate::Confinement`].
pub(crate) fn open_root(path: &Path) -> io::Result<OwnedFd> {
    open(path, OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty()).map_err(io::Error::from)
}

/// Opens `relative` beneath `root` for `access`, then checks the handle: it must be a regular file
/// with one link.
pub(crate) fn open_beneath(root: BorrowedFd<'_>, relative: &Path, access: Access) -> Result<File, Reason> {
    let fd = open_relative(root, relative, access)?;
    let stat = fstat(&fd).map_err(to_reason)?;
    if !matches!(FileType::from_raw_mode(stat.st_mode), FileType::RegularFile) {
        return Err(Reason::NotRegularFile);
    }
    // A link count above one means another name reaches this file, possibly outside the root.
    let links = u64::from(stat.st_nlink);
    if links > 1 {
        return Err(Reason::HardLink { links });
    }
    Ok(File::from(fd))
}

/// Flags for each access. `NONBLOCK` stops a FIFO inside the root from waiting for a peer, and the
/// regular-file check after the open refuses it.
fn flags(access: Access) -> OFlags {
    let common = OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    match access {
        Access::Read => common | OFlags::RDONLY,
        Access::Write => common | OFlags::WRONLY,
        Access::Create => common | OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL,
    }
}

#[cfg(target_os = "linux")]
fn open_relative(root: BorrowedFd<'_>, relative: &Path, access: Access) -> Result<OwnedFd, Reason> {
    let resolve = ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS;
    openat2(root, relative, flags(access), Mode::from_raw_mode(0o666), resolve).map_err(to_reason)
}

#[cfg(not(target_os = "linux"))]
fn open_relative(root: BorrowedFd<'_>, relative: &Path, access: Access) -> Result<OwnedFd, Reason> {
    let mut names = Vec::new();
    for component in relative.components() {
        match component {
            std::path::Component::Normal(name) => names.push(name),
            _ => return Err(Reason::OutsideRoots),
        }
    }
    let Some((leaf, directories)) = names.split_last() else {
        return Err(Reason::NotRegularFile);
    };
    let mut dir = rustix::io::dup(root).map_err(to_reason)?;
    for name in directories {
        let directory_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        dir = openat(&dir, *name, directory_flags, Mode::empty()).map_err(to_reason)?;
    }
    openat(&dir, *leaf, flags(access) | OFlags::NOFOLLOW, Mode::from_raw_mode(0o666)).map_err(to_reason)
}

/// A link that leads outside the root, or that can't be followed, is `Link`. Anything else is an
/// ordinary file system error.
fn to_reason(error: Errno) -> Reason {
    if error == Errno::LOOP || error == Errno::XDEV { Reason::Link } else { Reason::Io(io::Error::from(error)) }
}
