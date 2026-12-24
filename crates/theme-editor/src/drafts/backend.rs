//! Where the draft records are kept: the app's recovery folder (native), or one item of the settings store, which
//! the web fills with browser storage.

use craft_host::Files;
use craft_platform::autosave::AdoptionWait;
#[cfg(not(target_arch = "wasm32"))]
use craft_platform::autosave::{RecoveryEntry, RecoveryMeta, RecoveryStore};
use craft_settings::error::Source;
use craft_settings::store::CONFIG_FILE;
use craft_settings::{Location, OpenOptions, Settings, SettingsFiles, SettingsStore};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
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

/// How adopting a leftover went.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Adoption {
    /// The document owns the record now.
    Adopted,
    /// The record is not this window's to restore: another window changed, moved or
    /// removed it, or another instance took it.
    Unavailable,
    /// Recording ownership stayed busy with another instance's transaction for the
    /// whole wait: the record may still be there, so no older record of the same
    /// theme may take its place.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code, reason = "only the recovery folder can be busy, and it is native only"))]
    Busy,
}

/// The record store behind [`Drafts`](super::Drafts).
pub(super) enum Backend {
    // Boxed: both stores are large beside the enum's tag.
    #[cfg(not(target_arch = "wasm32"))]
    Recovery {
        store: Box<RecoveryStore>,
        /// The trials' probe, when one is watching this store's adoptions.
        #[cfg(feature = "testing")]
        probe: Option<Arc<super::testing::Probe>>,
    },
    Settings(Box<SettingsBox>),
    /// The trials' store, which reports each step and can hold a write.
    #[cfg(feature = "testing")]
    Probe(Arc<super::testing::Probe>),
}

impl Backend {
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn recovery(store: RecoveryStore) -> Backend {
        Backend::Recovery {
            store: Box::new(store),
            #[cfg(feature = "testing")]
            probe: None,
        }
    }

    /// The recovery store in `dir`, reporting its adoptions to `probe`.
    #[cfg(all(feature = "testing", not(target_arch = "wasm32")))]
    pub(super) fn recovery_probed(dir: &Path, probe: Arc<super::testing::Probe>) -> io::Result<Backend> {
        Ok(Backend::Recovery { store: Box::new(RecoveryStore::open(dir)?), probe: Some(probe) })
    }

