#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::unimplemented, clippy::todo, clippy::unreachable)]

//! Crash-safe file replacement: the unified atomic save engine for the Craft suite.
//!
//! [`atomic_write`] never truncates the destination file in place. It writes a temporary file
//! in the **same directory** as the destination, flushes it to non-volatile storage (`sync_all`),
//! renames it over the destination atomically, and on Unix, attempts to flush the directory so the rename
//! survives a power loss. If write or rename fails, the destination retains its original bytes and
//! the temporary staging file is removed.
//!
//! ### Guarantees: Atomicity vs. Durability
//! - **Atomicity Guarantee (All-or-Nothing)**:
//!   [`atomic_write`] guarantees that readers of the destination never observe a partial write. Either the target
//!   file retains its previous bytes, or it is replaced completely with the new contents. If an error occurs
//!   during staging or rename, the target remains unmodified and the staging file is removed in user space.
//!   An abnormal process termination (e.g. `SIGKILL`, crash, power loss) bypasses user-space cleanup and
//!   leaves the temporary staging file on disk. The library does not sweep in the background; the consuming
//!   application calls [`sweep_temp_files`] for a folder, for example at startup, to remove orphaned staging
//!   files. The destination file itself is never corrupted.
//! - **Durability & Ordering Boundaries**:
//!   Data persistence across power failures involves two sync points:
//!   1. **Content Flush (`sync_file`)**: The staging file's payload is forced to non-volatile storage
//!      (`F_FULLFSYNC` on macOS, `sync_all` on Windows/Linux) *before* the atomic rename.
//!   2. **Directory Flush (`sync_dir`, Unix only)**: On Unix, flushing the parent directory table is
//!      done *after* the rename. If directory sync fails, the call returns an error that says the file
//!      was saved but may not survive a power loss; the destination has already been replaced. A file
//!      system that can't sync directories (`Unsupported` or `InvalidInput`) counts as success, and
//!      so does a folder that can't be opened because it lacks read permission.
//!   3. **Hardware Durability Limits**: While this enforces strict kernel dispatch order
//!      (`sync_file < rename < sync_dir`), software flushes cannot guarantee data survival across
//!      unbuffered drive controller write-caching or physical power cutoffs.
//!
//! ### Permissions
//! New documents and exports use normal OS creation permissions, including while staging.
//! Use [`WriteOptions`] with [`NewFilePermissions::Private`] for settings or sensitive payloads.
//! Existing destinations always stage privately and retain their original Unix mode. Restoring
//! an already-matching mode needs no chmod, including on fixed-mode network filesystems.
//!
//! ### Attributes
//! A replaced file is the same document: its stage gets the file's extended attributes (macOS),
//! its hidden and system attributes (Windows, at creation) and its creation date (macOS,
//! Windows) before it is flushed. An extended attribute that cannot be read or copied whole, or
//! passes a bound, refuses the save and leaves the original as it was. Saving through a symbolic
//! link keeps the link and replaces the file it names, so the attributes kept are that file's.
//!
//! ### Platform Characteristics
//! - **Windows**: Antivirus scanners, search indexers, and backup utilities briefly hold files
//!   open with sharing violations. The rename is retried with exponential backoff (`RenameRetry`).
//! - **Cross-Device (`EXDEV`)**: Staging files are always created beside the destination in the
//!   same folder, guaranteeing same-filesystem replace semantics.
//! - **Apple Network Shares (macOS)**: `sync_all` issues `F_FULLFSYNC`. Where SMB shares or
//!   virtual filesystems reject this with `ENOTSUP` or `ENOTTY`, [`sync_file`] falls back to standard
//!   `fsync`.
//! - **Web / WASM**: On `wasm32`, returns standard unsupported `io::Error` rather than panicking.
//! - **Failure Injection**: [`atomic_write_custom`] accepts an [`AtomicFs`] implementation so
//!   callers and test suites can inject disk-full, lock-contention, or permission errors at each stage.
#![warn(missing_docs)]

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// File-system operations performed by atomic writes.
/// [`RealFs`] provides the production implementation; test suites implement this to inject faults.
pub trait AtomicFs {
    /// Exclusively create a payload file with the requested permission policy. On Unix,
    /// request mode `0600` for `Private` or `0666` for `PlatformDefault`; the OS applies its
    /// umask/default ACL. Other platforms keep their native creation behavior.
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File>;
    /// Create the stage like [`AtomicFs::create_new`], carrying over the attributes of the file it
    /// replaces that can only be given at creation (Windows: hidden and system). `keep` is the
    /// `metadata` of the regular file being replaced: a save through a symbolic link keeps the
    /// link and replaces the file it names, so `keep` describes that file, never the link. `None`
    /// for a new file. The default ignores `keep` and calls `create_new`.
    fn create_new_keeping(&self, path: &Path, permissions: NewFilePermissions, keep: Option<&std::fs::Metadata>) -> io::Result<File> {
        let _ = keep;
        self.create_new(path, permissions)
    }
    /// Flush a written file to durable storage.
    fn sync(&self, file: &File) -> io::Result<()>;
    /// Rename `from` over `to`, replacing it atomically.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Give the file `from` the second name `to`; fails with `AlreadyExists` when `to` exists.
    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()>;
    /// Remove a file.
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Flush a directory entry change to durable storage (Unix); no-op elsewhere.
    fn sync_dir(&self, dir: &Path) -> io::Result<()>;
    /// Give the open temporary file its final permissions.
    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()>;
    /// Put the open temporary file in group `gid` (Unix only).
    #[cfg(unix)]
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()>;
}

/// The production file system implementation.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealFs;

