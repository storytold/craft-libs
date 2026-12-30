//! The verified model download loop.
//!
//! A download starts only when [`Consent::permits`] is true for the exact manifest. Each file
//! goes to a hidden per-call temporary file, is bounded by the size the manifest records, is
//! checked against that size and SHA-256, and only then renamed. A failed transfer removes its
//! own temporary file and publishes no provenance sidecar.
//!
//! One install owns a directory at a time: an operating-system lock on a hidden file, held from
//! the first cache check to the sidecar, refuses a concurrent call with [`DownloadError::Busy`].
//! An interrupted install is not rolled back — files that finished stay installed and a retry
//! re-verifies them — and the sidecar is written only after every file is verified, so a sidecar
//! left by an earlier revision does not establish readiness. Readiness is
//! [`crate::manifest::check_dir`], which re-hashes every file against one manifest; an installer
//! that replaces an installed revision in place is expected to be re-run until both files verify.
//! The next install attempts (best effort) to reclaim every hidden
//! `.craft-ai-vlm-part.{name}.{pid}.{attempt}.part` temporary file in the folder, whatever
//! manifest entry it belonged to, because the lock guarantees no live install owns any of them;
//! a listing or removal error is ignored, so a leftover may stay.
//!
//! The model folder is opened once as a directory handle (no-follow on Unix and Windows) and
//! every create, verification, rename and sidecar write happens relative to that handle, so a
//! folder renamed and replaced by a symlink during an install receives none of the files: the
//! writes stay in the directory that was opened. Each final name is opened without following a
//! link as well.
//!
//! The lock file honours the creating process's umask. Targets that are neither Unix nor Windows
//! have no no-follow directory handle, so `download_with` refuses an install there with an
//! `Unsupported` error; the lock open also refuses an existing lock file rather than following a
//! substituted link, so a readiness check reports the folder as `Incomplete` rather than corrupt.

use std::io::Write;
use std::path::{Path, PathBuf};

#[cfg(any(unix, windows))]
use cap_fs_ext::{FollowSymlinks, OpenOptionsFollowExt};
#[cfg(any(unix, windows))]
use cap_std::fs::Dir;
use serde_json::json;

use crate::consent::Consent;
use crate::manifest::{ManifestError, ModelFile, ModelManifest, VerifyError, sha256_hex, verify_handle};

/// A transport failure: DNS, TLS, an HTTP status, an over-long body, or a body that stopped.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportError {
    message: String,
    oversized: bool,
}

impl TransportError {
    pub fn new(message: impl Into<String>) -> Self {
        let mut message = message.into();
        if message.chars().count() > 400 {
            message = message.chars().take(400).collect();
        }
        Self { message, oversized: false }
    }

    /// The source had more bytes than the manifest entry allows.
    pub fn oversized(limit: u64) -> Self {
        Self { message: format!("the file is larger than the {limit} bytes its manifest entry declares"), oversized: true }
    }

    /// True when the failure is a body past the manifest entry's byte limit, so an installer can
    /// report [`DownloadError::Oversized`] rather than a generic transport failure.
    pub fn is_oversized(&self) -> bool {
        self.oversized
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl std::fmt::Display for TransportError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for TransportError {}

/// Where a model file comes from. Implementations write the body to `sink`; the caller bounds
/// how many bytes the sink accepts.
pub trait Transport {
    /// Fetch `file.url` into `sink`. A transport must write at most `file.bytes` bytes and refuse
    /// a body that is larger, and it must apply the URL policy to every redirect hop. Acceptance
    /// and the directory-wide install belong to [`download_with`], not to a transport.
    fn fetch(&self, file: &ModelFile, sink: &mut dyn Write) -> Result<(), TransportError>;
}

/// Why a model download could not finish.
#[derive(Debug)]
pub enum DownloadError {
    ConsentRequired,
    Manifest(ManifestError),
    UnsafeDestination(String),
    Io(std::io::Error),
    Transport { file: String, problem: TransportError },
    Oversized { file: String, expected: u64 },
    Short { file: String, expected: u64, got: u64 },
    Verify { file: String, problem: VerifyError },
    Busy(PathBuf),
}

impl std::fmt::Display for DownloadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DownloadError::ConsentRequired => f.write_str("the model download has not been accepted"),
            DownloadError::Manifest(error) => write!(f, "the model manifest is damaged: {error}"),
            DownloadError::UnsafeDestination(path) => write!(f, "refusing to write through {path}"),
            DownloadError::Io(error) => write!(f, "disk error: {error}"),
            DownloadError::Transport { file, problem } => write!(f, "{file}: {problem}"),
            DownloadError::Oversized { file, expected } => write!(f, "{file}: the body is larger than the manifest's {expected} bytes"),
            DownloadError::Short { file, expected, got } => write!(f, "{file}: got {got} bytes, the manifest says {expected}"),
            DownloadError::Verify { file, problem } => write!(f, "{file}: {problem}"),
            DownloadError::Busy(dir) => write!(f, "another model install is using {}", dir.display()),
        }
    }
}

impl std::error::Error for DownloadError {}

impl From<ManifestError> for DownloadError {
    fn from(error: ManifestError) -> Self {
        DownloadError::Manifest(error)
    }
}

impl From<std::io::Error> for DownloadError {
    fn from(error: std::io::Error) -> Self {
        DownloadError::Io(error)
    }
}

/// A writer that refuses a byte past `remaining`: the bound [`Transport::fetch`] applies even
/// when a caller does not wrap the sink itself.
#[cfg(any(test, all(not(target_arch = "wasm32"), feature = "download")))]
struct BoundedWriter<'a> {
    inner: &'a mut dyn Write,
    remaining: u64,
    exceeded: bool,
}

