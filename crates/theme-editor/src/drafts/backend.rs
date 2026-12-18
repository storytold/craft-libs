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
    // Boxed: both stores are large beside the enum's tag.
    #[cfg(not(target_arch = "wasm32"))]
    Recovery(Box<RecoveryStore>),
    Settings(Box<SettingsBox>),
    /// The trials' store, which reports each step and can hold a write.
    #[cfg(feature = "testing")]
    Probe(Arc<super::testing::Probe>),
}

impl Backend {
    /// Writes the record of document `doc`, the draft of the theme `name`, at `revision`; the settings item keeps it
    /// under `key`.
    pub(super) fn write(&self, doc: u64, name: &str, key: &str, revision: u64, bytes: &[u8]) -> Result<(), String> {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Recovery(store) => {
                let meta = RecoveryMeta { name: name.to_owned(), original: None, extension: super::EXTENSION.to_owned(), revision, protected: false };
                store.write(doc, &meta, bytes).map_err(|error| error.to_string())
            }
            Backend::Settings(settings) => {
                // The settings item names a record by its key; `name` is for the recovery folder's listing.
                let _ = name;
                settings.write(doc, key, revision, bytes)
            }
            #[cfg(feature = "testing")]
            Backend::Probe(probe) => {
                probe.write(doc, revision);
                Ok(())
            }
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
            #[cfg(feature = "testing")]
            Backend::Probe(probe) => probe.discard(doc),
        }
    }

    /// Notes that a change to document `doc`'s record waits for the change of it that is running.
    pub(super) fn waiting(&self, doc: u64) {
        #[cfg(feature = "testing")]
        if let Backend::Probe(probe) = self {
            probe.waiting(doc);
        }
        #[cfg(not(feature = "testing"))]
        let _ = doc;
    }

    /// Notes that the removal of document `doc`'s record is left to the change of it that is running.
    pub(super) fn deferred(&self, doc: u64) {
        #[cfg(feature = "testing")]
        if let Backend::Probe(probe) = self {
            probe.deferred(doc);
        }
        #[cfg(not(feature = "testing"))]
        let _ = doc;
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
            #[cfg(feature = "testing")]
            Backend::Probe(_) => Vec::new(),
        }
    }

    /// Makes document `doc`'s next write replace `left`. The settings item first moves `left` to `key`, the key the
    /// document writes under, when it is kept under another. False when another window of the app changed or moved
    /// `left` since this one read it: the draft is that window's, and this one does not restore it.
    pub(super) fn adopt(&self, doc: u64, left: &Leftover, key: &str) -> bool {
        match (self, &left.origin) {
            #[cfg(not(target_arch = "wasm32"))]
            (Backend::Recovery(store), Origin::Recovery(entry)) => {
                store.adopt(doc, entry);
                true
            }
            (Backend::Settings(settings), Origin::Settings(stored)) => settings.adopt(doc, stored, key),
            #[cfg(feature = "testing")]
            (Backend::Probe(_), _) => true,
            #[cfg(not(target_arch = "wasm32"))]
            _ => true,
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
            #[cfg(feature = "testing")]
            (Backend::Probe(_), _) => {}
            #[cfg(not(target_arch = "wasm32"))]
            _ => {}
        }
    }
}

/// What the settings item holds: the newest record of each library theme, by the theme's id, and of each theme file,
/// by `<id>:<path>`.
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

impl Stored {
    /// Whether this is the record of the document whose records are kept under `key`.
    fn holds(&self, key: &str) -> bool {
        serde_json::from_str::<super::Record>(&self.record).is_ok_and(|record| super::key_of(&record.source, record.path.as_deref()) == key)
    }
}

impl DraftBox {
    /// Moves the record under `from` to `to`. A record already under `to`, here or, by `kept`, in the item as another
    /// window of the app has written it since, is newer, so it stays and the one under `from` is dropped.
    fn relocate(&mut self, from: &str, to: &str, kept: bool) {
        if let Some(record) = self.records.remove(from)
            && !kept
        {
            self.records.entry(to.to_owned()).or_insert(record);
        }
    }

    /// Whether `other` holds the same record as this item under `key`, or neither holds one.
    fn same_at(&self, other: &DraftBox, key: &str) -> bool {
        self.records.get(key) == other.records.get(key)
    }
}

impl Settings for DraftBox {
    const APP_ID: &'static str = "craft-theme-drafts";
    const SCHEMA_VERSION: u32 = 1;
}

/// The records as one settings item. A library theme and a theme file each have one record, so a later run's write
/// for one replaces the earlier run's without the document ids of the two runs having to agree.
pub(super) struct SettingsBox {
    store: Mutex<SettingsStore<DraftBox>>,
    /// The key of the record each document of this run wrote or adopted.
    keys: Mutex<HashMap<u64, String>>,
    /// The document whose record each key holds, for the keys this run wrote or adopted; a document's discard or move
    /// leaves the record another document wrote in place. Locked before `keys` and `store`.
    owners: Mutex<HashMap<String, Owner>>,
    /// Where the item is kept, to read what another window of the app has written to it since.
    dir: PathBuf,
    files: Arc<dyn SettingsFiles>,
}

/// The document whose record a key holds.
struct Owner {
    doc: u64,
    /// The key the document writes under, while its record is still under another: a theme file's record restored
    /// from the bare theme id when the move to `<id>:<path>` could not be written. A write of the library theme under
    /// the bare id moves it there first.
    moves_to: Option<String>,
}

