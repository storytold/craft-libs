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
//!   files. The destination file itself is never corrupted. The one exception is the opt-in copy
//!   for folders that refuse the stage or the rename, described under Platform Characteristics.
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
//! On Windows a private file, a replacement included, has an access list of the user and SYSTEM
//! only from the moment it is created. A volume that keeps no access lists (FAT32, exFAT) gets an
//! ordinary file. Without `Private`, new files and replacements get the access list of their folder.
//!
//! On macOS a private file, a replacement included, gets no entries from the access control list of its
//! folder. Other files do.
//!
//! ### Attributes
//! A replaced file is the same document: its stage gets the file's extended attributes (macOS),
//! its hidden and system attributes (Windows, at creation) and its creation date (macOS,
//! Windows) before it is flushed. An extended attribute that cannot be read or copied whole, or
//! passes a bound, refuses the save and leaves the original as it was. Saving through a symbolic
//! link keeps the link and replaces the file it names, so the attributes kept are that file's.
//!
//! ### Other Writers of the Same File
//! Two processes that check and replace one file can interleave: both check, then both rename,
//! and the second rename replaces the first writer's file without its check having seen it.
//! [`atomic_write_checked_locked`] holds a [`WriteLock`] on the destination from the first check
//! through the rename, so writers that use it with the same lock folder run one after the other.
//!
//! ### Platform Characteristics
//! - **Windows**: Antivirus scanners, search indexers, and backup utilities briefly hold files
//!   open with sharing violations. The rename is retried with exponential backoff (`RenameRetry`).
//! - **Cross-Device (`EXDEV`)**: Staging files are created beside the destination in the same
//!   folder, guaranteeing same-filesystem replace semantics, except as described next.
//! - **Folders that refuse the stage or the rename** (some network shares, a file another program
//!   holds open): off by default. With [`WriteOptions::with_copy_when_refused`], the replacement is
//!   staged in the system's temporary folder (owner-only) when the destination's folder refuses
//!   it, and the content is copied into the destination itself when the folder refuses the stage
//!   or the rename. That copy is not atomic, so the destination as it was is first copied and
//!   flushed beside the stage (extension `old`; on Windows in the system's temporary folder). If
//!   that copy cannot be made, the destination is left as it was and the save fails. If the copy
//!   into the destination fails, both copies stay and the error names them. A missing folder or a
//!   full volume is still an error. On Windows the copy of the old content is for the user and
//!   SYSTEM only, and so is a stage in the system's temporary folder. A newly created copy of the
//!   new content uses the save's permissions. A hard link keeps the stage's permissions.
//!   On Windows, a private save to an existing file fails when it would fall back to copying.
//!   [`read_only_location`] tells a location that cannot be written from such a recovery error.
//! - **Linux document portal**: a single-file grant can acknowledge a different name while keeping
//!   the data in a hidden staging file. After writing, check the host name reported by the portal.
//!   A different name is an error, and so is a lookup that fails for another reason than a missing
//!   attribute. The entry stays in place, as it may hold the only new content, and the error names
//!   it; recovery copies made by the fallback writer are kept.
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
    /// umask/default ACL. On Windows, `Private` is an access list of the user and SYSTEM only, on
    /// a volume that keeps access lists. Other platforms keep their native creation behavior.
    /// On macOS, the caller replaces a file that stays private and got an access control list from its
    /// folder with an empty one that has none.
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
    /// Rename `from` to `to` in one step that fails with `AlreadyExists` when `to` exists. The default, and a system or
    /// volume without such a rename, fails with `Unsupported`.
    fn rename_exclusive(&self, _from: &Path, _to: &Path) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
    /// Host location reported by the Linux document portal for a file at `path`.
    /// The default treats the file as outside the portal.
    ///
    /// `Ok(None)` when the file has no reported name. An `Err` means the lookup failed, so the
    /// name could not be checked and the save fails.
    fn document_portal_host_path(&self, _path: &Path) -> io::Result<Option<PathBuf>> {
        Ok(None)
    }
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
        #[cfg(windows)]
        if permissions == NewFilePermissions::Private {
            return craft_owner_only::open_new_private_file_where_kept(path, 0);
        }
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Apply the policy at creation: chmod afterward cannot revoke an already-open
            // handle to private payload, and ordinary new documents need no chmod at all.
            // file/private-mode: allow(on macOS the callers replace a file that has to stay private and got an access control list)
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
            let attributes = keep.file_attributes() & KEPT_ATTRIBUTES;
            if permissions == NewFilePermissions::Private {
                return craft_owner_only::open_new_private_file_where_kept(path, attributes);
            }
            let mut options = OpenOptions::new();
            options.write(true).create_new(true).attributes(attributes);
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

    fn rename_exclusive(&self, from: &Path, to: &Path) -> io::Result<()> {
        #[cfg(any(target_os = "linux", target_vendor = "apple"))]
        {
            use rustix::fs::{CWD, RenameFlags, renameat_with};
            use rustix::io::Errno;
            // Linux's SMB client takes the flag, looks for the name itself and asks the server for a rename that replaces.
            #[cfg(target_os = "linux")]
            {
                const CIFS_MAGIC_NUMBER: u32 = 0xFF53_4D42;
                const SMB2_MAGIC_NUMBER: u32 = 0xFE53_4D42;
                let parent = to.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
                // The field's type differs by architecture; both numbers are 32-bit.
                if matches!(rustix::fs::statfs(parent)?.f_type as u32, CIFS_MAGIC_NUMBER | SMB2_MAGIC_NUMBER) {
                    return Err(io::Error::from(io::ErrorKind::Unsupported));
                }
            }
            renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE).map_err(|e| match e {
                // Linux answers `EINVAL` for a file system that does not know the flag, and for a folder renamed into itself.
                Errno::INVAL if cfg!(target_os = "linux") => io::Error::new(io::ErrorKind::Unsupported, io::Error::from(e)),
                Errno::NOSYS | Errno::NOTSUP => io::Error::new(io::ErrorKind::Unsupported, io::Error::from(e)),
                e => e.into(),
            })
        }
        #[cfg(windows)]
        {
            craft_win32::security::rename_new(from, to)
        }
        // Android ends an app for a system call that its sandbox does not list.
        #[cfg(not(any(target_os = "linux", target_vendor = "apple", windows)))]
        {
            let _ = (from, to);
            Err(io::Error::from(io::ErrorKind::Unsupported))
        }
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        std::fs::remove_file(path)
    }

    fn document_portal_host_path(&self, path: &Path) -> io::Result<Option<PathBuf>> {
        portal::host_path(path)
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

/// Creation permissions for a new file on Unix and Windows. On Unix, existing destination modes are
/// preserved unless [`WriteOptions::private_replacement`] is set. On Windows a replacement gets
/// the access list these permissions give a new file. With `private_replacement`, it gets the
/// private list. Streaming callbacks may change a new file's mode. Choose `Private` up front
/// when the payload needs private access from the start.
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum NewFilePermissions {
    /// Request mode `0600` for new files, subject to the umask and default ACL.
    /// A streaming callback can select another mode.
    /// A replacement keeps the existing Unix mode unless
    /// [`WriteOptions::private_replacement`] is set.
    ///
    /// On Windows the file has an access list of the user and SYSTEM only, from the moment it is
    /// created. On a volume that keeps no access lists (FAT32, exFAT) it is an ordinary file, so
    /// a credential is written with `craft-owner-only`, whose other functions fail there. When any
    /// other volume does not give the file that list, the write fails.
    ///
    /// On macOS the file, a replacement included, gets no entries from the access control list of its
    /// folder. When no file without them can be made, the write fails.
    Private,
    /// Use the permissions normal creation with mode `0666` would receive in the destination
    /// directory. The OS applies its umask/default ACL; the library never changes process umask.
    /// The stage has these permissions while being written, just like ordinary file creation.
    #[default]
    PlatformDefault,
}

/// Permission policy for document saves and exports. Defaults to normal new-file creation,
/// matching [`atomic_write`] and [`write_new`]. Select [`NewFilePermissions::Private`] explicitly
/// for settings and other private data. On Unix, existing files always stage privately before
/// replacement.
///
/// ```
/// use craft_atomic::{NewFilePermissions, WriteOptions};
/// let private = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
/// # let _ = private;
/// ```
#[non_exhaustive]
#[derive(Debug, Clone, Copy, Default)]
pub struct WriteOptions {
    /// Permission policy for new files. Unix replacements keep the existing mode unless
    /// `private_replacement` is set.
    pub new_file_permissions: NewFilePermissions,
    /// Where the destination's folder refuses the staging file or the rename, copy the content
    /// into the destination itself instead of failing (see the crate docs). Off by default:
    /// that copy is not atomic. Applies to the `atomic_write*` methods only, except
    /// [`WriteOptions::atomic_write_checked`]. On Windows it does not apply to the replacement of a
    /// file with `Private` content either, which the copy would give the old file's readers. On macOS
    /// that is so for a file with an access control list.
    pub copy_when_refused: bool,
    /// Make a file that replaces one that exists when the save starts private, as
    /// [`NewFilePermissions::Private`] makes a new one. On Unix it requests mode `0600` and does not get the mode, group,
    /// or access ACL of the file it replaces. A mode the streaming callback selects is kept when
    /// the new file is renamed into place. If the old file disappears and `copy_when_refused`
    /// creates a file in its place, that file can be owner-only instead. The fallback cannot copy
    /// into an existing file with this option. Off by default.
    pub private_replacement: bool,
}

impl WriteOptions {
    /// Select creation permissions without depending on the complete set of options.
    pub const fn with_new_file_permissions(mut self, permissions: NewFilePermissions) -> Self {
        self.new_file_permissions = permissions;
        self
    }

    /// Select whether a refused staging file or rename falls back to copying into the destination.
    ///
    /// ```
    /// use craft_atomic::WriteOptions;
    /// let shares = WriteOptions::default().with_copy_when_refused(true);
    /// # let _ = shares;
    /// ```
    pub const fn with_copy_when_refused(mut self, copy: bool) -> Self {
        self.copy_when_refused = copy;
        self
    }

    /// Select whether a file that replaces an existing one is private instead of taking its mode.
    ///
    /// ```
    /// use craft_atomic::{NewFilePermissions, WriteOptions};
    /// let private = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private).with_private_replacement(true);
    /// # let _ = private;
    /// ```
    pub const fn with_private_replacement(mut self, private: bool) -> Self {
        self.private_replacement = private;
        self
    }

    /// [`atomic_write`] with this new-file permission policy.
    pub fn atomic_write(self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.atomic_write_custom(&RealFs, RenameRetry::platform(), path, bytes)
    }

    /// [`atomic_write_with`] with this policy. Existing modes are restored after the callback;
    /// for new files, and with `private_replacement`, callback-selected modes are kept.
    pub fn atomic_write_with(self, path: &Path, write_fn: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
        self.atomic_write_with_custom(&RealFs, RenameRetry::platform(), path, write_fn)
    }

    /// [`atomic_write_custom`] with this policy, an injected filesystem and caller-selected retries.
    pub fn atomic_write_custom(self, fs: &dyn AtomicFs, retry: RenameRetry, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.atomic_write_with_custom(fs, retry, path, |f| write_bytes(f, bytes))
    }

    /// Stream an atomic replacement through an injected filesystem with this policy.
    pub fn atomic_write_with_custom(
        self,
        fs: &dyn AtomicFs,
        retry: RenameRetry,
        path: &Path,
        write_fn: impl FnOnce(&mut File) -> io::Result<()>,
    ) -> io::Result<()> {
        replace_with_options(fs, retry, path, self, write_fn, None)
    }

    /// [`atomic_write_checked`] with this new-file permission policy. A refused staging file or
    /// rename is an error: `copy_when_refused` does not apply.
    ///
    /// ```
    /// use craft_atomic::{NewFilePermissions, WriteOptions};
    /// use std::io::Write;
    /// # let dir = std::env::temp_dir().join(format!("craft-atomic-doc-checked-{}", std::process::id()));
    /// # std::fs::create_dir_all(&dir)?;
    /// # let dir = std::fs::canonicalize(&dir)?;
    /// // Writes `cache.bin` in `dir`, and nothing when a link there leads to another file.
    /// let cache = dir.join("cache.bin");
    /// let private = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
    /// private.atomic_write_checked(&cache, |file| file.write_all(b"names"), |target| {
    ///     if target == cache { Ok(()) } else { Err(std::io::Error::other("a link is in the way")) }
    /// })?;
    /// # std::fs::remove_dir_all(&dir)?;
    /// # Ok::<(), std::io::Error>(())
    /// ```
    pub fn atomic_write_checked(
        self,
        path: &Path,
        write_fn: impl FnOnce(&mut File) -> io::Result<()>,
        check: impl Fn(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        #[cfg(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple"))]
        {
            anchored::replace_checked(path, self, write_fn, &check)
        }
        #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd", target_vendor = "apple")))]
        {
            replace_with_options(&RealFs, RenameRetry::platform(), path, self.with_copy_when_refused(false), write_fn, Some(&check))
        }
    }

    /// [`write_new`] with this new-file permission policy; never replaces an existing file.
    pub fn write_new(self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write_new_custom(&RealFs, path, bytes)
    }

    /// [`Self::write_new`] that does not follow a symbolic link at `path`. A link there, also one that leads to no file,
    /// is an error of kind [`io::ErrorKind::AlreadyExists`] and stays. On a volume without hard links, the name is checked
    /// right before the rename over the empty file, as [`write_new`] does.
    pub fn write_new_no_follow(self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        refuse_unsaveable(path, path, cfg!(windows))?;
        create_at(&RealFs, path, path.to_path_buf(), self.new_file_permissions, |f| write_bytes(f, bytes), None)
    }

    /// [`write_new_with`] with this policy. Callback-selected modes are kept.
    pub fn write_new_with(self, path: &Path, write_fn: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
        self.write_new_with_custom(&RealFs, path, write_fn)
    }

    /// [`write_new_custom`] with this policy and an injected filesystem.
    pub fn write_new_custom(self, fs: &dyn AtomicFs, path: &Path, bytes: &[u8]) -> io::Result<()> {
        self.write_new_with_custom(fs, path, |f| write_bytes(f, bytes))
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
/// [`WriteOptions::with_copy_when_refused`] copies the content into the target instead where the
/// folder refuses the stage or the rename.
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
    replace(fs, retry, path, |f| write_bytes(f, bytes))
}

/// [`atomic_write_with`] with `check`, which is called with the file that will be written (the
/// file a symbolic link names, in its folder with the folder's links resolved once, before the
/// first call; the write uses that path throughout. Where the folder is not opened (below), the
/// write fails with "the folder moved" when the folder no longer resolves to itself or its Unix
/// device and inode change at a later call, and on Windows the folder is held open without delete
/// sharing so it cannot be moved. A folder that cannot be resolved, a path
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
///
/// New files use normal OS creation permissions. Use [`WriteOptions::atomic_write_checked`] for
/// private data.
pub fn atomic_write_checked(
    path: &Path,
    write_fn: impl FnOnce(&mut File) -> io::Result<()>,
    check: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    WriteOptions::default().atomic_write_checked(path, write_fn, check)
}

/// [`atomic_write_checked`] while holding the [`WriteLock`] on `path`, from before the first
/// `check` through the rename. Another writer that uses this function (or holds the lock) with the
/// same `locks_dir` waits until this one has renamed, so its `check` sees the file this one wrote.
/// See [`WriteLock`] for what the lock does not cover.
///
/// When the lock cannot be taken (`locks_dir` cannot be created or written, or the system has no
/// file locks), the write goes ahead unlocked, as [`atomic_write_checked`]. A caller that would
/// rather fail holds [`WriteLock::hold`] itself around [`atomic_write_checked`].
pub fn atomic_write_checked_locked(
    locks_dir: &Path,
    path: &Path,
    write_fn: impl FnOnce(&mut File) -> io::Result<()>,
    check: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let _lock = WriteLock::hold(locks_dir, path).ok();
    atomic_write_checked(path, write_fn, check)
}
/// The replace path behind every `atomic_write*` function: stage the new content beside the
/// target, then rename it over the target.
fn replace(fs: &dyn AtomicFs, retry: RenameRetry, path: &Path, fill: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    replace_with_options(fs, retry, path, WriteOptions::default(), fill, None)
}

/// `check`, when given, is called with the resolved target before staging and again after the
/// stage is flushed, right before the rename (see [`atomic_write_checked`]).
fn replace_with_options(
    fs: &dyn AtomicFs,
    retry: RenameRetry,
    path: &Path,
    options: WriteOptions,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
    check: Option<Check<'_>>,
) -> io::Result<()> {
    let target = resolve_links(path)?;
    let (dir, name) = split(&target, path)?;
    let (dir, target, identity) = checked_target(check, dir, target, path)?;
    let pin = pin_folder(check, &dir)?;
    run_check(check, &dir, &target, identity)?;
    let existing = std::fs::metadata(&target).ok();
    let existed = existing.is_some();
    let private_replacement = existed && options.private_replacement;
    let new_permissions = if private_replacement { NewFilePermissions::Private } else { options.new_file_permissions };
    let options = options.with_new_file_permissions(new_permissions);
    let stays_private = new_permissions == NewFilePermissions::Private;
    if existing.as_ref().is_some_and(|m| m.is_file()) {
        check_writable(&target).map_err(|e| read_only_error(e, path))?;
    }

    let tmp = match stage(fs, (&dir, identity), &name, path, existing.as_ref().map(|m| (target.as_path(), m)), options, fill)? {
        (tmp, None) => tmp,
        (tmp, Some(refused)) => {
            // The stage is in the system's temporary folder, outside `dir`.
            if let Err(e) = run_check(check, &dir, &target, identity) {
                remove_stage(fs, &dir, &tmp, None);
                return Err(e);
            }
            let dest = Destination { target: &target, dir: &dir, path, before: existing.as_ref(), private_replacement, stays_private };
            // On Windows no later step gives a private file the access list of its folder.
            let creation = if cfg!(windows) { new_permissions } else { NewFilePermissions::Private };
            return write_over(fs, &tmp.path, dest, creation, refused);
        }
    };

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
        if options.copy_when_refused && copy_may_follow(&e) {
            if let Err(e) = run_check(check, &dir, &target, identity) {
                remove_stage(fs, &dir, &tmp, identity);
                return Err(e);
            }
            let dest = Destination { target: &target, dir: &dir, path, before: existing.as_ref(), private_replacement, stays_private };
            return write_over(fs, &tmp.path, dest, new_permissions, rename_error(e, path, existed));
        }
        remove_stage(fs, &dir, &tmp, identity);
        return Err(rename_error(e, path, existed));
    }
    #[cfg(windows)]
    if let Some(replaced) = existing.as_ref().filter(|m| m.is_file()) {
        restore_kept_attributes(&target, replaced);
    }

    let publication = check_portal_publication(fs, path, &target);
    // A checked write reports the file it wrote, which a moved folder link no longer names.
    let written_path = if check.is_some() { &target } else { path };
    sync_written_dir(fs, &dir, written_path, pin.as_ref().map(|p| (p, identity)), publication)
}

/// Flush `dir` after `path` was put in place in it. A folder that can't be flushed on this file
/// system (`Unsupported`, `InvalidInput`) counts as flushed; any other failure is reported, with
/// the file already written. `publication` is the result of the Linux document portal's host name
/// check: its refusal is returned, with the flush failure added to its message
/// when the flush failed too, and the folder is flushed either way. With `pinned` (a checked write's [`pin_folder`] handle and the
/// folder's identity), a Unix `dir` that no longer names the folder the file was put in (moved,
/// removed or replaced) is flushed through the handle instead, so a folder moved after the
/// placement is still flushed.
fn sync_written_dir(
    fs: &dyn AtomicFs,
    dir: &Path,
    path: &Path,
    pinned: Option<(&File, Option<FolderIdentity>)>,
    publication: io::Result<()>,
) -> io::Result<()> {
    #[cfg(unix)]
    let flushed = match pinned {
        Some((folder, identity)) if folder_identity(dir).ok() != identity => sync_file(folder),
        _ => fs.sync_dir(dir),
    };
    #[cfg(not(unix))]
    let flushed = {
        let _ = pinned;
        fs.sync_dir(dir)
    };
    portal::finish(path, publication, flushed)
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

/// For a checked write, an open handle to the resolved `dir`, held until the write returns. On
/// Windows it is opened without delete sharing, so the folder cannot be renamed, moved or removed
/// while the file is written: no replacement folder takes its path, and the placement and the
/// cleanup act on the folder the check approved. A Windows folder that cannot be opened this way
/// is an error. On Unix the folder flush goes through the handle when `dir` no longer names the
/// folder ([`sync_written_dir`]); a folder that cannot be opened there (no read permission) gives
/// `None`, as an unchecked write does.
fn pin_folder(check: Option<Check<'_>>, dir: &Path) -> io::Result<Option<File>> {
    if check.is_none() {
        return Ok(None);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ | FILE_SHARE_WRITE without FILE_SHARE_DELETE; FILE_FLAG_BACKUP_SEMANTICS
        // opens a folder.
        // Read access: a handle without data access does not enforce its share mode.
        OpenOptions::new().read(true).share_mode(0x1 | 0x2).custom_flags(0x0200_0000).open(dir).map(Some)
    }
    #[cfg(not(windows))]
    {
        Ok(File::open(dir).ok())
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
/// no longer resolves to itself or its Unix device and inode change, the write is refused. A
/// folder that is gone is reported as moved; any other error resolving it (a folder that can no
/// longer be searched) is returned with its kind.
fn run_check(check: Option<Check<'_>>, dir: &Path, target: &Path, identity: Option<FolderIdentity>) -> io::Result<()> {
    let Some(check) = check else {
        return Ok(());
    };
    let resolved = match std::fs::canonicalize(dir) {
        Err(e) if !matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Err(e),
        resolved => resolved.ok(),
    };
    if resolved.as_deref() != Some(dir) || folder_identity(dir).ok() != identity {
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
///
/// With `options.copy_when_refused`, a `dir` that refuses the temporary file for a reason other
/// than a missing folder or a full volume gets it in the system's temporary folder instead. That
/// stage stays owner-only: it never takes the replaced file's mode or group. The second value is
/// then the error `dir` gave, and the caller copies the stage into the file.
fn stage(
    fs: &dyn AtomicFs,
    (dir, folder): (&Path, Option<FolderIdentity>),
    name: &str,
    path: &Path,
    replaced: Option<(&Path, &std::fs::Metadata)>,
    options: WriteOptions,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<(Stage, Option<io::Error>)> {
    let new_permissions = options.new_file_permissions;
    let stays_private = new_permissions == NewFilePermissions::Private;
    let existed = replaced.is_some();
    // Windows files carry only a read-only flag, and a read-only file can't be replaced.
    // A private replacement keeps the mode its stage is created with.
    let perms = replaced.filter(|_| cfg!(unix) && !options.private_replacement).map(|(_, m)| m.permissions());
    // A folder or other non-file at the target has no attributes a stage could carry.
    let keep = replaced.map(|(_, m)| m).filter(|m| m.is_file());
    // New documents inherit the directory's policy directly: no probe or chmod is needed.
    // Existing destinations still stage privately, including when their final mode is shared, except
    // on Windows: there a private stage would leave a shared document readable by the user alone.
    let creation = if existed && !cfg!(windows) { NewFilePermissions::Private } else { new_permissions };
    for _ in 0..8 {
        let mut tmp = dir.join(temp_name(name));
        let mut refused = None;
        let created = match fs.create_new_keeping(&tmp, creation, keep) {
            Err(e) if name_taken(&e, &tmp) => continue,
            created => created.and_then(|f| without_folder_entries(&tmp, f, stays_private)),
        };
        let mut file = match created {
            Ok(f) => f,
            Err(e) => match stage_elsewhere(fs, options.copy_when_refused, &e, name, keep) {
                Some((other, f)) => {
                    tmp = other;
                    refused = Some(write_error(e, path, dir, existed));
                    f
                }
                None => return Err(write_error(e, path, dir, existed)),
            },
        };
        let staged = file_identity(file.metadata().ok().as_ref());
        // A stage in the system's folder is never renamed into place: it keeps its owner-only mode,
        // and when it replaces a file, one the callback widened is made owner-only again.
        let private_again = refused.is_some() && existed;
        let perms = if refused.is_some() { None } else { perms.clone() };
        let written = fill(&mut file)
            .map_err(|e| {
                if e.get_ref().is_some_and(|inner| inner.is::<BytesError>()) {
                    write_error(e, path, dir, existed)
                } else {
                    fill_error(e, path, existed)
                }
            })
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
            .and_then(|()| if private_again { owner_only(fs, &file).map_err(|e| permissions_error(e, path)) } else { Ok(()) })
            .and_then(|()| keep_attributes(&file, replaced.filter(|(_, m)| m.is_file())).map_err(|e| attributes_error(e, path)))
            .and_then(|()| fs.sync(&file).map_err(|e| write_error(e, path, dir, existed)));
        #[allow(
            clippy::drop_non_drop,
            reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes it before the next step"
        )]
        drop(file);
        let stage = Stage { path: tmp, identity: staged };
        if written.is_err() {
            // A stage in the system's temporary folder is not in `dir`.
            remove_stage(fs, dir, &stage, if refused.is_some() { None } else { folder });
        }
        return written.map(|()| (stage, refused));
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, format!("{}: could not create a temporary file", dir.display())))
}

/// The new, empty `file` at `path`. When it `stays_private` and its folder's access control list gave it entries (macOS),
/// a new empty file without them replaces it. On failure `file` is removed. A file that is private only while it is
/// written, as the stage of an ordinary replacement is, keeps them. Elsewhere a private file is private from the moment it
/// is created: on Linux its mode limits the entries of an inherited ACL, and on Windows it is created with its own list.
fn without_folder_entries(path: &Path, file: File, stays_private: bool) -> io::Result<File> {
    #[cfg(target_os = "macos")]
    if stays_private {
        return acl::without_folder_entries(rustix::fs::CWD, path, file);
    }
    let _ = (path, stays_private);
    Ok(file)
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
/// is, so a file of the same name in the replacement folder is never removed. Windows has no
/// identity here; there a checked write holds the folder with [`pin_folder`], so it cannot be
/// replaced.
fn remove_stage(fs: &dyn AtomicFs, dir: &Path, stage: &Stage, folder: Option<FolderIdentity>) {
    if file_identity(std::fs::symlink_metadata(&stage.path).ok().as_ref()) == stage.identity && folder_still_here(dir, folder) {
        let _ = fs.remove(&stage.path);
    }
}

fn folder_still_here(dir: &Path, folder: Option<FolderIdentity>) -> bool {
    folder.is_none() || (std::fs::canonicalize(dir).ok().as_deref() == Some(dir) && folder_identity(dir).ok() == folder)
}

/// A rename or link may succeed inside the portal without publishing the requested host name.
fn check_portal_publication(fs: &dyn AtomicFs, path: &Path, target: &Path) -> io::Result<()> {
    portal::check(path, target, fs.document_portal_host_path(target))
}

/// Clear the group and other permission bits of `file` (Unix), when it has any. Elsewhere nothing
/// to do.
fn owner_only(fs: &dyn AtomicFs, file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = file.metadata()?.permissions().mode();
        if mode & 0o077 != 0 {
            fs.set_permissions(file, std::fs::Permissions::from_mode(mode & 0o700))?;
        }
    }
    #[cfg(not(unix))]
    let _ = (fs, file);
    Ok(())
}

/// Whether a refused stage or rename may fall back to copying: not for a missing folder or file,
/// or a full volume, where nothing can be saved.
fn copy_may_follow(refused: &io::Error) -> bool {
    !matches!(refused.kind(), io::ErrorKind::NotFound | io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded)
}

/// The destination of a save that falls back to copying: `target` with links resolved, the folder
/// `dir` that holds it, the `path` the caller gave, and `before`, `target` as it was when the save
/// started (`None` when it was missing). With `private_replacement` nothing is copied into a file
/// that is there. Each file that is created gets no access control list from its folder (macOS) when the saved file
/// `stays_private`.
#[derive(Clone, Copy)]
struct Destination<'a> {
    target: &'a Path,
    dir: &'a Path,
    path: &'a Path,
    before: Option<&'a std::fs::Metadata>,
    private_replacement: bool,
    stays_private: bool,
}

/// The stage in the system's temporary folder, for a folder that refused it with `refused`. `None`
/// without `elsewhere`, for a folder that is missing or a volume that is full (nothing can be saved
/// there), on `wasm32`, or when the system's folder refuses it too.
fn stage_elsewhere(fs: &dyn AtomicFs, elsewhere: bool, refused: &io::Error, name: &str, keep: Option<&std::fs::Metadata>) -> Option<(PathBuf, File)> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = (fs, elsewhere, refused, name, keep);
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        if !elsewhere || !copy_may_follow(refused) {
            return None;
        }
        let tmp = std::env::temp_dir().join(temp_name(name));
        let file = fs.create_new_keeping(&tmp, NewFilePermissions::Private, keep).and_then(|f| without_folder_entries(&tmp, f, true));
        file.ok().map(|f| (tmp, f))
    }
}

/// Copy the whole, flushed stage at `tmp` into `target` itself and remove `tmp`: for a folder
/// that refused the stage or the rename with `refused` (some network shares, a file another
/// program holds open). This copy is not atomic, so a non-empty `target` is first copied and
/// flushed at [`old_path`]. Before `target` is created or truncated, the folder holding the new
/// content is flushed (Unix), and `target` is checked again to be the file at its name
/// ([`still_at_name`]).
///
/// - When `target` cannot be opened as the regular file at its name, it is unchanged: `tmp` is
///   removed and `refused` returned.
/// - On Windows, a private save can copy only into a file it creates. Copying into an existing
///   file would keep that file's access list. On macOS it can also copy into an existing file that
///   has no access control list.
/// - When the copy of `target` cannot be made and flushed with its folder (a file already has its
///   name, a failed flush), `target` is unchanged and the new content stays; the error names it.
/// - When the copy into `target` fails, the new content and the copy of the old content stay, and
///   the error names both.
///
/// The new content that stays is given the extension `new`, so [`sweep_temp_files`] does not
/// remove it. If that name cannot be secured, the destination is left unchanged. A file with more
/// than one hard link (Unix) is not overwritten, since every name it has would change. Writers that use this fallback for the same file take turns
/// through file locks; a file another writer keeps locked, or one on a volume without file locks,
/// is left unchanged.
///
/// `before` is the destination as it was when the save started. A destination that was missing
/// then and has a file now is left as it is, and (Unix) so is a file other than the one `before`
/// describes. When another file has the name once the copy is flushed, the save fails and the
/// recovery files stay. A failed copy into a created `target` is removed only while it is still
/// the file at that name.
///
/// A missing `target` is created as [`write_new`] creates a file where hard links and renames fail,
/// never replacing a file that appeared in the meantime, and locked like an existing one before the
/// copy. On Unix it takes the stage's mode where that differs. On Windows it is created with
/// `new_permissions`. When a file appeared in the meantime,
/// another writer wrote into the created file first, or the created file disappears or can't be
/// replaced with one without its folder's access list, the new content stays and the error names it. It also stays until
/// the folder holding `target` is flushed. When the created file cannot be
/// locked (a volume without file locks), it stays at the name, empty or as another writer left it.
///
/// For an existing `target`, a copy of the new content uses owner-only mode on Unix. On macOS
/// it can keep its folder's access list if removing it fails during an ordinary save.
/// On Windows a newly created recovery copy uses `new_permissions`. A hard link keeps the stage's
/// permissions.
fn write_over(fs: &dyn AtomicFs, tmp: &Path, dest: Destination<'_>, new_permissions: NewFilePermissions, refused: io::Error) -> io::Result<()> {
    use std::io::{Seek as _, SeekFrom};
    let Destination { target, dir, path, before, private_replacement, stays_private } = dest;
    let has_entries = || stays_private && acl::may_have_entries(target);
    let lookup = std::fs::symlink_metadata(target);
    let missing = matches!(&lookup, Err(e) if e.kind() == io::ErrorKind::NotFound);
    // A destination that was missing when the save started and has a file now got it from another
    // writer: that file stays as it is, and so does the new content.
    if before.is_none() && lookup.is_ok() {
        let new = keep_new(fs, tmp, new_permissions, true, stays_private);
        let _ = sync_recovery_folder(fs, &new);
        let why = format!("cannot save {}: the file already exists (the new content is kept in {})", path.display(), new.display());
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, RecoveryError(why)));
    }
    if missing {
        // On Unix the stage's mode becomes the new file's.
        let new = keep_new(fs, tmp, new_permissions, true, stays_private);
        if new == tmp {
            let why = format!("{refused}; cannot keep a recovery copy before creating the file; the new content is kept in {}", tmp.display());
            return Err(io::Error::new(refused.kind(), RecoveryError(why)));
        }
        if let Err(e) = sync_recovery_folder(fs, &new) {
            let why = format!("{refused}, and the folder of the new content cannot be flushed ({e}); the new content is kept in {}", new.display());
            return Err(io::Error::new(refused.kind(), RecoveryError(why)));
        }
        let created = fs.create_new(target, new_permissions);
        let was_created = created.is_ok();
        let to = match created.and_then(|to| without_folder_entries(target, to, stays_private)) {
            Ok(to) => to,
            // A file that appeared in the meantime is someone else's: it stays as it is, and so
            // does the new content.
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let why = format!("cannot save {}: the file already exists (the new content is kept in {})", path.display(), new.display());
                return Err(io::Error::new(e.kind(), RecoveryError(why)));
            }
            // The created file is gone, or can't be replaced with one without the folder's list.
            Err(e) if was_created => {
                let why = format!("{} (the new content is kept in {})", cannot_save(&e, path), new.display());
                return Err(io::Error::new(e.kind(), RecoveryError(why)));
            }
            Err(e) => {
                let _ = fs.remove(&new);
                return Err(write_error(e, path, dir, false));
            }
        };
        // Another writer that finds the file now opens and locks it before copying: take the lock
        // first. A file another writer locked already is theirs, and is left as it is. One that
        // another writer locked, wrote and unlocked while this one waited is theirs too.
        if let Err(e) = lock_for_copy(&to).and_then(|()| still_empty(target, &to)) {
            // The created file stays at the name: without a lock, another writer can fill it
            // between any check and a removal, and removing it would delete that content.
            #[allow(
                clippy::drop_non_drop,
                reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes it before the next step"
            )]
            drop(to);
            let why = format!(
                "cannot save {}: {e} (the file created at that name stays as it is; the new content is kept in {})",
                path.display(),
                new.display()
            );
            return Err(io::Error::new(e.kind(), RecoveryError(why)));
        }
        let copied = fill_new(fs, &new, to, target, new_permissions, true, None)
            .and_then(|()| check_portal_publication(fs, path, target).or_else(|e| sync_written_dir(fs, dir, path, None, Err(e))));
        return match copied {
            // The new content stays until the name of the file is flushed.
            Ok(()) => match sync_recovery_folder(fs, target) {
                Ok(()) => {
                    let _ = fs.remove(&new);
                    Ok(())
                }
                // The folder is no longer at its path: the file was written into it, but it is not
                // where the caller looks for it. New content staged in another folder stays there.
                // A file put where a folder above it was gives `NotADirectory`. A flush that fails
                // for another reason after the folder moved is checked by looking `target` up.
                Err(e) if not_there(&e) || std::fs::symlink_metadata(target).is_err_and(|l| not_there(&l)) => {
                    let lookup = std::fs::symlink_metadata(&new).map(drop);
                    let why = if lookup.is_ok() {
                        // Only the file left its path, or the new content was staged elsewhere.
                        format!(
                            "cannot save {}: its folder or the file was moved or removed after the file was written ({e}); the new content is kept in {}",
                            path.display(),
                            new.display()
                        )
                    } else if new.parent() == target.parent() {
                        let kept = new.file_name().map_or_else(|| new.display().to_string(), |n| n.to_string_lossy().into_owned());
                        format!(
                            "cannot save {}: its folder was moved or removed after the file was written ({e}); the file and the new content ({kept}) went with the folder",
                            path.display()
                        )
                    } else {
                        format!(
                            "cannot save {}: its folder was moved or removed after the file was written ({e}); the file went with the folder, and {}",
                            path.display(),
                            staged_elsewhere(lookup, &new)
                        )
                    };
                    Err(io::Error::new(e.kind(), RecoveryError(why)))
                }
                // The file is written; only its name may not survive a power loss.
                Err(e) => {
                    let why = format!("{e}; the new content is also kept in {}", new.display());
                    Err(written_error(io::Error::new(e.kind(), RecoveryError(why)), path))
                }
            },
            Err(e) => {
                let why = format!("{} (the new content is kept in {})", cannot_save(&e, path), new.display());
                Err(io::Error::new(e.kind(), RecoveryError(why)))
            }
        };
    }
    // An existing file keeps its access list, on macOS when it has one.
    if private_replacement || (cfg!(windows) && new_permissions == NewFilePermissions::Private) || has_entries() {
        let _ = fs.remove(tmp);
        return Err(refused);
    }
    let Ok((mut from, mut to)) = File::open(tmp).and_then(|from| Ok((from, open_in_place(target)?))).and_then(|(from, to)| {
        lock_for_copy(&to)?;
        Ok((from, to))
    }) else {
        let _ = fs.remove(tmp);
        return Err(refused);
    };
    let old = old_path(tmp);
    let new = keep_new(fs, tmp, new_permissions, false, stays_private);
    if new == tmp {
        let why = format!("{refused}; cannot keep a recovery copy before overwriting the file; the new content is kept in {}", tmp.display());
        return Err(io::Error::new(refused.kind(), RecoveryError(why)));
    }
    if let Err(e) = sync_recovery_folder(fs, &new) {
        let why = format!("{refused}, and the folder of the new content cannot be flushed ({e}); the new content is kept in {}", new.display());
        return Err(io::Error::new(refused.kind(), RecoveryError(why)));
    }
    // The file at the name may not be the one that was there when the save started.
    if let Some(e) = before.and_then(|b| same_as_before(&to, b).err()) {
        #[allow(
            clippy::drop_non_drop,
            reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes both before the next step"
        )]
        drop((from, to));
        let why = format!("{refused}, and the file changed before it was overwritten ({e}); the new content is kept in {}", new.display());
        return Err(io::Error::new(refused.kind(), RecoveryError(why)));
    }
    // An existing entry can belong to another writer. Refuse an ungranted name without removing it.
    let check_portal = || check_portal_publication(fs, path, target);
    if let Err(e) = check_portal() {
        let why = format!("{e} (the new content is kept in {})", new.display());
        return Err(io::Error::new(e.kind(), RecoveryError(why)));
    }
    // An empty file has nothing to keep.
    let kept = to.metadata().map_or(true, |m| m.len() > 0);
    if kept && let Err(e) = keep_old(fs, &mut to, &old, NewFilePermissions::Private, stays_private) {
        #[allow(
            clippy::drop_non_drop,
            reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes both before the next step"
        )]
        drop((from, to));
        let why =
            format!("{refused}, and the file cannot be copied aside before it is overwritten ({e}); the new content is kept in {}", new.display());
        return Err(io::Error::new(refused.kind(), RecoveryError(why)));
    }
    // Check the access list and file name again before writing.
    let ready = if has_entries() {
        Err(io::Error::new(io::ErrorKind::PermissionDenied, "the file may have an access control list"))
    } else {
        still_at_name(target, &to)
    };
    if let Err(e) = ready {
        #[allow(
            clippy::drop_non_drop,
            reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes both before the next step"
        )]
        drop((from, to));
        if kept {
            let _ = fs.remove(&old);
        }
        let why = format!("{refused}, and the file changed before it was overwritten ({e}); the new content is kept in {}", new.display());
        return Err(io::Error::new(refused.kind(), RecoveryError(why)));
    }
    // A file put at the name during the copy did not get the new content: the recovery files stay.
    let copied = to
        .seek(SeekFrom::Start(0))
        .and_then(|_| to.set_len(0))
        .and_then(|()| io::copy(&mut from, &mut to))
        .and_then(|_| fs.sync(&to))
        .and_then(|()| still_at_name(target, &to))
        .and_then(|()| check_portal());
    #[allow(
        clippy::drop_non_drop,
        reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes both before the next step"
    )]
    drop((from, to));
    match copied {
        Ok(()) => {
            // Best effort: the file is saved, so neither copy is needed.
            let _ = fs.remove(tmp);
            let _ = fs.remove(&new);
            if kept {
                let _ = fs.remove(&old);
            }
            sync_written_dir(fs, dir, path, None, Ok(()))
        }
        Err(e) => {
            let was = if kept { format!(", the file as it was in {}", old.display()) } else { String::new() };
            let why = format!("{} (the new content is kept in {}{was})", cannot_save(&e, path), new.display());
            Err(io::Error::new(e.kind(), RecoveryError(why)))
        }
    }
}