impl AtomicFs for RealFs {
    fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<File> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Apply the policy at creation: chmod afterward cannot revoke an already-open
            // handle to private payload, and ordinary new documents need no chmod at all.
            options.mode(match permissions {
                NewFilePermissions::Private => 0o600,
                NewFilePermissions::PlatformDefault => 0o666,
            });
        }
        #[cfg(not(unix))]
        let _ = permissions;
        options.open(path)
    }

    fn create_new_keeping(&self, path: &Path, permissions: NewFilePermissions, keep: Option<&std::fs::Metadata>) -> io::Result<File> {
        // Given as the file is created, so a hidden file's stage is never visible: Windows has no
        // safe call that sets them on an open file afterwards.
        #[cfg(windows)]
        if let Some(keep) = keep {
            use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
            let mut options = OpenOptions::new();
            options.write(true).create_new(true).attributes(keep.file_attributes() & KEPT_ATTRIBUTES);
            return options.open(path);
        }
        #[cfg(not(windows))]
        let _ = keep;
        self.create_new(path, permissions)
    }

    fn sync(&self, file: &File) -> io::Result<()> {
        sync_file(file)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::rename(from, to)
    }

    fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
        std::fs::hard_link(from, to)
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn sync_dir(&self, dir: &Path) -> io::Result<()> {
        #[cfg(unix)]
        {
            // A folder that can be searched and written but not read (mode 0o300) can't be opened
            // to flush it, so it counts as a folder this file system can't flush. Looking up `.`
            // inside it needs search permission on the folder and on every folder above it, so a
            // folder whose access was taken away after the rename is still a failed flush.
            let searchable = || std::fs::metadata(dir.join(".")).is_ok_and(|m| m.is_dir());
            let folder = File::open(dir).map_err(|e| match e.kind() {
                io::ErrorKind::PermissionDenied if searchable() => io::Error::new(io::ErrorKind::Unsupported, e),
                _ => e,
            })?;
            sync_file(&folder)
        }
        #[cfg(not(unix))]
        {
            let _ = dir;
            Ok(())
        }
    }

    fn set_permissions(&self, file: &File, perms: std::fs::Permissions) -> io::Result<()> {
        file.set_permissions(perms)
    }

    #[cfg(unix)]
    fn set_group(&self, file: &File, gid: u32) -> io::Result<()> {
        std::os::unix::fs::fchown(file, None, Some(gid))
    }
}

/// Flush `file` to stable storage (`sync_all`).
/// On Apple platforms, this issues an `F_FULLFSYNC`. Where the file system rejects full sync
/// (such as SMB network shares or virtual file systems), it falls back to a plain `fsync`.
pub fn sync_file(file: &File) -> io::Result<()> {
    #[cfg(target_vendor = "apple")]
    {
        or_plain_fsync(file.sync_all(), || rustix::fs::fsync(file).map_err(io::Error::from))
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        file.sync_all()
    }
}

/// Returns `full`, or calls `fsync()` if `full` failed only because `F_FULLFSYNC` is unsupported.
pub fn or_plain_fsync(full: io::Result<()>, fsync: impl FnOnce() -> io::Result<()>) -> io::Result<()> {
    match full {
        Err(e) if full_flush_unsupported(&e) => fsync(),
        other => other,
    }
}

fn full_flush_unsupported(e: &io::Error) -> bool {
    const ENOTTY: i32 = 25;
    const ENOTSUP: i32 = 45;
    cfg!(target_vendor = "apple") && matches!(e.raw_os_error(), Some(ENOTSUP | ENOTTY))
}

/// Retry configuration for renames that encounter transient file locks (see [`retry_rename`]).
#[derive(Debug, Clone, Copy)]
pub struct RenameRetry {
    /// Number of retries after the initial attempt (0 = no retry).
    pub attempts: u32,
    /// Delay before the first retry in milliseconds; doubles on each subsequent attempt, up to
    /// 200 ms per attempt.
    pub first_delay_ms: u64,
}

impl RenameRetry {
    /// Platform default: retry on Windows (7 attempts with 10ms exponential backoff), no-op elsewhere.
    pub fn platform() -> Self {
        if cfg!(windows) { Self { attempts: 7, first_delay_ms: 10 } } else { Self { attempts: 0, first_delay_ms: 0 } }
    }
}

/// Creation permissions for a new file on Unix. Existing destination modes are preserved.
/// Other platforms keep their existing creation behavior. Streaming callbacks may change a
/// new file's mode; choose `Private` up front when payload must not start with broader access.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NewFilePermissions {
    /// Keep the private staging mode (`0600`, subject to umask/default ACL), unless the streaming
    /// callback selects another mode. Use this for settings, credentials and recovery data.
    Private,
    /// Use the permissions normal creation with mode `0666` would receive in the destination
    /// directory. The OS applies its umask/default ACL; the library never changes process umask.
    /// The stage has these permissions while being written, just like ordinary file creation.
    #[default]
    PlatformDefault,
}

/// Permission policy for document saves and exports. Defaults to normal new-file creation,
/// matching [`atomic_write`] and [`write_new`]. Select [`NewFilePermissions::Private`] explicitly
/// for settings and other private data. Existing files always stage privately before replacement.
///
/// ```
/// use craft_atomic::{NewFilePermissions, WriteOptions};
/// let private = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
/// # let _ = private;
/// ```
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteOptions {
    /// Final permissions for new files; ignored when replacing an existing Unix file.
    pub new_file_permissions: NewFilePermissions,
}

impl WriteOptions {
    /// Select creation permissions without depending on the complete set of options.
    pub const fn with_new_file_permissions(mut self, permissions: NewFilePermissions) -> Self {
        self.new_file_permissions = permissions;
        self
    }

    /// [`atomic_write`] with this new-file permission policy.
    pub fn atomic_write(self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.atomic_write_custom(&RealFs, RenameRetry::platform(), path, bytes)
    }

    /// [`atomic_write_with`] with this policy. Existing modes are restored after the callback;
    /// for new files, callback-selected modes are kept.
    pub fn atomic_write_with(self, path: &Path, write_fn: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
        self.atomic_write_with_custom(&RealFs, RenameRetry::platform(), path, write_fn)
    }

    /// [`atomic_write_custom`] with this policy, an injected filesystem and caller-selected retries.
    pub fn atomic_write_custom(self, fs: &dyn AtomicFs, retry: RenameRetry, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.atomic_write_with_custom(fs, retry, path, |f| f.write_all(bytes))
    }

    /// Stream an atomic replacement through an injected filesystem with this policy.
    pub fn atomic_write_with_custom(
        self,
        fs: &dyn AtomicFs,
        retry: RenameRetry,
        path: &Path,
        write_fn: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        replace_with_options(fs, retry, path, self.new_file_permissions, write_fn, None)
    }

    /// [`write_new`] with this new-file permission policy; never replaces an existing file.
    pub fn write_new(self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write_new_custom(&RealFs, path, bytes)
    }

    /// [`write_new_with`] with this policy. Callback-selected modes are kept.
    pub fn write_new_with(self, path: &Path, write_fn: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
        self.write_new_with_custom(&RealFs, path, write_fn)
    }

    /// [`write_new_custom`] with this policy and an injected filesystem.
    pub fn write_new_custom(self, fs: &dyn AtomicFs, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write_new_with_custom(fs, path, |f| f.write_all(bytes))
    }

    /// Stream exclusive creation through an injected filesystem with this policy.
    pub fn write_new_with_custom(self, fs: &dyn AtomicFs, path: &Path, write_fn: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
        create_with_options(fs, path, self.new_file_permissions, write_fn, None)
    }
}

/// Atomically writes `bytes` to `path`, replacing any existing content.
///
/// New files use normal OS creation permissions. Use [`WriteOptions`] for private data.
/// If write or rename fails, the target file is untouched and any temporary staging file is removed.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    atomic_write_custom(&RealFs, RenameRetry::platform(), path, bytes)
}