impl Owner {
    fn of(doc: u64) -> Owner {
        Owner { doc, moves_to: None }
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

impl SettingsBox {
    /// The item in `dir` of `files`; an error when the settings cannot be written there.
    pub(super) fn open(dir: PathBuf, files: Arc<dyn SettingsFiles>) -> std::io::Result<SettingsBox> {
        let (store, report) = SettingsStore::<DraftBox>::open_with(OpenOptions::new(Location::Dir(dir.clone())).files(Arc::clone(&files)));
        if let Some(reason) = &report.read_only {
            return Err(std::io::Error::other(reason.to_string()));
        }
        Ok(SettingsBox { store: Mutex::new(store), keys: Mutex::default(), owners: Mutex::default(), dir, files })
    }

    /// The item as it is kept now, with what another window of the app wrote after this one read it.
    fn current(&self) -> DraftBox {
        let options = OpenOptions::new(Location::Dir(self.dir.clone())).files(Arc::clone(&self.files));
        SettingsStore::<DraftBox>::read(&options).0
    }

    /// The bare theme id of the theme file key `key` when the record under that id is the file's record, as an earlier
    /// version kept it, both here and in the item as it is kept now, and no document of this run holds it; none for a
    /// library theme's key, or when the id holds a library theme's record.
    fn legacy(&self, owners: &HashMap<String, Owner>, key: &str) -> Option<String> {
        let (id, _) = key.split_once(':')?;
        if owners.contains_key(id) {
            return None;
        }
        let here = lock(&self.store).get().records.get(id).cloned().filter(|stored| stored.holds(key))?;
        (self.current().records.get(id) == Some(&here)).then(|| id.to_owned())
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

    /// Writes document `doc`'s record under `key`, and removes the record the document wrote or adopted under another
    /// key while no other document has written there since. A record another document adopted under `key` and has not
    /// moved to its own key yet moves there in the same write, and a record of the same theme file that an earlier
    /// version left under the bare theme id, and no document of this run holds, is removed.
    fn write(&self, doc: u64, key: &str, revision: u64, bytes: &[u8]) -> Result<(), String> {
        let record = String::from_utf8(bytes.to_vec()).map_err(|error| error.to_string())?;
        let mut owners = lock(&self.owners);
        let before = lock(&self.keys).get(&doc).cloned();
        let moved = before.filter(|old| old != key && owners.get(old).is_none_or(|owner| owner.doc == doc));
        let displaced = owners.get(key).filter(|owner| owner.doc != doc).and_then(|owner| Some((owner.doc, owner.moves_to.clone()?)));
        let legacy = self.legacy(&owners, key);
        let kept = displaced.as_ref().is_some_and(|(_, to)| self.current().records.contains_key(to));
        self.change(|draft_box| {
            if let Some(id) = &legacy {
                draft_box.records.remove(id);
            }
            if let Some((_, to)) = &displaced {
                draft_box.relocate(key, to, kept);
            }
            draft_box.records.insert(key.to_owned(), Stored { revision, record });
            if let Some(old) = &moved {
                draft_box.records.remove(old);
            }
        })?;
        if let Some(old) = &moved {
            owners.remove(old);
        }
        let mut keys = lock(&self.keys);
        // The other document's record moved to its own key; when another window had written there, the record there is
        // that window's, and the other document holds none.
        if let Some((other, to)) = displaced {
            if kept {
                keys.remove(&other);
            } else {
                keys.insert(other, to.clone());
                owners.insert(to, Owner::of(other));
            }
        }
        owners.insert(key.to_owned(), Owner::of(doc));
        keys.insert(doc, key.to_owned());
        Ok(())
    }

    fn discard(&self, doc: u64) {
        let mut owners = lock(&self.owners);
        let Some(key) = lock(&self.keys).remove(&doc) else { return };
        if owners.get(&key).is_some_and(|owner| owner.doc != doc) {
            return;
        }
        owners.remove(&key);
        let legacy = self.legacy(&owners, &key);
        let _ = self.change(|draft_box| {
            draft_box.records.remove(&key);
            if let Some(id) = &legacy {
                draft_box.records.remove(id);
            }
        });
    }

    fn remove(&self, key: &str) {
        let _ = self.change(|draft_box| {
            draft_box.records.remove(key);
        });
    }

    /// The records, those of theme files (`<id>:<path>`) first: a theme file's record that an earlier version left under
    /// the bare theme id beside a newer one under the file's key comes after it, and is dropped as its duplicate.
    fn leftovers(&self) -> Vec<Leftover> {
        let store = lock(&self.store);
        let (files, themes): (Vec<_>, Vec<_>) = store.get().records.iter().partition(|(key, _)| key.contains(':'));
        files
            .into_iter()
            .chain(themes)
            .map(|(key, stored)| Leftover { origin: Origin::Settings(key.clone()), bytes: Some(stored.record.clone().into_bytes()) })
            .collect()
    }

    /// Adopts the record under `stored` for document `doc`, first moving it to `key` when that differs, so that the
    /// write of another document under `stored` does not replace it. When the move cannot be written, the record stays
    /// under `stored`, and the document's next write, or another document's write under `stored`, moves it. False, with
    /// nothing changed, when another window of the app has changed the record under `stored` or written one under
    /// `key` since this one read the item.
    fn adopt(&self, doc: u64, stored: &str, key: &str) -> bool {
        let mut owners = lock(&self.owners);
        let moved = if stored == key {
            false
        } else {
            let current = self.current();
            let unchanged = lock(&self.store).get().same_at(&current, stored) && !current.records.contains_key(key);
            if !unchanged {
                return false;
            }
            self.change(|draft_box| draft_box.relocate(stored, key, false)).is_ok()
        };
        let (at, moves_to) = if moved || stored == key { (key, None) } else { (stored, Some(key.to_owned())) };
        lock(&self.keys).insert(doc, at.to_owned());
        owners.insert(at.to_owned(), Owner { doc, moves_to });
        true
    }
}
