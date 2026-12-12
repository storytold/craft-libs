//! A successful write in the Linux document portal can still have a different name on the host.

use std::path::{Path, PathBuf};
use std::{fmt, io};

/// A refused file name is distinct from a read-only folder.
#[derive(Debug)]
pub(super) struct PortalNameError(String);

impl fmt::Display for PortalNameError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PortalNameError {}

/// Check the reported host name without deleting the entry, which may hold the only new content.
pub(super) fn check(path: &Path, target: &Path, host: Option<PathBuf>) -> io::Result<()> {
    let Some(host) = host.filter(|host| host.file_name() != target.file_name()) else { return Ok(()) };
    let message = format!(
        "cannot save {}: the document portal can only publish the file name chosen in the save dialog; choose this name again or grant access to the folder; the entry at {} was left in place (the portal reports {})",
        path.display(),
        target.display(),
        host.display()
    );
    Err(io::Error::new(io::ErrorKind::PermissionDenied, PortalNameError(message)))
}

/// Report an unverified portal name even if flushing the retained entry also failed.
pub(super) fn finish(path: &Path, publication: io::Result<()>, flushed: io::Result<()>) -> io::Result<()> {
    let flush_error = flushed.err().filter(|e| !matches!(e.kind(), io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput));
    match (publication, flush_error) {
        (Err(e), Some(flush)) => Err(io::Error::new(e.kind(), PortalNameError(format!("{e}; the folder could not be flushed ({flush})")))),
        (Err(e), None) => Err(e),
        (Ok(()), Some(e)) => Err(super::written_error(e, path)),
        (Ok(()), None) => Ok(()),
    }
}

/// Only ask the actual portal mount. A file copied out of the portal can carry a stale attribute.
#[cfg(target_os = "linux")]
pub(super) fn host_path(path: &Path) -> Option<PathBuf> {
    let dir = path.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
    let dir = std::fs::canonicalize(dir).ok()?;
    if !in_mount(&dir) {
        return None;
    }
    read_host_path(&dir.join(path.file_name()?))
}

#[cfg(not(target_os = "linux"))]
pub(super) fn host_path(_path: &Path) -> Option<PathBuf> {
    None
}

/// Look up the newly published entry through the folder the checked writer already holds.
#[cfg(target_os = "linux")]
pub(super) fn host_path_at(dir: &std::os::fd::OwnedFd, folder: &Path, name: &std::ffi::OsStr) -> Option<PathBuf> {
    use std::os::fd::AsRawFd;
    if !in_mount(folder) {
        return None;
    }
    let anchored = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd())).join(name);
    read_host_path(&anchored)
}

#[cfg(any(target_os = "linux", test))]
fn in_mount(path: &Path) -> bool {
    use std::path::Component::{Normal, ParentDir, RootDir};
    let mut parts = path.components();
    if parts.clone().any(|part| part == ParentDir) || parts.next() != Some(RootDir) {
        return false;
    }
    let mut part = || match parts.next() {
        Some(Normal(name)) => name.to_str(),
        _ => None,
    };
    match (part(), part()) {
        (Some("run"), Some("flatpak")) => part() == Some("doc"),
        (Some("run"), Some("user")) => part().is_some_and(|uid| uid.bytes().all(|byte| byte.is_ascii_digit())) && part() == Some("doc"),
        _ => false,
    }
}

#[cfg(target_os = "linux")]
fn read_host_path(path: &Path) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut value = vec![0; 4096];
    let length = rustix::fs::lgetxattr(path, "user.document-portal.host-path", value.as_mut_slice()).ok()?;
    value.truncate(length);
    while value.last() == Some(&0) {
        value.pop();
    }
    (!value.is_empty()).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&value)))
}

#[cfg(test)]
mod tests {
    use super::in_mount;
    use std::path::Path;

    #[test]
    fn identifies_only_portal_mounts() {
        for path in ["/run/user/1000/doc", "/run/user/1000/doc/id", "/run/flatpak/doc", "/run/flatpak/doc/id/save.psd"] {
            assert!(in_mount(Path::new(path)), "{path}");
        }
        for path in ["run/user/1000/doc", "/run/user/a/doc", "/run/user/1000/documents", "/run/flatpak/doc/../elsewhere", "/home/me/doc"] {
            assert!(!in_mount(Path::new(path)), "{path}");
        }
    }
}
