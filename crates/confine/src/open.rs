//! The Unix open. The file is opened from the root's descriptor, so no step of the lookup can leave
//! the root, and a directory swapped after the lookup starts is caught by the kernel, not by a
//! check made before the open.
//!
//! Linux asks the kernel to resolve beneath the root (`openat2` with `RESOLVE_BENEATH`). Other Unix
//! systems use the available beneath-root flags or walk directory components with `O_NOFOLLOW`.
//! The input to these opens has already had its links resolved by the policy layer.

use std::fs::File;
use std::io;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::path::Path;

#[cfg(not(target_os = "linux"))]
use rustix::fs::openat;
use rustix::fs::{FileType, Mode, OFlags, fstat};
#[cfg(target_os = "linux")]
use rustix::fs::{ResolveFlags, openat2};
use rustix::io::Errno;

use crate::{Access, Reason};

/// Opens `relative` beneath `root` for `access`, then checks the handle: it must be a regular file
/// with one link.
pub(crate) fn open_beneath(root: BorrowedFd<'_>, relative: &Path, access: Access) -> Result<File, Reason> {
    let fd = open_relative(root, relative, access)?;
    let stat = fstat(&fd).map_err(to_reason)?;
    if !matches!(FileType::from_raw_mode(stat.st_mode), FileType::RegularFile) {
        return Err(Reason::NotRegularFile);
    }
    // A link count above one means another name reaches this file, possibly outside the root.
    Reason::require_single_link(stat.st_nlink)?;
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

/// Verifies kernel support for the confined Linux open before accepting a root.
#[cfg(target_os = "linux")]
pub(crate) fn check_available(root: &OwnedFd) -> Result<(), Reason> {
    openat2(root, ".", OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC, Mode::empty(), LINUX_RESOLVE)
        .map(drop)
        .map_err(|error| if error == Errno::NOSYS { Reason::Unsupported } else { to_reason(error) })
}

/// Kernel-enforced confinement used by the Linux startup check and all subsequent opens.
#[cfg(target_os = "linux")]
const LINUX_RESOLVE: ResolveFlags = ResolveFlags::BENEATH.union(ResolveFlags::NO_MAGICLINKS).union(ResolveFlags::NO_SYMLINKS);

/// Opens a previously resolved name beneath the Linux root without following replacement links.
#[cfg(target_os = "linux")]
fn open_relative(root: BorrowedFd<'_>, relative: &Path, access: Access) -> Result<OwnedFd, Reason> {
    let mode = if access == Access::Create { Mode::from_raw_mode(0o666) } else { Mode::empty() };
    openat2(root, relative, flags(access), mode, LINUX_RESOLVE).map_err(to_reason)
}

/// Darwin's `O_RESOLVE_BENEATH` from sys/fcntl.h, which rustix does not expose on macOS.
#[cfg(target_os = "macos")]
const BENEATH: OFlags = OFlags::from_bits_retain(0x0000_1000);

/// Darwin's ENOTCAPABLE from sys/errno.h.
#[cfg(target_os = "macos")]
const NOT_CAPABLE: Errno = Errno::from_raw_os_error(107);

/// FreeBSD's native beneath-root open flag.
#[cfg(target_os = "freebsd")]
const BENEATH: OFlags = OFlags::RESOLVE_BENEATH;

/// FreeBSD's native error for a lookup outside the descriptor.
#[cfg(target_os = "freebsd")]
const NOT_CAPABLE: Errno = Errno::NOTCAPABLE;

/// Requires the kernel to reject an absolute directory lookup with the beneath-root flag.
#[cfg(any(target_os = "macos", target_os = "freebsd"))]
pub(crate) fn check_available(root: &OwnedFd) -> Result<(), Reason> {
    let probe = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | BENEATH;
    match openat(root, "/", probe, Mode::empty()) {
        Err(NOT_CAPABLE) => Ok(()),
        _ => Err(Reason::Unsupported),
    }
}

/// Opens a resolved path using the kernel's beneath-root and no-symlink checks.
#[cfg(target_os = "macos")]
fn open_relative(root: BorrowedFd<'_>, relative: &Path, access: Access) -> Result<OwnedFd, Reason> {
    let checks = BENEATH | OFlags::NOFOLLOW_ANY;
    openat(root, relative, flags(access) | checks, Mode::from_raw_mode(0o666)).map_err(to_reason)
}

/// Opens beneath the FreeBSD root with the kernel enforcing containment.
#[cfg(target_os = "freebsd")]
fn open_relative(root: BorrowedFd<'_>, relative: &Path, access: Access) -> Result<OwnedFd, Reason> {
    openat(root, relative, flags(access) | BENEATH | OFlags::NOFOLLOW, Mode::from_raw_mode(0o666)).map_err(to_reason)
}

/// Walks each directory beneath the root without following replacement links.
#[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "freebsd")))]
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
    let mut dir = rustix::io::fcntl_dupfd_cloexec(root, 0).map_err(to_reason)?;
    for name in directories {
        let directory_flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
        dir = openat(&dir, *name, directory_flags, Mode::empty()).map_err(to_reason)?;
    }
    openat(&dir, *leaf, flags(access) | OFlags::NOFOLLOW, Mode::from_raw_mode(0o666)).map_err(to_reason)
}

/// A link that leads outside the root, or that can't be followed, is `Link`. Anything else is an
/// ordinary file system error.
fn to_reason(error: Errno) -> Reason {
    #[cfg(any(target_os = "macos", target_os = "freebsd"))]
    if error == NOT_CAPABLE {
        return Reason::Link;
    }
    #[cfg(target_os = "freebsd")]
    if error == Errno::MLINK {
        return Reason::Link;
    }
    if error == Errno::LOOP || error == Errno::XDEV { Reason::Link } else { Reason::Io(io::Error::from(error)) }
}