/// Atomically writes to `path` using a streaming writer callback `F`.
///
/// On Unix, a new destination is staged with mode `0666`, subject to umask/default ACL.
/// Replacements stage privately (`0600`) and restore the existing mode after the callback.
/// New files keep callback-selected modes. Use [`WriteOptions`] for private new files.
pub fn atomic_write_with<F>(path: &Path, write_fn: F) -> io::Result<()>
where
    F: FnOnce(&mut File) -> io::Result<()>,
{
    replace(&RealFs, RenameRetry::platform(), path, write_fn)
}

/// Atomically writes `bytes` to `path` through custom [`AtomicFs`] and [`RenameRetry`].
pub fn atomic_write_custom(fs: &dyn AtomicFs, retry: RenameRetry, path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace(fs, retry, path, |f| f.write_all(bytes))
}

/// [`atomic_write_with`] with `check`, which is called with the file that will be written (the
/// file a symbolic link names, in its folder with the folder's links resolved once, before the
/// first call; the write uses that path throughout, and fails with "the folder moved" when the
/// folder no longer resolves to itself or its Unix device and inode change at a later call;
/// other targets compare only the path. A folder that cannot be resolved, a path
/// written as a folder, and on Windows a file name that ends with a dot or a space, contains
/// `:`, or uses a reserved device name (case-insensitive, including extensions and spaces before
/// the extension), are returned as errors) before the
/// temporary file is created, and again after the temporary file is filled and flushed, right
/// before each attempt to rename it over that file (a held file retries the rename on Windows).
/// An error from `check` is returned as it is (except for a folder that moved, below) and `path`
/// is left unchanged. Removing the temporary file is best effort: if that removal fails, the
/// temporary file stays in the staging folder. Use it to stop a save that was canceled while it
/// was written, or to ask again whether the file may still be written.
///
/// On Linux, Android, FreeBSD and Apple platforms the folder that holds the file is opened once,
/// and `check` gets the path that open folder has. The temporary file, the rename and the folder
/// flush go through that open folder and never look its path up again: a folder replaced (or
/// swapped for a link) after it is opened does not receive the file, and a link put at the file's
/// name meanwhile is replaced, not followed. A folder that moved while the file was written is
/// checked at its new path; when that check fails, or the system does not report the new path,
/// the save fails with an error saying the folder moved, in place of the check's error. A move
/// between that last check and the rename is not caught. A path written as a folder (`name/`,
/// `name/.`), or a link that leads to one, is refused with [`io::ErrorKind::InvalidInput`].
pub fn atomic_write_checked(
    path: &Path,
    write_fn: impl FnOnce(&mut File) -> io::Result<()>,
    check: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
    {
        anchored::replace_checked(path, write_fn, &check)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple")))]
    {
        replace_with_options(&RealFs, RenameRetry::platform(), path, NewFilePermissions::default(), write_fn, Some(&check))
    }
}
/// The replace path behind every `atomic_write*` function: stage the new content beside the
/// target, then rename it over the target.
fn replace(fs: &dyn AtomicFs, retry: RenameRetry, path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    replace_with_options(fs, retry, path, NewFilePermissions::default(), fill, None)
}

/// `check`, when given, is called with the resolved target before staging and again after the
/// stage is flushed, right before the rename (see [`atomic_write_checked`]).
fn replace_with_options(
    fs: &dyn AtomicFs,
    retry: RenameRetry,
    path: &Path,
    new_permissions: NewFilePermissions,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
    check: Option<Check<'_>>,
) -> io::Result<()> {
    let target = resolve_links(path)?;
    let (dir, name) = split(&target, path)?;
    let (dir, target, identity) = checked_target(check, dir, target, path)?;
    run_check(check, &dir, &target, identity)?;
    let existing = std::fs::metadata(&target).ok();
    let existed = existing.is_some();
    if existing.as_ref().is_some_and(|m| m.is_file()) {
        check_writable(&target).map_err(|e| read_only_error(e, path))?;
    }

    let tmp = stage(fs, (&dir, identity), &name, path, existing.as_ref().map(|m| (target.as_path(), m)), new_permissions, fill)?;
    // Checked before every rename attempt, retries included; a refusal is never retried.
    let refused = std::cell::Cell::new(None);
    let renamed = retry_rename(retry, || match run_check(check, &dir, &target, identity) {
        Ok(()) => fs.rename(&tmp.path, &target),
        Err(e) => {
            refused.set(Some(e));
            Ok(())
        }
    });
    if let Some(e) = refused.take() {
        remove_stage(fs, &dir, &tmp, identity);
        return Err(e);
    }
    if let Err(e) = renamed {
        remove_stage(fs, &dir, &tmp, identity);
        return Err(rename_error(e, path, existed));
    }
    #[cfg(windows)]
    if let Some(replaced) = existing.as_ref().filter(|m| m.is_file()) {
        restore_kept_attributes(&target, replaced);
    }

    // A checked write reports the file it wrote, which a moved folder link no longer names.
    sync_written_dir(fs, &dir, if check.is_some() { &target } else { path })
}

/// Flush `dir` after `path` was put in place in it. A folder that can't be flushed on this file
/// system (`Unsupported`, `InvalidInput`) counts as flushed; any other failure is reported, with
/// the file already written.
fn sync_written_dir(fs: &dyn AtomicFs, dir: &Path, path: &Path) -> io::Result<()> {
    match fs.sync_dir(dir) {
        Err(e) if !matches!(e.kind(), io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput) => Err(written_error(e, path)),
        _ => Ok(()),
    }
}

/// A rename replaces a file the user can't write (Unix only needs the folder to be writable), so
/// refuse, as writing it in place would. Opening for writing without truncating changes nothing.
#[cfg(unix)]
fn check_writable(target: &Path) -> io::Result<()> {
    OpenOptions::new().write(true).open(target).map(drop)
}

/// Windows refuses to rename over a read-only file by itself.
#[cfg(not(unix))]
fn check_writable(_: &Path) -> io::Result<()> {
    Ok(())
}

/// The folder `target` is in and its file name. `path` is the caller's path, for the error.
fn split(target: &Path, path: &Path) -> io::Result<(PathBuf, String)> {
    let name = target.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not a file path", path.display())))?;
    let dir = match target.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.to_path_buf(),
        _ => PathBuf::from("."),
    };
    Ok((dir, name.to_string_lossy().into_owned()))
}

/// A caller's check on the file about to be put in place.
type Check<'a> = &'a dyn Fn(&Path) -> io::Result<()>;

#[cfg(unix)]
type FolderIdentity = (u64, u64);
#[cfg(not(unix))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FolderIdentity;