    /// Writes the record of document `doc`, the draft of the theme `name`, at `revision`; the settings item keeps it
    /// under `key`.
    pub(super) fn write(&self, doc: u64, name: &str, key: &str, revision: u64, bytes: &[u8]) -> Result<(), String> {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Backend::Recovery { store, .. } => {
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
            Backend::Recovery { store, .. } => store.discard(doc).map_err(|error| error.to_string()),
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
            Backend::Recovery { store, .. } => store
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

    /// Makes document `doc`'s next write replace `left`. [`Adoption::Unavailable`] when another window of the app
    /// changed or removed `left` in the settings item since this one read it, or when another instance took `left` in
    /// the recovery folder or its ownership could not be recorded: the draft is not this window's, and this one does
    /// not restore it. A recovery ownership transaction of another instance, even for an unrelated draft, is only
    /// temporary contention (`WouldBlock`): it is waited out within `wait`, as the legacy-folder move waits, and
    /// only a wait that runs out is [`Adoption::Busy`], never a reason to restore an older record instead. The
    /// wait belongs to the restore pass and is shared by every record, so a stuck transaction delays it once,
    /// not once per theme; a record reached after it still gets one try. The deadline itself lives in
    /// craft-platform, with the filesystem work it bounds, so this crate reads no clock to wait.
    pub(super) fn adopt(
        &self,
        doc: u64,
        left: &Leftover,
        #[cfg_attr(target_arch = "wasm32", allow(unused_variables, reason = "only the recovery folder waits, and it is native only"))]
        wait: &AdoptionWait,
    ) -> Adoption {
        match (self, &left.origin) {
            #[cfg(not(target_arch = "wasm32"))]
            (Backend::Recovery { store, .. }, Origin::Recovery(entry)) => {
                #[cfg(feature = "testing")]
                if let Backend::Recovery { probe: Some(probe), .. } = self {
                    probe.adopting(doc);
                }
                #[cfg(feature = "testing")]
                let probe = match self {
                    Backend::Recovery { probe, .. } => probe.clone(),
                    _ => None,
                };
                match store.try_adopt_waiting(doc, entry, wait, || {
                    #[cfg(feature = "testing")]
                    if let Some(probe) = &probe {
                        probe.ownership_busy(doc);
                    }
                }) {
                    Ok(()) => Adoption::Adopted,
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => Adoption::Busy,
                    Err(_) => Adoption::Unavailable,
                }
            }
            (Backend::Settings(settings), Origin::Settings(left)) => {
                if settings.adopt(doc, left) {
                    Adoption::Adopted
                } else {
                    Adoption::Unavailable
                }
            }
            #[cfg(feature = "testing")]
            (Backend::Probe(_), _) => Adoption::Adopted,
            #[cfg(not(target_arch = "wasm32"))]
            _ => Adoption::Adopted,
        }
    }

    /// Removes `left`; false when it is still there: the removal failed, or, in the settings item, another window of
    /// the app wrote a record under its key since this one read it.
    pub(super) fn remove(&self, left: &Leftover) -> bool {
        match (self, &left.origin) {
            #[cfg(not(target_arch = "wasm32"))]
            (Backend::Recovery { store, .. }, Origin::Recovery(entry)) => store.remove(entry).is_ok(),
            (Backend::Settings(settings), Origin::Settings(left)) => settings.remove(left),
            #[cfg(feature = "testing")]
            (Backend::Probe(_), _) => true,
            #[cfg(not(target_arch = "wasm32"))]
            _ => true,
        }
    }
}

/// What the settings item holds: the newest record of each library theme, by the theme's id, and of each theme file,
/// by `<id>:<path>`. A record is a table of its `revision` and its `record`, as JSON text; it is read as any value, so
/// one that is something else keeps its key.
#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct DraftBox {
    records: BTreeMap<String, Value>,
}

impl Settings for DraftBox {
    const APP_ID: &'static str = "craft-theme-drafts";
    const SCHEMA_VERSION: u32 = 1;
}

/// The JSON text of the record `stored`; none when it is not a record.
fn text_of(stored: &Value) -> Option<&str> {
    stored.get("record")?.as_str()
}

/// The record `stored` as [`super::Drafts`] wrote it; none when it does not decode.
fn decoded(stored: &Value) -> Option<super::Record> {
    serde_json::from_str(text_of(stored)?).ok()
}

/// The key of the document whose record `stored` is, which is under `key`: another one only for a theme file's record
/// that an earlier version kept under the bare theme id.
fn own_key(key: &str, stored: &Value) -> String {
    let record = if key.contains(':') { None } else { decoded(stored) };
    record.map_or_else(|| key.to_owned(), |record| super::key_of(&record.source, record.path.as_deref()))
}

impl DraftBox {
    /// Puts each theme file's record that an earlier version kept under the bare theme id under the file's own key. One
    /// beside a record of the same file under that key is the older of the two and is dropped, unless the other does not
    /// restore.
    fn settle(&mut self) {
        let keys: Vec<(String, String)> = self.records.iter().map(|(key, stored)| (key.clone(), own_key(key, stored))).collect();
        for (key, own) in keys.into_iter().filter(|(key, own)| key != own) {
            let Some(stored) = self.records.remove(&key) else { continue };
            if self.records.get(&own).and_then(decoded).is_none_or(|record| record.restore().is_none()) {
                self.records.insert(own, stored);
            }
        }
    }

    /// Gives each record that is not one as `known` has it.
    fn repair(&mut self, known: &DraftBox) {
        for (key, stored) in &mut self.records {
            let is_record = text_of(stored).is_some() && stored.get("revision").is_some_and(Value::is_u64);
            if !is_record && let Some(known) = known.records.get(key) {
                *stored = known.clone();
            }
        }
    }

