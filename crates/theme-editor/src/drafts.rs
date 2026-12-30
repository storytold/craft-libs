//! Unsaved drafts across runs: each dirty editable session's draft is a record, written on the suite's autosave timer
//! and restored, without asking, at the next start. The records are files in the app's recovery folder, or, where there
//! is no folder (the web), items of the browser's storage, one per record. A host with files of its own can keep them in
//! one item of the settings store.
//!
//! A record is a small JSON envelope: the theme's id, the stamp of the file the draft is based on, the path of that
//! file when it is outside the library, the base and the draft as theme file text, and, for each companion the theme
//! names (its icon pack and app-icon set) that has changes, that companion's base and draft as file text. The recovery store keys records
//! by document id: each document gets one for the run, and a restored record's key is adopted, so the next write
//! replaces it. The settings item keys a library theme's record by the theme's id and a theme file's record by
//! `<id>:<path>`, so two documents of one theme keep separate records. A theme file's record kept under the bare id
//! moves to `<id>:<path>` with the next change of the item. Browser storage keeps a library theme's record under the
//! theme's id and a theme file's under `:<path>`.

use crate::session::RestoredCompanion;
use crate::{Companion, CompanionFile, CompanionSource, SessionKey, Sessions, ThemeSession, ThemeSource};
use craft_host::time::Instant;
use craft_host::{Files, Jobs};
use craft_theme::format;
use craft_theme_store::FileStamp;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering, fence};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError};
use std::time::Duration;

mod backend;
mod items;
#[cfg(feature = "testing")]
pub mod testing;
use backend::{Backend, SettingsBox};
use craft_platform::autosave::{Autosave, AutosaveDoc};
use craft_platform::logs::crash;
use craft_settings::{Items, SettingsFiles};
use items::ItemsBox;
use std::path::PathBuf;

/// The extension of a draft record.
pub const EXTENSION: &str = "themedraft";

/// How long after a change a draft is written at the latest.
pub const INTERVAL: Duration = Duration::from_secs(1);

/// The most bytes the draft records may take in the browser's storage; a write that would pass it fails, and the host
/// shows the failure once.
#[cfg(target_arch = "wasm32")]
pub const BROWSER_LIMIT: usize = 2 << 20;

/// What a record holds.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Record {
    /// The id of the theme the draft edits.
    pub(crate) source: String,
    /// The stamp of the file the draft is based on.
    pub(crate) stamp: FileStamp,
    /// The theme file outside the library the draft is based on; none for a library theme.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<PathBuf>,
    /// The file the draft is based on, as theme file text.
    pub(crate) base: String,
    /// The draft, as theme file text.
    pub(crate) draft: String,
    /// The icon pack the draft names, while it has changes; none for a record without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) pack: Option<CompanionPart>,
    /// The app-icon set the draft names, while it has changes; none for a record without one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) app_icons: Option<CompanionPart>,
}

/// A companion part of a record: the companion's saved version and its draft, as file text, and where the saved
/// version comes from.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct CompanionPart {
    /// The stamp of the library file the draft is based on; none for a copy a theme file carries or a new companion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stamp: Option<FileStamp>,
    /// The companion was made in the session and has no file yet.
    #[serde(default)]
    pub(crate) new: bool,
    /// The companion's saved version, as file text.
    pub(crate) base: String,
    /// The draft, as file text.
    pub(crate) draft: String,
}

impl CompanionPart {
    /// The part of `session`'s draft of `companion`: none while it has no changes; `None` when it does not write.
    fn of(session: &ThemeSession, companion: Companion) -> Option<Option<CompanionPart>> {
        let Some((base, source, draft)) = session.companion_record(companion) else { return Some(None) };
        let (stamp, new) = match source {
            CompanionSource::Library { stamp } => (Some(stamp), false),
            CompanionSource::New => (None, true),
            _ => (None, false),
        };
        Some(Some(CompanionPart { stamp, new, base: base.write().ok()?, draft: draft.write().ok()? }))
    }