/// The device and inode of `_dir` on Unix; elsewhere a placeholder that always compares equal.
fn folder_identity(_dir: &Path) -> io::Result<FolderIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let metadata = std::fs::metadata(_dir)?;
        Ok((metadata.dev(), metadata.ino()))
    }
    #[cfg(not(unix))]
    {
        Ok(FolderIdentity)
    }
}

/// For a checked write, the folder with its links resolved and the target in it, so the stage,
/// the rename, the cleanup and the folder flush use the path the check gets. The target's file
/// name is kept as it is, never in its lossy UTF-8 form. A folder that cannot be resolved is an
/// error. An unchecked write keeps `dir` and `target` as they are.
fn checked_target(check: Option<Check<'_>>, dir: PathBuf, target: PathBuf, given: &Path) -> io::Result<(PathBuf, PathBuf, Option<FolderIdentity>)> {
    if check.is_none() {
        return Ok((dir, target, None));
    }
    // `file_name` drops a trailing `/` or `/.`, which would turn a folder path into a file path.
    let spelled = target.as_os_str().as_encoded_bytes();
    let folder_form = |sep: &[u8]| spelled.ends_with(sep) || spelled.ends_with(&[sep, b"."].concat());
    if folder_form(b"/") || (cfg!(windows) && folder_form(b"\\")) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not a file path", target.display())));
    }
    let name = target.file_name().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not a file path", target.display())))?;
    refuse_unsaveable(&target, given, cfg!(windows))?;
    let dir = std::fs::canonicalize(&dir)?;
    let identity = folder_identity(&dir)?;
    let target = dir.join(name);
    Ok((dir, target, Some(identity)))
}

/// With `windows` set, refuses a file name that a verbatim path would keep as it is, in the
/// resolved `target` and in the caller's `given` path: a trailing dot or space, `:` and reserved
/// device names. Windows drops a trailing dot or space when it resolves the given path, so the
/// given name can reach a link whose resolved name passes. A folder name in either path that
/// ends with a dot or a space is refused too, since resolving it would name a different folder.
fn refuse_unsaveable(target: &Path, given: &Path, windows: bool) -> io::Result<()> {
    if !windows {
        return Ok(());
    }
    let trimmed = |p: &Path| {
        p.parent().into_iter().flat_map(Path::components).any(|c| match c {
            std::path::Component::Normal(n) => n.as_encoded_bytes().ends_with(b".") || n.as_encoded_bytes().ends_with(b" "),
            _ => false,
        })
    };
    if trimmed(target) || trimmed(given) {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not a folder name Windows can save in", given.display())));
    }
    for name in [target.file_name(), given.file_name()].into_iter().flatten() {
        // `:` starts a stream or a drive-relative path.
        let bytes = name.as_encoded_bytes();
        let upper = name.to_string_lossy().to_ascii_uppercase();
        let stem = upper.split('.').next().unwrap_or_default().trim_end_matches(' ');
        let device = matches!(stem, "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
            || matches!(
                stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT")),
                Some("1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³")
            );
        if bytes.ends_with(b".") || bytes.ends_with(b" ") || bytes.contains(&b':') || device {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("{}: not a file name Windows can save", given.display())));
        }
    }
    Ok(())
}

/// Calls a caller's check, when there is one, with `target` from [`checked_target`]. When `dir`
/// no longer resolves to itself or its Unix device and inode change, the write is refused.
fn run_check(check: Option<Check<'_>>, dir: &Path, target: &Path, identity: Option<FolderIdentity>) -> io::Result<()> {
    let Some(check) = check else {
        return Ok(());
    };
    if std::fs::canonicalize(dir).ok().as_deref() != Some(dir) || folder_identity(dir).ok() != identity {
        return Err(io::Error::other(format!("{}: the folder moved", dir.display())));
    }
    check(target)
}

/// Give `perms` the replaced file's group, or drop its group bits when the stage cannot join
/// that group. A stage already in the group needs no fchown, which some filesystems reject even
/// as a no-op, and dropping the bits there would narrow a mode the replaced file granted.
#[cfg(unix)]
fn adopt_group(fs: &dyn AtomicFs, file: &File, stage_gid: u32, replaced_gid: u32, perms: std::fs::Permissions) -> io::Result<std::fs::Permissions> {
    use std::os::unix::fs::PermissionsExt;
    if perms.mode() & 0o070 == 0 || stage_gid == replaced_gid {
        return Ok(perms);
    }
    if fs.set_group(file, replaced_gid).is_ok() {
        return Ok(perms);
    }
    let mut narrowed = perms;
    narrowed.set_mode(narrowed.mode() & !0o070);
    Ok(narrowed)
}

mod acl;

/// Create a temporary file in `dir` (with its `folder` identity from [`checked_target`]), fill it with `fill`, give it the permissions and group of
/// the file it replaces (`replaced`: its resolved path and `metadata`, Unix), install its Linux
/// access ACL before restoring its mode, keep its other attributes ([`keep_attributes`]) and
/// flush it. Permission restoration is skipped when the mode already matches after `fill`; the
/// group bits are dropped when the file cannot be put
/// in the replaced file's group, so they never open the file to a group that was not granted
/// them. A name something already has (a leftover file, a link, a folder) is skipped, never
/// opened, so nothing planted there receives or redirects the write. When any step fails, the
/// temporary file is removed as [`remove_stage`] removes it.
fn stage(
    fs: &dyn AtomicFs,
    (dir, folder): (&Path, Option<FolderIdentity>),
    name: &str,
    path: &Path,
    replaced: Option<(&Path, &std::fs::Metadata)>,
    new_permissions: NewFilePermissions,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<Stage> {
    let existed = replaced.is_some();
    // Windows files carry only a read-only flag, and a read-only file can't be replaced.
    let perms = replaced.filter(|_| cfg!(unix)).map(|(_, m)| m.permissions());
    // A folder or other non-file at the target has no attributes a stage could carry.
    let keep = replaced.map(|(_, m)| m).filter(|m| m.is_file());
    // New documents inherit the directory's policy directly: no probe or chmod is needed.
    // Existing destinations still stage privately, including when their final mode is shared.
    let creation = if existed { NewFilePermissions::Private } else { new_permissions };
    for _ in 0..8 {
        let tmp = dir.join(temp_name(name));
        let mut file = match fs.create_new_keeping(&tmp, creation, keep) {
            Ok(f) => f,
            Err(e) if name_taken(&e, &tmp) => continue,
            Err(e) => return Err(write_error(e, path, dir, existed)),
        };
        let staged = file_identity(file.metadata().ok().as_ref());
        let written = fill(&mut file)
            .map_err(|e| write_error(e, path, dir, existed))
            .and_then(|()| acl::drop_inherited_acl(&file, existed).map_err(|e| attributes_error(e, path)))
            .and_then(|()| {
                perms.map_or(Ok(()), |p| {
                    #[cfg(unix)]
                    let p = if let Some((_, replaced)) = replaced {
                        let stage_gid = std::os::unix::fs::MetadataExt::gid(&file.metadata().map_err(|e| permissions_error(e, path))?);
                        let replaced_gid = std::os::unix::fs::MetadataExt::gid(replaced);
                        adopt_group(fs, &file, stage_gid, replaced_gid, p).map_err(|e| permissions_error(e, path))?
                    } else {
                        p
                    };
                    acl::keep_access_acl(&file, replaced.filter(|(_, m)| m.is_file())).map_err(|e| attributes_error(e, path))?;
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        // GVfs/SMB and document portals can expose a fixed mode but reject
                        // chmod, even when the requested mode is already in effect. Check
                        // after fill: a streaming callback may have changed the stage's mode.
                        // Compare permission and special bits, not file-type bits.
                        let current = file.metadata().map_err(|e| permissions_error(e, path))?;
                        if (current.permissions().mode() & 0o7777) == (p.mode() & 0o7777) {
                            return Ok(());
                        }
                    }
                    fs.set_permissions(&file, p).map_err(|e| permissions_error(e, path))
                })
            })
            .and_then(|()| keep_attributes(&file, replaced.filter(|(_, m)| m.is_file())).map_err(|e| attributes_error(e, path)))
            .and_then(|()| fs.sync(&file).map_err(|e| write_error(e, path, dir, existed)));
        #[allow(
            clippy::drop_non_drop,
            reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes it before the next step"
        )]
        drop(file);
        let stage = Stage { path: tmp, identity: staged };
        if written.is_err() {
            remove_stage(fs, dir, &stage, folder);
        }
        return written.map(|()| stage);
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{}: could not create a temporary file", dir.display())))
}