#[cfg(any(test, all(not(target_arch = "wasm32"), feature = "download")))]
impl Write for BoundedWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() as u64 > self.remaining {
            self.exceeded = true;
            return Err(std::io::Error::other("body larger than the manifest's size"));
        }
        let written = self.inner.write(buf)?;
        self.remaining = self.remaining.saturating_sub(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// A writer that refuses a byte past `remaining`.
#[cfg(any(unix, windows))]
struct LimitedWriter<W: Write> {
    inner: W,
    remaining: u64,
    exceeded: bool,
}

#[cfg(any(unix, windows))]
impl<W: Write> Write for LimitedWriter<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() as u64 > self.remaining {
            self.exceeded = true;
            return Err(std::io::Error::other("body larger than the manifest's size"));
        }
        let written = self.inner.write(buf)?;
        self.remaining = self.remaining.saturating_sub(written as u64);
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// The hidden file a directory's install lock is taken on. A manifest file name can never be
/// this (a name starts with a letter), and the file itself carries no state: the lock is held
/// by the operating system, which releases it if the holder exits.
pub(crate) const LOCK: &str = ".craft-ai-vlm-install.lock";

/// The installer's temporary-file namespace: every file it creates starts with this prefix, so
/// cleanup selects only files it owns and leaves an app's own `.other.1.0.part` alone.
const PART_PREFIX: &str = ".craft-ai-vlm-part.";

/// Windows open flag: open the entry itself, not a reparse point it names.
#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
/// Windows open flag: allow opening a directory handle.
#[cfg(windows)]
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
/// Windows share mode: other readers may open the directory handle.
#[cfg(windows)]
const FILE_SHARE_READ: u32 = 0x0000_0001;
/// Windows share mode: other writers may open the directory handle; delete/rename access is
/// deliberately left out so the directory cannot move underneath the handle.
#[cfg(windows)]
const FILE_SHARE_WRITE: u32 = 0x0000_0002;
/// Windows attribute set on a reparse point (a symlink or junction).
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// The right to install into one directory, held from the first cache check to the sidecar.
///
/// Without it two accepted manifests with the same file names and different digests can
/// interleave — A installs `a.bin`, B installs both and publishes its sidecar, then A renames
/// its `b.bin` over B's — and both return success over a directory that matches neither.
///
/// The exclusion is an advisory lock the operating system holds on the lock file, so there is no
/// lease to expire and no reclamation to race: a holder that crashes, is killed or is suspended
/// cannot be mistaken for a dead one. A second call is refused with [`DownloadError::Busy`]
/// rather than waited on, so an unattended install never blocks.
pub(crate) struct DirectoryLock {
    file: std::fs::File,
}

/// Open the directory's lock file, creating it if needed and refusing a symlink at its path.
fn open_lock(dir: &Path) -> Result<std::fs::File, DownloadError> {
    let path = dir.join(LOCK);
    // `create_new` is exclusive, so a planted symlink (dangling or not) makes it fail instead
    // of being followed.
    match std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&path) {
        Ok(file) => Ok(file),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => open_existing_lock(&path),
        Err(error) => Err(error.into()),
    }
}

/// The lock file is created with the process's umask, so an account the umask excludes cannot
/// open or lock it; an account that can read it but not write it (for example an installer under
/// another identity in a shared folder) opens it read-only instead — `flock` needs no write
/// access — which [`open_lock_read_only`] provides.
fn open_lock_for_lock(dir: &Path) -> Result<std::fs::File, DownloadError> {
    match open_lock(dir) {
        Ok(file) => Ok(file),
        Err(error) => match open_lock_read_only(dir) {
            Ok(file) => Ok(file),
            Err(_) => Err(error),
        },
    }
}

/// Open an existing lock file without following a symlink substituted after the create attempt:
/// on unix `O_NOFOLLOW` refuses it atomically and on Windows `FILE_FLAG_OPEN_REPARSE_POINT`
/// opens the entry itself, whose reparse-point attribute is then refused. Targets with neither
/// have no atomic no-follow open, so they refuse an existing lock file (an `Unsupported` error,
/// not a corrupt model): the first install there can create the lock, but reusing it is not
/// supported.
fn open_existing_lock(path: &Path) -> Result<std::fs::File, DownloadError> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        match std::fs::OpenOptions::new().read(true).write(true).create(false).custom_flags(libc::O_NOFOLLOW).open(path) {
            Ok(file) => {
                if file.metadata().map(|meta| meta.is_file()).unwrap_or(false) {
                    Ok(file)
                } else {
                    Err(DownloadError::UnsafeDestination(format!("{} (not a regular file)", path.display())))
                }
            }
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                Err(DownloadError::UnsafeDestination(format!("{} (a symlink)", path.display())))
            }
            Err(error) => Err(error.into()),
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

        let file = std::fs::OpenOptions::new().read(true).write(true).create(false).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path)?;
        let meta = file.metadata()?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(DownloadError::UnsafeDestination(format!("{} (a reparse point)", path.display())));
        }
        if !meta.is_file() {
            return Err(DownloadError::UnsafeDestination(format!("{} (not a regular file)", path.display())));
        }
        Ok(file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        // No atomic no-follow open exists on this platform, so an existing lock file is refused
        // rather than opened through a path a substitution could have changed after a check.
        // The error is `Unsupported`, not `UnsafeDestination`, so a readiness check reports the
        // folder as `Incomplete` (a limitation of the platform) rather than corrupt model data.
        Err(unsupported_lock_reuse(path))
    }
}

/// The error for an existing lock file on a target with no atomic no-follow open.
#[cfg(not(any(unix, windows)))]
fn unsupported_lock_reuse(path: &Path) -> DownloadError {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        format!("{}: this platform cannot reuse an existing lock file without following links", path.display()),
    )
    .into()
}

impl DirectoryLock {
    /// The exclusive lock a test takes through the same directory handle an install uses.
    #[cfg(test)]
    pub(crate) fn acquire(dir: &Path) -> Result<Self, DownloadError> {
        #[cfg(any(unix, windows))]
        {
            InstallDir::open(dir)?.lock()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let file = open_lock_for_lock(dir)?;
            match file.try_lock() {
                Ok(()) => Ok(DirectoryLock { file }),
                Err(std::fs::TryLockError::WouldBlock) => Err(DownloadError::Busy(dir.to_path_buf())),
                Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
            }
        }
    }

    /// A shared lock a readiness check holds while it hashes. Checks run together; an install's
    /// exclusive lock makes them report busy instead of hashing a half-replaced folder, and a
    /// check in progress makes a concurrent install busy rather than interleaved.
    pub(crate) fn acquire_shared(dir: &Path) -> Result<Self, DownloadError> {
        let file = open_lock_for_lock(dir)?;
        match file.try_lock_shared() {
            Ok(()) => Ok(DirectoryLock { file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(DownloadError::Busy(dir.to_path_buf())),
            Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }
}

impl Drop for DirectoryLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

/// Open an existing lock file read-only without following a symlink: a shared lock only needs
/// read access, so a reader without write permission on the lock file can still coordinate.
fn open_lock_read_only(dir: &Path) -> Result<std::fs::File, DownloadError> {
    let path = dir.join(LOCK);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;

        // `O_NONBLOCK`: a FIFO at the lock path must not make this read-only open wait for a
        // writer; the metadata check on the opened handle refuses a non-regular file.
        match std::fs::OpenOptions::new().read(true).create(false).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(&path) {
            Ok(file) => {
                if file.metadata().map(|meta| meta.is_file()).unwrap_or(false) {
                    Ok(file)
                } else {
                    Err(DownloadError::UnsafeDestination(format!("{} (not a regular file)", path.display())))
                }
            }
            Err(error) if error.raw_os_error() == Some(libc::ELOOP) => {
                Err(DownloadError::UnsafeDestination(format!("{} (a symlink)", path.display())))
            }
            Err(error) => Err(error.into()),
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

        let file = std::fs::OpenOptions::new().read(true).create(false).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&path)?;
        let meta = file.metadata()?;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(DownloadError::UnsafeDestination(format!("{} (a reparse point)", path.display())));
        }
        if !meta.is_file() {
            return Err(DownloadError::UnsafeDestination(format!("{} (not a regular file)", path.display())));
        }
        Ok(file)
    }
    #[cfg(not(any(unix, windows)))]
    {
        // Fail closed: without an atomic no-follow open this branch would race a substitution.
        Err(unsupported_lock_reuse(&path))
    }
}

/// The model folder opened once as a directory capability.
///
/// Every create, verification, rename and sidecar write below resolves through [`Dir`], never
/// through an ambient path built from `dir` again: a folder renamed mid-install keeps its open
/// handle, so the files still land in that directory rather than in whatever replaces its path.
#[cfg(any(unix, windows))]
struct InstallDir {
    dir: Dir,
    path: PathBuf,
}

#[cfg(unix)]
fn open_dir_nofollow(path: &Path) -> Result<Dir, DownloadError> {
    use std::os::unix::fs::OpenOptionsExt;

    // `O_NOFOLLOW` refuses a symlink planted before this open, `O_DIRECTORY` refuses a file, and
    // `O_CLOEXEC` keeps the handle out of a spawned child.
    match std::fs::OpenOptions::new().read(true).custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC).open(path) {
        Ok(file) => Ok(Dir::from_std_file(file)),
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => Err(DownloadError::UnsafeDestination(format!("{} (a symlink)", path.display()))),
        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
fn open_dir_nofollow(path: &Path) -> Result<Dir, DownloadError> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};

