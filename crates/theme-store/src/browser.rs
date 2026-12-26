//! The suite in browser storage: one item per file, keyed by its path in the desktop folder under `ArtCraft/themes/`.
//!
//! The web has no synchronous lock across tabs. Each store operation runs from start to end inside one JS task, so
//! nothing else in the page comes between its read and its write, and each write checks the item once more just
//! before it, as the disk backend does where the file system has no locks.

use std::{collections::BTreeMap, io, path::PathBuf, sync::Arc};

use craft_settings::Items;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::{JsCast, closure::Closure};
#[cfg(target_arch = "wasm32")]
use web_sys::StorageEvent;

use crate::{
    BROWSER_BUDGET,
    backend::{FileKind, FileStamp, LibraryFile, WriteError},
};

/// The key prefix of every suite item: the suite folder's name on the desktop.
pub(crate) const PREFIX: &str = "ArtCraft/themes/";

/// How many `selection.broken-<n>.json` names a move aside tries.
const MAX_BROKEN: u32 = 1000;

pub(crate) struct Browser {
    items: Arc<dyn Items>,
    /// Files a delete in progress has set aside, held here rather than copied, so a delete never needs room for a
    /// second copy. A delete runs inside one JS task, so no other tab sees the gap.
    hidden: BTreeMap<String, String>,
}

fn selection_key() -> String {
    format!("{PREFIX}selection.json")
}

fn file_key(kind: FileKind, stem: &str) -> String {
    format!("{PREFIX}{}/{stem}.json", kind.folder())
}

/// FNV-1a, 64 bits: fixed across builds, since drafts keep the stamps of the files they were loaded from.
fn fnv1a64(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// The stamp of an item's text: its length and a hash of it, so another tab's write changes it and the same text
/// read twice gives the same stamp.
fn stamp_of(bytes: &[u8]) -> FileStamp {
    FileStamp { len: bytes.len() as u64, modified_nanos: None, identity: fnv1a64(bytes) }
}

fn capped(text: String, cap: usize) -> Vec<u8> {
    let mut bytes = text.into_bytes();
    bytes.truncate(cap.saturating_add(1));
    bytes
}

fn text(bytes: &[u8]) -> io::Result<&str> {
    std::str::from_utf8(bytes).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))
}

fn megabytes(bytes: usize) -> f64 {
    bytes as f64 / 1_000_000.0
}

impl Browser {
    pub fn new(items: Arc<dyn Items>) -> Self {
        Browser { items, hidden: BTreeMap::new() }
    }

    fn read(&self, key: &str, cap: usize) -> io::Result<Option<Vec<u8>>> {
        Ok(self.items.get(key)?.map(|text| capped(text, cap)))
    }

    fn stamp(&self, key: &str) -> io::Result<Option<FileStamp>> {
        Ok(self.items.get(key)?.map(|text| stamp_of(text.as_bytes())))
    }

    /// Writes a library file when the suite's items stay within [`BROWSER_BUDGET`] with it.
    fn put_within_budget(&self, key: &str, bytes: &[u8]) -> io::Result<()> {
        let value = text(bytes)?;
        let mut total = key.len() + value.len();
        for other in self.items.keys(PREFIX)? {
            if other != key {
                total += other.len() + self.items.get(&other)?.map_or(0, |v| v.len());
            }
        }
        if total > BROWSER_BUDGET {
            return Err(io::Error::new(
                io::ErrorKind::QuotaExceeded,
                format!(
                    "not enough browser storage: themes, icon packs and app-icon sets may take {:.1} MB in the browser, and this would take {:.1} MB",
                    megabytes(BROWSER_BUDGET),
                    megabytes(total)
                ),
            ));
        }
        self.items.set(key, value)
    }

    pub fn read_selection(&self, cap: usize) -> io::Result<Option<Vec<u8>>> {
        self.read(&selection_key(), cap)
    }

    pub fn selection_stamp(&self) -> io::Result<Option<FileStamp>> {
        self.stamp(&selection_key())
    }

    pub fn write_selection(&self, bytes: &[u8], expected: Option<&[u8]>) -> Result<(), WriteError> {
        let key = selection_key();
        let now = self.items.get(&key).map_err(WriteError::Io)?;
        if now.as_deref().map(str::as_bytes) != expected {
            return Err(WriteError::Raced);
        }
        self.items.set(&key, text(bytes).map_err(WriteError::Io)?).map_err(WriteError::Io)
    }

    /// Moves a damaged selection to `selection.broken-<n>.json`, the first free `n`: the browser's `SystemTime` gives
    /// no time for the desktop's timestamp. Returns the key, as the path the store records.
    pub fn move_aside_selection(&self) -> io::Result<PathBuf> {
        let key = selection_key();
        let damaged = self.items.get(&key)?.ok_or(io::ErrorKind::NotFound)?;
        for n in 1..=MAX_BROKEN {
            let target = format!("{PREFIX}selection.broken-{n}.json");
            if self.items.get(&target)?.is_none() {
                self.items.set(&target, &damaged)?;
                self.items.remove(&key)?;
                return Ok(PathBuf::from(target));
            }
        }
        Err(io::Error::new(io::ErrorKind::AlreadyExists, "too many broken copies of selection.json"))
    }