/// A flushed temporary file: its path and, on Unix, its device and inode.
struct Stage {
    path: PathBuf,
    identity: Option<FolderIdentity>,
}

/// The device and inode in `metadata` on Unix; elsewhere the placeholder, when there is metadata.
fn file_identity(metadata: Option<&std::fs::Metadata>) -> Option<FolderIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        metadata.map(|m| (m.dev(), m.ino()))
    }
    #[cfg(not(unix))]
    {
        metadata.map(|_| FolderIdentity)
    }
}

/// Removes `stage` only while its path still names the file [`stage`] created: on Unix the same
/// device and inode, and for a checked write (`folder` set) only while `dir` still resolves to
/// itself with the same identity. A stage in a folder that was moved or replaced stays where it
/// is, so a file of the same name in the replacement folder is never removed.
fn remove_stage(fs: &dyn AtomicFs, dir: &Path, stage: &Stage, folder: Option<FolderIdentity>) {
    if file_identity(std::fs::symlink_metadata(&stage.path).ok().as_ref()) != stage.identity {
        return;
    }
    if folder.is_some() && (std::fs::canonicalize(dir).ok().as_deref() != Some(dir) || folder_identity(dir).ok() != folder) {
        return;
    }
    let _ = fs.remove(&stage.path);
}

/// Whether creating the stage failed because something already has its name: a file, a link
/// (even a dangling one) or a folder. Windows reports a folder there as access denied.
fn name_taken(e: &io::Error, tmp: &Path) -> bool {
    match e.kind() {
        io::ErrorKind::AlreadyExists => true,
        io::ErrorKind::PermissionDenied => cfg!(windows) && std::fs::symlink_metadata(tmp).is_ok(),
        _ => false,
    }
}

/// The Windows attributes a replaced file passes on to its stage: hidden and system, the two that
/// say who should see the file. A read-only file is never replaced, the archive bit is the
/// system's to set on a changed file, and the others describe how the volume stores it.
#[cfg(windows)]
const KEPT_ATTRIBUTES: u32 = 0x2 | 0x4;

/// A server that hides dot-named files (Samba, NAS) marks the stage hidden and keeps the mark
/// through the rename: the saved file then gets the replaced file's attributes back. Only when the
/// kept bits differ, since restoring the whole attribute word on a local disk would clear the
/// archive bit backup tools read. Best effort: the new bytes are already in place.
#[cfg(windows)]
fn restore_kept_attributes(target: &Path, replaced: &std::fs::Metadata) {
    use std::os::windows::fs::MetadataExt;
    let saved = std::fs::symlink_metadata(target).map(|m| m.file_attributes() & KEPT_ATTRIBUTES);
    if saved.is_ok_and(|bits| bits != replaced.file_attributes() & KEPT_ATTRIBUTES) {
        let _ = std::fs::set_permissions(target, replaced.permissions());
    }
}