    /// Whether `held` is still here as this window read or wrote it.
    fn holds(&self, held: &Held) -> bool {
        self.records.get(&held.key) == Some(&held.stored)
    }
}

/// A record of the settings item as this window read or wrote it, and its document's key.
#[derive(Clone)]
struct Held {
    key: String,
    stored: Value,
}

/// The files of one change of the item: what the change writes replaces the text it was read from, or nothing. Every
/// read after the first fails when another window of the app has changed the item since, and the item is read again just
/// before the backup, the write and the move of a damaged item. The change holds the files' lock, so on disk no window
/// comes between; browser storage has no lock across tabs, so there the last read and the write run one after the other
/// in one call, as `craft-theme-store`'s browser storage does.
struct Unchanged {
    files: Arc<dyn SettingsFiles>,
    /// The item's text as the change read it, once it has.
    seen: Mutex<Option<Option<String>>>,
}

impl SettingsFiles for Unchanged {
    fn read_bytes(&self, path: &Path) -> io::Result<Option<Vec<u8>>> {
        self.files.read_bytes(path)
    }

    fn read(&self, path: &Path) -> io::Result<Option<String>> {
        let text = self.files.read(path)?;
        if *lock(&self.seen).get_or_insert_with(|| text.clone()) != text {
            return Err(io::Error::other("another window of the app changed the theme drafts"));
        }
        Ok(text)
    }

    fn write(&self, path: &Path, text: &str) -> io::Result<()> {
        self.read(path)?;
        self.files.write(path, text)
    }

    fn move_aside(&self, path: &Path) -> io::Result<PathBuf> {
        self.read(path)?;
        let moved = self.files.move_aside(path)?;
        *lock(&self.seen) = Some(None);
        Ok(moved)
    }

    fn write_backup(&self, path: &Path, text: &str) -> io::Result<()> {
        self.read(path)?;
        self.files.write_backup(path, text)
    }

    fn create_dir(&self, dir: &Path) -> io::Result<()> {
        self.files.create_dir(dir)
    }

    /// [`SettingsBox::open`] has checked the folder, and a write that fails is reported.
    fn check_writable(&self, _dir: &Path) -> io::Result<()> {
        Ok(())
    }
}

/// The item as this window last read or wrote it.
struct Known {
    item: DraftBox,
    /// A damaged item was moved aside and nothing has been written since: a missing item says nothing about the records.
    lost: bool,
}

/// How many times a change is tried, each time from a new read of the item.
const ATTEMPTS: usize = 3;

/// The records as one settings item. A library theme and a theme file each have one record, so a later run's write
/// for one replaces the earlier run's without the document ids of the two runs having to agree. Other windows of the
/// app change the item too, so nothing is decided on what this one remembers: every change reads the item, is made to
/// what it holds, and is written only over the text it was read from.
pub(super) struct SettingsBox {
    /// What a damaged item is written back from.
    known: Mutex<Known>,
    /// The record each document of this run wrote or adopted.
    held: Mutex<HashMap<u64, Held>>,
    dir: PathBuf,
    files: Arc<dyn SettingsFiles>,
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
        let known = Known { item: store.get().clone(), lost: false };
        Ok(SettingsBox { known: Mutex::new(known), held: Mutex::default(), dir, files })
    }

    /// Makes `change` to the records the item holds now and writes them. An attempt that fails, also because another
    /// window changed the item meanwhile, writes nothing, and the next one makes `change` again to what the item holds
    /// then. An error is what the last attempt said.
    fn change(&self, mut change: impl FnMut(&mut DraftBox)) -> Result<(), String> {
        let mut known = lock(&self.known);
        let mut result = Ok(());
        for _ in 0..ATTEMPTS {
            result = self.attempt(&mut known, &mut change);
            if result.is_ok() {
                break;
            }
        }
        result
    }