    // Open the entry itself, not a reparse point it names, without `FILE_SHARE_DELETE`: the
    // latter stops another process renaming or deleting the directory while it is open.
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .open(path)?;
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(DownloadError::UnsafeDestination(format!("{} (a reparse point)", path.display())));
    }
    if !meta.is_dir() {
        return Err(DownloadError::UnsafeDestination(format!("{} (not a directory)", path.display())));
    }
    Ok(Dir::from_std_file(file))
}

#[cfg(any(unix, windows))]
impl InstallDir {
    fn open(path: &Path) -> Result<Self, DownloadError> {
        Ok(Self { dir: open_dir_nofollow(path)?, path: path.to_path_buf() })
    }

    /// Take the directory's exclusive install lock through the same handle every write uses.
    fn lock(&self) -> Result<DirectoryLock, DownloadError> {
        let file = open_lock_for_lock_in(&self.dir, &self.path)?;
        match file.try_lock() {
            Ok(()) => Ok(DirectoryLock { file }),
            Err(std::fs::TryLockError::WouldBlock) => Err(DownloadError::Busy(self.path.clone())),
            Err(std::fs::TryLockError::Error(error)) => Err(error.into()),
        }
    }

    /// Remove temporary files an install left behind, whatever manifest entry they belonged to.
    /// Called with the directory lock held, so no live install owns any of them: a process killed
    /// mid-transfer releases the lock but leaves its `PART_PREFIX{name}.{pid}.{attempt}.part` file,
    /// and an app that abandons an interrupted revision for another one would otherwise strand
    /// that space. Only files in the installer's own `PART_PREFIX` namespace with a numeric pid
    /// and attempt are selected, so an app's `.other.1.0.part` or `.m.gguf.backup.part` is left
    /// alone; a part file from any earlier naming scheme outside this namespace is not reclaimed.
    /// Listing or removal errors are ignored: this is a best-effort cleanup, not a guarantee.
    fn remove_stale_parts(&self) {
        let Ok(entries) = self.dir.entries() else { return };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            let Some(rest) = name.strip_prefix(PART_PREFIX).and_then(|rest| rest.strip_suffix(".part")) else { continue };
            let parts: Vec<&str> = rest.split('.').collect();
            let is_ours = parts.len() >= 3 && is_number(parts[parts.len() - 1]) && is_number(parts[parts.len() - 2]);
            if is_ours {
                let _ = entry.remove_file();
            }
        }
    }

    /// Open one file inside the directory without following a link at its name.
    fn open_existing(&self, name: &str) -> std::io::Result<cap_std::fs::File> {
        let mut options = cap_std::fs::OpenOptions::new();
        options.read(true).follow(FollowSymlinks::No);
        #[cfg(unix)]
        {
            use cap_std::fs::OpenOptionsExt;
            // `O_NONBLOCK` keeps a FIFO at the name from blocking the open before its type is
            // inspected; `O_NOFOLLOW` refuses a symlink in the same open.
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        #[cfg(windows)]
        {
            use cap_std::fs::OpenOptionsExt;
            options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        }
        self.dir.open_with(name, &options)
    }

    /// Check one file against `file` through the directory handle.
    fn verify(&self, name: &str, file: &ModelFile) -> Result<(), VerifyError> {
        let handle = self.open_existing(name).map_err(|error| {
            if error.kind() == std::io::ErrorKind::NotFound {
                VerifyError::Missing { name: file.name.clone() }
            } else {
                VerifyError::Io { name: file.name.clone(), problem: error.to_string() }
            }
        })?;
        verify_handle(handle.into_std(), file)
    }

    /// A hidden temporary file this call owns in the installer's own namespace, created
    /// exclusively inside the open directory.
    ///
    /// The file is opened with `create_new` without following links, so a name another process
    /// has taken — including a planted symlink, whose `exists()` is false while `create_new`
    /// still refuses it — is stepped over instead of being written through. The caller keeps the
    /// handle and writes through it, so the bytes cannot land in another file.
    fn create_temp(&self, name: &str) -> std::io::Result<(String, cap_std::fs::File)> {
        let pid = std::process::id();
        let mut last = std::io::Error::other("no temporary file name was free");
        for attempt in 0..64u32 {
            let temp_name = format!("{PART_PREFIX}{name}.{pid}.{attempt}.part");
            let mut options = cap_std::fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use cap_std::fs::OpenOptionsExt;
                options.custom_flags(libc::O_NOFOLLOW);
            }
            #[cfg(windows)]
            {
                use cap_std::fs::OpenOptionsExt;
                options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
            }
            match self.dir.open_with(&temp_name, &options) {
                Ok(file) => return Ok((temp_name, file)),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => last = error,
                Err(error) => return Err(error),
            }
        }
        Err(last)
    }

    fn fetch_one<T: Transport>(
        &self,
        transport: &T,
        file: &ModelFile,
        part: &str,
        handle: cap_std::fs::File,
        destination: &str,
    ) -> Result<(), DownloadError> {
        let mut writer = LimitedWriter { inner: std::io::BufWriter::new(handle.into_std()), remaining: file.bytes, exceeded: false };
        let fetched = transport.fetch(file, &mut writer);
        let flushed = writer.flush();
        let exceeded = writer.exceeded;
        drop(writer);
        if exceeded {
            return Err(DownloadError::Oversized { file: file.name.clone(), expected: file.bytes });
        }
        if let Err(problem) = fetched {
            return Err(if problem.is_oversized() {
                DownloadError::Oversized { file: file.name.clone(), expected: file.bytes }
            } else {
                DownloadError::Transport { file: file.name.clone(), problem }
            });
        }
        flushed?;
        let got = self.dir.symlink_metadata(part).map(|meta| meta.len()).unwrap_or(0);
        if got != file.bytes {
            let _ = self.dir.remove_file(part);
            return Err(DownloadError::Short { file: file.name.clone(), expected: file.bytes, got });
        }
        self.verify(part, file).map_err(|problem| {
            let _ = self.dir.remove_file(part);
            DownloadError::Verify { file: file.name.clone(), problem }
        })?;
        self.dir.rename(part, &self.dir, destination)?;
        Ok(())
    }

    /// Write the provenance sidecar after every file verified.
    ///
    /// The sidecar's temporary file is created exclusively, so a planted symlink at its name is
    /// stepped over instead of written through, and the bytes go to the file this call opened.
    fn write_sidecar(&self, manifest: &ModelManifest) -> std::io::Result<()> {
        let body = json!({
            "id": manifest.id,
            "revision": manifest.revision,
            "manifest": manifest,
            "fingerprint": crate::consent::fingerprint(manifest).ok(),
        });
        let bytes = serde_json::to_vec_pretty(&body).unwrap_or_else(|_| sha256_hex(manifest.id.as_bytes()).into_bytes());
        let (tmp, mut out) = self.create_temp(crate::manifest::SIDECAR)?;
        let written = out.write_all(&bytes).and_then(|()| out.flush());
        drop(out);
        if let Err(error) = written {
            let _ = self.dir.remove_file(&tmp);
            return Err(error);
        }
        if let Err(error) = self.dir.rename(&tmp, &self.dir, crate::manifest::SIDECAR) {
            let _ = self.dir.remove_file(&tmp);
            return Err(error);
        }
        Ok(())
    }
}