/// Give the stage what the replaced regular file (`replaced`: its resolved path and `metadata`)
/// carries besides its bytes and mode, before the stage is flushed: on macOS its extended
/// attributes (`copy_xattrs`; an attribute that cannot be kept refuses the save), on macOS and
/// Windows its creation date (best effort: a volume that stores none keeps the stage's own). A
/// saved document is the same document. A new file has nothing to keep.
fn keep_attributes(stage: &File, replaced: Option<(&Path, &std::fs::Metadata)>) -> io::Result<()> {
    let Some((target, meta)) = replaced else { return Ok(()) };
    #[cfg(target_os = "macos")]
    copy_xattrs(target, stage)?;
    #[cfg(not(target_os = "macos"))]
    let _ = target;
    #[cfg(any(target_os = "macos", windows))]
    if let Ok(created) = meta.created() {
        #[cfg(target_os = "macos")]
        use std::os::macos::fs::FileTimesExt;
        #[cfg(windows)]
        use std::os::windows::fs::FileTimesExt;
        let _ = stage.set_times(std::fs::FileTimes::new().set_created(created));
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    let _ = (stage, meta);
    Ok(())
}

/// The longest list of extended attribute names read from a replaced file.
#[cfg(target_os = "macos")]
const MAX_XATTR_NAMES_BYTES: usize = 64 * 1024;
/// The most extended attributes copied from a replaced file.
#[cfg(target_os = "macos")]
const MAX_XATTRS: usize = 1024;
/// The largest extended attribute value copied (a resource fork can be larger than ordinary ones).
#[cfg(target_os = "macos")]
const MAX_XATTR_VALUE_BYTES: usize = 16 * 1024 * 1024;
/// The most extended attribute bytes copied from one file in all.
#[cfg(target_os = "macos")]
const MAX_XATTR_TOTAL_BYTES: usize = 64 * 1024 * 1024;

/// Copy the extended attributes of the regular file at `target` (Finder tags, the "Open with"
/// binding, quarantine, resource forks) to the stage. The attributes are as untrusted as the
/// bytes, so the reads are bounded; one that cannot be read or written whole, or passes a bound,
/// refuses the save rather than dropping the user's metadata unnoticed. Only a volume without
/// extended attributes (`ENOTSUP`) is skipped. So is a file whose data the user may not read when
/// its attribute names can't be listed either, as with mode 0200: its attributes are dropped, as
/// before attributes were kept, since the user can't read them (or its bytes) at all. One whose
/// data is denied but whose names can be listed (an ACL that denies reading) refuses the save.
/// `com.apple.provenance` belongs to macOS, which gives the new file its own. Compression
/// bookkeeping stays hidden (no `XATTR_SHOWCOMPRESSION`).
#[cfg(target_os = "macos")]
fn copy_xattrs(target: &Path, stage: &File) -> io::Result<()> {
    use rustix::fs::{Mode, OFlags, open};
    use rustix::io::Errno;

    // Never read through a link: the target is already resolved, and a link swapped in since
    // names another file. NONBLOCK keeps a FIFO put at the name from hanging the open.
    let source = match open(target, OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK, Mode::empty()) {
        Ok(fd) => File::from(fd),
        Err(Errno::NOENT | Errno::LOOP) => return Ok(()),
        Err(Errno::ACCESS) => return unreadable_has_no_attributes(target),
        Err(e) => return Err(e.into()),
    };
    if !source.metadata()?.is_file() {
        return Ok(());
    }
    copy_xattrs_from(&source, stage)
}

/// The stage receives bounded extended attributes from the open source file.
#[cfg(target_os = "macos")]
fn copy_xattrs_from(source: &File, stage: &File) -> io::Result<()> {
    use rustix::fs::{XattrFlags, fgetxattr, fgetxattr_query, flistxattr, fsetxattr};
    use rustix::io::Errno;

    let names_too_long = || io::Error::other("the extended attribute names exceed 64 KiB");
    let mut names = vec![0u8; MAX_XATTR_NAMES_BYTES];
    let len = match flistxattr(source, names.as_mut_slice()) {
        Ok(len) => len,
        Err(Errno::NOTSUP) => return Ok(()),
        Err(Errno::RANGE) => return Err(names_too_long()),
        Err(e) => return Err(e.into()),
    };
    let names = names.get(..len).ok_or_else(names_too_long)?;
    let mut total = 0usize;
    for (index, name) in names.split(|b| *b == 0).filter(|name| !name.is_empty()).enumerate() {
        if index >= MAX_XATTRS {
            return Err(io::Error::other("more than 1024 extended attributes"));
        }
        if name == b"com.apple.provenance" {
            continue;
        }
        let name = std::ffi::CString::new(name).map_err(|_| io::Error::other("an extended attribute name is not valid"))?;
        // An empty read buffer reads zero bytes in rustix, not the size: query it explicitly.
        let size = fgetxattr_query(source, &name)?;
        if size > MAX_XATTR_VALUE_BYTES || size > MAX_XATTR_TOTAL_BYTES.saturating_sub(total) {
            return Err(io::Error::other("the extended attributes exceed 16 MiB per value or 64 MiB in total"));
        }
        let value = read_xattr_value(size, |buffer| Ok(fgetxattr(source, &name, buffer)?), || Ok(fgetxattr_query(source, &name)?))?;
        fsetxattr(stage, &name, &value, XattrFlags::empty())?;
        total = total.saturating_add(value.len());
    }
    Ok(())
}

/// For a target whose data can't be opened for reading: `Ok` when the user can list no extended
/// attribute names on it (none, only `com.apple.provenance`, none supported, or listing is denied too,
/// as for mode 0200, whose attributes are then dropped); otherwise refuse the save, as the attributes
/// can't be copied without opening the file. The names are read without following a link, by path.
#[cfg(target_os = "macos")]
fn unreadable_has_no_attributes(target: &Path) -> io::Result<()> {
    unreadable_attributes(|names| rustix::fs::llistxattr(target, names))
}

#[cfg(target_os = "macos")]
fn unreadable_attributes(list: impl FnOnce(&mut [u8]) -> rustix::io::Result<usize>) -> io::Result<()> {
    use rustix::io::Errno;
    let mut names = vec![0u8; MAX_XATTR_NAMES_BYTES];
    match list(names.as_mut_slice()) {
        Ok(0) | Err(Errno::NOTSUP | Errno::ACCESS | Errno::NOENT) => Ok(()),
        Ok(len) if names.get(..len).is_some_and(|names| names.split(|b| *b == 0).all(|name| name.is_empty() || name == b"com.apple.provenance")) => {
            Ok(())
        }
        Ok(_) | Err(Errno::RANGE) => {
            Err(io::Error::new(io::ErrorKind::PermissionDenied, "the file can't be read, so its extended attributes can't be copied"))
        }
        Err(e) => Err(e.into()),
    }
}

/// Read one attribute value of `size` bytes (already within the bounds) with `read`, then ask
/// its size again with `query_size`. A read that does not fill `size`, or a size that changed,
/// is refused: a growing resource fork returns the prefix that fits instead of an error.
#[cfg(target_os = "macos")]
fn read_xattr_value(
    size: usize,
    read: impl FnOnce(&mut [u8]) -> io::Result<usize>,
    query_size: impl FnOnce() -> io::Result<usize>,
) -> io::Result<Vec<u8>> {
    let mut value = vec![0u8; size.max(1)];
    let len = read(value.as_mut_slice())?;
    let after = query_size()?;
    if len != size || after != size {
        return Err(io::Error::other("an extended attribute changed size while saving"));
    }
    value.truncate(len);
    Ok(value)
}

/// Exclusively creates and writes `path` with normal OS permissions, without replacing existing files.
/// Use [`WriteOptions`] for private data.
pub fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_new_with(path, |f| f.write_all(bytes))
}

/// Exclusively creates and writes `path` with a streaming writer callback `F`.
/// On Unix, new files start with normal creation permissions (`0666`, subject to umask/default
/// ACL); the callback may change the mode. Use [`WriteOptions`] for private new files.
pub fn write_new_with<F>(path: &Path, write_fn: F) -> io::Result<()>
where
    F: FnOnce(&mut File) -> io::Result<()>,
{
    create(&RealFs, path, write_fn)
}

/// Exclusively creates and writes `bytes` to `path` through a custom [`AtomicFs`].
pub fn write_new_custom(fs: &dyn AtomicFs, path: &Path, bytes: &[u8]) -> io::Result<()> {
    create(fs, path, |f| f.write_all(bytes))
}

/// [`write_new_with`] with `check`, called before creating the temporary file and, after filling
/// and flushing it, right before creating the hard link. On volumes without hard links, `check`
/// is called again right before creating the destination for the copy. Once the copy starts,
/// `check` does not stop it. A check error removes any temporary file, leaves the destination
/// unchanged, and is returned unchanged. As in [`atomic_write_checked`], `check` gets the target
/// with its folder's links resolved, and removing the temporary file is best effort.
pub fn write_new_checked(path: &Path, write_fn: impl FnOnce(&mut File) -> io::Result<()>, check: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    create_with_options(&RealFs, path, NewFilePermissions::default(), write_fn, Some(&check))
}