    pub fn restore_selection(&self, moved: &std::path::Path) -> io::Result<()> {
        let moved = moved.to_string_lossy();
        let damaged = self.items.get(&moved)?.ok_or(io::ErrorKind::NotFound)?;
        self.items.set(&selection_key(), &damaged)?;
        self.items.remove(&moved)
    }

    pub fn list(&self, kind: FileKind) -> io::Result<Vec<LibraryFile>> {
        let folder = format!("{PREFIX}{}/", kind.folder());
        let mut out = Vec::new();
        for key in self.items.keys(&folder)? {
            let Some(stem) = key.strip_prefix(&folder).and_then(|name| name.strip_suffix(".json")) else { continue };
            if stem.starts_with('.') || stem.contains('/') {
                continue;
            }
            // An item removed after the listing is simply not listed.
            if let Some(stamp) = self.stamp(&key)? {
                out.push(LibraryFile { stem: stem.to_owned(), stamp });
            }
        }
        out.sort_by(|a, b| a.stem.cmp(&b.stem));
        Ok(out)
    }

    pub fn read_file(&self, kind: FileKind, stem: &str, cap: usize) -> io::Result<Option<Vec<u8>>> {
        self.read(&file_key(kind, stem), cap)
    }

    pub fn file_stamp(&self, kind: FileKind, stem: &str) -> io::Result<Option<FileStamp>> {
        self.stamp(&file_key(kind, stem))
    }

    pub fn create_file(&self, kind: FileKind, stem: &str, bytes: &[u8]) -> io::Result<()> {
        let key = file_key(kind, stem);
        if self.items.get(&key)?.is_some() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        self.put_within_budget(&key, bytes)
    }

    pub fn replace_file(&self, kind: FileKind, stem: &str, bytes: &[u8], expected: FileStamp) -> Result<FileStamp, WriteError> {
        let key = file_key(kind, stem);
        if self.stamp(&key).map_err(WriteError::Io)? != Some(expected) {
            return Err(WriteError::Raced);
        }
        self.put_within_budget(&key, bytes).map_err(WriteError::Io)?;
        Ok(stamp_of(bytes))
    }

    pub fn hide_file(&mut self, kind: FileKind, stem: &str) -> io::Result<()> {
        let key = file_key(kind, stem);
        let text = self.items.get(&key)?.ok_or(io::ErrorKind::NotFound)?;
        self.items.remove(&key)?;
        self.hidden.insert(key, text);
        Ok(())
    }

    pub fn unhide_file(&mut self, kind: FileKind, stem: &str) -> io::Result<()> {
        let key = file_key(kind, stem);
        let text = self.hidden.remove(&key).ok_or(io::ErrorKind::NotFound)?;
        self.items.set(&key, &text)
    }

    pub fn purge_hidden_file(&mut self, kind: FileKind, stem: &str) -> io::Result<()> {
        self.hidden.remove(&file_key(kind, stem));
        Ok(())
    }

    pub fn remove_file(&self, kind: FileKind, stem: &str) -> io::Result<()> {
        let key = file_key(kind, stem);
        if self.items.get(&key)?.is_none() {
            return Err(io::ErrorKind::NotFound.into());
        }
        self.items.remove(&key)
    }
}

/// The page's `storage` listener: the browser fires it in every other tab of the site when an item changes, and
/// it calls `changed` for the suite's items (`true` after the whole storage was cleared). Removed on drop.
#[cfg(target_arch = "wasm32")]
pub(crate) struct Listener(Closure<dyn FnMut(StorageEvent)>);

#[cfg(target_arch = "wasm32")]
impl Listener {
    /// `None` when the page has no window or refuses the listener: the suite then shows other tabs' changes after
    /// a reload.
    pub fn add(changed: impl Fn(bool) + 'static) -> Option<Listener> {
        let on_event = move |event: StorageEvent| match event.key() {
            None => changed(true),
            Some(key) if key.starts_with(PREFIX) => changed(false),
            Some(_) => {}
        };
        let closure = Closure::<dyn FnMut(StorageEvent)>::new(on_event);
        let window = web_sys::window()?;
        window.add_event_listener_with_callback("storage", closure.as_ref().unchecked_ref()).ok()?;
        Some(Listener(closure))
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(window) = web_sys::window() {
            let _ = window.remove_event_listener_with_callback("storage", self.0.as_ref().unchecked_ref());
        }
    }
}

#[cfg(test)]
pub(crate) mod tests;