#[cfg(any(unix, windows))]
fn is_number(part: &str) -> bool {
    !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit())
}

/// Download every missing file of `manifest` into `dir`, reporting `(done, total)` bytes, then
/// write the provenance sidecar. The consent gate runs before any filesystem or transport work.
pub fn download_with<T: Transport>(
    consent: &Consent,
    manifest: &ModelManifest,
    dir: &Path,
    transport: &T,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), DownloadError> {
    if !consent.permits(manifest) {
        return Err(DownloadError::ConsentRequired);
    }
    manifest.validate()?;
    // Strip trailing separators and `.` components before inspecting: `symlink_metadata("m/")`
    // and `symlink_metadata("m/.")` resolve the final component, so a symlink at `m` would be
    // inspected through its target (and the install paths would then enter it too).
    let normalized = dir.components().collect::<PathBuf>();
    let dir = normalized.as_path();
    #[cfg(any(unix, windows))]
    {
        install_into_dir(manifest, dir, transport, progress)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (transport, progress);
        Err(unsupported_install(dir))
    }
}

#[cfg(not(any(unix, windows)))]
fn unsupported_install(path: &Path) -> DownloadError {
    std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        format!("{}: this platform has no no-follow directory handle for a model install", path.display()),
    )
    .into()
}

#[cfg(any(unix, windows))]
fn install_into_dir<T: Transport>(
    manifest: &ModelManifest,
    dir: &Path,
    transport: &T,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<(), DownloadError> {
    if std::fs::symlink_metadata(dir).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(DownloadError::UnsafeDestination(format!("{} (a symlink)", dir.display())));
    }
    std::fs::create_dir_all(dir)?;
    // Opened once and held for the whole install: the lock, every destination check and write,
    // every rename and the sidecar resolve through this handle, never through `dir` again.
    let install = InstallDir::open(dir)?;
    // Held from the first cache check to the sidecar: two installs cannot interleave here, so a
    // successful return leaves the directory consistent with the sidecar it published. The binding
    // has to live to the end of the function, not be dropped here.
    let _lock = install.lock()?;
    install.remove_stale_parts();
    let total = manifest.total_bytes();
    let mut done = 0u64;
    for file in &manifest.files {
        let name = file.safe_name().ok_or_else(|| ManifestError::UnsafeName(file.name.clone()))?;
        if install.dir.symlink_metadata(name).is_ok_and(|meta| meta.is_symlink()) {
            return Err(DownloadError::UnsafeDestination(dir.join(name).display().to_string()));
        }
        if install.verify(name, file).is_ok() {
            done = done.saturating_add(file.bytes).min(total);
            progress(done, total);
            continue;
        }
        // The temporary file belongs to this call alone: hidden, so no manifest entry can name
        // it, and created exclusively inside the open directory, so a planted symlink or a stale
        // file is never written through.
        let (part, handle) = install.create_temp(name)?;
        let outcome = install.fetch_one(transport, file, &part, handle, name);
        match outcome {
            Ok(()) => {
                done = done.saturating_add(file.bytes).min(total);
                progress(done, total);
            }
            Err(error) => {
                let _ = install.dir.remove_file(&part);
                return Err(error);
            }
        }
    }
    install.write_sidecar(manifest)?;
    progress(total, total);
    Ok(())
}

#[cfg(any(unix, windows))]
fn open_lock_for_lock_in(dir: &Dir, path: &Path) -> Result<std::fs::File, DownloadError> {
    match open_lock_in(dir, path) {
        Ok(file) => Ok(file),
        Err(error) => match open_lock_read_only_in(dir, path) {
            Ok(file) => Ok(file),
            Err(_) => Err(error),
        },
    }
}

#[cfg(any(unix, windows))]
fn open_lock_in(dir: &Dir, path: &Path) -> Result<std::fs::File, DownloadError> {
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use cap_std::fs::OpenOptionsExt;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    match dir.open_with(LOCK, &options) {
        Ok(file) => Ok(file.into_std()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => open_existing_lock_in(dir, path),
        Err(error) => Err(error.into()),
    }
}

#[cfg(unix)]
fn open_existing_lock_in(dir: &Dir, path: &Path) -> Result<std::fs::File, DownloadError> {
    use cap_std::fs::OpenOptionsExt;

    let lock = path.join(LOCK);
    if dir.symlink_metadata(LOCK).is_ok_and(|meta| meta.is_symlink()) {
        return Err(DownloadError::UnsafeDestination(format!("{} (a symlink)", lock.display())));
    }
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true).write(true).follow(FollowSymlinks::No).custom_flags(libc::O_NOFOLLOW);
    match dir.open_with(LOCK, &options) {
        Ok(file) => {
            let file = file.into_std();
            if file.metadata().map(|meta| meta.is_file()).unwrap_or(false) {
                Ok(file)
            } else {
                Err(DownloadError::UnsafeDestination(format!("{} (not a regular file)", lock.display())))
            }
        }
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => Err(DownloadError::UnsafeDestination(format!("{} (a symlink)", lock.display()))),
        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
fn open_existing_lock_in(dir: &Dir, path: &Path) -> Result<std::fs::File, DownloadError> {
    use std::os::windows::fs::MetadataExt;

    use cap_std::fs::OpenOptionsExt;

    let lock = path.join(LOCK);
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true).write(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    let file = dir.open_with(LOCK, &options)?.into_std();
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(DownloadError::UnsafeDestination(format!("{} (a reparse point)", lock.display())));
    }
    if !meta.is_file() {
        return Err(DownloadError::UnsafeDestination(format!("{} (not a regular file)", lock.display())));
    }
    Ok(file)
}

#[cfg(unix)]
fn open_lock_read_only_in(dir: &Dir, path: &Path) -> Result<std::fs::File, DownloadError> {
    use cap_std::fs::OpenOptionsExt;

    let lock = path.join(LOCK);
    if dir.symlink_metadata(LOCK).is_ok_and(|meta| meta.is_symlink()) {
        return Err(DownloadError::UnsafeDestination(format!("{} (a symlink)", lock.display())));
    }
    let mut options = cap_std::fs::OpenOptions::new();
    // `O_NONBLOCK`: a FIFO at the lock path must not make this read-only open wait for a writer;
    // the metadata check on the opened handle refuses a non-regular file.
    options.read(true).follow(FollowSymlinks::No).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    match dir.open_with(LOCK, &options) {
        Ok(file) => {
            let file = file.into_std();
            if file.metadata().map(|meta| meta.is_file()).unwrap_or(false) {
                Ok(file)
            } else {
                Err(DownloadError::UnsafeDestination(format!("{} (not a regular file)", lock.display())))
            }
        }
        Err(error) if error.raw_os_error() == Some(libc::ELOOP) => Err(DownloadError::UnsafeDestination(format!("{} (a symlink)", lock.display()))),
        Err(error) => Err(error.into()),
    }
}

#[cfg(windows)]
fn open_lock_read_only_in(dir: &Dir, path: &Path) -> Result<std::fs::File, DownloadError> {
    use std::os::windows::fs::MetadataExt;

    use cap_std::fs::OpenOptionsExt;

    let lock = path.join(LOCK);
    let mut options = cap_std::fs::OpenOptions::new();
    options.read(true).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    let file = dir.open_with(LOCK, &options)?.into_std();
    let meta = file.metadata()?;
    if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(DownloadError::UnsafeDestination(format!("{} (a reparse point)", lock.display())));
    }
    if !meta.is_file() {
        return Err(DownloadError::UnsafeDestination(format!("{} (not a regular file)", lock.display())));
    }
    Ok(file)
}