    fn restore(&self, companion: Companion) -> Option<RestoredCompanion> {
        let base = CompanionFile::parse(companion, self.base.as_bytes()).ok()?;
        let draft = CompanionFile::parse(companion, self.draft.as_bytes()).ok()?;
        let source = match (self.stamp, self.new) {
            (Some(stamp), _) => CompanionSource::library(stamp),
            (None, true) => CompanionSource::New,
            (None, false) => CompanionSource::Embedded,
        };
        (draft.id() == base.id()).then_some(RestoredCompanion { base, source, draft })
    }
}

impl Record {
    /// The record of `session`'s draft; none for a read-only session or a theme that does not write.
    pub(crate) fn of(session: &ThemeSession) -> Option<Record> {
        let stamp = session.stamp()?;
        let path = session.path().map(|path| path.to_path_buf());
        Some(Record {
            source: session.id().as_str().to_owned(),
            stamp,
            path,
            base: session.saved_file().ok()?,
            draft: session.draft_file().ok()?,
            pack: CompanionPart::of(session, Companion::IconPack)?,
            app_icons: CompanionPart::of(session, Companion::AppIcons)?,
        })
    }

    /// The session the record restores: the base, with the draft as one undo step over it.
    pub(crate) fn restore(&self) -> Option<ThemeSession> {
        // A theme file outside the library may carry embedded sets; a library file never does.
        let read = if self.path.is_some() { format::parse_shared } else { format::parse };
        let base = read(self.base.as_bytes()).ok()?;
        let draft = read(self.draft.as_bytes()).ok()?;
        let source = match &self.path {
            Some(path) => ThemeSource::file(path.as_path(), self.stamp),
            None => ThemeSource::library(self.stamp),
        };
        let mut companions = Vec::new();
        for (part, companion) in [(&self.pack, Companion::IconPack), (&self.app_icons, Companion::AppIcons)] {
            if let Some(part) = part {
                companions.push(part.restore(companion)?);
            }
        }
        if base.theme.id.as_str() != self.source || draft.theme.id != base.theme.id {
            return None;
        }
        ThemeSession::restored(base, source, draft.theme, companions)
    }
}

/// A finished write: the document, the draft revision it holds, and how it went.
struct Written {
    doc: u64,
    revision: u64,
    /// The lane's generation as the write was started.
    generation: u64,
    result: Result<(), String>,
}

/// Why a write failed whose job ended without a result.
const NOT_FINISHED: &str = "the background write did not finish";
/// Why a write failed that panicked.
const PANICKED: &str = "the background write stopped unexpectedly";

/// Reports how a write job went. Dropped without a result (the host could not start the job, or the job panicked
/// outside the write), it reports the write as failed, so the timer writes the draft again. [`Drafts::collect`] does not
/// tell the timer about a job that a discard or a flush has replaced.
struct WriteReport {
    doc: u64,
    revision: u64,
    generation: u64,
    /// None once the result is sent.
    sent: Option<Sender<Written>>,
}

impl WriteReport {
    fn send(&mut self, result: Result<(), String>) {
        if let Some(sent) = self.sent.take() {
            let _ = sent.send(Written { doc: self.doc, revision: self.revision, generation: self.generation, result });
        }
    }
}

impl Drop for WriteReport {
    fn drop(&mut self) {
        self.send(Err(NOT_FINISHED.to_owned()));
    }
}

