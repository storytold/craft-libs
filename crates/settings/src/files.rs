//! [`SettingsFiles`]: the file access a [`SettingsStore`](crate::SettingsStore) goes through, so an
//! app can route its settings elsewhere (PhotoCraft's `Services` file closures, browser storage).

mod items;
mod local_storage;

pub use items::Items;
#[cfg(target_arch = "wasm32")]
pub use items::LocalStorage;
pub use local_storage::LocalStorageFiles;

use std::any::Any;
use std::io;
use std::path::{Path, PathBuf};

/// A stored item as bytes. One over `cap` bytes is an `ErrorKind::FileTooLarge` error, not an absent item, so the
/// store goes read-only instead of starting on defaults and saving over it.
fn item_bytes(text: Option<String>, cap: usize) -> io::Result<Option<Vec<u8>>> {
    match text {
        Some(text) if text.len() > cap => Err(io::Error::new(
            io::ErrorKind::FileTooLarge,
            format!("the stored item is {} bytes, over the {cap} byte limit for browser settings", text.len()),
        )),
        text => Ok(text.map(String::into_bytes)),
    }
}

/// How the store reads and writes its files. [`DiskFiles`] is the file system, the default; an
/// app plugs in its own through [`OpenOptions::files`](crate::OpenOptions::files).
///
/// Every method is called on the thread that ticks the store. The store keeps its rules (backup
/// before overwrite, a damaged file moved aside, owner-only permissions) and asks this trait only
/// for the operations.
pub trait SettingsFiles: Send + Sync {
    /// Reads raw bytes, preserving missing paths and I/O failures.
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>>;

    /// The file's text; `Ok(None)` when it doesn't exist and `InvalidData` for invalid UTF-8.
    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        self.read_bytes(path)?.map(|bytes| String::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))).transpose()
    }
    /// Replaces the file atomically; a new file is owner-only.
    fn write(&self, path: &Path, text: &str) -> io::Result<()>;
    /// Renames a damaged file aside and returns the new path
    /// ([`move_aside`](crate::recovery::move_aside)'s naming).
    fn move_aside(&self, path: &Path) -> io::Result<PathBuf>;
    /// Replaces the damaged file at `path` by `text` and returns the path of a copy of the damaged file, named as
    /// [`move_aside`](Self::move_aside) names it. The files of this crate keep the damaged file at `path` until the
    /// new one takes its place, also when the write fails, so the next start still finds it and reads the backup. The
    /// default moves the file aside and then writes, so a write that fails leaves no file at `path`.
    fn replace_damaged(&self, path: &Path, text: &str) -> io::Result<PathBuf> {
        let moved = self.move_aside(path)?;
        self.write(path, text)?;
        Ok(moved)
    }
    /// Writes the backup beside `path` ([`write_backup`](crate::recovery::write_backup)'s rules).
    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()>;
    /// Makes sure the folder exists before the store checks it. Files that have no folders
    /// (browser storage) keep the default, which does nothing.
    fn create_dir(&self, dir: &Path) -> io::Result<()> {
        let _ = dir;
        Ok(())
    }
    /// Whether `dir` accepts a new file.
    fn check_writable(&self, dir: &Path) -> io::Result<()>;
    /// Takes a `.lock` file beside the settings file at `path`, held from the disk check to the write; dropping the
    /// box releases it. Files with nothing to lock keep the default, which holds none.
    fn lock(&self, path: &Path) -> Option<Box<dyn Any + Send>> {
        let _ = path;
        None
    }
}

/// The file system, through `craft-atomic` and [`recovery`](crate::recovery): what the store does
/// today, unchanged.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug, Default)]
pub struct DiskFiles;