/// `cannot save <path>: <e>`, except for a document portal refusal, whose message says so already.
fn cannot_save(e: &io::Error, path: &Path) -> String {
    if e.get_ref().is_some_and(|inner| inner.is::<portal::PortalNameError>()) {
        e.to_string()
    } else {
        format!("cannot save {}: {e}", path.display())
    }
}

/// `target` opened for reading and writing, when it is still the regular file at its name: not a
/// link put there since its path was resolved, and (Unix) the same file the name holds.
fn open_in_place(target: &Path) -> io::Result<File> {
    let to = OpenOptions::new().read(true).write(true).open(target)?;
    still_at_name(target, &to)?;
    Ok(to)
}

/// `Ok` when `to` is still the regular file at `target`'s name: not a link put there, and (Unix)
/// the same file the name holds (on Windows, the same volume serial number and file index), with
/// no other name.
fn still_at_name(target: &Path, to: &File) -> io::Result<()> {
    let at_name = std::fs::symlink_metadata(target)?;
    let opened = to.metadata()?;
    #[cfg(unix)]
    let same = {
        use std::os::unix::fs::MetadataExt;
        (at_name.dev(), at_name.ino()) == (opened.dev(), opened.ino())
    };
    #[cfg(windows)]
    let (same, links) = {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS: a link put at the name is
        // opened itself, not the file it points to. No access right is needed to read the identity.
        let name = OpenOptions::new().access_mode(0).custom_flags(0x0020_0000 | 0x0200_0000).open(target)?;
        let name = winapi_util::file::information(winapi_util::HandleRef::from_file(&name))?;
        let file = winapi_util::file::information(winapi_util::HandleRef::from_file(to))?;
        let id = |i: &winapi_util::file::Information| (i.volume_serial_number(), i.file_index());
        (same_file_id(id(&name), id(&file)), file.number_of_links())
    };
    #[cfg(not(any(unix, windows)))]
    let same = true;
    if !at_name.is_file() || !opened.is_file() || !same {
        return Err(io::Error::other("the file changed while it was opened"));
    }
    #[cfg(windows)]
    if links > 1 {
        return Err(io::Error::other("the file has more than one name"));
    }
    #[cfg(unix)]
    if std::os::unix::fs::MetadataExt::nlink(&opened) > 1 {
        return Err(io::Error::other("the file has more than one name"));
    }
    Ok(())
}