/// The drafts of a run: the record store, the autosave timer and the document id of each theme.
pub struct Drafts {
    store: Arc<Backend>,
    timer: Autosave,
    docs: BTreeMap<SessionKey, u64>,
    /// Per document, the order of the changes to its record.
    lanes: BTreeMap<u64, Arc<Lane>>,
    sent: Sender<Written>,
    written: Receiver<Written>,
    /// The revision of the last write job of each document.
    started: BTreeMap<u64, u64>,
    /// The lane's generation of each document's write job that has not reported yet.
    running: BTreeMap<u64, u64>,
    /// When the host looks at how the running write jobs went; none while there are none.
    look: Option<Instant>,
    /// What the last write of each document said when it failed; a retry that fails the same way is not noted again.
    failing: BTreeMap<u64, String>,
    /// The documents whose last removal failed, or was left to a write that was running.
    unremoved: BTreeSet<u64>,
    /// What the last failed write or removal said, for the host to show once, and the document when a write job said it.
    note: Option<(Option<u64>, String)>,
}

impl Drafts {
    /// The drafts in the recovery folder `dir`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(dir: impl Into<PathBuf>) -> std::io::Result<Drafts> {
        Ok(Drafts::over(Backend::Recovery(Box::new(craft_platform::autosave::RecoveryStore::open(dir)?))))
    }

    /// The drafts in one item of the settings kept in `dir` of `files`. An error when that item cannot be written.
    /// Browser storage has no lock across tabs, so there use [`Drafts::in_items`].
    pub fn in_settings(dir: impl Into<PathBuf>, files: Arc<dyn SettingsFiles>) -> std::io::Result<Drafts> {
        Ok(Drafts::over(Backend::Settings(Box::new(SettingsBox::open(dir.into(), files)?))))
    }

    /// The drafts in `items`, one item per draft under keys that start with `prefix`: the way the web keeps them, in
    /// browser storage (`Drafts::open_browser` on wasm). Nothing else may keep an item under `prefix`. A write
    /// that would take the drafts over `limit` bytes together fails; two tabs that write at the same moment can pass it.
    /// An error when the items cannot be listed.
    pub fn in_items(prefix: impl Into<String>, items: Arc<dyn Items>, limit: usize) -> std::io::Result<Drafts> {
        Ok(Drafts::over(Backend::Items(Box::new(ItemsBox::open(prefix.into(), items, limit)?))))
    }

    /// The drafts in the browser's local storage, under [`BROWSER_LIMIT`] bytes.
    #[cfg(target_arch = "wasm32")]
    pub fn open_browser() -> std::io::Result<Drafts> {
        Drafts::in_items("craft-theme-drafts/records/", Arc::new(craft_settings::LocalStorage), BROWSER_LIMIT)
    }

    fn over(store: Backend) -> Drafts {
        let (sent, written) = channel();
        Drafts {
            store: Arc::new(store),
            timer: Autosave::new(Some(INTERVAL)),
            docs: BTreeMap::new(),
            lanes: BTreeMap::new(),
            sent,
            written,
            started: BTreeMap::new(),
            running: BTreeMap::new(),
            look: None,
            failing: BTreeMap::new(),
            unremoved: BTreeSet::new(),
            note: None,
        }
    }

    /// The document id of the session of `key` in this run.
    fn doc(&mut self, key: SessionKey) -> u64 {
        let next = self.docs.len() as u64 + 1;
        let doc = *self.docs.entry(key).or_insert(next);
        self.lanes.entry(doc).or_default();
        doc
    }

    /// The lane of `doc`.
    fn lane(&mut self, doc: u64) -> Arc<Lane> {
        Arc::clone(self.lanes.entry(doc).or_default())
    }

    /// Removes the record of `doc` without waiting: a write of it that is running removes it as it finishes, and one
    /// that has not started writes nothing. It takes the place of an earlier removal that failed.
    fn remove(&mut self, doc: u64) {
        self.failing.remove(&doc);
        if self.lane(doc).remove(&self.store, doc) {
            self.unremoved.remove(&doc);
            self.timer.discarded(doc, Ok(()));
        } else {
            // The running write does not wake the host when its removal fails, so the timer makes the removal again.
            self.unremoved.insert(doc);
            self.timer.discarded(doc, Err(String::new()));
        }
    }

    /// Reads how the write jobs and the removals went: the timer makes a removal that failed again at its next interval.
    fn collect(&mut self) {
        // The failures are taken before the writes are read and noted after: a write reports before the removal left to
        // it runs, so the write before each failure taken is read here, and none clears a failure read earlier.
        let failed: Vec<(u64, String)> = self.lanes.iter().filter_map(|(&doc, lane)| Some((doc, lane.failed().take()?))).collect();
        self.store.collecting();
        while let Ok(written) = self.written.try_recv() {
            if self.running.get(&written.doc) == Some(&written.generation) {
                self.running.remove(&written.doc);
            }
            if written.result.is_ok() {
                // The written record replaced the one a failed removal left.
                self.unremoved.remove(&written.doc);
                self.failing.remove(&written.doc);
            }
            if self.lanes.get(&written.doc).is_none_or(|lane| lane.generation.load(Ordering::SeqCst) != written.generation) {
                // The discard or the flush that replaced the write ended it for the timer, which may be waiting for a
                // later write of the same revision.
                continue;
            }
            if let Some(note) = self.timer.finished(written.doc, written.revision, written.result)
                && self.failing.get(&written.doc) != Some(&note)
            {
                self.failing.insert(written.doc, note.clone());
                self.set_note(Some(written.doc), note);
            }
        }
        for (doc, error) in failed {
            self.set_note(None, format!("A theme draft could not be removed: {error}"));
            self.unremoved.insert(doc);
            self.timer.discarded(doc, Err(error));
        }
    }

    /// The sessions of the drafts earlier runs left, read through `files`, the newest record of each document. Each
    /// record's key is adopted, so the session's next write replaces it; an older record of the same theme is removed,
    /// and so is a record no session comes from, with a note. A record that cannot be read now stays for a later restore,
    /// with a note, and so do all of them when browser storage cannot be listed. A record in the settings item or in browser storage that another window of the app has changed, moved or removed
    /// since this one read it is left to that window. A record in browser storage is read once more to tell; when that
    /// read fails, the record stays for a later restore, with a note.
    pub fn restore(&mut self, files: &dyn Files) -> Vec<ThemeSession> {
        let mut restored: Vec<ThemeSession> = Vec::new();
        let records = match self.store.leftovers(files) {
            Ok(records) => records,
            Err(error) => {
                self.set_note(None, format!("The theme drafts could not be restored: {error}"));
                return restored;
            }
        };
        for left in records {
            let bytes = match &left.bytes {
                Ok(bytes) => bytes,
                Err(error) => {
                    self.set_note(None, format!("A theme draft could not be restored: {error}"));
                    continue;
                }
            };
            let Some(session) = serde_json::from_slice::<Record>(bytes).ok().and_then(|record| record.restore()) else {
                let note = if self.store.remove(&left) {
                    "A theme draft could not be restored and was removed"
                } else {
                    "A theme draft could not be restored"
                };
                self.set_note(None, note.to_owned());
                continue;
            };
            if restored.iter().any(|kept| kept.key() == session.key()) {
                let _ = self.store.remove(&left);
                continue;
            }
            let doc = self.doc(session.key());
            match self.store.adopt(doc, &left) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(error) => {
                    self.set_note(None, format!("A theme draft could not be restored: {error}"));
                    continue;
                }
            }
            self.timer.mark_autosaved(doc, session.revision());
            restored.push(session);
        }
        restored
    }

    /// Writes the drafts the timer says are due, on `jobs`, and discards the records of drafts that turned clean.
    /// A write that fails, also because its job could not start or panicked, is noted by the tick that reads it, and its
    /// draft is written again at the next interval; a retry that fails the same way is not noted again. Returns when the next write is due, or when to look at how a running
    /// one went, for the host's `tick`: a write job does not wake the host.
    pub fn tick(&mut self, now: Instant, sessions: &Sessions, jobs: &dyn Jobs) -> Option<Instant> {
        self.collect();
        let editable: Vec<&ThemeSession> = sessions.iter().filter(|session| !session.is_read_only()).collect();
        let docs: Vec<AutosaveDoc> = editable
            .iter()
            .map(|session| AutosaveDoc { id: self.doc(session.key()), revision: session.revision(), dirty: session.is_dirty() })
            .collect();
        // A draft that is clean or closed has no write to try again.
        self.failing.retain(|&doc, _| docs.iter().any(|d| d.id == doc && d.dirty));
        // The timer drops a removal to make again while the draft is dirty; it is asked for again once the edit is undone.
        for &doc in &self.unremoved {
            if !docs.iter().any(|d| d.id == doc && d.dirty) {
                self.timer.discarded(doc, Err(String::new()));
            }
        }
        let due = self.timer.due(now, docs.iter().copied());
        for doc in due.discard {
            self.remove(doc);
        }
        for doc in due.save {
            let Some((session, revision)) = editable.iter().zip(&docs).find(|(_, d)| d.id == doc).map(|(session, d)| (*session, d.revision)) else {
                continue;
            };
            let lane = self.lane(doc);
            let generation = lane.generation.load(Ordering::SeqCst);
            let mut report = WriteReport { doc, revision, generation, sent: Some(self.sent.clone()) };
            let bytes = match record_bytes(session) {
                Ok(bytes) => bytes,
                Err(error) => {
                    report.send(Err(error));
                    continue;
                }
            };
            let (name, key) = (session.id().as_str().to_owned(), record_key(session));
            let store = Arc::clone(&self.store);
            self.started.insert(doc, revision);
            self.running.insert(doc, generation);
            jobs.spawn(
                "theme-draft",
                Box::new(move || {
                    let held = lane.hold(&store, doc);
                    if lane.generation.load(Ordering::SeqCst) != generation {
                        lane.let_go(held, &store, doc);
                        return;
                    }
                    // A panic is a failed write, and is not kept for the app's error window, which would open again with
                    // each retry.
                    let result = crash::catch(|| store.write(doc, &name, &key, revision, &bytes)).unwrap_or_else(|_| Err(PANICKED.to_owned()));
                    // Sent before letting go, so a flush that waited for this write reads it.
                    report.send(result);
                    lane.let_go(held, &store, doc);
                }),
            );
        }
        self.collect();
        // A write that a discard or a flush has replaced has nothing left to look at.
        self.running.retain(|doc, generation| self.lanes.get(doc).is_some_and(|lane| lane.generation.load(Ordering::SeqCst) == *generation));
        self.look = (!self.running.is_empty()).then(|| self.look.filter(|&at| at > now).unwrap_or(now + INTERVAL));
        self.timer.deadline().into_iter().chain(self.look).min()
    }

    /// Writes the record of every editable session with changes now, on this thread: what the app does as it quits, so
    /// the edits of the last interval are kept too. A write of such a session that is running finishes first, and one
    /// that has not started writes nothing. The records of clean editable sessions are removed, a removal that failed
    /// before is made again, and a removal left to a write that is running is made before this returns. After a write
    /// that fails here, `tick` writes the draft again.
    pub fn flush(&mut self, sessions: &Sessions) {
        self.collect();
        let editable: Vec<&ThemeSession> = sessions.iter().filter(|session| !session.is_read_only()).collect();
        let (dirty, clean): (Vec<&ThemeSession>, Vec<&ThemeSession>) = editable.into_iter().partition(|session| session.is_dirty());
        // A clean session has no draft to keep: its record goes, as at the next tick.
        for session in clean {
            if let Some(&doc) = self.docs.get(&session.key()) {
                self.timer.forget(doc);
                self.remove(doc);
            }
        }
        let docs: Vec<u64> = dirty.iter().map(|session| self.doc(session.key())).collect();
        for &doc in &docs {
            self.lane(doc).generation.fetch_add(1, Ordering::SeqCst);
        }
        for (&doc, lane) in &self.lanes {
            // A lane someone holds may be making a removal that has already cleared its flag.
            if docs.contains(&doc) || lane.removal.load(Ordering::SeqCst) || lane.record.try_lock().is_err() {
                let held = lane.hold(&self.store, doc);
                lane.let_go(held, &self.store, doc);
            }
        }
        // The writes that were running have ended. A removal that failed is made once more; a dirty session's write
        // replaces the record its failed removal left.
        self.collect();
        let again: Vec<u64> = self.unremoved.iter().copied().filter(|doc| !docs.contains(doc)).collect();
        for doc in again {
            self.remove(doc);
            let lane = self.lane(doc);
            let held = lane.hold(&self.store, doc);
            lane.let_go(held, &self.store, doc);
        }
        for (session, doc) in dirty.into_iter().zip(docs) {
            let lane = self.lane(doc);
            let held = lane.hold(&self.store, doc);
            let (revision, name, key) = (session.revision(), session.id().as_str().to_owned(), record_key(session));
            let result = record_bytes(session).and_then(|bytes| self.store.write(doc, &name, &key, revision, &bytes));
            lane.let_go(held, &self.store, doc);
            match result {
                Ok(()) => {
                    self.unremoved.remove(&doc);
                    self.failing.remove(&doc);
                    self.timer.mark_autosaved(doc, revision);
                }
                Err(error) => {
                    // The write job this flush replaced writes nothing and reports nothing: its write ends here, so
                    // the timer writes the draft again.
                    if let Some(&started) = self.started.get(&doc) {
                        let _ = self.timer.finished(doc, started, Err(error.clone()));
                    }
                    self.set_note(None, error);
                }
            }
        }
        self.collect();
    }

    /// Removes the record of the session of `key`, whose draft was saved or dropped, without waiting: a write of it
    /// that is running removes the record as it finishes, and one that has not started writes nothing.
    pub fn discard(&mut self, key: impl Into<SessionKey>) {
        if let Some(&doc) = self.docs.get(&key.into()) {
            self.timer.forget(doc);
            self.remove(doc);
        }
    }

    /// What the last failed write, removal or restore said, once.
    pub fn take_note(&mut self) -> Option<String> {
        self.note.take().map(|(_, note)| note)
    }

    /// Sets the note, said by a write job of `doc` or by something else. The failure of another document's write that the
    /// host has not read is lost with the note it replaces, so its next retry notes it again.
    fn set_note(&mut self, doc: Option<u64>, note: String) {
        if let Some((Some(lost), _)) = self.note.replace((doc, note))
            && doc != Some(lost)
        {
            self.failing.remove(&lost);
        }
    }
}