#[cfg(not(target_arch = "wasm32"))]
impl SettingsFiles for DiskFiles {
    /// A file larger than [`MAX_CONFIG_BYTES`](crate::store::MAX_CONFIG_BYTES) fails with
    /// `ErrorKind::FileTooLarge` without being read into memory.
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        use std::io::Read as _;
        let file = match open_disk_file(std::fs::OpenOptions::new().read(true), path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e),
        };
        let limit = crate::store::MAX_CONFIG_BYTES;
        if file.metadata()?.len() > limit {
            return Err(crate::store::too_large());
        }
        // The file can grow after the check, so the read is capped too.
        let mut bytes = Vec::new();
        file.take(limit + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(crate::store::too_large());
        }
        Ok(Some(bytes))
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        write_private(path, text.as_bytes())
    }

    fn create_dir(&self, dir: &Path) -> io::Result<()> {
        std::fs::create_dir_all(dir)
    }

    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        crate::recovery::move_aside(path)
    }

    fn replace_damaged(&self, path: &Path, text: &str) -> io::Result<PathBuf> {
        let damaged = self.read_bytes(path)?.ok_or(io::ErrorKind::NotFound)?;
        let copy = crate::recovery::aside_path(path)?;
        write_private(&copy, &damaged)?;
        if let Err(e) = self.write(path, text) {
            // The damaged file is still in place, and each try makes a copy.
            if let Err(left) = std::fs::remove_file(&copy) {
                log::warn!("settings: a copy of the damaged file stays after a failed save: {left}");
            }
            return Err(e);
        }
        Ok(copy)
    }

    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        crate::recovery::write_backup(path, text)
    }

    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        crate::recovery::check_writable(dir)
    }

    /// An advisory lock on `.<file>.lock` beside `path`, so two processes saving at once (logging out closes every
    /// window together) take turns at checking, merging and replacing the file instead of one losing the other's
    /// changes. `None` (save unlocked) when the lock file cannot be opened or is not free within `LOCK_WAIT`.
    fn lock(&self, path: &Path) -> Option<Box<dyn Any + Send>> {
        let name = path.file_name().map_or_else(|| "config.toml".into(), |n| n.to_string_lossy().into_owned());
        let lock = path.with_file_name(format!(".{name}.lock"));
        let file = match craft_atomic::open_lock_file(&lock) {
            Ok(file) => file,
            Err(e) => {
                log::warn!("settings: cannot open {}, saving without it: {e}", lock.display());
                return None;
            }
        };
        let start = std::time::Instant::now();
        loop {
            match file.try_lock() {
                Ok(()) => return Some(Box::new(file)),
                Err(std::fs::TryLockError::WouldBlock) if start.elapsed() < LOCK_WAIT => std::thread::sleep(LOCK_POLL),
                Err(e) => {
                    log::warn!("settings: {} is held, saving without it: {e}", lock.display());
                    return None;
                }
            }
        }
    }
}

/// Writes `bytes` to `path` atomically; a new file is owner-only.
#[cfg(not(target_arch = "wasm32"))]
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let options = craft_atomic::WriteOptions::default().with_new_file_permissions(craft_atomic::NewFilePermissions::Private);
    let written = options.atomic_write_with(path, |file| {
        restrict_permissions(file)?;
        file.write_all(bytes)
    });
    // The new settings are in place, so the store's baseline follows them.
    match written {
        Err(e) if craft_atomic::written_but_not_flushed(&e) => Ok(()),
        written => written,
    }
}

/// Check the opened file. A path check alone can miss a pipe put in place before the open.
#[cfg(not(target_arch = "wasm32"))]
fn open_disk_file(options: &mut std::fs::OpenOptions, path: &Path) -> io::Result<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(rustix::fs::OFlags::NONBLOCK.bits() as i32);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "settings path is not a regular file"));
    }
    Ok(file)
}

/// How long a save waits for another process's save to finish before going ahead anyway: a save takes
/// milliseconds, and a process stuck holding the lock must not stop this one from saving.
#[cfg(not(target_arch = "wasm32"))]
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// How often a waiting save tries the lock again.
#[cfg(not(target_arch = "wasm32"))]
const LOCK_POLL: std::time::Duration = std::time::Duration::from_millis(10);

/// New files are owner-only; on a replace `craft-atomic` keeps the existing file's mode.
#[cfg(all(unix, not(target_arch = "wasm32")))]
fn restrict_permissions(file: &std::fs::File) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(std::fs::Permissions::from_mode(0o600))
}

#[cfg(all(not(unix), not(target_arch = "wasm32")))]
fn restrict_permissions(_file: &std::fs::File) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn item_over_the_cap_is_too_large_not_absent() {
        assert_eq!(item_bytes(None, 4).unwrap(), None);
        assert_eq!(item_bytes(Some("abcd".into()), 4).unwrap().as_deref(), Some(&b"abcd"[..]));
        let err = item_bytes(Some("abcde".into()), 4).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::FileTooLarge);
    }
}
