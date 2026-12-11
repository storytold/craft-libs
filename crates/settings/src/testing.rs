//! Test helpers for crates that open a [`SettingsStore`](crate::SettingsStore) or keep data in browser storage: an
//! in-memory [`SettingsFiles`], in-memory browser [`Items`] and the store's retry schedule.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};

use crate::files::{Items, SettingsFiles};
pub use crate::store::retry_delay;

/// Settings files held in memory, for tests that open the store with
/// [`OpenOptions::files`](crate::OpenOptions::files). [`fail_writes`](Self::fail_writes) makes every write
/// fail until it is switched off, for the save-failure and retry cases.
#[derive(Debug, Default)]
pub struct MemoryFiles {
    files: Mutex<BTreeMap<PathBuf, Vec<u8>>>,
    fail_writes: AtomicBool,
}

impl MemoryFiles {
    /// Supplies raw bytes, including invalid UTF-8, for legacy import trials.
    pub fn put_bytes(&self, path: impl Into<PathBuf>, bytes: impl Into<Vec<u8>>) {
        self.files().insert(path.into(), bytes.into());
    }

    /// No files, writes succeed.
    pub fn new() -> Self {
        Self::default()
    }

    /// The text at `path`; `None` when absent or supplied raw bytes are not UTF-8.
    pub fn text(&self, path: &Path) -> Option<String> {
        self.files().get(path).and_then(|bytes| String::from_utf8(bytes.clone()).ok())
    }

    /// While `fail` is on, every write and backup fails with an I/O error and keeps the old text.
    pub fn fail_writes(&self, fail: bool) {
        self.fail_writes.store(fail, Ordering::SeqCst);
    }

    /// A test that panicked while holding the lock leaves the map usable for the next one.
    fn files(&self) -> MutexGuard<'_, BTreeMap<PathBuf, Vec<u8>>> {
        self.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn check_write(&self) -> io::Result<()> {
        if self.fail_writes.load(Ordering::SeqCst) {
            return Err(io::Error::other("writes are failing (MemoryFiles::fail_writes)"));
        }
        Ok(())
    }
}

impl SettingsFiles for MemoryFiles {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        Ok(self.files().get(path).cloned())
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        self.check_write()?;
        self.files().insert(path.to_path_buf(), text.as_bytes().to_vec());
        Ok(())
    }

    /// Renames to `<stem>.broken-<n>.<ext>`, the first `n` not taken; the disk version's
    /// timestamp is left out so tests can name the result.
    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        self.check_write()?;
        let mut files = self.files();
        let Some(text) = files.remove(path) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "nothing to move aside"));
        };
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("config");
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("toml");
        let target = (0u32..)
            .map(|n| path.with_file_name(format!("{stem}.broken-{n}.{ext}")))
            .find(|candidate| !files.contains_key(candidate))
            .unwrap_or_else(|| path.with_file_name(format!("{stem}.broken.{ext}")));
        files.insert(target.clone(), text);
        Ok(target)
    }

    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        self.check_write()?;
        self.files().insert(crate::recovery::backup_path(path), text.as_bytes().to_vec());
        Ok(())
    }

    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        let _ = dir;
        Ok(())
    }
}

/// Browser storage [`Items`] held in memory. Clones share the items, so two clones stand for two tabs of one site.
/// [`with_quota`](Self::with_quota) stands for the browser's limit: a write that would take the keys and values over
/// it fails with `QuotaExceeded`, as localStorage's does.
#[derive(Clone, Debug, Default)]
pub struct MemoryItems {
    items: std::sync::Arc<Mutex<BTreeMap<String, String>>>,
    quota: Option<usize>,
}

impl MemoryItems {
    /// No items and no quota.
    pub fn new() -> Self {
        Self::default()
    }

    /// No items; writes fail past `quota` bytes of keys and values.
    pub fn with_quota(quota: usize) -> Self {
        Self { quota: Some(quota), ..Self::default() }
    }

    /// Every item, by key.
    pub fn all(&self) -> BTreeMap<String, String> {
        self.items().clone()
    }

    fn items(&self) -> MutexGuard<'_, BTreeMap<String, String>> {
        self.items.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

impl Items for MemoryItems {
    fn get(&self, key: &str) -> io::Result<Option<String>> {
        Ok(self.items().get(key).cloned())
    }

    fn set(&self, key: &str, value: &str) -> io::Result<()> {
        let mut items = self.items();
        if let Some(quota) = self.quota {
            let others: usize = items.iter().filter(|(k, _)| *k != key).map(|(k, v)| k.len() + v.len()).sum();
            if others + key.len() + value.len() > quota {
                return Err(io::Error::new(io::ErrorKind::QuotaExceeded, "the browser's storage for this site is full"));
            }
        }
        items.insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn remove(&self, key: &str) -> io::Result<()> {
        self.items().remove(key);
        Ok(())
    }

    fn keys(&self, prefix: &str) -> io::Result<Vec<String>> {
        Ok(self.items().keys().filter(|k| k.starts_with(prefix)).cloned().collect())
    }
}