/// The order of the changes to one document's record. A write holds `record` from its generation check to its end, so a
/// flush waits for it and writes last. A discard does not wait: it asks for a removal, which whoever holds `record`
/// makes before letting go, and which the discard makes itself when nobody holds it.
#[derive(Default)]
struct Lane {
    /// Bumped by a discard or a flush; a write job started under an older value writes nothing.
    generation: AtomicU64,
    /// A removal asked for and not made yet.
    removal: AtomicBool,
    /// Held while the record is written or removed.
    record: Mutex<()>,
    /// What the last removal said when it failed.
    failed: Mutex<Option<String>>,
}

impl Lane {
    /// Holds the record, after the change of it that is running, and makes a removal asked for before.
    fn hold(&self, store: &Backend, doc: u64) -> MutexGuard<'_, ()> {
        let held = match self.record.try_lock() {
            Ok(held) => held,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                store.waiting(doc);
                self.record.lock().unwrap_or_else(PoisonError::into_inner)
            }
        };
        self.removed(store, doc);
        held
    }

    /// Lets go of the record, making a removal asked for while it was held, also one asked for as it was let go.
    fn let_go(&self, held: MutexGuard<'_, ()>, store: &Backend, doc: u64) {
        let mut held = Some(held);
        while let Some(guard) = held.take() {
            self.removed(store, doc);
            drop(guard);
            // Pairs with the fence in `remove`: a removal asked for while the record was held is seen here.
            fence(Ordering::SeqCst);
            if self.removal.load(Ordering::SeqCst) {
                held = self.record.try_lock().ok();
            }
        }
    }

    /// Removes the record now, or, while a change of it is running, leaves the removal to that change; a write that has
    /// not started writes nothing. Returns whether the removal was made here, also one that failed.
    fn remove(&self, store: &Backend, doc: u64) -> bool {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.removal.store(true, Ordering::SeqCst);
        fence(Ordering::SeqCst);
        let held = match self.record.try_lock() {
            Ok(held) => held,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => {
                store.deferred(doc);
                return false;
            }
        };
        self.let_go(held, store, doc);
        true
    }

    /// Makes the removal asked for, if any, and keeps what it said when it failed.
    fn removed(&self, store: &Backend, doc: u64) {
        if self.removal.swap(false, Ordering::SeqCst) {
            *self.failed() = store.discard(doc).err();
        }
    }

    /// What the last removal said, when it failed and [`Drafts`] has not read it yet.
    fn failed(&self) -> MutexGuard<'_, Option<String>> {
        self.failed.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The key of `session`'s record in the settings item; browser storage makes its key from it.
