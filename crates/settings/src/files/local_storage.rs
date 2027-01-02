//! Browser settings storage: [`LocalStorageFiles`].

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{Items, SettingsFiles};

/// How many `.aside-<n>` names `move_aside` tries before giving up.
const MAX_ASIDE: u32 = 1000;

/// Settings files kept as browser storage [`Items`] under a byte cap. A stored value over the cap fails to read with
/// `ErrorKind::FileTooLarge`. For `config.toml` the store then goes read-only and leaves it untouched; for a legacy
/// item the error goes to its parser, and if nothing imports the store stays writable. The backup is keyed by
/// [`backup_path`](crate::recovery::backup_path).
///
/// Each file is one item keyed by the path's text, so [`Location::Dir`](crate::Location::Dir) names the key prefix.
#[derive(Clone)]
pub struct LocalStorageFiles {
    cap: usize,
    items: Arc<dyn Items>,
}

impl std::fmt::Debug for LocalStorageFiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LocalStorageFiles").field("cap", &self.cap).finish_non_exhaustive()
    }
}

impl LocalStorageFiles {
    /// The page's localStorage, refusing to read or write a value over `cap` bytes.
    #[cfg(target_arch = "wasm32")]
    pub fn new(cap: usize) -> Self {
        Self::over(Arc::new(super::LocalStorage), cap)
    }

    /// `items` under a cap of `cap` bytes: the browser's storage, or an in-memory one in tests.
    pub fn over(items: Arc<dyn Items>, cap: usize) -> Self {
        Self { cap, items }
    }

    /// Writes `text` under `key` when it fits the cap; over it, the old item stays and the write fails.
    fn put(&self, key: &str, text: &str) -> io::Result<()> {
        if text.len() > self.cap {
            return Err(io::Error::new(
                io::ErrorKind::FileTooLarge,
                format!("{} bytes is over the {} byte limit for browser settings", text.len(), self.cap),
            ));
        }
        self.items.set(key, text)
    }
}

/// The item key of `path`.
fn key(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

impl SettingsFiles for LocalStorageFiles {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        // An oversized item is an error, not an absent item.
        super::item_bytes(self.items.get(&key(path))?, self.cap)
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        self.put(&key(path), text)
    }

    /// Copies the item to `<stem>.aside-<n>.<ext>` and removes it. A counter stands in for the native rule's
    /// timestamp, which the browser's `SystemTime` cannot give.
    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        let copy = self.copy_aside(path)?;
        self.items.remove(&key(path))?;
        Ok(copy)
    }

    fn replace_damaged(&self, path: &Path, text: &str) -> io::Result<PathBuf> {
        let copy = self.copy_aside(path)?;
        if let Err(e) = self.write(path, text) {
            // The damaged item is still in place, and each try makes a copy.
            if let Err(left) = self.items.remove(&key(&copy)) {
                log::warn!("settings: a copy of the damaged item stays after a failed save: {left}");
            }
            return Err(e);
        }
        Ok(copy)
    }

    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        self.put(&key(&crate::recovery::backup_path(path)), text)
    }

    /// Whether the items answer at all: the browser may block its storage.
    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        self.items.get(&key(dir)).map(|_| ())
    }
}

impl LocalStorageFiles {
    /// Copies the item of `path` to the first free `<stem>.aside-<n>.<ext>` and returns that path.
    fn copy_aside(&self, path: &Path) -> io::Result<PathBuf> {
        let Some(text) = self.items.get(&key(path))? else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "nothing to move aside"));
        };
        let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("config");
        let ext = path.extension().and_then(|s| s.to_str()).unwrap_or("toml");
        for n in 1..=MAX_ASIDE {
            let target = path.with_file_name(format!("{stem}.aside-{n}.{ext}"));
            if self.items.get(&key(&target))?.is_some() {
                continue;
            }
            // The damaged text is kept whole even over the cap: it is the user's to recover.
            self.items.set(&key(&target), &text)?;
            return Ok(target);
        }
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many damaged copies"))
    }
}
