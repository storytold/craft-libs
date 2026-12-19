//! Where the draft records are kept: the app's recovery folder (native), or one item of the settings store, which
//! the web fills with browser storage.

use craft_host::Files;
#[cfg(not(target_arch = "wasm32"))]
use craft_platform::autosave::{RecoveryEntry, RecoveryMeta, RecoveryStore};
use craft_settings::{Location, OpenOptions, Settings, SettingsFiles, SettingsStore};
use serde::{Deserialize, Serialize};
use std::any::Any;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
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
    Settings(Held),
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

    /// Removes the record of document `doc`. After an error the record is still the document's, so another call removes
    /// it.
    pub(super) fn discard(&self, doc: u64) -> Result<(), String> {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Recovery(store) => store.discard(doc).map_err(|error| error.to_string()),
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

    /// Notes that [`super::Drafts`] is between reading the removals that failed and reading the writes that finished.
    pub(super) fn collecting(&self) {
        #[cfg(feature = "testing")]
        if let Backend::Probe(probe) = self {
            probe.collecting();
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
            (Backend::Settings(settings), Origin::Settings(left)) => settings.adopt(doc, left, key),
            #[cfg(feature = "testing")]
            (Backend::Probe(_), _) => true,
            #[cfg(not(target_arch = "wasm32"))]
            _ => true,
        }
    }

    /// Removes `left`; false when it is still there: the removal failed, or, in the settings item, another window of
    /// the app wrote a record under its key since this one read it.
    pub(super) fn remove(&self, left: &Leftover) -> bool {
        match (self, &left.origin) {
            #[cfg(not(target_arch = "wasm32"))]
            (Backend::Recovery(store), Origin::Recovery(entry)) => store.remove(entry).is_ok(),
            (Backend::Settings(settings), Origin::Settings(left)) => settings.remove(left),
            #[cfg(feature = "testing")]
            (Backend::Probe(_), _) => true,
            #[cfg(not(target_arch = "wasm32"))]
            _ => true,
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

/// A record of the settings item as this window read, moved or wrote it, and the key it is under.
#[derive(Clone)]
struct Held {
    key: String,
    stored: Stored,
}

impl Held {
    /// Whether `current`, the item as it is kept now, still holds this record: no other window of the app has changed
    /// or removed it.
    fn unchanged_in(&self, current: &DraftBox) -> bool {
        current.records.get(&self.key) == Some(&self.stored)
    }
}

impl DraftBox {
    /// The record under `key`, if any.
    fn at(&self, key: &str) -> Option<Stored> {
        self.records.get(key).cloned()
    }

    /// Whether this item holds, under each key of `expect`, the record given beside it, or none where none is given.
    fn holds_all(&self, expect: &[(String, Option<Stored>)]) -> bool {
        expect.iter().all(|(key, stored)| self.records.get(key) == stored.as_ref())
    }
}

/// How many times a change reads the item again when another window of the app changed it between this window's read
/// and its write.
const ATTEMPTS: usize = 3;

/// What a change says after [`ATTEMPTS`] reads of the item that another window of the app changed before the write.
const KEPT_CHANGING: &str = "another window of the app kept changing the theme drafts";

/// The item as it is kept in `dir` of `files` now; an error when it cannot be read, and an `InvalidData` one when it is
/// damaged or its records do not decode. Neither says that a record was removed, and neither does a single record that
/// does not decode: it is given as `known` has it.
fn read_item(dir: &Path, files: &Arc<dyn SettingsFiles>, known: &DraftBox) -> io::Result<DraftBox> {
    let options = OpenOptions::new(Location::Dir(dir.to_path_buf())).files(Arc::clone(files));
    let (mut item, report) = SettingsStore::<DraftBox>::read(&options);
    if let Some(reason) = &report.read_only {
        return Err(io::Error::other(reason.to_string()));
    }
    // The records are the item's one section, `records`; what is wrong in one of them is named `records.<key>`.
    if report.damaged.is_some() || report.section_errors.iter().any(|error| error.section == "records") {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "the theme drafts are damaged"));
    }
    for (key, stored) in &known.records {
        let undecoded = report.section_errors.iter().any(|error| {
            let rest = error.section.strip_prefix("records.").and_then(|path| path.strip_prefix(key.as_str()));
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
        });
        if undecoded {
            item.records.entry(key.clone()).or_insert_with(|| stored.clone());
        }
    }
    Ok(item)
}

/// The files the item is kept in, which check the records a change relies on just before the item is written: the
/// store reads the item and merges its change into it under the files' lock, and this check reads the item once more
/// after that read. When another window of the app changed one of those records since this window read the item, the
/// write fails, nothing is written, and the change reads the item again. Browser storage has no lock across tabs, so
/// there the check and the write run one after the other in one call, as `craft-theme-store`'s browser storage does.
struct Guarded {
    files: Arc<dyn SettingsFiles>,
    dir: PathBuf,
    /// The record each key must hold, or none, for the write in progress; empty when no write relies on any.
    expect: Mutex<Vec<(String, Option<Stored>)>>,
    /// Whether the last write failed because the item no longer held what `expect` names.
    raced: AtomicBool,
}

impl Guarded {
    /// Fails when the item no longer holds what `expect` names. An item that cannot be read fails it too, without
    /// counting as another window's change. One whose records do not decode has none to compare with, and the store
    /// writes over them, so it passes.
    fn check(&self) -> io::Result<()> {
        let expect = lock(&self.expect).clone();
        if expect.is_empty() {
            return Ok(());
        }
        let known = DraftBox { records: expect.iter().filter_map(|(key, stored)| Some((key.clone(), stored.clone()?))).collect() };
        match read_item(&self.dir, &self.files, &known) {
            Ok(item) if item.holds_all(&expect) => Ok(()),
            Ok(_) => {
                self.raced.store(true, Ordering::SeqCst);
                Err(io::Error::other("another window of the app changed the theme drafts"))
            }
            Err(error) if error.kind() == io::ErrorKind::InvalidData => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl SettingsFiles for Guarded {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.files.read_bytes(path)
    }

    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        self.files.read(path)
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        self.check()?;
        self.files.write(path, text)
    }

    /// The store moves a damaged item aside and then writes this window's records. No record can be read from the
    /// damaged item, so that write is not checked.
    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        let moved = self.files.move_aside(path)?;
        lock(&self.expect).clear();
        Ok(moved)
    }

    /// The store writes the backup before the item, so a refused change leaves the previous backup in place too.
    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        self.check()?;
        self.files.write_backup(path, text)
    }

    fn create_dir(&self, dir: &Path) -> io::Result<()> {
        self.files.create_dir(dir)
    }

    fn check_writable(&self, dir: &Path) -> io::Result<()> {
        self.files.check_writable(dir)
    }

    fn lock(&self, path: &Path) -> Option<Box<dyn Any + Send>> {
        self.files.lock(path)
    }
}