/// The most redirects one download follows.
#[cfg(all(not(target_arch = "wasm32"), feature = "download"))]
const MAX_REDIRECTS: usize = 5;

/// The HTTPS transport for model files, behind the `download` feature: an app that only enables
/// `http` (or `ai-vlm` on the facade) gets the chat client, not a raw model-host fetcher.
#[cfg(all(not(target_arch = "wasm32"), feature = "download"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct HttpTransport;

#[cfg(all(not(target_arch = "wasm32"), feature = "download"))]
impl HttpTransport {
    /// The transport's agent: finite resolve, connect, header and body deadlines, and redirects
    /// handled by [`HttpTransport::redirect_target`] so the URL policy applies to every hop.
    fn agent() -> ureq::Agent {
        ureq::Agent::config_builder()
            // Every hop is checked by `redirect_target`; ureq must not follow one behind its back.
            .max_redirects(0)
            .timeout_resolve(Some(std::time::Duration::from_secs(15)))
            .timeout_connect(Some(std::time::Duration::from_secs(15)))
            .timeout_recv_response(Some(std::time::Duration::from_secs(60)))
            // Each read resets; this is the stall guard in the middle of a body.
            .timeout_per_read(Some(std::time::Duration::from_secs(60)))
            // The whole body, which reads do not reset: a 1.5 GiB model fits easily.
            .timeout_recv_body(Some(std::time::Duration::from_secs(60 * 60)))
            .build()
            .into()
    }

    /// Where a redirect points, when that URL is HTTPS on an allowlisted model host.
    fn redirect_target(current: &str, location: &str) -> Result<String, TransportError> {
        let next = resolve_redirect(current, location).ok_or_else(|| TransportError::new("the server redirected to an unusable location"))?;
        if !crate::manifest::model_url_allowed(&next) {
            return Err(TransportError::new("refusing a redirect to a URL that is not HTTPS on an allowlisted model host"));
        }
        Ok(next)
    }
}

/// Resolve a `Location` header against the URL that was requested. Only an absolute HTTPS URL or
/// a path relative to the same origin is produced; the caller applies the URL policy to the
/// result.
#[cfg(all(not(target_arch = "wasm32"), feature = "download"))]
fn resolve_redirect(current: &str, location: &str) -> Option<String> {
    let location = location.trim();
    if location.is_empty() {
        return None;
    }
    // An absolute reference has a scheme before any path, query or fragment delimiter; a
    // same-origin path whose query mentions another URL is still relative.
    if location.find("://").is_some_and(|index| !location[..index].contains(['/', '?', '#'])) {
        return Some(location.to_string());
    }
    let (scheme, rest) = current.split_once("://")?;
    let (authority, path) = match rest.find(['/', '?', '#']) {
        Some(index) => (&rest[..index], &rest[index..]),
        None => (rest, "/"),
    };
    if let Some(protocol_relative) = location.strip_prefix("//") {
        return Some(format!("{scheme}://{protocol_relative}"));
    }
    let path_only = path.split(['?', '#']).next().unwrap_or("/");
    if location.starts_with('/') {
        return Some(format!("{scheme}://{authority}{location}"));
    }
    // A query reference replaces the current query; a fragment reference keeps the current path
    // and query (RFC 3986 §5.3) and only replaces the fragment.
    if location.starts_with('?') {
        return Some(format!("{scheme}://{authority}{path_only}{location}"));
    }
    if location.starts_with('#') {
        let base = path.split('#').next().unwrap_or(path_only);
        return Some(format!("{scheme}://{authority}{base}{location}"));
    }
    let directory = match path_only.rfind('/') {
        Some(index) => &path_only[..=index],
        None => "/",
    };
    Some(format!("{scheme}://{authority}{directory}{location}"))
}

