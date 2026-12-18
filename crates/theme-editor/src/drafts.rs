//! Unsaved drafts across runs: each dirty editable session's draft is a record, written on the suite's autosave timer
//! and restored, without asking, at the next start. The records are files in the app's recovery folder, or, where there
//! is no folder (the web), one item of the settings store.
//!
//! A record is a small JSON envelope: the theme's id, the stamp of the file the draft is based on, the path of that
//! file when it is outside the library, the base and the draft as theme file text, and, for each companion the theme
//! names (its icon pack and app-icon set) that has changes, that companion's base and draft as file text. The recovery store keys records
//! by document id: each document gets one for the run, and a restored record's key is adopted, so the next write
//! replaces it. The settings item keeps one record per theme.

use crate::session::RestoredCompanion;
use crate::{Companion, CompanionFile, CompanionSource, SessionKey, Sessions, ThemeSession, ThemeSource};
use craft_host::time::Instant;
use craft_host::{Files, Jobs};
use craft_theme::format;
use craft_theme_store::FileStamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

mod backend;
use backend::{Backend, SettingsBox};
use craft_platform::autosave::{Autosave, AutosaveDoc};
use craft_settings::SettingsFiles;
use std::path::PathBuf;

/// The extension of a draft record.
pub const EXTENSION: &str = "themedraft";

/// How long after a change a draft is written at the latest.
pub const INTERVAL: Duration = Duration::from_secs(1);

/// The most the browser's storage item of the drafts may hold; a write that would pass it fails, and the host shows
/// the failure once.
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
    result: Result<(), String>,
}

/// The drafts of a run: the record store, the autosave timer and the document id of each theme.
pub struct Drafts {
    store: Arc<Backend>,
    timer: Autosave,
    docs: BTreeMap<SessionKey, u64>,
    /// Per document, a count `discard` bumps; a write job started under an older count is stale and writes nothing.
    generations: BTreeMap<u64, Arc<AtomicU64>>,
    sent: Sender<Written>,
    written: Receiver<Written>,
    /// What the last failed write said, for the host to show once.
    note: Option<String>,
}