/// The create path behind every `write_new*` function: stage the content beside the target,
/// then give it the target's name with a hard link, which fails rather than replace a file that
/// appeared in the meantime. Volumes without hard links get a copy into a newly created file.
fn create(fs: &dyn AtomicFs, path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    create_with_options(fs, path, NewFilePermissions::default(), fill, None)
}

/// `check` is called as in [`replace_with_options`], the second time right before the link.
fn create_with_options(
    fs: &dyn AtomicFs,
    path: &Path,
    new_permissions: NewFilePermissions,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
    check: Option<Check<'_>>,
) -> io::Result<()> {
    let target = resolve_links(path)?;
    let (dir, name) = split(&target, path)?;
    let (dir, target, identity) = checked_target(check, dir, target, path)?;
    run_check(check, &dir, &target, identity)?;
    if target.exists() {
        return Err(write_error(io::Error::from(io::ErrorKind::AlreadyExists), path, &dir, true));
    }

    let tmp = stage(fs, (&dir, identity), &name, path, None, new_permissions, fill)?;
    if let Err(e) = run_check(check, &dir, &target, identity) {
        remove_stage(fs, &dir, &tmp, identity);
        return Err(e);
    }

    // Where hard links fail, the copy creates the file: checked again right before it.
    let mut refused = None;
    let placed = match fs.hard_link(&tmp.path, &target) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => match run_check(check, &dir, &target, identity) {
            Ok(()) => copy_new(fs, &tmp.path, &dir, &target, new_permissions, identity),
            Err(e) => {
                refused = Some(e);
                Ok(())
            }
        },
        linked => linked,
    };
    remove_stage(fs, &dir, &tmp, identity);
    if let Some(e) = refused {
        return Err(e);
    }
    if let Err(e) = placed {
        // A file that appeared in the meantime is someone else's and stays as it is.
        let existed = e.kind() == io::ErrorKind::AlreadyExists;
        return Err(write_error(e, path, &dir, existed));
    }

    // As in `replace_with_options`, a checked write reports the file it wrote.
    sync_written_dir(fs, &dir, if check.is_some() { &target } else { path })
}

/// Copy `tmp` into `target`, which must not exist yet, and flush it. A partly written `target` is
/// removed as [`remove_stage`] removes a stage, so a file at `target` in a replacement of `dir`
/// stays.
fn copy_new(
    fs: &dyn AtomicFs,
    tmp: &Path,
    dir: &Path,
    target: &Path,
    permissions: NewFilePermissions,
    folder: Option<FolderIdentity>,
) -> io::Result<()> {
    let mut to = fs.create_new(target, permissions)?;
    let created = Stage { path: target.to_path_buf(), identity: file_identity(to.metadata().ok().as_ref()) };
    let copied = File::open(tmp).and_then(|mut from| {
        #[cfg(unix)]
        let final_permissions = {
            use std::os::unix::fs::PermissionsExt;
            let source = from.metadata()?.permissions();
            let current = to.metadata()?.permissions();
            (source.mode() != current.mode()).then_some(source)
        };
        // Normal creation already inherits the correct mode/ACL. Avoid a redundant chmod on
        // volumes that reject it. If the callback narrowed the stage, narrow the destination
        // before copying any payload, so it is never exposed with the default broader mode.
        #[cfg(unix)]
        if permissions == NewFilePermissions::PlatformDefault
            && let Some(ref mode) = final_permissions
        {
            fs.set_permissions(&to, mode.clone())?;
        }
        io::copy(&mut from, &mut to)?;
        // Explicit private writes keep their copy destination private until writing finishes,
        // then preserve any mode the callback deliberately selected, as the hard link does.
        #[cfg(unix)]
        if permissions == NewFilePermissions::Private
            && let Some(mode) = final_permissions
        {
            fs.set_permissions(&to, mode)?;
        }
        fs.sync(&to)
    });
    #[allow(
        clippy::drop_non_drop,
        reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes it before the next step"
    )]
    drop(to);
    if copied.is_err() {
        remove_stage(fs, dir, &created, folder);
    }
    copied
}

/// The longest pause between two rename attempts.
const MAX_RETRY_DELAY_MS: u64 = 200;

/// Retries an operation with exponential backoff while it fails because another process holds
/// the file: `PermissionDenied`, or on Windows a sharing or lock violation.
pub fn retry_rename(retry: RenameRetry, mut rename: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let mut delay = retry.first_delay_ms.min(MAX_RETRY_DELAY_MS);
    let mut left = retry.attempts;
    loop {
        match rename() {
            Err(e) if is_transient_lock(&e) && left > 0 => {
                left -= 1;
                sleep_ms(delay);
                delay = delay.saturating_mul(2).min(MAX_RETRY_DELAY_MS);
            }
            r => return r,
        }
    }
}

fn is_transient_lock(e: &io::Error) -> bool {
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    e.kind() == io::ErrorKind::PermissionDenied || (cfg!(windows) && matches!(e.raw_os_error(), Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)))
}

#[cfg(not(target_arch = "wasm32"))]
fn sleep_ms(ms: u64) {
    if ms > 0 {
        std::thread::sleep(std::time::Duration::from_millis(ms));
    }
}
#[cfg(target_arch = "wasm32")]
fn sleep_ms(_ms: u64) {}

/// Symbolic links followed before giving up (a loop, or an absurd chain).
const MAX_LINKS: usize = 40;

/// The file a chain of symbolic links ends at (`path` itself when it is not a link), so the link
/// is kept and the file it names is written. A dangling link resolves to the missing file it
/// names, which is then created.
fn resolve_links(path: &Path) -> io::Result<PathBuf> {
    let mut p = path.to_path_buf();
    for _ in 0..MAX_LINKS {
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => {
                let to = std::fs::read_link(&p).map_err(|e| io::Error::new(e.kind(), format!("cannot save {}: {e}", path.display())))?;
                p = match p.parent() {
                    Some(dir) if to.is_relative() => dir.join(to),
                    _ => to,
                };
            }
            _ => return Ok(p),
        }
    }
    Err(io::Error::new(io::ErrorKind::InvalidInput, format!("cannot save {}: too many levels of symbolic links", path.display())))
}

/// The most bytes of the target's name a temporary name keeps: with the leading `.`, the pid, the
/// counter and `.craft_tmp` the name stays within the 255-byte (Linux, macOS) and 255-unit
/// (Windows) limits however long the target's name is.
const TEMP_STEM_BYTES: usize = 128;