#[cfg(all(not(target_arch = "wasm32"), feature = "download"))]
impl Transport for HttpTransport {
    fn fetch(&self, file: &ModelFile, sink: &mut dyn Write) -> Result<(), TransportError> {
        if !crate::manifest::model_url_allowed(&file.url) {
            return Err(TransportError::new("refusing a URL that is not HTTPS on an allowlisted model host"));
        }
        if file.bytes == 0 || file.bytes > crate::manifest::MAX_FILE_BYTES {
            return Err(TransportError::new("refusing a file whose declared size is outside the manifest limit"));
        }
        let agent = Self::agent();
        let mut current = file.url.clone();
        for hop in 0..=MAX_REDIRECTS {
            let mut response = agent.get(&current).call().map_err(|error| TransportError::new(error.to_string()))?;
            if response.status().is_redirection() {
                if hop == MAX_REDIRECTS {
                    return Err(TransportError::new("too many redirects"));
                }
                let location = response
                    .headers()
                    .get("location")
                    .and_then(|value| value.to_str().ok())
                    .ok_or_else(|| TransportError::new("the server redirected without a Location header"))?;
                current = Self::redirect_target(&current, location)?;
                continue;
            }
            let mut limited = BoundedWriter { inner: &mut *sink, remaining: file.bytes, exceeded: false };
            if let Err(error) = std::io::copy(&mut response.body_mut().as_reader(), &mut limited) {
                return Err(if limited.exceeded { TransportError::oversized(file.bytes) } else { TransportError::new(error.to_string()) });
            }
            return Ok(());
        }
        Err(TransportError::new("too many redirects"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{ModelManifest, sha256_hex};

    struct FakeTransport {
        body: Vec<u8>,
        calls: std::cell::Cell<usize>,
    }

    impl Transport for FakeTransport {
        fn fetch(&self, _file: &ModelFile, sink: &mut dyn Write) -> Result<(), TransportError> {
            self.calls.set(self.calls.get() + 1);
            sink.write_all(&self.body).map_err(|error| TransportError::new(error.to_string()))
        }
    }

    fn manifest(body: &[u8]) -> ModelManifest {
        ModelManifest {
            id: "m".into(),
            name: "M".into(),
            repo: "o/m".into(),
            revision: "r1".into(),
            license: "Apache-2.0".into(),
            source_url: "https://huggingface.co/o/m".into(),
            files: vec![ModelFile {
                name: "m.gguf".into(),
                bytes: body.len() as u64,
                sha256: sha256_hex(body),
                url: "https://huggingface.co/o/m/resolve/r1/m.gguf".into(),
            }],
        }
    }

    fn two_file_manifest() -> ModelManifest {
        let first = b"first weights";
        let second = b"second weights";
        let mut manifest = manifest(first);
        manifest.files = vec![
            ModelFile {
                name: "a.gguf".into(),
                bytes: first.len() as u64,
                sha256: sha256_hex(first),
                url: "https://huggingface.co/o/m/resolve/r1/a.gguf".into(),
            },
            ModelFile {
                name: "b.gguf".into(),
                bytes: second.len() as u64,
                sha256: sha256_hex(second),
                url: "https://huggingface.co/o/m/resolve/r1/b.gguf".into(),
            },
        ];
        manifest
    }

    #[test]
    fn no_consent_means_no_directory_and_no_request() {
        let body = b"weights";
        let manifest = manifest(body);
        let transport = FakeTransport { body: body.to_vec(), calls: std::cell::Cell::new(0) };
        let dir = tempfile::tempdir().expect("tempdir").path().join("model");
        let mut progress = |_, _| {};
        let error = download_with(&Consent::new(), &manifest, &dir, &transport, &mut progress).expect_err("refused");
        assert!(matches!(error, DownloadError::ConsentRequired));
        assert_eq!(transport.calls.get(), 0);
        assert!(!dir.exists());
    }

    #[test]
    fn a_verified_download_renames_and_writes_provenance() {
        let body = b"weights";
        let manifest = manifest(body);
        let transport = FakeTransport { body: body.to_vec(), calls: std::cell::Cell::new(0) };
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model");
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let mut last = (0, 0);
        let mut progress = |done, total| last = (done, total);
        download_with(&consent, &manifest, &model, &transport, &mut progress).expect("install");
        assert_eq!(std::fs::read(model.join("m.gguf")).expect("file"), body);
        assert!(model.join(crate::manifest::SIDECAR).is_file());
        assert_eq!(last, (body.len() as u64, body.len() as u64));
    }

    #[test]
    fn an_oversized_body_is_refused_and_the_part_file_removed() {
        let expected = b"short";
        let manifest = manifest(expected);
        let transport = FakeTransport { body: b"much longer body".to_vec(), calls: std::cell::Cell::new(0) };
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model");
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let mut progress = |_, _| {};
        let error = download_with(&consent, &manifest, &model, &transport, &mut progress).expect_err("refused");
        assert!(matches!(error, DownloadError::Oversized { .. }), "{error}");
        assert!(!model.join("m.gguf").exists());
    }

    #[test]
    fn an_already_verified_file_is_not_fetched_again() {
        let body = b"weights";
        let manifest = manifest(body);
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::write(dir.path().join("m.gguf"), body).expect("seed");
        let transport = FakeTransport { body: body.to_vec(), calls: std::cell::Cell::new(0) };
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let mut progress = |_, _| {};
        download_with(&consent, &manifest, dir.path(), &transport, &mut progress).expect("install");
        assert_eq!(transport.calls.get(), 0);
    }

    #[test]
    fn one_install_per_directory_at_a_time() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manifest = manifest(b"weights");
        let transport = FakeTransport { body: b"weights".to_vec(), calls: std::cell::Cell::new(0) };
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let target = dir.path().join("model");
        std::fs::create_dir_all(&target).expect("mkdir");
        let held = DirectoryLock::acquire(&target).expect("the first install takes the lock");
        assert!(matches!(download_with(&consent, &manifest, &target, &transport, &mut |_, _| {}), Err(DownloadError::Busy(_))));
        assert_eq!(transport.calls.get(), 0, "a refused install requests nothing");
        assert!(!target.join("m.gguf").exists(), "and installs nothing");
        drop(held);
        download_with(&consent, &manifest, &target, &transport, &mut |_, _| {}).expect("the directory is free again");
        DirectoryLock::acquire(&target).expect("the lock is released once the install ends");
    }

    #[test]
    fn a_leftover_lock_file_is_not_a_held_lock() {
        // The kernel releases an install's lock when its holder exits; the empty file stays, and
        // the next install must proceed.
        let dir = tempfile::tempdir().expect("tempdir");
        let manifest = manifest(b"weights");
        let transport = FakeTransport { body: b"weights".to_vec(), calls: std::cell::Cell::new(0) };
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let target = dir.path().join("model");
        std::fs::create_dir_all(&target).expect("mkdir");
        std::fs::write(target.join(LOCK), b"").expect("write");
        download_with(&consent, &manifest, &target, &transport, &mut |_, _| {}).expect("a leftover lock file does not block an install");
        assert_eq!(std::fs::read(target.join("m.gguf")).expect("installed"), b"weights");
    }

    #[cfg(unix)]
    #[test]
    fn an_installer_takes_the_exclusive_lock_through_a_read_only_lock_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().expect("tempdir");
        let target = dir.path().join("model");
        std::fs::create_dir_all(&target).expect("mkdir");
        let lock = target.join(LOCK);
        std::fs::write(&lock, b"").expect("lock file");
        std::fs::set_permissions(&lock, std::fs::Permissions::from_mode(0o400)).expect("read-only lock");
        // Root (or a filesystem that ignores modes) opens a 0400 file for writing, so the test
        // would exercise the ordinary path and never the read-only fallback: skip there rather
        // than report coverage it does not have. Unprivileged runs (the CI runners) exercise it.
        if std::fs::OpenOptions::new().read(true).write(true).open(&lock).is_ok() {
            eprintln!("skipping: this account can open a read-only lock file for writing");
            return;
        }
        let held = DirectoryLock::acquire(&target).expect("a read-only lock file still coordinates an install");
        assert!(matches!(DirectoryLock::acquire(&target), Err(DownloadError::Busy(_))), "the exclusive lock is held");
        drop(held);
        assert!(DirectoryLock::acquire(&target).is_ok(), "and released again");
    }

    #[cfg(unix)]
    #[test]
    fn a_substituted_symlink_at_the_lock_path_is_not_followed_by_the_existing_open() {
        let dir = tempfile::tempdir().expect("tempdir");
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"unrelated").expect("victim");
        let lock = dir.path().join(LOCK);
        std::os::unix::fs::symlink(&victim, &lock).expect("plant a symlink");
        // The create attempt fails with AlreadyExists; the existing-file open must not follow.
        assert!(matches!(open_lock(dir.path()), Err(DownloadError::UnsafeDestination(_))));
        assert!(matches!(open_existing_lock(&lock), Err(DownloadError::UnsafeDestination(_))));
    }

    #[test]
    fn a_body_past_the_manifest_size_is_refused_by_the_bounded_writer() {
        let mut sink = Vec::new();
        let mut bounded = BoundedWriter { inner: &mut sink, remaining: 4, exceeded: false };
        assert!(std::io::Write::write_all(&mut bounded, b"1234").is_ok());
        assert!(!bounded.exceeded);
        assert!(std::io::Write::write_all(&mut bounded, b"5").is_err(), "a byte past the declared size is refused");
        assert!(bounded.exceeded, "the bound error is distinguishable from a transport failure");
        assert_eq!(sink, b"1234");
    }

