//! Browser settings storage: [`LocalStorageFiles`] and [`LocalStorageSections`].

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_host::SectionStore;

use super::{Items, SettingsFiles};
use crate::document;
use toml_edit::DocumentMut;

/// How many names to try when keeping a damaged file or section.
const MAX_ASIDE: u32 = 1000;

/// Settings files kept as browser storage [`Items`] under a byte cap. A stored value over the cap reads as absent,
/// so the store uses defaults, and is not reported as damaged. The backup is keyed by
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
    /// The page's localStorage, ignoring a stored value over `cap` bytes and refusing to write one.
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
        let text = self.items.get(&key(path))?;
        // An oversized item is ignored rather than reported as damaged: the next save replaces it.
        Ok(text.filter(|text| text.len() <= self.cap).map(String::into_bytes))
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        self.put(&key(path), text)
    }

    /// Copies the item to `<stem>.aside-<n>.<ext>` and removes it. A counter stands in for the native rule's
    /// timestamp, which the browser's `SystemTime` cannot give.
    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        let from = key(path);
        let Some(text) = self.items.get(&from)? else {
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
            self.items.remove(&from)?;
            return Ok(target);
        }
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many damaged copies"))
    }

    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        self.put(&key(&crate::recovery::backup_path(path)), text)
    }

    /// Whether the items answer at all: the browser may block its storage.
    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        self.items.get(&key(dir)).map(|_| ())
    }
}

/// A [`SectionStore`] over browser storage. Give each app its own prefix: each section is a TOML
/// document under `<prefix>:section:<key>`. Reads ask storage each time, but the browser may not
/// show another tab's write during a synchronous edit. Checking and setting are separate calls.
/// Unparseable text reads as absent and is copied to `<prefix>:aside-<n>:<key>` before replacement.
/// If the copy fails the original stays in place. There is no lock between tabs.
#[derive(Clone)]
pub struct LocalStorageSections {
    items: Arc<dyn Items>,
    prefix: String,
}

impl LocalStorageSections {
    /// Sections in the page's localStorage.
    #[cfg(target_arch = "wasm32")]
    pub fn new(prefix: &str) -> Self {
        Self::over(Arc::new(super::LocalStorage), prefix)
    }

    /// Sections over the browser's items or in-memory items in tests.
    pub fn over(items: Arc<dyn Items>, prefix: &str) -> Self {
        Self { items, prefix: prefix.to_owned() }
    }

    fn item(&self, key: &str) -> String {
        format!("{}:section:{key}", self.prefix)
    }

    fn decode(text: &str) -> io::Result<Option<(DocumentMut, toml::Table)>> {
        // Malformed text is backed up on replacement. A valid table that would lose keys is not missing.
        let Ok(doc) = document::parse(text) else { return Ok(None) };
        let section = toml::from_str(text).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        document::check_section(doc.as_table(), &section)?;
        Ok(Some((doc, section)))
    }

    fn write_if(&self, key: &str, table: toml::Table, accept: impl FnOnce(Option<&toml::Table>) -> bool) -> io::Result<bool> {
        let fresh = toml_edit::ser::to_document(&table).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
        let item = self.item(key);
        let old = self.items.get(&item)?;
        let mut current = old.as_deref().map(Self::decode).transpose()?.flatten();
        if !accept(current.as_ref().map(|(_, section)| section)) {
            return Ok(false);
        }
        let text = if let Some((doc, _)) = &mut current {
            document::edit_section(doc.as_table_mut(), fresh.as_table(), &table);
            document::render(doc)
        } else {
            document::render(&fresh)
        };
        let Some((parsed, _)) = Self::decode(&text)? else {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "cannot read the new settings section"));
        };
        document::check_section(parsed.as_table(), &table)?;
        if let (Some(old), None) = (old, current) {
            self.keep_damaged(key, &old)?;
        }
        self.items.set(&item, &text)?;
        Ok(true)
    }

    fn keep_damaged(&self, key: &str, text: &str) -> io::Result<()> {
        for n in 1..=MAX_ASIDE {
            let backup = format!("{}:aside-{n}:{key}", self.prefix);
            match self.items.get(&backup)? {
                None => return self.items.set(&backup, text),
                // A previous attempt may have saved the copy but not the replacement.
                Some(saved) if saved == text => return Ok(()),
                Some(_) => continue,
            }
        }
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many damaged copies"))
    }
}

impl SectionStore for LocalStorageSections {
    fn read(&self, key: &str) -> Option<toml::Table> {
        self.try_read(key).unwrap_or_else(|e| {
            log::warn!("settings: cannot read section {key}: {e}");
            None
        })
    }

    fn write(&self, key: &str, table: toml::Table) {
        if let Err(e) = self.try_write(key, table) {
            log::warn!("settings: cannot write section {key}: {e}");
        }
    }

    fn try_read(&self, key: &str) -> io::Result<Option<toml::Table>> {
        let Some(text) = self.items.get(&self.item(key))? else { return Ok(None) };
        Ok(Self::decode(&text)?.map(|(_, section)| section))
    }

    fn try_write(&self, key: &str, table: toml::Table) -> io::Result<()> {
        self.write_if(key, table, |_| true).map(|_| ())
    }

    fn try_write_if_unchanged(&self, key: &str, expected: Option<&toml::Table>, table: toml::Table) -> io::Result<bool> {
        self.write_if(key, table, |current| craft_host::same_section(current, expected))
    }
}
