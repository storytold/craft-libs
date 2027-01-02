//! Confined file access for agent entry points (RFC-0015).
//!
//! A [`Confinement`] holds the read roots and write roots that an agent entry point was given. Each
//! access is one call: [`Confinement::open_read`], [`Confinement::open_write`] or
//! [`Confinement::create`] resolves the path, compares it with the roots and opens it, and returns an
//! [`OpenFile`] handle. The caller uses the handle; it never gets a path to open later, because a
//! directory or a link can change between a check and a later open.
//!
//! Rules, from RFC-0015 section 1:
//!
//! - A write root can also be read. A read root that is not a write root can't be written.
//! - A relative path is resolved against the first write root, or the first read root when there is
//!   no write root.
//! - `..` is collapsed, links are followed, and the comparison is of whole resolved components.
//!   Names are compared exactly.
//! - Network paths and device names are refused from their text, before any file system call.
//! - A regular file with more than one link is refused, because a link can reach outside a root.
//!
//! Confined opens work on Linux, macOS, FreeBSD and Windows. Other Unix platforms return `Reason::Unsupported`.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

use std::fmt;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[cfg(unix)]
mod open;
mod resolve;
mod text;
#[cfg(windows)]
mod windows;

/// What the caller wants to do with a path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Read an existing file.
    Read,
    /// Write to an existing file, without truncating it.
    Write,
    /// Create a new file. It is an error if the name already exists.
    Create,
}

impl fmt::Display for Access {
    /// Formats this value for a diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::Create => "create",
        })
    }
}

/// Why the roots could not be built.
#[derive(Debug)]
#[non_exhaustive]
pub enum RootError {
    /// A root does not exist.
    Missing(PathBuf),
    /// A root exists but is not a directory.
    NotADirectory(PathBuf),
    /// An agent entry point was built with no read root.
    NoReadRoot,
    /// An agent entry point was built with no write root.
    NoWriteRoot,
    /// A root was refused by confinement policy.
    Refused {
        /// The root as it was given.
        path: PathBuf,
        /// The confinement rule that refused it.
        reason: Reason,
    },
    /// A root could not be examined or opened.
    Io {
        /// The root as it was given.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
}

impl fmt::Display for RootError {
    /// Formats this value for a diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(path) => write!(f, "root {} does not exist", path.display()),
            Self::NotADirectory(path) => write!(f, "root {} is not a directory", path.display()),
            Self::NoReadRoot => f.write_str("an agent entry point needs --automation-read-root"),
            Self::NoWriteRoot => f.write_str("an agent entry point needs --automation-write-root"),
            Self::Refused { path, reason } => write!(f, "root {} refused: {reason}", path.display()),
            Self::Io { path, source } => write!(f, "root {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for RootError {
    /// Returns the underlying file-system error when one is available.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            _ => None,
        }
    }
}

/// A root directory, held open where the platform allows it.
#[derive(Debug)]
struct Root {
    /// Absolute spelling supplied by the operator.
    #[cfg(any(unix, windows))]
    alias: PathBuf,
    /// The root with its links resolved. Every containment check compares against this.
    path: PathBuf,
    /// Link targets passed while resolving the root. A link on the same chain may use these spellings.
    #[cfg(any(unix, windows))]
    spellings: Vec<PathBuf>,
    /// The root's descriptor. Opens are made beneath it, so the root can't be swapped under them.
    #[cfg(unix)]
    dir: std::os::fd::OwnedFd,
    /// The held directory used for Windows handle-relative opens.
    #[cfg(windows)]
    dir: File,
}

impl Root {
    /// Opens and validates a configured root.
    fn open(path: &Path) -> Result<Self, RootError> {
        if let Some(reason) = text::refused_by_name(path) {
            return Err(RootError::Refused { path: path.into(), reason });
        }
        let absolute = std::path::absolute(path).map_err(|source| root_io(path, source))?;
        Self::open_local(&absolute)
    }

    /// Whether an intermediate link may use the root's supplied or resolved spelling.
    #[cfg(any(unix, windows))]
    fn contains_link(&self, link: &Path) -> bool {
        #[cfg(unix)]
        {
            link.starts_with(&self.path) || link.starts_with(&self.alias) || self.spellings.iter().any(|spelling| link.starts_with(spelling))
        }
        #[cfg(windows)]
        {
            windows::within_disk_path(link, &self.path)
                || windows::within_disk_path(link, &self.alias)
                || self.spellings.iter().any(|spelling| windows::within_disk_path(link, spelling))
        }
    }