/// Whether two (volume serial number, file index) pairs name the same file: both parts must match,
/// since file indexes are numbered per volume.
#[cfg_attr(not(windows), allow(dead_code, reason = "used on Windows and by the tests"))]
fn same_file_id(at_name: (u64, u64), opened: (u64, u64)) -> bool {
    at_name == opened
}

/// What tells the open `file` from every other file: its device and inode, or on Windows its volume serial number and
/// file index. `None` when it can't be read.
fn id_of(file: &File) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        file_identity(file.metadata().ok().as_ref())
    }
    #[cfg(windows)]
    {
        let info = winapi_util::file::information(winapi_util::HandleRef::from_file(file)).ok()?;
        Some((info.volume_serial_number(), info.file_index()))
    }
    #[cfg(not(any(unix, windows)))]
    {
        file.metadata().ok().map(|_| (0, 0))
    }
}

/// [`id_of`] for the file or link at `path`. A link is not followed.
fn id_at(path: &Path) -> Option<(u64, u64)> {
    #[cfg(unix)]
    {
        file_identity(std::fs::symlink_metadata(path).ok().as_ref())
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // As in `still_at_name`: a link is opened itself, and no access right is needed.
        id_of(&OpenOptions::new().access_mode(0).custom_flags(0x0020_0000 | 0x0200_0000).open(path).ok()?)
    }
    #[cfg(not(any(unix, windows)))]
    {
        std::fs::symlink_metadata(path).ok().map(|_| (0, 0))
    }
}