impl Drafts {
    /// The drafts in the recovery folder `dir`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn open(dir: impl Into<PathBuf>) -> std::io::Result<Drafts> {
        Ok(Drafts::over(Backend::Recovery(Box::new(craft_platform::autosave::RecoveryStore::open(dir)?))))
    }

    /// The drafts in one item of the settings kept in `dir` of `files`: the way the web keeps them, in browser
    /// storage (`Drafts::open_browser` on wasm). An error when that item cannot be written.
    pub fn in_settings(dir: impl Into<PathBuf>, files: Arc<dyn SettingsFiles>) -> std::io::Result<Drafts> {
        Ok(Drafts::over(Backend::Settings(Box::new(SettingsBox::open(dir.into(), files)?))))
    }

    /// The drafts in the browser's local storage, under [`BROWSER_LIMIT`] bytes.
    #[cfg(target_arch = "wasm32")]
    pub fn open_browser() -> std::io::Result<Drafts> {
        Drafts::in_settings("craft-theme-drafts", Arc::new(craft_settings::LocalStorageFiles::new(BROWSER_LIMIT)))
    }

    fn over(store: Backend) -> Drafts {
        let (sent, written) = channel();
        Drafts {
            store: Arc::new(store),
            timer: Autosave::new(Some(INTERVAL)),
            docs: BTreeMap::new(),
            generations: BTreeMap::new(),
            sent,
            written,
            note: None,
        }
    }

    /// The document id of the session of `key` in this run.
    fn doc(&mut self, key: SessionKey) -> u64 {
        let next = self.docs.len() as u64 + 1;
        let doc = *self.docs.entry(key).or_insert(next);
        self.generations.entry(doc).or_default();
        doc
    }

    /// Marks the writes of `doc` that are already running as stale.
    fn invalidate(&self, doc: u64) {
        if let Some(generation) = self.generations.get(&doc) {
            generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// The sessions of the drafts earlier runs left, read through `files`, the newest record of each document. Each
    /// record's key is adopted, so the session's next write replaces it; an older record of the same theme is removed,
    /// and so is a record no session comes from, with a note. A record that cannot be read now stays for the next run.
    pub fn restore(&mut self, files: &dyn Files) -> Vec<ThemeSession> {
        let mut restored: Vec<ThemeSession> = Vec::new();
        for left in self.store.leftovers(files) {
            let Some(bytes) = left.bytes.as_deref() else { continue };
            let Some(session) = serde_json::from_slice::<Record>(bytes).ok().and_then(|record| record.restore()) else {
                self.store.remove(&left);
                self.note = Some("A theme draft could not be restored and was removed".to_owned());
                continue;
            };
            if restored.iter().any(|kept| kept.key() == session.key()) {
                self.store.remove(&left);
                continue;
            }
            let doc = self.doc(session.key());
            self.store.adopt(doc, &left);
            self.timer.mark_autosaved(doc, session.revision());
            restored.push(session);
        }
        restored
    }

    /// Writes the drafts the timer says are due, on `jobs`, and discards the records of drafts that turned clean.
    /// Returns when the next write is due, for the host's `tick`.
    pub fn tick(&mut self, now: Instant, sessions: &Sessions, jobs: &dyn Jobs) -> Option<Instant> {
        while let Ok(written) = self.written.try_recv() {
            if let Some(note) = self.timer.finished(written.doc, written.revision, written.result) {
                self.note = Some(note);
            }
        }
        let editable: Vec<&ThemeSession> = sessions.iter().filter(|session| !session.is_read_only()).collect();
        let docs: Vec<AutosaveDoc> = editable
            .iter()
            .map(|session| AutosaveDoc { id: self.doc(session.key()), revision: session.revision(), dirty: session.is_dirty() })
            .collect();
        let due = self.timer.due(now, docs.iter().copied());
        for doc in due.discard {
            self.invalidate(doc);
            self.store.discard(doc);
        }
        for doc in due.save {
            let Some((session, revision)) = editable.iter().zip(&docs).find(|(_, d)| d.id == doc).map(|(session, d)| (*session, d.revision)) else {
                continue;
            };
            let bytes = match record_bytes(session) {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = self.sent.send(Written { doc, revision, result: Err(error) });
                    continue;
                }
            };
            let name = session.id().as_str().to_owned();
            let (store, sent) = (Arc::clone(&self.store), self.sent.clone());
            let generation = Arc::clone(self.generations.entry(doc).or_default());
            let started = generation.load(Ordering::SeqCst);
            jobs.spawn(
                "theme-draft",
                Box::new(move || {
                    if generation.load(Ordering::SeqCst) != started {
                        return;
                    }
                    let result = store.write(doc, &name, revision, &bytes);
                    let _ = sent.send(Written { doc, revision, result });
                }),
            );
        }
        self.timer.deadline()
    }

    /// Writes the record of every editable session with changes now, on this thread: what the app does as it quits, so
    /// the edits of the last interval are kept too. A write already running for such a session writes nothing.
    pub fn flush(&mut self, sessions: &Sessions) {
        for session in sessions.iter().filter(|session| !session.is_read_only() && session.is_dirty()) {
            let doc = self.doc(session.key());
            self.invalidate(doc);
            let (revision, name) = (session.revision(), session.id().as_str().to_owned());
            match record_bytes(session).and_then(|bytes| self.store.write(doc, &name, revision, &bytes)) {
                Ok(()) => self.timer.mark_autosaved(doc, revision),
                Err(error) => self.note = Some(error),
            }
        }
    }

    /// Removes the record of the session of `key`, whose draft was saved or dropped.
    pub fn discard(&mut self, key: impl Into<SessionKey>) {
        if let Some(&doc) = self.docs.get(&key.into()) {
            self.timer.forget(doc);
            self.invalidate(doc);
            self.store.discard(doc);
        }
    }

    /// What the last failed write said, once.
    pub fn take_note(&mut self) -> Option<String> {
        self.note.take()
    }
}

/// The record of `session`'s draft, as the store keeps it.
fn record_bytes(session: &ThemeSession) -> Result<Vec<u8>, String> {
    let record = Record::of(session).ok_or_else(|| "the draft is not a valid theme".to_owned())?;
    serde_json::to_vec(&record).map_err(|error| error.to_string())
}