    /// Resolves and holds a Unix directory.
    #[cfg(unix)]
    fn open_local(path: &Path) -> Result<Self, RootError> {
        let (canonical, dir, spellings) = resolve::resolve_root(path).map_err(|reason| match reason {
            Reason::NotRegularFile => RootError::NotADirectory(path.into()),
            Reason::Io(source) => root_io(path, source),
            reason => RootError::Refused { path: path.into(), reason },
        })?;
        #[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
        open::check_available(&dir).map_err(|reason| RootError::Refused { path: path.into(), reason })?;
        Ok(Self { path: canonical, alias: path.into(), spellings, dir })
    }

    /// Refuses configuration on an unsupported operating system.
    #[cfg(not(any(unix, windows)))]
    fn open_local(path: &Path) -> Result<Self, RootError> {
        Err(RootError::Refused { path: path.into(), reason: Reason::Unsupported })
    }

    /// Resolves and holds a local Windows directory.
    #[cfg(windows)]
    fn open_local(path: &Path) -> Result<Self, RootError> {
        let (resolved, spellings) = windows::resolve_root(path).map_err(|reason| RootError::Refused { path: path.into(), reason })?;
        let dir = resolved.file.ok_or_else(|| RootError::Missing(path.into()))?;
        let info = craft_win32::confine::entry_info(&dir).map_err(|source| root_io(path, source))?;
        if !info.directory {
            return Err(RootError::NotADirectory(path.into()));
        }
        Ok(Self { path: resolved.path, alias: path.into(), spellings, dir })
    }
}

/// Converts a root's file-system error to a startup diagnostic.
fn root_io(path: &Path, source: io::Error) -> RootError {
    if source.kind() == io::ErrorKind::NotFound { RootError::Missing(path.to_path_buf()) } else { RootError::Io { path: path.to_path_buf(), source } }
}

/// The read and write roots of one confined process.
#[derive(Debug)]
pub struct Confinement {
    read: Vec<Root>,
    write: Vec<Root>,
}

impl Confinement {
    /// Builds the confinement from the parsed flags. Either list may be empty. Every root must exist
    /// and be a directory; a root that is not is an error here, before anything else runs.
    ///
    /// # Errors
    ///
    /// Returns [`RootError`] when a root is missing, is not a directory, or can't be opened.
    pub fn new(read_roots: &[PathBuf], write_roots: &[PathBuf]) -> Result<Self, RootError> {
        let read = read_roots.iter().map(|p| Root::open(p)).collect::<Result<Vec<Root>, RootError>>()?;
        let write = write_roots.iter().map(|p| Root::open(p)).collect::<Result<Vec<Root>, RootError>>()?;
        Ok(Self { read, write })
    }

    /// Builds the confinement for an agent entry point, which refuses to start unless both a read
    /// root and a write root are given. An unset root is a refusal of the feature, not unrestricted
    /// access.
    ///
    /// # Errors
    ///
    /// Returns [`RootError::NoReadRoot`] or [`RootError::NoWriteRoot`] when that list is empty, and
    /// otherwise the errors of [`Confinement::new`].
    pub fn for_agent(read_roots: &[PathBuf], write_roots: &[PathBuf]) -> Result<Self, RootError> {
        if read_roots.is_empty() {
            return Err(RootError::NoReadRoot);
        }
        if write_roots.is_empty() {
            return Err(RootError::NoWriteRoot);
        }
        Self::new(read_roots, write_roots)
    }

    /// Opens an existing file for reading. A write root can be read too.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] when the path is outside the roots, is refused by its text, leads
    /// through a link out of the root, is a hard link, or can't be opened.
    pub fn open_read(&self, path: impl AsRef<Path>) -> Result<OpenFile, Refusal> {
        self.access(path.as_ref(), Access::Read)
    }

    /// Opens an existing file for writing, without truncating it. Only a write root allows this.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] for the same reasons as [`Confinement::open_read`], and when the path is
    /// in a read root that is not also a write root.
    pub fn open_write(&self, path: impl AsRef<Path>) -> Result<OpenFile, Refusal> {
        self.access(path.as_ref(), Access::Write)
    }