/// Why a change of the item was not written.
enum Refused {
    /// Another window of the app changed a record the change relies on since this window read the item.
    Raced,
    /// The write failed.
    Failed(String),
}

impl Settings for DraftBox {
    const APP_ID: &'static str = "craft-theme-drafts";
    const SCHEMA_VERSION: u32 = 1;
}

/// The records as one settings item. A library theme and a theme file each have one record, so a later run's write
/// for one replaces the earlier run's without the document ids of the two runs having to agree.
pub(super) struct SettingsBox {
    store: Mutex<SettingsStore<DraftBox>>,
    /// The record each document of this run wrote or adopted.
    keys: Mutex<HashMap<u64, Held>>,
    /// The document whose record each key holds, for the keys this run wrote or adopted; a document's discard or move
    /// leaves the record another document wrote in place. Locked before `keys` and `store`.
    owners: Mutex<HashMap<String, Owner>>,
    /// Where the item is kept, to read what another window of the app has written to it since.
    dir: PathBuf,
    files: Arc<dyn SettingsFiles>,
    /// The files the store writes through.
    guard: Arc<Guarded>,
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
        let guard = Arc::new(Guarded { files: Arc::clone(&files), dir: dir.clone(), expect: Mutex::default(), raced: AtomicBool::new(false) });
        let through: Arc<dyn SettingsFiles> = Arc::clone(&guard) as Arc<dyn SettingsFiles>;
        let (store, report) = SettingsStore::<DraftBox>::open_with(OpenOptions::new(Location::Dir(dir.clone())).files(through));
        if let Some(reason) = &report.read_only {
            return Err(std::io::Error::other(reason.to_string()));
        }
        Ok(SettingsBox { store: Mutex::new(store), keys: Mutex::default(), owners: Mutex::default(), dir, files, guard })
    }

    /// The item as it is kept now, with what another window of the app wrote after this one read it; an error when it
    /// cannot be read or is damaged. A record in it that does not decode is given as `known` has it.
    fn current(&self, known: &DraftBox) -> io::Result<DraftBox> {
        read_item(&self.dir, &self.files, known)
    }

    /// Reads the item again into the store, as loaded rather than changed here, and returns it. The next change is then
    /// merged against what the item holds now: a record another window removed is not taken for one this window still
    /// has there, and is not written back. An item that cannot be read leaves the store as this window last read or
    /// wrote it: the check before the write still compares it, and a damaged item is replaced by what this window holds.
    fn refresh(&self) -> DraftBox {
        let mut store = lock(&self.store);
        if let Ok(current) = self.current(store.get()) {
            store.update_loaded(|draft_box| *draft_box = current);
        }
        store.get().clone()
    }

    /// The bare theme id of the theme file key `key` with the file's record under it, as an earlier version kept it,
    /// when no document of this run holds that id; none for a library theme's key, or when the id holds a library
    /// theme's record.
    fn legacy_here(&self, owners: &HashMap<String, Owner>, key: &str) -> Option<Held> {
        let (id, _) = key.split_once(':')?;
        if owners.contains_key(id) {
            return None;
        }
        let stored = lock(&self.store).get().at(id).filter(|stored| stored.holds(key))?;
        Some(Held { key: id.to_owned(), stored })
    }

    /// The id of [`legacy_here`](Self::legacy_here) when `current`, the item as it is kept now, holds the same record
    /// under it.
    fn legacy(legacy_here: Option<&Held>, current: &DraftBox) -> Option<String> {
        legacy_here.filter(|here| here.unchanged_in(current)).map(|here| here.key.clone())
    }

    /// Replaces the stored value and writes it, when that value, and the item as it is kept just before the write, hold
    /// the record `expect` gives under each of its keys, or none where it gives none. A write that is refused or fails
    /// leaves the stored value as it was. A save that fails before its first check reads the item again, to tell
    /// whether another window changed it.
    fn change(&self, expect: Vec<(String, Option<Stored>)>, change: impl FnOnce(&mut DraftBox)) -> Result<(), Refused> {
        let mut store = lock(&self.store);
        if !store.get().holds_all(&expect) {
            return Err(Refused::Raced);
        }
        let before = store.get().clone();
        store.update(change);
        self.guard.raced.store(false, Ordering::SeqCst);
        *lock(&self.guard.expect) = expect;
        let flushed = store.flush();
        // Empty once the store has moved a damaged item aside, which leaves nothing to compare with.
        let expect = std::mem::take(&mut *lock(&self.guard.expect));
        flushed.map_err(|error| {
            let raced = self.guard.raced.swap(false, Ordering::SeqCst) || self.current(&before).is_ok_and(|current| !current.holds_all(&expect));
            store.set(before);
            if raced { Refused::Raced } else { Refused::Failed(error.to_string()) }
        })
    }

    /// Writes document `doc`'s record under `key`, and removes the record the document wrote or adopted under another
    /// key while no other document, here or in another window of the app, has written there since. A record of
    /// another document under `key`, which that document adopted and has not moved to its own key yet, moves there in
    /// the same write, also when another window has changed it since, unless its own key holds a record. A record of the
    /// same theme file that an earlier version left under the bare theme id, and no document of this run holds, is
    /// removed.
    fn write(&self, doc: u64, key: &str, revision: u64, bytes: &[u8]) -> Result<(), String> {
        let record = String::from_utf8(bytes.to_vec()).map_err(|error| error.to_string())?;
        let mut owners = lock(&self.owners);
        let before = lock(&self.keys).get(&doc).cloned();
        let moved = before.filter(|old| old.key != key && owners.get(&old.key).is_none_or(|owner| owner.doc == doc));
        let displaced = owners.get(key).filter(|owner| owner.doc != doc).and_then(|owner| {
            let held = lock(&self.keys).get(&owner.doc).cloned()?;
            Some((owner.doc, owner.moves_to.clone()?, held))
        });
        let legacy_here = self.legacy_here(&owners, key);
        // The record that moves to the other document's key.
        let mut relocated = None;
        let mut written = false;
        for _ in 0..ATTEMPTS {
            let relies = legacy_here.is_some() || displaced.is_some() || moved.is_some();
            let current = if relies { self.refresh() } else { DraftBox::default() };
            // The removal of this document's older records and the move of the other document's record rest on what the
            // item held as it was read here.
            let old = moved.as_ref().filter(|old| old.unchanged_in(&current)).map(|old| old.key.clone());
            let removed: Vec<String> = old.into_iter().chain(Self::legacy(legacy_here.as_ref(), &current)).collect();
            let mut expect: Vec<_> = removed.iter().map(|key| (key.clone(), current.at(key))).collect();
            relocated = None;
            if let Some((_, to, _)) = &displaced {
                if !current.records.contains_key(to) {
                    relocated = current.at(key).filter(|stored| stored.holds(to));
                }
                expect.push((key.to_owned(), current.at(key)));
                expect.push((to.clone(), current.at(to)));
            }
            let record = record.clone();
            let changed = self.change(expect, |draft_box| {
                draft_box.records.retain(|key, _| !removed.contains(key));
                if let (Some((_, to, _)), Some(stored)) = (&displaced, &relocated) {
                    draft_box.records.insert(to.clone(), stored.clone());
                }
                draft_box.records.insert(key.to_owned(), Stored { revision, record });
            });
            match changed {
                Ok(()) => {
                    written = true;
                    break;
                }
                Err(Refused::Raced) => {}
                Err(Refused::Failed(error)) => return Err(error),
            }
        }
        if !written {
            return Err(KEPT_CHANGING.to_owned());
        }
        if let Some(old) = &moved {
            owners.remove(&old.key);
        }
        let mut keys = lock(&self.keys);
        // The other document's record moved to its own key; when another window had changed it or written there, what the
        // item holds is that window's, and the other document holds none.
        if let Some((other, to, held)) = displaced {
            if relocated.is_some_and(|stored| stored == held.stored) {
                keys.insert(other, Held { key: to.clone(), stored: held.stored });
                owners.insert(to, Owner::of(other));
            } else {
                keys.remove(&other);
            }
        }
        owners.insert(key.to_owned(), Owner::of(doc));
        // As the save merged it with what another window wrote under the key.
        if let Some(stored) = lock(&self.store).get().at(key) {
            keys.insert(doc, Held { key: key.to_owned(), stored });
        }
        Ok(())
    }

    /// Removes the record document `doc` wrote or adopted, and a theme file's older record under the bare theme id. A
    /// record another window of the app has written there since stays: it holds that window's newer draft. When the
    /// removal cannot be written, the document keeps its record, so a later discard removes it.
    fn discard(&self, doc: u64) -> Result<(), String> {
        let mut owners = lock(&self.owners);
        let Some(held) = lock(&self.keys).get(&doc).cloned() else { return Ok(()) };
        if owners.get(&held.key).is_some_and(|owner| owner.doc != doc) {
            lock(&self.keys).remove(&doc);
            return Ok(());
        }
        let legacy_here = self.legacy_here(&owners, &held.key);
        for _ in 0..ATTEMPTS {
            let current = self.refresh();
            let own = held.unchanged_in(&current).then(|| held.key.clone());
            let removed: Vec<String> = own.into_iter().chain(Self::legacy(legacy_here.as_ref(), &current)).collect();
            let expect = removed.iter().map(|key| (key.clone(), current.at(key))).collect();
            let changed =
                if removed.is_empty() { Ok(()) } else { self.change(expect, |draft_box| draft_box.records.retain(|key, _| !removed.contains(key))) };
            match changed {
                Ok(()) => {
                    owners.remove(&held.key);
                    lock(&self.keys).remove(&doc);
                    return Ok(());
                }
                Err(Refused::Raced) => {}
                Err(Refused::Failed(error)) => return Err(error),
            }
        }
        Err(KEPT_CHANGING.to_owned())
    }

    /// Removes the record `left` when the item still holds it as this window read it; a record another window of the
    /// app wrote there since stays. False when the record is still there.
    fn remove(&self, left: &Held) -> bool {
        self.refresh();
        self.change(vec![(left.key.clone(), Some(left.stored.clone()))], |draft_box| {
            draft_box.records.remove(&left.key);
        })
        .is_ok()
    }

    /// The records, those of theme files (`<id>:<path>`) first: a theme file's record that an earlier version left under
    /// the bare theme id beside a newer one under the file's key comes after it, and is dropped as its duplicate. A
    /// record another window of the app has changed or removed since this one read the item is left out: it is that
    /// window's. An item that cannot be read now does not tell that, so every record is listed as it was read.
    fn leftovers(&self) -> Vec<Leftover> {
        let store = lock(&self.store);
        let current = self.current(store.get());
        let records = store.get().records.iter();
        let unchanged = records.filter(|(key, stored)| current.as_ref().map_or(true, |current| current.records.get(*key) == Some(*stored)));
        let (files, themes): (Vec<_>, Vec<_>) = unchanged.partition(|(key, _)| key.contains(':'));
        files
            .into_iter()
            .chain(themes)
            .map(|(key, stored)| Leftover {
                bytes: Some(stored.record.clone().into_bytes()),
                origin: Origin::Settings(Held { key: key.clone(), stored: stored.clone() }),
            })
            .collect()
    }

    /// Adopts the record `left` for document `doc`, first moving it to `key` when it is under another, so that the
    /// write of another document under that key does not replace it. When the move cannot be written, the record stays
    /// where it is, and the document's next write, or another document's write under that key, moves it. False, with
    /// nothing changed, when another window of the app has changed or removed the record or written one under `key`
    /// since this one read `left`.
    fn adopt(&self, doc: u64, left: &Held, key: &str) -> bool {
        let mut owners = lock(&self.owners);
        let (at, moves_to) = if left.key == key {
            (key, None)
        } else {
            self.refresh();
            let expect = vec![(left.key.clone(), Some(left.stored.clone())), (key.to_owned(), None)];
            let changed = self.change(expect, |draft_box| {
                draft_box.records.remove(&left.key);
                draft_box.records.insert(key.to_owned(), left.stored.clone());
            });
            match changed {
                Ok(()) => (key, None),
                Err(Refused::Raced) => return false,
                Err(Refused::Failed(_)) => (left.key.as_str(), Some(key.to_owned())),
            }
        };
        lock(&self.keys).insert(doc, Held { key: at.to_owned(), stored: left.stored.clone() });
        owners.insert(at.to_owned(), Owner { doc, moves_to });
        true
    }
}