    #[test]
    fn an_oversized_transport_failure_is_reported_as_oversized_and_cleans_its_part_file() {
        // The built-in transport refuses a body past `file.bytes` itself; the installer must
        // still report `DownloadError::Oversized` (not a generic transport error) and remove
        // the temporary file.
        struct Oversized;
        impl Transport for Oversized {
            fn fetch(&self, file: &ModelFile, sink: &mut dyn Write) -> Result<(), TransportError> {
                sink.write_all(&b"1234"[..file.bytes as usize]).expect("within the bound");
                Err(TransportError::oversized(file.bytes))
            }
        }
        let manifest = manifest(b"1234");
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model");
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let error = download_with(&consent, &manifest, &model, &Oversized, &mut |_, _| {}).expect_err("refused");
        assert!(matches!(error, DownloadError::Oversized { .. }), "{error}");
        let leftovers: Vec<_> =
            std::fs::read_dir(&model).expect("model dir").flatten().filter(|entry| entry.file_name().to_string_lossy().ends_with(".part")).collect();
        assert!(leftovers.is_empty(), "the temporary file was removed");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_directory_is_refused_even_with_a_trailing_separator_or_dot() {
        let body = b"weights";
        let manifest = manifest(body);
        let root = tempfile::tempdir().expect("tempdir");
        let victim = root.path().join("victim");
        std::fs::create_dir_all(&victim).expect("victim dir");
        let link = root.path().join("model");
        std::os::unix::fs::symlink(&victim, &link).expect("plant a symlink");
        let transport = FakeTransport { body: body.to_vec(), calls: std::cell::Cell::new(0) };
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        for spelling in [PathBuf::from(format!("{}/", link.display())), link.join(".")] {
            let error = download_with(&consent, &manifest, &spelling, &transport, &mut |_, _| {}).expect_err("refused");
            assert!(matches!(error, DownloadError::UnsafeDestination(_)), "{}: {error}", spelling.display());
        }
        assert!(!victim.join("m.gguf").exists(), "the install wrote through the symlink");
        assert!(!victim.join(crate::manifest::SIDECAR).exists(), "the sidecar was written through the symlink");
        assert!(!victim.join(LOCK).exists(), "the lock was created through the symlink");
        assert_eq!(transport.calls.get(), 0, "a refused install requests nothing");
    }

    #[cfg(unix)]
    #[test]
    fn a_planted_symlink_at_the_lock_path_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let manifest = manifest(b"weights");
        let transport = FakeTransport { body: b"weights".to_vec(), calls: std::cell::Cell::new(0) };
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        let target = dir.path().join("model");
        std::fs::create_dir_all(&target).expect("mkdir");
        let victim = dir.path().join("victim");
        std::os::unix::fs::symlink(&victim, target.join(LOCK)).expect("plant a symlink");
        let error = download_with(&consent, &manifest, &target, &transport, &mut |_, _| {}).expect_err("refused");
        assert!(matches!(error, DownloadError::UnsafeDestination(_)), "{error}");
        assert!(!victim.exists(), "the lock open created its target through the planted symlink");
        assert_eq!(transport.calls.get(), 0, "a refused install requests nothing");
    }