    /// Creates a new file. Only a write root allows this. The name must not exist.
    ///
    /// # Errors
    ///
    /// Returns a [`Refusal`] for the same reasons as [`Confinement::open_write`], and when the name
    /// already exists. A failure during verification of a newly created handle can leave an empty
    /// file at the requested name.
    pub fn create(&self, path: impl AsRef<Path>) -> Result<OpenFile, Refusal> {
        self.access(path.as_ref(), Access::Create)
    }

    /// Resolves an access request and opens it through its authorized root.
    fn access(&self, path: &Path, access: Access) -> Result<OpenFile, Refusal> {
        let refuse = |reason| Refusal::new(path, access, self.roots_for(access), reason);
        if let Some(reason) = text::refused_by_name(path) {
            return Err(refuse(reason));
        }
        let Some(base) = self.write.first().or_else(|| self.read.first()) else {
            return Err(refuse(Reason::OutsideRoots));
        };
        let requested = if path.is_absolute() { path.to_path_buf() } else { base.path.join(path) };
        let target = self.resolve_access(&requested, access).map_err(refuse)?;
        let Some(root) = self.pick_root(access, &target) else {
            return Err(refuse(Reason::OutsideRoots));
        };
        let Ok(relative) = target.strip_prefix(&root.path) else {
            return Err(refuse(Reason::OutsideRoots));
        };
        let file = open_in(root, relative, access).map_err(refuse)?;
        Ok(OpenFile { file, access })
    }

    /// Resolves links for existing files and only parent-directory links for exclusive creation.
    #[cfg(any(unix, windows))]
    fn resolve_access(&self, requested: &Path, access: Access) -> Result<PathBuf, Reason> {
        let link_allowed = |link: &Path| self.allowed(access).any(|root| root.contains_link(link));
        #[cfg(unix)]
        let resolve = resolve::resolve;
        #[cfg(windows)]
        let resolve = windows::resolve;
        if access == Access::Create {
            let requested = resolve::collapse(requested).ok_or(Reason::OutsideRoots)?;
            let name = requested.file_name().ok_or(Reason::NotRegularFile)?;
            let parent = requested.parent().ok_or(Reason::OutsideRoots)?;
            Ok(resolve(parent, true, &link_allowed)?.join(name))
        } else {
            resolve(requested, false, &link_allowed)
        }
    }

    /// Refuses access on platforms without a confined backend.
    #[cfg(not(any(unix, windows)))]
    fn resolve_access(&self, _: &Path, _: Access) -> Result<PathBuf, Reason> {
        Err(Reason::Unsupported)
    }

    /// The roots an access may use: read roots and write roots for a read, write roots otherwise.
    fn allowed(&self, access: Access) -> impl Iterator<Item = &Root> {
        let (read, write) = match access {
            Access::Read => (self.read.as_slice(), self.write.as_slice()),
            Access::Write | Access::Create => (&[][..], self.write.as_slice()),
        };
        read.iter().chain(write)
    }

    /// The most specific allowed root that contains `target`.
    fn pick_root(&self, access: Access, target: &Path) -> Option<&Root> {
        self.allowed(access).filter(|root| target.starts_with(&root.path)).max_by_key(|root| root.path.components().count())
    }

    /// Collects the root paths shown in a refusal.
    fn roots_for(&self, access: Access) -> Vec<PathBuf> {
        self.allowed(access).map(|root| root.path.clone()).collect()
    }
}

/// Opens a file through its held Unix root.
#[cfg(unix)]
fn open_in(root: &Root, relative: &Path, access: Access) -> Result<File, Reason> {
    use std::os::fd::AsFd;
    open::open_beneath(root.dir.as_fd(), relative, access)
}

/// Opens a file through its held Windows root.
#[cfg(windows)]
fn open_in(root: &Root, relative: &Path, access: Access) -> Result<File, Reason> {
    windows::open_beneath(&root.dir, &root.path, relative, access)
}

/// Rejects opens on platforms without a confined backend.
#[cfg(not(any(unix, windows)))]
fn open_in(root: &Root, relative: &Path, access: Access) -> Result<File, Reason> {
    let _ = (root, relative, access);
    Err(Reason::Unsupported)
}

/// A file opened by a confined access. Reads, writes and seeks go to the file.
#[derive(Debug)]
pub struct OpenFile {
    file: File,
    access: Access,
}

impl OpenFile {
    /// The access this handle was opened for.
    #[must_use]
    pub fn access(&self) -> Access {
        self.access
    }

    /// The file, for code that needs a `std::fs::File`.
    #[must_use]
    pub fn as_file(&self) -> &File {
        &self.file
    }