/// `Ok` when `to` is the file that was at the destination's name when the save started (Unix).
/// Windows has no file identity to compare here.
fn same_as_before(to: &File, before: &std::fs::Metadata) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = to.metadata()?;
        if (opened.dev(), opened.ino()) != (before.dev(), before.ino()) {
            return Err(io::Error::other("another file took the name after the save started"));
        }
    }
    #[cfg(not(unix))]
    let _ = (to, before);
    Ok(())
}

/// `Ok` when `to`, a file this save created at `target`, is still the file at that name and still
/// empty.
fn still_empty(target: &Path, to: &File) -> io::Result<()> {
    still_at_name(target, to)?;
    if to.metadata()?.len() > 0 {
        return Err(io::Error::new(io::ErrorKind::AlreadyExists, "another program wrote the file first"));
    }
    Ok(())
}

/// Whether `e` says a path no longer reaches anything: nothing is at it, or a file is where one of
/// its folders was.
fn not_there(e: &io::Error) -> bool {
    matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// Where the new content staged at `new`, outside the destination's moved folder, is now, from
/// `lookup`, the result of looking `new` up. Only `NotFound` means it is gone: the stage's folder
/// was inside the moved folder, so the new content moved too.
fn staged_elsewhere(lookup: io::Result<()>, new: &Path) -> String {
    match lookup {
        Ok(()) => format!("the new content is kept in {}", new.display()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => format!("the new content is no longer at {}", new.display()),
        Err(e) => format!("its location could not be checked ({e}); the new content may still be in {}", new.display()),
    }
}

/// Flush the folder that holds the new content at `new` before the destination is written. A
/// folder whose volume cannot flush folders (`Unsupported`, `InvalidInput`) is not an error, as
/// before the destination is written without a copy aside; any other failure is.
fn sync_recovery_folder(fs: &dyn AtomicFs, new: &Path) -> io::Result<()> {
    match sync_parent(fs, new) {
        Err(e) if matches!(e.kind(), io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput) => Ok(()),
        other => other,
    }
}

/// Flush the folder that holds `file`, so its name survives a power loss.
fn sync_parent(fs: &dyn AtomicFs, file: &Path) -> io::Result<()> {
    match file.parent() {
        Some(folder) if !folder.as_os_str().is_empty() => fs.sync_dir(folder),
        _ => fs.sync_dir(Path::new(".")),
    }
}

/// Where the copy of the file as it was goes for the stage at `tmp`: beside it, with the extension
/// `old`. On Windows the copy goes in the system's temporary folder, which by default admits only
/// the user, also where the destination's volume keeps no access lists.
fn old_path(tmp: &Path) -> PathBuf {
    let old = tmp.with_extension("old");
    #[cfg(windows)]
    if let Some(name) = old.file_name() {
        return std::env::temp_dir().join(name);
    }
    old
}

/// Lock `to` for the copy, waiting up to about a second for another writer. A lock still held, a
/// volume without file locks (two copies could mix their bytes), or any other failure is an error.
fn lock_for_copy(to: &File) -> io::Result<()> {
    let mut delay = 10;
    for _ in 0..8 {
        match to.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::Error(e)) if e.kind() == io::ErrorKind::Unsupported => {
                return Err(io::Error::new(io::ErrorKind::Unsupported, "the volume cannot lock the file against other writers"));
            }
            Err(std::fs::TryLockError::Error(e)) => return Err(e),
            Err(std::fs::TryLockError::WouldBlock) => {
                sleep_ms(delay);
                delay = delay.saturating_mul(2).min(MAX_RETRY_DELAY_MS);
            }
        }
    }
    Err(io::Error::new(io::ErrorKind::WouldBlock, "another program is writing the file"))
}

