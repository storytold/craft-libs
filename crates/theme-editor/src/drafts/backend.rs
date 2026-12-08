//! Where the draft records are kept: the app's recovery folder (native), or one item of the settings store, which
//! the web fills with browser storage.

use craft_host::Files;
#[cfg(not(target_arch = "wasm32"))]
use craft_platform::autosave::{RecoveryEntry, RecoveryMeta, RecoveryStore};
use craft_settings::{Location, OpenOptions, Settings, SettingsFiles, SettingsStore};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

/// A record an earlier run left, and where it was found.
pub(super) struct Leftover {
    origin: Origin,
    /// The record's bytes; none when they could not be read.
    pub(super) bytes: Option<Vec<u8>>,
}

enum Origin {
    #[cfg(not(target_arch = "wasm32"))]
    Recovery(RecoveryEntry),
    Settings(String),
}

/// The record store behind [`Drafts`](super::Drafts).
pub(super) enum Backend {
    // Boxed: the recovery store is large beside the settings box.
    #[cfg(not(target_arch = "wasm32"))]
    Recovery(Box<RecoveryStore>),
    Settings(SettingsBox),
}

impl Backend {
    /// Writes the record of document `doc`, the draft of the theme `name`, at `revision`.
    pub(super) fn write(&self, doc: u64, name: &str, revision: u64, bytes: &[u8]) -> Result<(), String> {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Recovery(store) => {
                let meta = RecoveryMeta { name: name.to_owned(), original: None, extension: super::EXTENSION.to_owned(), revision, protected: false };
                store.write(doc, &meta, bytes).map_err(|error| error.to_string())
            }
            Backend::Settings(settings) => settings.write(doc, name, revision, bytes),
        }
    }

    /// Removes the record of document `doc`.
    pub(super) fn discard(&self, doc: u64) {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Recovery(store) => {
                let _ = store.discard(doc);
            }
            Backend::Settings(settings) => settings.discard(doc),
        }
    }

    /// The records earlier runs left, read through `files` where they are files.
    pub(super) fn leftovers(&self, files: &dyn Files) -> Vec<Leftover> {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Recovery(store) => store
                .leftovers()
                .into_iter()
                .filter(|entry| entry.meta.extension == super::EXTENSION)
                .map(|entry| Leftover { bytes: files.read(&entry.path).ok(), origin: Origin::Recovery(entry) })
                .collect(),
            Backend::Settings(settings) => {
                let _ = files;
                settings.leftovers()
            }
        }
    }

    /// Makes document `doc`'s next write replace `left`.
    pub(super) fn adopt(&self, doc: u64, left: &Leftover) {
        match (self, &left.origin) {
            #[cfg(not(target_arch = "wasm32"))]
            (Backend::Recovery(store), Origin::Recovery(entry)) => store.adopt(doc, entry),
            (Backend::Settings(settings), Origin::Settings(key)) => settings.adopt(doc, key),
            #[cfg(not(target_arch = "wasm32"))]
            _ => {}
        }
    }

    /// Removes `left`.
    pub(super) fn remove(&self, left: &Leftover) {
        match (self, &left.origin) {
            #[cfg(not(target_arch = "wasm32"))]
            (Backend::Recovery(store), Origin::Recovery(entry)) => {
                let _ = store.remove(entry);
            }
            (Backend::Settings(settings), Origin::Settings(key)) => settings.remove(key),
            #[cfg(not(target_arch = "wasm32"))]
            _ => {}
        }
    }
}

/// What the settings item holds: the newest record of each theme, by the theme's id.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct DraftBox {
    records: BTreeMap<String, Stored>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
struct Stored {
    revision: u64,
    /// The record, as JSON text.
    record: String,
}

impl Settings for DraftBox {
    const APP_ID: &'static str = "craft-theme-drafts";
    const SCHEMA_VERSION: u32 = 1;
}

/// The records as one settings item. A theme has one record, so a later run's write for a theme replaces the earlier
/// run's without the document ids of the two runs having to agree.
pub(super) struct SettingsBox {
    store: Mutex<SettingsStore<DraftBox>>,
    /// The key each document of this run writes under.
    keys: Mutex<HashMap<u64, String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl SettingsBox {
    /// The item in `dir` of `files`; an error when the settings cannot be written there.
    pub(super) fn open(dir: PathBuf, files: Arc<dyn SettingsFiles>) -> std::io::Result<SettingsBox> {
        let (store, report) = SettingsStore::<DraftBox>::open_with(OpenOptions::new(Location::Dir(dir)).files(files));
        if let Some(reason) = &report.read_only {
            return Err(std::io::Error::other(reason.to_string()));
        }
        Ok(SettingsBox { store: Mutex::new(store), keys: Mutex::default() })
    }

    /// Replaces the stored value and writes it; a write that fails leaves the stored value as it was.
    fn change(&self, change: impl FnOnce(&mut DraftBox)) -> Result<(), String> {
        let mut store = lock(&self.store);
        let before = store.get().clone();
        store.update(change);
        store.flush().map_err(|error| {
            store.set(before);
            error.to_string()
        })
    }

    fn write(&self, doc: u64, name: &str, revision: u64, bytes: &[u8]) -> Result<(), String> {
        let record = String::from_utf8(bytes.to_vec()).map_err(|error| error.to_string())?;
        lock(&self.keys).insert(doc, name.to_owned());
        self.change(|draft_box| {
            draft_box.records.insert(name.to_owned(), Stored { revision, record });
        })
    }

    fn discard(&self, doc: u64) {
        if let Some(key) = lock(&self.keys).remove(&doc) {
            self.remove(&key);
        }
    }

    fn remove(&self, key: &str) {
        let _ = self.change(|draft_box| {
            draft_box.records.remove(key);
        });
    }

    fn leftovers(&self) -> Vec<Leftover> {
        let store = lock(&self.store);
        store
            .get()
            .records
            .iter()
            .map(|(key, stored)| Leftover { origin: Origin::Settings(key.clone()), bytes: Some(stored.record.clone().into_bytes()) })
            .collect()
    }

    fn adopt(&self, doc: u64, key: &str) {
        lock(&self.keys).insert(doc, key.to_owned());
    }
}