/// Generates a unique, hidden temporary file name beside `file`: `.{file}.{pid}-{n}.craft_tmp`,
/// with `file` cut to its first 128 bytes between characters.
pub fn temp_name(file: &str) -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let end = file.char_indices().map(|(i, c)| i + c.len_utf8()).take_while(|&end| end <= TEMP_STEM_BYTES).last().unwrap_or(0);
    let stem = file.get(..end).unwrap_or_default();
    #[cfg(not(target_arch = "wasm32"))]
    let pid = std::process::id();
    #[cfg(target_arch = "wasm32")]
    let pid = 0;
    format!(".{stem}.{pid}-{n}.craft_tmp")
}

/// Removes staging files that interrupted writes left in `dir`, and returns how many it removed.
///
/// A file is removed when its name has the form [`temp_name`] gives, it is a regular file (a
/// symbolic link is not followed), and it was last modified at least `min_age` ago. The process
/// id in the name is not used to decide, since the system reuses process ids. A save updates its
/// staging file's modification time only while it writes bytes, not while it flushes or renames,
/// and removing the staging file makes that save fail. Pass a `min_age` longer than the longest
/// time any save into `dir`, by any process including the calling one, may go without writing,
/// counting the final flush and rename. On Windows, a write may not update the modification time
/// until the staging file's handle closes, so pass a `min_age` longer than the longest whole save,
/// from the staging file's creation through the rename. Entries that cannot be read or removed are
/// left in place. Subfolders are not searched.
/// On `wasm32` this returns an `Unsupported` error.
pub fn sweep_temp_files(dir: &Path, min_age: std::time::Duration) -> io::Result<usize> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (dir, min_age);
        Err(io::Error::new(io::ErrorKind::Unsupported, "staging files cannot be swept on this platform"))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let now = std::time::SystemTime::now();
        let entries = std::fs::read_dir(dir).map_err(|e| io::Error::new(e.kind(), format!("cannot read {}: {e}", dir.display())))?;
        let mut removed = 0;
        for entry in entries.flatten() {
            if !entry.file_name().to_str().is_some_and(is_temp_name) {
                continue;
            }
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
            let old = meta.modified().ok().and_then(|m| now.duration_since(m).ok()).is_some_and(|age| age >= min_age);
            if meta.is_file() && old && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }
}

/// Whether `name` has the form [`temp_name`] gives (`.{stem}.{pid}-{n}.craft_tmp`), with a stem
/// of at most [`TEMP_STEM_BYTES`] bytes.
#[cfg(not(target_arch = "wasm32"))]
fn is_temp_name(name: &str) -> bool {
    // Decimal digits with no leading zero, as `format!` writes an integer; a lone `0` is allowed.
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()) && (s == "0" || !s.starts_with('0'));
    let Some((stem, tail)) = name.strip_prefix('.').and_then(|rest| rest.strip_suffix(".craft_tmp")).and_then(|rest| rest.rsplit_once('.')) else {
        return false;
    };
    let Some((pid, n)) = tail.split_once('-') else { return false };
    stem.len() <= TEMP_STEM_BYTES && digits(pid) && digits(n) && pid.parse::<u32>().is_ok() && n.parse::<u64>().is_ok()
}

/// The end of an error message: whether an original file was left as it was.
fn unchanged(existed: bool) -> &'static str {
    if existed { "; the original file was not changed" } else { "" }
}

fn write_error(e: io::Error, path: &Path, dir: &Path, existed: bool) -> io::Error {
    let kept = unchanged(existed);
    let msg = match e.kind() {
        io::ErrorKind::AlreadyExists => format!("cannot save {}: the file already exists{kept}", path.display()),
        io::ErrorKind::NotFound => format!("cannot save {}: the folder {} does not exist ({e}){kept}", path.display(), dir.display()),
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            format!("cannot save {}: the folder {} is not writable ({e}){kept}", path.display(), dir.display())
        }
        io::ErrorKind::StorageFull => format!("cannot save {}: the disk is full ({e}){kept}", path.display()),
        _ => format!("cannot save {}: {e}{kept}", path.display()),
    };
    io::Error::new(e.kind(), msg)
}

fn permissions_error(e: io::Error, path: &Path) -> io::Error {
    let msg = format!("cannot save {}: the new file cannot be given the original's permissions ({e}){}", path.display(), unchanged(true));
    io::Error::new(e.kind(), msg)
}

fn attributes_error(e: io::Error, path: &Path) -> io::Error {
    let msg = format!("cannot save {}: the original's extended attributes cannot be kept ({e}){}", path.display(), unchanged(true));
    io::Error::new(e.kind(), msg)
}

fn written_error(e: io::Error, path: &Path) -> io::Error {
    io::Error::new(e.kind(), NotFlushed { path: path.to_path_buf(), source: e })
}

/// The error inside an [`io::Error`] for a write whose file is in place but whose folder could not
/// be flushed afterwards. The error keeps the flush failure's kind; [`written_but_not_flushed`]
/// tells it apart from a write that did not happen.
#[derive(Debug)]
pub struct NotFlushed {
    path: PathBuf,
    source: io::Error,
}

impl NotFlushed {
    /// The file that was written.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl std::fmt::Display for NotFlushed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} was saved, but its folder could not be flushed, so the save may not survive a power loss ({})",
            self.path.display(),
            self.source
        )
    }
}

impl std::error::Error for NotFlushed {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.source)
    }
}

/// Whether `e` reports a file that was written and put in place, with only the folder flush after
/// it failed ([`NotFlushed`]).
pub fn written_but_not_flushed(e: &io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<NotFlushed>())
}

fn read_only_error(e: io::Error, path: &Path) -> io::Error {
    let kept = unchanged(true);
    let msg = match e.kind() {
        io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem => {
            format!("cannot save {}: the file is read-only ({e}){kept}", path.display())
        }
        _ => format!("cannot save {}: {e}{kept}", path.display()),
    };
    io::Error::new(e.kind(), msg)
}

fn rename_error(e: io::Error, path: &Path, existed: bool) -> io::Error {
    let kept = unchanged(existed);
    let msg = if is_cross_device(&e) {
        format!("cannot save {}: the temporary file is on a different volume than the destination ({e}){kept}", path.display())
    } else if e.kind() == io::ErrorKind::PermissionDenied {
        format!("cannot save {}: the file is locked or read-only ({e}){kept}", path.display())
    } else {
        format!("cannot save {}: {e}{kept}", path.display())
    };
    io::Error::new(e.kind(), msg)
}

fn is_cross_device(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::CrossesDevices || (cfg!(unix) && e.raw_os_error() == Some(18)) || (cfg!(windows) && e.raw_os_error() == Some(17))
}

#[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
mod anchored;

#[cfg(test)]
mod tests;

#[cfg(test)]
extern crate self as craft_atomic;

#[cfg(test)]
#[path = "../tests/main.rs"]
mod integration;