/// Where the new content at `tmp` stays after a failed copy: `tmp` with the extension `new`, given
/// by a hard link or a flushed copy into a newly created file, whichever works first, so
/// [`sweep_temp_files`] does not remove it. Neither replaces a file that already has the name.
/// `tmp` itself when neither works.
///
/// On Windows, a copy uses the save's `permissions`. On Unix it starts private and takes the
/// stage's mode if `keep_stage_mode` is set. A hard link keeps the stage's permissions.
///
/// On macOS a new copy can keep the folder's access list if removing it fails during an ordinary save.
fn keep_new(fs: &dyn AtomicFs, tmp: &Path, permissions: NewFilePermissions, keep_stage_mode: bool, stays_private: bool) -> PathBuf {
    let new = tmp.with_extension("new");
    if fs.hard_link(tmp, &new).is_ok() {
        let _ = fs.remove(tmp);
        return new;
    }
    let creation = if cfg!(windows) { permissions } else { NewFilePermissions::Private };
    let copied = if keep_stage_mode {
        create_recovery(fs, &new, creation, stays_private).and_then(|to| fill_new(fs, tmp, to, &new, creation, false, None))
    } else {
        File::open(tmp).and_then(|mut from| keep_old(fs, &mut from, &new, creation, stays_private))
    };
    if copied.is_ok() {
        let _ = fs.remove(tmp);
        return new;
    }
    tmp.to_path_buf()
}

