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
//! Status: confined opens are implemented on Unix only. On other platforms, a path that passes the
//! text checks is refused with [`Reason::Unsupported`], so nothing is opened.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[cfg(unix)]
mod open;
mod resolve;
mod text;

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
    /// A root could not be examined or opened.
    Io {
        /// The root as it was given.
        path: PathBuf,
        /// The underlying error.
        source: io::Error,
    },
}

impl fmt::Display for RootError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(path) => write!(f, "root {} does not exist", path.display()),
            Self::NotADirectory(path) => write!(f, "root {} is not a directory", path.display()),
            Self::NoReadRoot => f.write_str("an agent entry point needs --automation-read-root"),
            Self::NoWriteRoot => f.write_str("an agent entry point needs --automation-write-root"),
            Self::Io { path, source } => write!(f, "root {}: {source}", path.display()),
        }
    }
}

impl std::error::Error for RootError {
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
    /// The root with its links resolved. Every containment check compares against this.
    path: PathBuf,
    /// The root's descriptor. Opens are made beneath it, so the root can't be swapped under them.
    #[cfg(unix)]
    dir: std::os::fd::OwnedFd,
}

impl Root {
    fn open(path: &Path) -> Result<Self, RootError> {
        let metadata = fs::metadata(path).map_err(|source| root_io(path, source))?;
        if !metadata.is_dir() {
            return Err(RootError::NotADirectory(path.to_path_buf()));
        }
        let canonical = fs::canonicalize(path).map_err(|source| root_io(path, source))?;
        #[cfg(unix)]
        let dir = open::open_root(&canonical).map_err(|source| root_io(path, source))?;
        Ok(Self {
            path: canonical,
            #[cfg(unix)]
            dir,
        })
    }
}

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
    /// already exists.
    pub fn create(&self, path: impl AsRef<Path>) -> Result<OpenFile, Refusal> {
        self.access(path.as_ref(), Access::Create)
    }

    fn access(&self, path: &Path, access: Access) -> Result<OpenFile, Refusal> {
        let refuse = |reason| Refusal::new(path, access, self.roots_for(access), reason);
        if let Some(reason) = text::refused_by_name(path) {
            return Err(refuse(reason));
        }
        let Some(base) = self.write.first().or_else(|| self.read.first()) else {
            return Err(refuse(Reason::OutsideRoots));
        };
        let target = resolve::resolve(&base.path.join(path)).map_err(refuse)?;
        let Some(root) = self.pick_root(access, &target) else {
            return Err(refuse(Reason::OutsideRoots));
        };
        let Ok(relative) = target.strip_prefix(&root.path) else {
            return Err(refuse(Reason::OutsideRoots));
        };
        let file = open_in(root, relative, access).map_err(refuse)?;
        Ok(OpenFile { file, access })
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

    fn roots_for(&self, access: Access) -> Vec<PathBuf> {
        self.allowed(access).map(|root| root.path.clone()).collect()
    }
}

#[cfg(unix)]
fn open_in(root: &Root, relative: &Path, access: Access) -> Result<File, Reason> {
    use std::os::fd::AsFd;
    open::open_beneath(root.dir.as_fd(), relative, access)
}

#[cfg(not(unix))]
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
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.file.read(buf)
    }
}

impl Write for OpenFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

impl Seek for OpenFile {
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

impl fmt::Display for Reason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutsideRoots => f.write_str("the path is outside the roots that allow this access"),
            Self::NetworkPath => f.write_str("network and verbatim paths are refused"),
            Self::DeviceName => f.write_str("device names are refused"),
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
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match &self.reason {
            Reason::Io(source) => Some(source),
            _ => None,
        }
    }
}