    /// Gives up the handle and returns the file.
    #[must_use]
    pub fn into_file(self) -> File {
        self.file
    }
}

impl Read for OpenFile {
    /// Reads from the held file.
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.file.read(buf)
    }
}

impl Write for OpenFile {
    /// Writes to the held file.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    /// Flushes the held file.
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for OpenFile {
    /// Seeks in the held file.
    fn seek(&mut self, pos: SeekFrom) -> io::Result<u64> {
        self.file.seek(pos)
    }
}

/// Why an access was refused.
#[derive(Debug)]
#[non_exhaustive]
pub enum Reason {
    /// The resolved path is not inside a root that allows this access.
    OutsideRoots,
    /// The path is a UNC, WebDAV, verbatim or device-namespace path. Refused before resolution.
    NetworkPath,
    /// A component is a device name such as `NUL`, `COM1` or `CONIN$`. Refused before resolution.
    DeviceName,
    /// A Windows name ends in a period or space. Other programs drop it, so they could not open or delete the file.
    TrimmedName,
    /// A Windows path relies on a current drive or drive-specific working directory.
    DriveRelative,
    /// The volume is unavailable, remote, or does not support reliable hard-link checks.
    UnsupportedVolume,
    /// A symbolic link on the way to the file leads outside the root, or can't be followed.
    Link,
    /// The file has more than one link, so another name reaches it.
    HardLink {
        /// The link count the handle reported.
        links: u64,
    },
    /// The path names something other than a regular file, such as a directory.
    NotRegularFile,
    /// Confined opens are not implemented on this platform yet.
    Unsupported,
    /// The file system reported an error.
    Io(io::Error),
}

#[cfg(any(unix, windows))]
impl Reason {
    /// Accepts the platform's link count only when it identifies a single name.
    fn require_single_link(count: impl Into<u64>) -> Result<(), Self> {
        let links = count.into();
        if links == 1 { Ok(()) } else { Err(Self::HardLink { links }) }
    }
}

impl fmt::Display for Reason {
    /// Formats this value for a diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideRoots => f.write_str("the path is outside the roots that allow this access"),
            Self::NetworkPath => f.write_str("network and verbatim paths are refused"),
            Self::DeviceName => f.write_str("device names are refused"),
            Self::TrimmedName => f.write_str("names ending in a period or space are refused"),
            Self::DriveRelative => f.write_str("drive-relative and current-drive paths are refused"),
            Self::UnsupportedVolume => f.write_str("the drive is unavailable, remote, or not an NTFS volume with hard links"),
            Self::Link => f.write_str("a link on the path leads outside the root or can't be followed"),
            Self::HardLink { links } => write!(f, "the file has {links} links, and hard links are refused"),
            Self::NotRegularFile => f.write_str("only regular files can be opened"),
            Self::Unsupported => f.write_str("confined file access is not available on this platform yet"),
            Self::Io(source) => write!(f, "{source}"),
        }
    }
}

/// A confined access that was refused. It names the path, the access and the roots, and never
/// falls back to another location.
#[derive(Debug)]
pub struct Refusal {
    path: PathBuf,
    access: Access,
    roots: Vec<PathBuf>,
    reason: Reason,
}

impl Refusal {
    /// Captures the request and its applicable roots.
    fn new(path: &Path, access: Access, roots: Vec<PathBuf>, reason: Reason) -> Self {
        Self { path: path.to_path_buf(), access, roots, reason }
    }

    /// The path as the caller gave it.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The access that was refused.
    #[must_use]
    pub fn access(&self) -> Access {
        self.access
    }

    /// The roots that allow this access, with their links resolved.
    #[must_use]
    pub fn roots(&self) -> &[PathBuf] {
        &self.roots
    }

    /// Why it was refused.
    #[must_use]
    pub fn reason(&self) -> &Reason {
        &self.reason
    }
}

impl fmt::Display for Refusal {
    /// Formats this value for a diagnostic.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} of {} refused: {}; roots: [{}]",
            self.access,
            self.path.display(),
            self.reason,
            self.roots.iter().map(|root| root.display().to_string()).collect::<Vec<_>>().join(", ")
        )
    }
}

impl std::error::Error for Refusal {
    /// Returns the underlying file-system error when one is available.
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.reason {
            Reason::Io(source) => Some(source),
            _ => None,
        }
    }
}