/// Copy `target` into a new file at `old` with the requested `permissions` and flush the file
/// and its folder. A folder that cannot be flushed (`Unsupported`, `InvalidInput`) is accepted,
/// as in [`sync_recovery_folder`]. An unfinished copy is removed. An existing file at `old` is
/// left as it is. See [`create_recovery`] for access lists on macOS.
fn keep_old(fs: &dyn AtomicFs, target: &mut File, old: &Path, permissions: NewFilePermissions, stays_private: bool) -> io::Result<()> {
    let mut to = create_recovery(fs, old, permissions, stays_private)?;
    let copied = io::copy(target, &mut to).and_then(|_| fs.sync(&to));
    #[allow(
        clippy::drop_non_drop,
        reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes it before the next step"
    )]
    drop(to);
    let copied = copied.and_then(|()| sync_recovery_folder(fs, old));
    if copied.is_err() {
        let _ = fs.remove(old);
    }
    copied
}

/// Create a recovery file. On macOS, replace a file created with `Private` with one without
/// the folder's access list. If replacement fails during an ordinary save, create the file
/// again with the list if the name is free.
fn create_recovery(fs: &dyn AtomicFs, path: &Path, permissions: NewFilePermissions, stays_private: bool) -> io::Result<File> {
    let file = fs.create_new(path, permissions)?;
    match without_folder_entries(path, file, permissions == NewFilePermissions::Private) {
        Err(e) if !stays_private && e.kind() != io::ErrorKind::AlreadyExists => fs.create_new(path, permissions),
        result => result,
    }
}