    #[cfg(unix)]
    #[test]
    fn create_temp_steps_over_a_planted_symlink_without_following_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"untouched").expect("victim");
        let pid = std::process::id();
        for attempt in 0..2 {
            std::os::unix::fs::symlink(&victim, dir.path().join(format!("{PART_PREFIX}m.gguf.{pid}.{attempt}.part"))).expect("plant a symlink");
        }
        // Called directly, without the stale-part cleanup an install runs first: the exclusive
        // create must step over both planted names and write through the file it opened.
        let install = InstallDir::open(dir.path()).expect("open the directory");
        let (name, mut handle) = install.create_temp("m.gguf").expect("a free name");
        assert_eq!(name, format!("{PART_PREFIX}m.gguf.{pid}.2.part"));
        std::io::Write::write_all(&mut handle, b"weights").expect("write");
        drop(handle);
        assert_eq!(std::fs::read(&victim).expect("victim"), b"untouched", "create_temp wrote through the planted symlink");
        assert_eq!(std::fs::read(dir.path().join(&name)).expect("temp"), b"weights");
    }

    #[cfg(unix)]
    #[test]
    fn opening_a_final_name_does_not_follow_a_relative_symlink_inside_the_model_directory() {
        let body = b"weights";
        let manifest = manifest(body);
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model");
        std::fs::create_dir_all(&model).expect("mkdir");
        std::fs::write(model.join("real.gguf"), body).expect("seed");
        std::os::unix::fs::symlink("real.gguf", model.join("m.gguf")).expect("plant a relative symlink");
        let install = InstallDir::open(&model).expect("open the directory");
        assert!(
            install.verify("m.gguf", &manifest.files[0]).is_err(),
            "the open followed a relative symlink inside the folder instead of refusing it"
        );
    }

    #[cfg(unix)]
    #[test]
    fn replacing_the_model_directory_with_a_symlink_mid_install_writes_nothing_to_the_target() {
        struct RenameMidInstall {
            model: PathBuf,
            moved: PathBuf,
            victim: PathBuf,
            calls: std::cell::Cell<usize>,
        }

        impl Transport for RenameMidInstall {
            fn fetch(&self, file: &ModelFile, sink: &mut dyn Write) -> Result<(), TransportError> {
                if self.calls.get() == 0 {
                    std::fs::rename(&self.model, &self.moved).expect("move the opened model folder away");
                    std::os::unix::fs::symlink(&self.victim, &self.model).expect("plant a symlink at the model folder path");
                }
                self.calls.set(self.calls.get() + 1);
                let body: &[u8] = match file.name.as_str() {
                    "a.gguf" => b"first weights",
                    "b.gguf" => b"second weights",
                    _ => return Err(TransportError::new("unexpected model file")),
                };
                sink.write_all(body).map_err(|error| TransportError::new(error.to_string()))
            }
        }

        let manifest = two_file_manifest();
        let root = tempfile::tempdir().expect("tempdir");
        let model = root.path().join("model");
        let moved = root.path().join("model-moved");
        let victim = root.path().join("victim");
        std::fs::create_dir_all(&model).expect("model dir");
        std::fs::create_dir_all(&victim).expect("victim dir");
        let unrelated = victim.join("unrelated.txt");
        std::fs::write(&unrelated, b"untouched").expect("seed victim");
        let transport = RenameMidInstall { model: model.clone(), moved: moved.clone(), victim: victim.clone(), calls: std::cell::Cell::new(0) };
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");

        download_with(&consent, &manifest, &model, &transport, &mut |_, _| {}).expect("the install stays in the opened folder");

        assert_eq!(std::fs::read(&unrelated).expect("victim file"), b"untouched", "the install wrote into the symlinked target");
        assert!(!victim.join("a.gguf").exists(), "a model file was written into the symlinked target");
        assert!(!victim.join("b.gguf").exists(), "a model file was written into the symlinked target");
        assert!(!victim.join(crate::manifest::SIDECAR).exists(), "the sidecar was written into the symlinked target");
        assert!(!victim.join(LOCK).exists(), "the lock was written into the symlinked target");
        let leftovers: Vec<_> = std::fs::read_dir(&victim)
            .expect("victim listing")
            .flatten()
            .map(|entry| entry.file_name())
            .filter(|name| name != "unrelated.txt")
            .collect();
        assert!(leftovers.is_empty(), "the install left files in the symlinked target: {leftovers:?}");
        assert_eq!(std::fs::read(moved.join("a.gguf")).expect("a.gguf in the moved folder"), b"first weights");
        assert_eq!(std::fs::read(moved.join("b.gguf")).expect("b.gguf in the moved folder"), b"second weights");
        assert!(moved.join(crate::manifest::SIDECAR).is_file(), "the sidecar was written into the moved folder");
    }

    #[cfg(unix)]
    #[test]
    fn an_install_steps_over_a_planted_symlink_at_the_temporary_path() {
        let body = b"weights";
        let manifest = manifest(body);
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model");
        std::fs::create_dir_all(&model).expect("mkdir");
        let victim = dir.path().join("victim");
        std::fs::write(&victim, b"untouched").expect("victim");
        let pid = std::process::id();
        std::os::unix::fs::symlink(&victim, model.join(format!("{PART_PREFIX}m.gguf.{pid}.0.part"))).expect("plant a symlink");
        std::os::unix::fs::symlink(&victim, model.join(format!("{PART_PREFIX}manifest.json.{pid}.0.part"))).expect("plant a symlink");
        let transport = FakeTransport { body: body.to_vec(), calls: std::cell::Cell::new(0) };
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        download_with(&consent, &manifest, &model, &transport, &mut |_, _| {}).expect("install");
        assert_eq!(std::fs::read(&victim).expect("victim"), b"untouched", "the download wrote through the planted symlink");
        assert_eq!(std::fs::read(model.join("m.gguf")).expect("installed"), body);
        assert!(model.join(crate::manifest::SIDECAR).is_file());
    }

    #[test]
    fn a_stale_part_file_from_an_interrupted_install_is_removed_and_unrelated_files_are_kept() {
        let body = b"weights";
        let manifest = manifest(body);
        let transport = FakeTransport { body: body.to_vec(), calls: std::cell::Cell::new(0) };
        let dir = tempfile::tempdir().expect("tempdir");
        let model = dir.path().join("model");
        std::fs::create_dir_all(&model).expect("mkdir");
        let stale = model.join(format!("{PART_PREFIX}m.gguf.99999.0.part"));
        let stale_sidecar = model.join(format!("{PART_PREFIX}manifest.json.99999.0.part"));
        let abandoned_revision = model.join(format!("{PART_PREFIX}old-model.gguf.4242.0.part"));
        let foreign_shape = model.join(".other.1.0.part");
        let prefix_sharing = model.join(format!("{PART_PREFIX}m.gguf.backup.part"));
        let non_numeric = model.join(format!("{PART_PREFIX}m.gguf.x.0.part"));
        let visible = model.join("m.gguf.99999.0.part");
        for (path, bytes) in [
            (&stale, b"half a model".as_slice()),
            (&stale_sidecar, b"{}".as_slice()),
            (&abandoned_revision, b"old".as_slice()),
            (&foreign_shape, b"keep".as_slice()),
            (&prefix_sharing, b"keep".as_slice()),
            (&non_numeric, b"keep".as_slice()),
            (&visible, b"keep".as_slice()),
        ] {
            std::fs::write(path, bytes).expect("seed");
        }
        let mut consent = Consent::new();
        consent.accept(&manifest).expect("accept");
        download_with(&consent, &manifest, &model, &transport, &mut |_, _| {}).expect("install");
        assert!(!stale.exists(), "the stale part file was not reclaimed");
        assert!(!stale_sidecar.exists(), "the stale sidecar part file was not reclaimed");
        assert!(!abandoned_revision.exists(), "an abandoned earlier revision's part file was not reclaimed");
        for kept in [&foreign_shape, &prefix_sharing, &non_numeric, &visible] {
            assert!(kept.is_file(), "a file the installer does not own was removed: {}", kept.display());
        }
        assert_eq!(std::fs::read(model.join("m.gguf")).expect("installed"), body);
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "download"))]
    #[test]
    fn the_model_transport_agent_bounds_hostname_resolution_and_keeps_phase_deadlines() {
        let agent = HttpTransport::agent();
        let timeouts = agent.config().timeouts();
        assert!(timeouts.resolve.is_some(), "hostname resolution has a deadline");
        assert!(timeouts.connect.is_some());
        assert!(timeouts.recv_response.is_some());
        assert!(agent.config().timeout_per_read().is_some());
        assert!(timeouts.recv_body.is_some());
    }

    #[cfg(all(not(target_arch = "wasm32"), feature = "download"))]
    #[test]
    fn a_redirect_target_must_pass_the_same_url_policy_as_the_first_request() {
        let base = "https://huggingface.co/o/m/resolve/r1/m.gguf";
        // A permitted model-CDN redirect keeps working.
        assert_eq!(
            HttpTransport::redirect_target(base, "https://cdn-lfs-us-1.hf.co/o/m/file").expect("allowed"),
            "https://cdn-lfs-us-1.hf.co/o/m/file"
        );
        // A relative location resolves on the same origin and stays allowed.
        assert_eq!(HttpTransport::redirect_target(base, "/o/m/resolve/r2/m.gguf").expect("allowed"), "https://huggingface.co/o/m/resolve/r2/m.gguf");
        // A query-only location keeps the current path and file name.
        assert_eq!(
            HttpTransport::redirect_target("https://huggingface.co/o/m/resolve/r1/m.gguf?x=1", "?download=1").expect("allowed"),
            "https://huggingface.co/o/m/resolve/r1/m.gguf?download=1"
        );
        // A fragment-only reference keeps the current path and query string.
        assert_eq!(
            HttpTransport::redirect_target("https://huggingface.co/o/m/resolve/r1/m.gguf?token=abc#old", "#part").expect("allowed"),
            "https://huggingface.co/o/m/resolve/r1/m.gguf?token=abc#part"
        );
        // A same-origin path whose query mentions another URL is still a relative location.
        assert_eq!(
            HttpTransport::redirect_target(base, "/o/m/resolve/r1/m.gguf?next=https://x").expect("allowed"),
            "https://huggingface.co/o/m/resolve/r1/m.gguf?next=https://x"
        );
        // A non-HTTP scheme is an absolute reference and is refused.
        assert!(HttpTransport::redirect_target(base, "ftp://huggingface.co/o/m/m.gguf").is_err());
        // Another host, a plaintext downgrade and a scheme-relative hop are all refused.
        assert!(HttpTransport::redirect_target(base, "https://evil.example/m.gguf").is_err());
        assert!(HttpTransport::redirect_target(base, "http://huggingface.co/o/m/m.gguf").is_err());
        assert!(HttpTransport::redirect_target(base, "//evil.example/m.gguf").is_err());
    }
}