    /// One attempt of [`change`](Self::change). A damaged item says nothing about the records, so the change is made to
    /// what this window last knew of them.
    fn attempt(&self, known: &mut Known, change: &mut impl FnMut(&mut DraftBox)) -> Result<(), String> {
        let _lock = self.files.lock(&self.dir.join(CONFIG_FILE));
        let files = Arc::new(Unchanged { files: Arc::clone(&self.files), seen: Mutex::default() });
        let (mut store, report) = SettingsStore::<DraftBox>::open_with(OpenOptions::new(Location::Dir(self.dir.clone())).files(files));
        if let Some(reason) = &report.read_only {
            return Err(reason.to_string());
        }
        // The records are the item's one section, so an error in a section means that they are no table.
        known.lost = report.damaged.is_some() || !report.section_errors.is_empty() || (known.lost && report.source == Source::Defaults);
        if !known.lost {
            let mut item = store.get().clone();
            item.repair(&known.item);
            known.item = item;
        }
        let mut item = known.item.clone();
        item.settle();
        change(&mut item);
        store.set(item.clone());
        if store.is_dirty() {
            store.flush().map_err(|error| error.to_string())?;
        }
        *known = Known { item, lost: false };
        Ok(())
    }

    /// Writes document `doc`'s record under `key`, over any record there, and removes the record the document wrote or
    /// adopted under another key.
    fn write(&self, doc: u64, key: &str, revision: u64, bytes: &[u8]) -> Result<(), String> {
        let text = std::str::from_utf8(bytes).map_err(|error| error.to_string())?;
        let stored = serde_json::json!({ "revision": revision, "record": text });
        let before = lock(&self.held).get(&doc).cloned();
        self.change(|item| {
            if let Some(before) = before.as_ref().filter(|before| item.holds(before)) {
                item.records.remove(&before.key);
            }
            item.records.insert(key.to_owned(), stored.clone());
        })?;
        lock(&self.held).insert(doc, Held { key: key.to_owned(), stored });
        Ok(())
    }

    /// Removes the record document `doc` wrote or adopted. A record another window of the app has written there since
    /// stays: it holds that window's newer draft. When the removal cannot be written, the document keeps its record, so
    /// a later discard removes it.
    fn discard(&self, doc: u64) -> Result<(), String> {
        let Some(held) = lock(&self.held).get(&doc).cloned() else { return Ok(()) };
        self.take(&held)?;
        lock(&self.held).remove(&doc);
        Ok(())
    }

    /// Removes the record `left`, unless another window of the app wrote one there since or a document of this run holds
    /// its key: `left` is then that document's older record, which the change that adopted the newer one dropped. False
    /// when a record is still there.
    fn remove(&self, left: &Held) -> bool {
        let adopted = lock(&self.held).values().any(|held| held.key == left.key);
        !adopted && self.take(left).is_ok_and(|gone| gone)
    }

    /// Removes `held` when the item still has it as this window read or wrote it. Returns whether its key is free now.
    fn take(&self, held: &Held) -> Result<bool, String> {
        let mut gone = false;
        self.change(|item| {
            if item.holds(held) {
                item.records.remove(&held.key);
            }
            gone = !item.records.contains_key(&held.key);
        })?;
        Ok(gone)
    }

    /// The records as this window last read them, those of theme files under their own keys first: one an earlier version
    /// kept under the bare theme id comes after a newer one of the same file, and is its duplicate.
    fn leftovers(&self) -> Vec<Leftover> {
        let records = lock(&self.known).item.records.clone();
        let (own, bare): (Vec<_>, Vec<_>) = records.into_iter().partition(|(key, _)| key.contains(':'));
        let left = |(key, stored): (String, Value)| Leftover {
            bytes: Some(text_of(&stored).unwrap_or_default().as_bytes().to_vec()),
            origin: Origin::Settings(Held { key: own_key(&key, &stored), stored }),
        };
        own.into_iter().chain(bare).map(left).collect()
    }

    /// Adopts the record `left` for document `doc`, moving it to the document's own key when an earlier version kept it
    /// under the bare theme id. When the move cannot be written, a later change makes it. False, with the item as the
    /// other window left it, when another window of the app has changed or removed the record since this one read it.
    fn adopt(&self, doc: u64, left: &Held) -> bool {
        // An item that cannot be read does not tell that the record changed.
        let mut there = true;
        let _ = self.change(|item| there = item.holds(left));
        if there {
            lock(&self.held).insert(doc, left.clone());
        }
        there
    }
}