/// An error that names where the new content (and the file as it was) were kept after the file
/// could not be written whole. Its text and kind are the message and kind of the returned error.
#[derive(Debug)]
struct RecoveryError(String);

impl std::fmt::Display for RecoveryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for RecoveryError {}

/// An error the write callback returned. Its text and kind are the message and kind of the
/// returned error.
#[derive(Debug)]
struct CallbackError(String);

impl std::fmt::Display for CallbackError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CallbackError {}

/// An error writing the bytes of [`atomic_write`] or [`write_new`] into the stage: an error of the
/// save itself, not of a caller's callback.
#[derive(Debug)]
struct BytesError(io::Error);

impl std::fmt::Display for BytesError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for BytesError {}

/// Write `bytes` into the stage `f`, marking a failure as the save's own ([`BytesError`]).
fn write_bytes(f: &mut File, bytes: &[u8]) -> io::Result<()> {
    f.write_all(bytes).map_err(|e| io::Error::new(e.kind(), BytesError(e)))
}

/// Whether a failed save means the location cannot be written: the file, its folder or the
/// volume is read-only, or the system denied the write (`ReadOnlyFilesystem`, `PermissionDenied`).
/// An error that names where the new content was kept is never one, whatever its kind: the file
/// could be opened for writing, and the user needs the kept copies to recover it. Neither is an
/// error the write callback returned, which may come from something it reads, or a write whose
/// file is in place and only its folder flush failed ([`written_but_not_flushed`]). Nor is an
/// error that reports a Linux document portal entry under another name than the one requested, or
/// a name the portal did not report: the file was written, and the message tells how to proceed.
pub fn read_only_location(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::ReadOnlyFilesystem | io::ErrorKind::PermissionDenied)
        && !error
            .get_ref()
            .is_some_and(|e| e.is::<RecoveryError>() || e.is::<CallbackError>() || e.is::<NotFlushed>() || e.is::<portal::PortalNameError>())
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
///
/// The finished file appears at `path` at once. On a volume without hard links, an empty file is at
/// `path` just before that. A partial file can be seen there only where the volume also refuses to
/// rename the finished one over the empty one, so its content is copied.
pub fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    write_new_with(path, |f| write_bytes(f, bytes))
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
    create(fs, path, |f| write_bytes(f, bytes))
}

/// [`write_new_with`] with `check`, called before creating the temporary file and, after filling
/// and flushing it, right before creating the hard link. On volumes without hard links, `check`
/// is called again right before creating the destination, and `check` does not stop the rename or
/// the copy that follows. A check error removes any temporary file, leaves the destination
/// unchanged, and is returned unchanged. As in [`atomic_write_checked`], `check` gets the target
/// with its folder's links resolved, and removing the temporary file is best effort.
pub fn write_new_checked(path: &Path, write_fn: impl FnOnce(&mut File) -> io::Result<()>, check: impl Fn(&Path) -> io::Result<()>) -> io::Result<()> {
    create_with_options(&RealFs, path, NewFilePermissions::default(), write_fn, Some(&check))
}

/// Give the file `from` the name `to` on the same volume. An existing `to` is not replaced: it is an error of kind
/// [`io::ErrorKind::AlreadyExists`], and `from` stays. A symbolic link gets the new name itself.
///
/// The file gets the new name with a hard link, and then loses the old one. An old name that can't be removed stays as a
/// second name of the file. On a volume without hard links (FAT32, exFAT, some network shares), it is renamed in one step
/// that fails when `to` exists.
///
/// Where the volume refuses that rename too, as exFAT and FAT32 do on macOS, an empty private file is created at `to`, and
/// `from` is renamed over it. This is not one step: bytes that another program puts in the empty file right before the
/// rename are replaced, and a process that ends between the two leaves the empty file at `to` and `from` in place. If
/// that rename is refused as well, the empty file is removed and the call fails.
///
/// The old name and the empty file are checked right before they are removed, and one that holds another program's file
/// stays. The check and the removal are two steps, so a file put there between them is lost.
///
/// Nothing is copied or flushed. Fails with [`io::ErrorKind::CrossesDevices`] for a `to` on another volume.
///
/// ```no_run
/// # fn main() -> std::io::Result<()> {
/// craft_atomic::rename_new("draft.old".as_ref(), "draft.txt".as_ref())
/// # }
/// ```
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    rename_new_custom(&RealFs, from, to)
}

/// [`rename_new`] through a custom [`AtomicFs`].
pub fn rename_new_custom(fs: &dyn AtomicFs, from: &Path, to: &Path) -> io::Result<()> {
    let final_answer = |e: &io::Error| e.kind() == io::ErrorKind::AlreadyExists || is_cross_device(e);
    let meta = std::fs::symlink_metadata(from)?;
    let source = id_at(from);
    match fs.hard_link(from, to) {
        Ok(()) => {
            // Another file can have the old name by now.
            if source.is_some() && id_at(from) == source {
                let _ = fs.remove(from);
            }
            Ok(())
        }
        Err(e) if final_answer(&e) => Err(e),
        Err(_) => match fs.rename_exclusive(from, to) {
            Err(e) if !final_answer(&e) && meta.is_file() => {
                let dir = to.parent().filter(|dir| !dir.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."));
                place_new(fs, from, dir, to, NewFilePermissions::Private, None, true)
            }
            renamed => renamed,
        },
    }
}

/// The create path behind every `write_new*` function: stage the content beside the target,
/// then give it the target's name with a hard link, which fails rather than replace a file that
/// appeared in the meantime. Volumes without hard links go through [`place_new`].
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
    create_at(fs, path, resolve_links(path)?, new_permissions, fill, check)
}