fn record_key(session: &ThemeSession) -> String {
    key_of(session.id().as_str(), session.path().map(|path| &**path))
}

/// The key in the settings item of the record of theme `id`: the id, and `<id>:<path>` for the theme file at `path`. A
/// theme id has no `:`, so the two forms do not collide. The path is written from its components, joined by the
/// platform's separator, with a drive letter in upper case, so two spellings of one path that the session's key treats
/// as equal (`a/./b` and `a/b`, `c:\a` and `C:\a`) give one key; a path that is not Unicode is written with its invalid
/// parts replaced.
pub(crate) fn key_of(id: &str, path: Option<&std::path::Path>) -> String {
    use std::path::{Component, Prefix};
    let Some(path) = path else { return id.to_owned() };
    let mut key = format!("{id}:");
    let mut after_name = false;
    for part in path.components() {
        if after_name {
            key.push(std::path::MAIN_SEPARATOR);
        }
        match part {
            // Written from the parsed prefix, which is what the session's key compares.
            Component::Prefix(prefix) => key.push_str(&match prefix.kind() {
                Prefix::Disk(letter) => format!("{}:", char::from(letter.to_ascii_uppercase())),
                Prefix::VerbatimDisk(letter) => format!(r"\\?\{}:", char::from(letter.to_ascii_uppercase())),
                Prefix::UNC(server, share) => format!(r"\\{}\{}", server.to_string_lossy(), share.to_string_lossy()),
                Prefix::VerbatimUNC(server, share) => format!(r"\\?\UNC\{}\{}", server.to_string_lossy(), share.to_string_lossy()),
                Prefix::Verbatim(name) => format!(r"\\?\{}", name.to_string_lossy()),
                Prefix::DeviceNS(name) => format!(r"\\.\{}", name.to_string_lossy()),
            }),
            _ => key.push_str(&part.as_os_str().to_string_lossy()),
        }
        after_name = !matches!(part, Component::Prefix(_) | Component::RootDir);
    }
    key
}

/// The record of `session`'s draft, as the store keeps it.
fn record_bytes(session: &ThemeSession) -> Result<Vec<u8>, String> {
    let record = Record::of(session).ok_or_else(|| "the draft is not a valid theme".to_owned())?;
    serde_json::to_vec(&record).map_err(|error| error.to_string())
}
