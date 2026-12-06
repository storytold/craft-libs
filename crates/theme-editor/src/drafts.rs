//! Unsaved drafts across runs: each dirty editable session's draft is a record in the app's recovery folder, written
//! on the suite's autosave timer and restored, without asking, at the next start.
//!
//! A record is a small JSON envelope: the theme's id, the stamp of the file the draft is based on, the path of that
//! file when it is outside the library, and the base and the draft as theme file text. The recovery store keys records
//! by document id: each document gets one for the run, and a restored record's key is adopted, so the next write
//! replaces it.

use crate::{SessionKey, Sessions, ThemeSession, ThemeSource};
use craft_host::{Files, Jobs};
use craft_platform::autosave::{Autosave, AutosaveDoc, RecoveryMeta, RecoveryStore};
use craft_theme::format;
use craft_theme_store::FileStamp;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

/// The extension of a draft record.
pub const EXTENSION: &str = "themedraft";

/// How long after a change a draft is written at the latest.
pub const INTERVAL: Duration = Duration::from_secs(1);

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
}

impl Record {
    /// The record of `session`'s draft; none for a read-only session or a theme that does not write.
    pub(crate) fn of(session: &ThemeSession) -> Option<Record> {
        let stamp = session.stamp()?;
        let path = session.path().map(|path| path.to_path_buf());
        Some(Record { source: session.id().as_str().to_owned(), stamp, path, base: session.saved_file().ok()?, draft: session.draft_file().ok()? })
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
        (base.theme.id.as_str() == self.source && draft.theme.id == base.theme.id).then(|| ThemeSession::restored(base, source, draft.theme))
    }
}

/// A finished write: the document, the draft revision it holds, and how it went.
struct Written {
    doc: u64,
    revision: u64,
    result: Result<(), String>,
}

/// The drafts of a run: the recovery store, the autosave timer and the document id of each theme.
pub struct Drafts {
    store: Arc<RecoveryStore>,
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
    pub fn open(dir: impl Into<PathBuf>) -> std::io::Result<Drafts> {
        let (sent, written) = channel();
        let store = Arc::new(RecoveryStore::open(dir)?);
        Ok(Drafts { store, timer: Autosave::new(Some(INTERVAL)), docs: BTreeMap::new(), generations: BTreeMap::new(), sent, written, note: None })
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
    /// record's key is adopted, so the session's next write replaces it; an older record of the same theme is removed.
    pub fn restore(&mut self, files: &dyn Files) -> Vec<ThemeSession> {
        let mut restored: Vec<ThemeSession> = Vec::new();
        for entry in self.store.leftovers() {
            if entry.meta.extension != EXTENSION {
                continue;
            }
            let session =
                files.read(&entry.path).ok().and_then(|bytes| serde_json::from_slice::<Record>(&bytes).ok()).and_then(|record| record.restore());
            let Some(session) = session else { continue };
            if restored.iter().any(|kept| kept.key() == session.key()) {
                let _ = self.store.remove(&entry);
                continue;
            }
            let doc = self.doc(session.key());
            self.store.adopt(doc, &entry);
            self.timer.mark_autosaved(doc, session.draft().revision().count);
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
            .map(|session| AutosaveDoc { id: self.doc(session.key()), revision: session.draft().revision().count, dirty: session.is_dirty() })
            .collect();
        let due = self.timer.due(now, docs.iter().copied());
        for doc in due.discard {
            self.invalidate(doc);
            let _ = self.store.discard(doc);
        }
        for doc in due.save {
            let Some((session, revision)) = editable.iter().zip(&docs).find(|(_, d)| d.id == doc).map(|(session, d)| (*session, d.revision)) else {
                continue;
            };
            let written = Record::of(session)
                .ok_or_else(|| "the draft is not a valid theme".to_owned())
                .and_then(|record| serde_json::to_vec(&record).map_err(|error| error.to_string()));
            let bytes = match written {
                Ok(bytes) => bytes,
                Err(error) => {
                    let _ = self.sent.send(Written { doc, revision, result: Err(error) });
                    continue;
                }
            };
            let meta =
                RecoveryMeta { name: session.id().as_str().to_owned(), original: None, extension: EXTENSION.to_owned(), revision, protected: false };
            let (store, sent) = (Arc::clone(&self.store), self.sent.clone());
            let generation = Arc::clone(self.generations.entry(doc).or_default());
            let started = generation.load(Ordering::SeqCst);
            jobs.spawn(
                "theme-draft",
                Box::new(move || {
                    if generation.load(Ordering::SeqCst) != started {
                        return;
                    }
                    let result = store.write(doc, &meta, &bytes).map_err(|error| error.to_string());
                    let _ = sent.send(Written { doc, revision, result });
                }),
            );
        }
        self.timer.deadline()
    }

    /// Removes the record of the session of `key`, whose draft was saved or dropped.
    pub fn discard(&mut self, key: impl Into<SessionKey>) {
        if let Some(&doc) = self.docs.get(&key.into()) {
            self.timer.forget(doc);
            self.invalidate(doc);
            let _ = self.store.discard(doc);
        }
    }

    /// What the last failed write said, once.
    pub fn take_note(&mut self) -> Option<String> {
        self.note.take()
    }
}