/// [`create_with_options`] at `target`, the file that `path` leads to. A link at `target` is not followed.
fn create_at(
    fs: &dyn AtomicFs,
    path: &Path,
    target: PathBuf,
    new_permissions: NewFilePermissions,
    fill: impl FnOnce(&mut File) -> io::Result<()>,
    check: Option<Check<'_>>,
) -> io::Result<()> {
    let (dir, name) = split(&target, path)?;
    let (dir, target, identity) = checked_target(check, dir, target, path)?;
    let pin = pin_folder(check, &dir)?;
    run_check(check, &dir, &target, identity)?;
    if std::fs::symlink_metadata(&target).is_ok() {
        return Err(write_error(io::Error::from(io::ErrorKind::AlreadyExists), path, &dir, true));
    }

    let options = WriteOptions::default().with_new_file_permissions(new_permissions);
    let (tmp, _) = stage(fs, (&dir, identity), &name, path, None, options, fill)?;
    if let Err(e) = run_check(check, &dir, &target, identity) {
        remove_stage(fs, &dir, &tmp, identity);
        return Err(e);
    }

    // Where hard links fail, `place_new` creates the file: checked again right before it.
    let mut refused = None;
    let placed = match fs.hard_link(&tmp.path, &target) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => match run_check(check, &dir, &target, identity) {
            Ok(()) => place_new(fs, &tmp.path, &dir, &target, new_permissions, identity, false),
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

    let publication = check_portal_publication(fs, path, &target);
    // As in `replace_with_options`, a checked write reports the file it wrote.
    let written_path = if check.is_some() { &target } else { path };
    sync_written_dir(fs, &dir, written_path, pin.as_ref().map(|p| (p, identity)), publication)
}

/// Give the flushed `tmp` the name `target`, which must not exist yet, where hard links fail. An
/// empty file created at `target` holds the name, then `tmp` is renamed over it. A reader sees that
/// empty file or the whole content. A file another writer gives the name first, or bytes it has put
/// in the empty file by the last check before the rename, are left alone with `AlreadyExists`. The
/// check and the rename are two steps: exFAT and FAT volumes on macOS refuse a rename that replaces
/// nothing, as they refuse hard links.
///
/// Where the rename is refused too, `tmp` is copied into the empty file and flushed. A partly
/// written `target` is removed as [`remove_stage`] removes a stage, so a file at `target` in a
/// replacement of `dir` stays. With `rename_only`, nothing is copied: the empty file is removed and
/// the error of the rename returned.
fn place_new(
    fs: &dyn AtomicFs,
    tmp: &Path,
    dir: &Path,
    target: &Path,
    permissions: NewFilePermissions,
    folder: Option<FolderIdentity>,
    rename_only: bool,
) -> io::Result<()> {
    let create_empty = || {
        let to = fs.create_new(target, permissions)?;
        without_folder_entries(target, to, permissions == NewFilePermissions::Private)
    };
    let to = create_empty()?;
    #[cfg(windows)]
    let empty = to.metadata();
    let created = id_of(&to);
    let someone_elses = || {
        let other_file = id_at(target).is_some_and(|held| created.is_some_and(|ours| ours != held));
        other_file || std::fs::symlink_metadata(target).is_ok_and(|held| !held.is_file() || held.len() > 0)
    };
    // Windows can refuse to rename over an open file.
    #[cfg(windows)]
    drop(to);
    let mut taken = false;
    let renamed = retry_rename(RenameRetry::platform(), || {
        taken = someone_elses();
        if taken { Err(io::Error::from(io::ErrorKind::AlreadyExists)) } else { fs.rename(tmp, target) }
    });
    if taken || renamed.is_ok() {
        // The staging file's name can have marked it hidden.
        #[cfg(windows)]
        if renamed.is_ok()
            && let Ok(empty) = &empty
        {
            restore_kept_attributes(target, empty);
        }
        return renamed;
    }
    if rename_only {
        if !someone_elses() {
            let _ = fs.remove(target);
        }
        return renamed;
    }
    #[cfg(windows)]
    let to = if someone_elses() { Err(io::Error::from(io::ErrorKind::AlreadyExists)) } else { reopen_empty(target, permissions) };
    // Another program can fill or replace the empty file.
    #[cfg(not(windows))]
    let to = still_empty(target, &to).map(|()| to);
    let to = match to {
        // A refused rename can remove the empty file. Both files are gone when the folder moved: the
        // file is not created in a replacement of it.
        Err(e) if e.kind() == io::ErrorKind::NotFound && tmp.exists() && folder_still_here(dir, folder) => create_empty()?,
        to => to?,
    };
    fill_new(fs, tmp, to, target, permissions, false, Some((dir, folder)))
}

/// The empty file [`place_new`] created at `target`, opened again to copy into it, with the retries
/// of a rename. As in [`write_over`], it stays when it cannot be opened: another program can have it
/// open to fill it. A private file is checked again, since another file can have its name by now.
#[cfg(windows)]
fn reopen_empty(target: &Path, permissions: NewFilePermissions) -> io::Result<File> {
    let mut to = None;
    retry_rename(RenameRetry::platform(), || {
        to = Some(OpenOptions::new().read(true).write(true).open(target)?);
        Ok(())
    })
    .map_err(|e| io::Error::new(e.kind(), format!("{e} (the file created at {} stays as it is)", target.display())))?;
    let to = to.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
    if permissions == NewFilePermissions::Private {
        craft_owner_only::check_private_where_kept(&to)?;
    }
    still_empty(target, &to)?;
    Ok(to)
}

/// The copy of [`place_new`], and of [`write_over`] for a missing destination: copy `tmp` into
/// `to`, the empty file at `target`, and flush it. A partly written `target` is removed; with
/// `guard` (the folder holding `target` and its identity from [`checked_target`]) only as
/// [`remove_stage`] removes a stage.
///
/// With `shared` or `guard`, other programs may give `target`'s name to another file meanwhile:
/// after the flush `to` must still be the file at that name, and a failed `target` is removed only
/// while it still is. Another file at the name is left as it is.
fn fill_new(
    fs: &dyn AtomicFs,
    tmp: &Path,
    mut to: File,
    target: &Path,
    permissions: NewFilePermissions,
    shared: bool,
    guard: Option<(&Path, Option<FolderIdentity>)>,
) -> io::Result<()> {
    #[cfg(not(unix))]
    let _ = permissions;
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
    let named = shared || guard.is_some();
    let copied = copied.and_then(|()| if named { still_at_name(target, &to) } else { Ok(()) });
    // A failed copy is checked again just before it is removed; a successful one is not.
    let ours = copied.is_ok() || !named || still_at_name(target, &to).is_ok();
    // With `shared`, a failed `target` is removed while `to` is still open: `to` holds the lock
    // other writers take before they copy, so none of them can fill the file before it is removed.
    // Without it there is no lock, and `to` is closed first.
    let left_partly_written = copied.is_err() && shared && ours && fs.remove(target).is_err();
    #[allow(
        clippy::drop_non_drop,
        reason = "File has no drop glue on wasm32-unknown-unknown; on other targets the drop closes it before the next step"
    )]
    drop(to);
    match copied {
        Err(e) if !ours => Err(io::Error::new(e.kind(), format!("{e}; another file now has the name and is left as it is"))),
        // Some file systems refuse to remove an open file.
        Err(e) if left_partly_written => Err(io::Error::new(e.kind(), format!("{e}; the partly written file stays at {}", target.display()))),
        Err(e) => {
            // A shared `target` was removed above, while `to` still held the lock.
            match guard {
                Some((dir, folder)) => remove_stage(fs, dir, &created, folder),
                None if !shared => {
                    let _ = fs.remove(target);
                }
                None => {}
            }
            Err(e)
        }
        Ok(()) => Ok(()),
    }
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
    // one look more than the links allowed: the last one finds the file
    for _ in 0..=MAX_LINKS {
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

/// The file a write to `path` replaces, for a caller that stages a file itself: `path`, or the file
/// at the end of the chain of symbolic links that starts there, so renaming over it keeps the link.
/// A link to nothing is an error: the write would land wherever it points, in the empty mount point
/// of a drive that isn't plugged in, for one. So is a link whose target can't be looked up.
pub fn follow_links(path: &Path) -> io::Result<PathBuf> {
    let target = resolve_links(path)?;
    if target.as_path() != path
        && let Err(e) = std::fs::symlink_metadata(&target)
    {
        let why = if e.kind() == io::ErrorKind::NotFound {
            format!("the symbolic link points to {}, which doesn't exist", target.display())
        } else {
            format!("cannot follow the symbolic link to {}: {e}", target.display())
        };
        return Err(io::Error::new(e.kind(), why));
    }
    Ok(target)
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

/// The error of a write callback: its kind, and a message that does not blame the folder, since
/// the callback may have failed on something else (an input file it reads).
fn fill_error(e: io::Error, path: &Path, existed: bool) -> io::Error {
    let msg = format!("cannot save {}: {e}{}", path.display(), unchanged(existed));
    io::Error::new(e.kind(), CallbackError(msg))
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
mod lock;
mod portal;

pub use lock::{WriteLock, is_named_by, is_only_name, open_existing_lock_file, open_lock_file, open_lock_file_with};

#[cfg(test)]
mod tests;

#[cfg(test)]
extern crate self as craft_atomic;

#[cfg(test)]
#[path = "../tests/main.rs"]
mod integration;
