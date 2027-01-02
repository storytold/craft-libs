//! File › Save and File › Save As with their guards (N10.07), on the file service's pickers
//! ([`Files`]) and the watcher's file versions ([`FileWatch`]).
//!
//! [`SaveFlow`] decides where a save writes and what to ask first; the app serializes and writes
//! (on a job when large) and reports back. One save runs at a time per flow. The guards:
//!
//! - **No file, or Save As**: the save picker opens in the document's own folder
//!   ([`save_dialog_folder`], or [`SaveDocument::directory`] when the app names one), with the
//!   document's name and extension suggested. The file
//!   service applies the extension policy and asks about replacing a file the panel didn't ask
//!   about.
//! - **An email attachment's temporary copy** ([`is_mail_temp_copy`]): Save asks where to keep
//!   the document, as for a new one; that folder is no place to keep work.
//! - **The file changed on disk** since the document was opened or last saved (another app
//!   wrote it): Save asks first ([`SaveStep::AskChangedOnDisk`]); the app opens craft-ui's
//!   `StandardPrompt::changed_on_disk` and answers with [`SaveFlow::replace`] (Replace),
//!   [`SaveFlow::save_elsewhere`] (Save As, keeps both) or [`SaveFlow::cancel`]. Only when
//!   confirming the document's own file (storytold/photocraft#6596, storytold/pdfcraft#2166).
//!   A file whose stamp changed but whose bytes are the ones the document came from (a cloud-sync
//!   client set attributes on it, or put the same bytes back as a new file) does not ask. The
//!   comparison runs on a thread ([`FileWatch::check_disk`]); meanwhile the step is
//!   [`SaveStep::Picking`] and [`SaveFlow::take_pick`] gives the next one.
//!   The thread calls the [`FileWatch`]'s `Wake` when it is done; an app whose watcher was made
//!   with `Wake::none` gets no frame from it, so the save goes on only at its next pass (an input
//!   event), unless it calls [`SaveFlow::wait_check`]. Such an app passes a real `Wake` to
//!   [`FileWatch::new`].
//!
//! It is egui-free: the questions are steps the app answers, as with craft-quit's `CloseGuard`,
//! which hands its `GuardStep::Save(doc)` to [`SaveFlow::start`] and hears back through
//! [`SaveFlow::written`] (`CloseGuard::saved`) or a cancelled step (`CloseGuard::save_failed`).

use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use craft_host::{FileFilter, Files, PickId, PickRequest, Picked};
use craft_platform::PlatformText;
use craft_platform::open::same_file_on_disk;
use craft_platform::watch::{DiskCheck, FileStamp, FileWatch};

/// Where a save writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SaveTarget {
    /// File › Save: the document's own file; asks for one when it has none.
    InPlace,
    /// File › Save As: always asks; the document takes the new file.
    As,
    /// File › Save a Copy: always asks; the document keeps its own file and stays unsaved.
    Copy,
}

/// How a save in place compares the document's own file with the version the document came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Compare {
    /// After a change of stamp, the file's bytes are compared with [`SaveDocument::saved`] or
    /// the watcher's digest ([`FileWatch::check_disk`]).
    #[default]
    Bytes,
    /// The file is never opened: any change of its stamp asks ([`FileWatch::check_stamp`]). For a
    /// save whose file-access scope may not read the file. [`SaveDocument::saved`] is not used.
    StampOnly,
}

/// The document a save is for, as the flow needs it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SaveDocument<D> {
    /// The app's key for the document; every step carries it back.
    pub key: D,
    /// The display name ("poster.psd", "Untitled-2"): the suggested file name, and `{name}` in
    /// messages.
    pub name: String,
    /// The document's own file; `None` for a new document or one opened from bytes.
    pub path: Option<PathBuf>,
    /// The extension a picked name without one gets, lowercase (`"pdf"`).
    pub extension: String,
    /// The picker's filters, the document's format first.
    pub filters: Vec<FileFilter>,
    /// The picker's remembered-folder purpose (`"document"`).
    pub purpose: String,
    /// The bytes the app last wrote or read for the document's file (PdfCraft's `saved_bytes`).
    /// When the file's stamp changed but it still holds these bytes, Save doesn't ask. `None`
    /// compares with the digest the watcher took when the app recorded that version
    /// ([`FileWatch::known_now`]).
    pub saved: Option<Arc<Vec<u8>>>,
    /// The folder the picker starts in; `None` keeps [`save_dialog_folder`]'s rule.
    pub directory: Option<PathBuf>,
}

/// What the app does next.
#[derive(Clone, Debug, PartialEq, Eq)]
#[must_use = "a save step needs its answer"]
pub enum SaveStep<D> {
    /// The save picker is open, or the document's own file is being compared with the version it
    /// came from; [`SaveFlow::take_pick`] gives the next step once the user has answered the
    /// picker (the native panel answers after the pass that opened it) or the comparison has
    /// finished.
    Picking,
    /// `path` is the document's own file and another app changed it: ask, then answer with
    /// [`SaveFlow::replace`], [`SaveFlow::save_elsewhere`] or [`SaveFlow::cancel`].
    AskChangedOnDisk {
        /// The document.
        key: D,
        /// The document's file, as the save panel named it when it was picked there.
        path: PathBuf,
    },
    /// Write the document to `path` now; then call [`SaveFlow::written`] or
    /// [`SaveFlow::failed`]. With [`SaveTarget::As`] the document takes `path` as its file; with
    /// [`SaveTarget::Copy`] it keeps its own.
    Write {
        /// The document.
        key: D,
        /// Where to write.
        path: PathBuf,
        /// Whether the document takes `path` as its file or keeps its own.
        target: SaveTarget,
        /// The index of the file type picked in the save panel, when it reported one; `None` for a save in place,
        /// which opens no panel.
        file_type: Option<usize>,
    },
    /// The user cancelled (the picker or the question); nothing was written.
    Cancelled {
        /// The document whose save was cancelled.
        key: D,
    },
    /// Another save of this flow is still running (a picker, a comparison, a question or a write); nothing
    /// started. The app shows [`SAVE_IN_PROGRESS`].
    Busy,
}

/// The state of one save.
#[derive(Debug)]
enum Pending<D> {
    Picking {
        document: SaveDocument<D>,
        target: SaveTarget,
        ticket: PickId,
        compare: Compare,
    },
    /// The comparison of `path`, the document's own file, with the version it came from.
    Checking {
        document: SaveDocument<D>,
        target: SaveTarget,
        path: PathBuf,
        file_type: Option<usize>,
        check: DiskCheck,
        /// [`Write::unasked`] of the write that follows when the file has not changed.
        unasked: bool,
    },
    /// The changed-on-disk question, with the file type the save panel picked for the path, if any.
    Asking {
        document: SaveDocument<D>,
        target: SaveTarget,
        path: PathBuf,
        file_type: Option<usize>,
        compare: Compare,
    },
    Writing(Write<D>),
}

/// One write a [`SaveFlow`] asked for, from [`SaveFlow::running_write`]. The app reports the write's
/// result with it ([`SaveFlow::written_id`], [`SaveFlow::failed_id`]), so a result is matched to
/// its own write even when an earlier write of the same document to the same file is outstanding.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WriteId(u64);

/// A write the flow asked for: the document, the file it writes and how the save compares that file.
#[derive(Debug)]
struct Write<D> {
    id: WriteId,
    key: D,
    path: PathBuf,
    target: SaveTarget,
    compare: Compare,
    /// Nobody was asked about replacing a file at the picked `path` ([`Files::take_answer_unasked`]).
    unasked: bool,
    /// [`SaveFlow::running_write`] gave the app this write's id, so the app can report or abandon it by id.
    id_given: AtomicBool,
}

impl<D: Eq> Write<D> {
    fn is(&self, key: &D, path: &Path) -> bool {
        self.key == *key && self.path == path
    }
}

/// Save and Save As for an app's documents, one save at a time.
///
/// ```ignore
/// // File › Save
/// match saves.start(host.files(), &watch, document(doc), SaveTarget::InPlace) {
///     SaveStep::Write { key, path, target, file_type } => write_on_a_job(key, path, target, file_type),
///     SaveStep::AskChangedOnDisk { key, path } => { dialogs.open(StandardPrompt::changed_on_disk(name(key)).tag(key)); }
///     SaveStep::Busy => status(SAVE_IN_PROGRESS),
///     SaveStep::Picking | SaveStep::Cancelled { .. } => {}
/// }
/// // Each pass: the picker's answer.
/// if let Some(step) = saves.take_pick(host.files(), &watch) { handle(step) }
/// // The job finished:
/// saves.written(&mut watch, key, &path);
/// ```
#[derive(Debug)]
pub struct SaveFlow<D> {
    pending: Option<Pending<D>>,
    /// Writes whose saves were canceled before they finished, oldest first.
    canceled_writes: Vec<Write<D>>,
    /// The id the next write gets.
    next_write: u64,
}

impl<D> Default for SaveFlow<D> {
    fn default() -> Self {
        Self { pending: None, canceled_writes: Vec::new(), next_write: 0 }
    }
}

impl<D: Clone + Eq + Hash + Send + 'static> SaveFlow<D> {
    /// A flow with no save in progress.
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts a save. [`SaveTarget::InPlace`] of a document with a file (not a mail temporary
    /// copy) goes straight to the changed-on-disk check: [`SaveStep::Write`] or
    /// [`SaveStep::AskChangedOnDisk`] when it answers at once, else [`SaveStep::Picking`] while
    /// the comparison runs (see
    /// [`take_pick`](Self::take_pick)); anything else
    /// opens the save picker in [`save_dialog_folder`] with `name` (its extension made
    /// `extension`) suggested.
    // pdfcraft: crates/ui-egui/src/editing/save.rs:41 save_then, :125 save_doc_to_then
    // pc: crates/ui-egui/src/app/files.rs:165 save_dialog_flow
    pub fn start(&mut self, files: &dyn Files, watch: &FileWatch<D>, document: SaveDocument<D>, target: SaveTarget) -> SaveStep<D> {
        self.start_comparing(files, watch, document, target, Compare::Bytes)
    }

    /// [`start`](Self::start), comparing the document's own file as `compare` says, here and when
    /// the save picker names it. With [`Compare::StampOnly`] the file is never read: a save whose
    /// file-access scope may not read it asks whenever its stamp changed.
    pub fn start_comparing(
        &mut self,
        files: &dyn Files,
        watch: &FileWatch<D>,
        document: SaveDocument<D>,
        target: SaveTarget,
        compare: Compare,
    ) -> SaveStep<D> {
        if self.pending.is_some() {
            return SaveStep::Busy;
        }
        match document.path.clone() {
            Some(path) if target == SaveTarget::InPlace && !is_mail_temp_copy(&path) => self.confirm(watch, document, target, path, None, compare),
            _ => self.open_picker(files, document, target, compare),
        }
    }

    /// The picker's answer, once it has come ([`Files::take_answer`] of the flow's own ticket;
    /// other features' answers stay where they are): the changed-on-disk check when the picked
    /// path is the document's own file, also through a linked folder or a link to the file
    /// ([`same_file_on_disk`]), else [`SaveStep::Write`]. The step carries the path as it was
    /// picked. A cancelled pick is [`SaveStep::Cancelled`]. With [`Compare::StampOnly`] any change of the
    /// file's stamp asks, also when its bytes are the same. With [`Compare::Bytes`] the file may have to be
    /// read first, and the comparison's answer comes from here once it has finished: the question
    /// when the file's bytes changed, else [`SaveStep::Write`]. `None` while the picker is still
    /// open or the comparison still runs, or when neither is pending; [`SaveStep::Picking`] when
    /// a pick of the document's own file starts a comparison. Call it every pass while
    /// [`is_busy`](Self::is_busy).
    // pc: crates/ui-egui/src/app/files.rs:205 pick_save continuation
    pub fn take_pick(&mut self, files: &dyn Files, watch: &FileWatch<D>) -> Option<SaveStep<D>> {
        let ticket = match &mut self.pending {
            Some(Pending::Picking { ticket, .. }) => *ticket,
            Some(Pending::Checking { check, .. }) => {
                let differs = check.answer()?;
                return self.checked(differs);
            }
            _ => return None,
        };
        let (picked, unasked) = files.take_answer_unasked(ticket)?;
        let Some(Pending::Picking { document, target, compare, .. }) = self.pending.take() else { return None };
        let Picked::Saved { path, file_type } = picked else { return Some(SaveStep::Cancelled { key: document.key }) };
        let step = if document.path.as_deref().is_some_and(|own| same_file_on_disk(own, &path)) {
            self.confirm(watch, document, target, path, file_type, compare)
        } else {
            self.writing(document.key.clone(), path.clone(), target, compare);
            SaveStep::Write { key: document.key, path, target, file_type }
        };
        self.note_unasked(unasked);
        Some(step)
    }

    /// Keeps `now` as [`Write::unasked`] with the write that runs, or with the comparison that comes before it. The
    /// changed-on-disk question asks about the file, so the write after it is not unasked.
    fn note_unasked(&mut self, now: bool) {
        if let Some(Pending::Writing(Write { unasked, .. }) | Pending::Checking { unasked, .. }) = &mut self.pending {
            *unasked = now;
        }
    }

    /// The changed-on-disk question's Replace: write over the changed file. [`SaveStep::Busy`]
    /// when no such question is open.
    // pdfcraft: crates/ui-egui/src/editing/save.rs:141 overwrite_changed_file
    pub fn replace(&mut self) -> SaveStep<D> {
        let Some(Pending::Asking { document, target, path, file_type, compare }) = self.pending.take() else { return SaveStep::Busy };
        self.writing(document.key.clone(), path.clone(), target, compare);
        SaveStep::Write { key: document.key, path, target, file_type }
    }

    /// The changed-on-disk question's Save As: leave the file on disk as it is and ask where to
    /// put this version.
    // pdfcraft: crates/ui-egui/src/editing/save.rs:150 save_changed_file_elsewhere
    pub fn save_elsewhere(&mut self, files: &dyn Files) -> SaveStep<D> {
        let Some(Pending::Asking { document, target, compare, .. }) = self.pending.take() else { return SaveStep::Busy };
        let target = if target == SaveTarget::Copy { target } else { SaveTarget::As };
        self.open_picker(files, document, target, compare)
    }

    /// Cancels the save in progress: [`SaveStep::Cancelled`] for its document; `None` when
    /// nothing was running. A pending pick's ticket is dropped with [`Files::forget`], so its
    /// answer never reaches another save. The app calls it when the changed-on-disk question
    /// or a format options dialog is canceled, and when the document closes mid-save. After
    /// canceling a write that never started, the app calls [`abandoned`](Self::abandoned) with its id.
    /// Every canceled write stays outstanding until its result comes, except that for an app that
    /// never took the ids ([`running_write`](Self::running_write)), a newer canceled write of the
    /// document to the same file replaces an older canceled Save or Save As.
    pub fn cancel(&mut self, files: &dyn Files) -> Option<SaveStep<D>> {
        let key = match self.pending.take()? {
            Pending::Picking { document, ticket, .. } => {
                files.forget(ticket);
                document.key
            }
            Pending::Asking { document, .. } | Pending::Checking { document, .. } => document.key,
            Pending::Writing(mut write) => {
                let key = write.key.clone();
                // An app that never took write ids reports results by document and file alone, and may cancel a
                // Save or Save As that never started (a format options dialog) without reporting it: a newer
                // canceled write of the document to the same file replaces such a write, so a Copy's result is
                // not taken for it. Canceled Copies stay, one for each result still to come.
                if !write.id_given.load(Ordering::Relaxed) {
                    self.canceled_writes.retain(|old| {
                        let replaced = old.is(&write.key, &write.path) && old.target != SaveTarget::Copy && !old.id_given.load(Ordering::Relaxed);
                        if replaced && old.compare == Compare::StampOnly {
                            write.compare = Compare::StampOnly;
                        }
                        !replaced
                    });
                }
                self.canceled_writes.push(write);
                key
            }
        };
        Some(SaveStep::Cancelled { key })
    }

    /// Waits for the comparison of the document's own file to finish and gives the step that
    /// follows, as [`take_pick`](Self::take_pick) would once it has finished. For callers that
    /// must finish a save before returning, such as automation. `None` when no comparison runs.
    pub fn wait_check(&mut self) -> Option<SaveStep<D>> {
        if !matches!(self.pending, Some(Pending::Checking { .. })) {
            return None;
        }
        let Some(Pending::Checking { document, target, path, file_type, check, unasked }) = self.pending.take() else { return None };
        let differs = check.wait();
        let step = self.decide(document, target, path, file_type, differs, Compare::Bytes);
        self.note_unasked(unasked);
        Some(step)
    }

    /// The write the last [`SaveStep::Write`] asked for succeeded: the flow is free again (only for
    /// the write of `key`; a finished write of another document leaves the pending save alone) and
    /// the watcher records the file's new version, so the app's own save never reads as a change
    /// on disk (not for [`SaveTarget::Copy`], whose file isn't the document's). A save started with
    /// [`Compare::StampOnly`] records the version's stamp without reading the file
    /// ([`FileWatch::known_stamp_only`]).
    pub fn written(&mut self, watch: &mut FileWatch<D>, key: D, path: &Path) {
        self.written_comparing(watch, key, path, Compare::Bytes);
    }

    /// [`written`](Self::written) for a write the app started with `compare`. Without the write's id
    /// the finished write is the one of `key` to `path`, each write keeping its own target and
    /// comparison: the running write, else the oldest write to `path` whose save was canceled, so a
    /// canceled write that finishes beside a newer write of the same document to another file leaves
    /// the newer one running. When no write goes to `path`, the running write of `key` is the one,
    /// else the oldest canceled write of `key`. Since two writes of `key` to `path` can't be told
    /// apart, [`Compare::StampOnly`] from the app or from any outstanding write of `key` to `path`
    /// records the stamp alone. A completion for the running write also removes canceled writes
    /// of `key` to `path`, unless the running write is a [`SaveTarget::Copy`]; [`written_id`](Self::written_id) matches the write exactly.
    pub fn written_comparing(&mut self, watch: &mut FileWatch<D>, key: D, path: &Path, compare: Compare) {
        let running = match &self.pending {
            Some(Pending::Writing(write)) => Some(write),
            _ => None,
        };
        let completes_running = running.is_some_and(|write| write.is(&key, path));
        let stamp_only = compare == Compare::StampOnly
            || running.into_iter().chain(&self.canceled_writes).any(|write| write.is(&key, path) && write.compare == Compare::StampOnly);
        let finished = self.take_write(&key, path);
        if completes_running && finished.as_ref().is_some_and(|write| write.target != SaveTarget::Copy) {
            self.canceled_writes.retain(|write| !write.is(&key, path));
        }
        let compare = if stamp_only { Compare::StampOnly } else { Compare::Bytes };
        Self::record(watch, key, path, finished.as_ref(), compare);
    }

    /// Whether the running write goes to a picked path nobody was asked about ([`Files::take_answer_unasked`]). The
    /// app creates that file without replacing one, and asks when one is there.
    pub fn write_unasked(&self) -> bool {
        matches!(&self.pending, Some(Pending::Writing(write)) if write.unasked)
    }

    /// The id of the write the last [`SaveStep::Write`] asked for, while it runs; `None` when no
    /// write runs. The app takes it with the step and reports the write's result with
    /// [`written_id`](Self::written_id) or [`failed_id`](Self::failed_id).
    pub fn running_write(&self) -> Option<WriteId> {
        match &self.pending {
            Some(Pending::Writing(write)) => {
                write.id_given.store(true, Ordering::Relaxed);
                Some(write.id)
            }
            _ => None,
        }
    }

    /// The write `id` of `key` to `path` succeeded, as [`written_comparing`](Self::written_comparing)
    /// says, with the target and comparison of that write alone, whether it is still running or its
    /// save was canceled. A successful running write removes canceled writes of the same document,
    /// except a [`SaveTarget::Copy`], which removes only its own entry. Other documents' writes stay
    /// outstanding. An id the flow no longer holds leaves the watcher and the pending save untouched.
    pub fn written_id(&mut self, watch: &mut FileWatch<D>, id: WriteId, key: D, path: &Path, compare: Compare) {
        if let Some(finished) = self.finish_id(id) {
            Self::record(watch, key, path, Some(&finished), compare);
        }
    }

    /// [`written_id`](Self::written_id) with `stamp`, the file's stamp the app took after writing it
    /// (on the thread that wrote it). The watcher records that stamp without looking the file up on
    /// the caller's thread: [`FileWatch::known_as`] for [`Compare::Bytes`], whose digest is taken on a
    /// thread of the watcher's, and [`FileWatch::known_stamp_only_as`] for [`Compare::StampOnly`].
    /// A watcher made with [`FileWatch::inline`] takes the digest on the caller's thread.
    pub fn written_id_stamped(&mut self, watch: &mut FileWatch<D>, id: WriteId, key: D, path: &Path, compare: Compare, stamp: Option<FileStamp>) {
        self.record_stamped(watch, id, key, path, compare, (stamp, None));
    }

    /// [`written_id_stamped`](Self::written_id_stamped) with `written`: the file's stamp the app took
    /// after writing it, and the [`content_digest`](craft_platform::watch::content_digest) of the
    /// bytes it wrote. For [`Compare::Bytes`] the watcher records that digest
    /// ([`FileWatch::known_as_digest`]) instead of reading the file, so another app that puts the
    /// same bytes back before the app reports the write does not make the next Save ask.
    /// [`Compare::StampOnly`] records the stamp alone, as
    /// [`written_id_stamped`](Self::written_id_stamped) does. Without `written` nothing is known of
    /// the file, as [`written_id_stamped`](Self::written_id_stamped) without a stamp.
    pub fn written_id_stamped_digest(
        &mut self,
        watch: &mut FileWatch<D>,
        id: WriteId,
        key: D,
        path: &Path,
        compare: Compare,
        written: Option<(FileStamp, [u8; 32])>,
    ) {
        let (stamp, digest) = written.map_or((None, None), |(stamp, digest)| (Some(stamp), Some(digest)));
        self.record_stamped(watch, id, key, path, compare, (stamp, digest));
    }

    /// Records the write `id` with `version`'s stamp, and with its digest when the app gives the
    /// digest of the bytes it wrote.
    fn record_stamped(
        &mut self,
        watch: &mut FileWatch<D>,
        id: WriteId,
        key: D,
        path: &Path,
        compare: Compare,
        version: (Option<FileStamp>, Option<[u8; 32]>),
    ) {
        let (stamp, digest) = version;
        let Some(finished) = self.finish_id(id) else { return };
        let compare = if finished.compare == Compare::StampOnly { Compare::StampOnly } else { compare };
        match (finished.target, compare, digest) {
            (SaveTarget::Copy, _, _) => {}
            (_, Compare::Bytes, Some(digest)) => watch.known_as_digest(key, path, stamp, digest),
            (_, Compare::Bytes, None) => watch.known_as(key, path, stamp),
            (_, Compare::StampOnly, _) => watch.known_stamp_only_as(key, path, stamp),
        }
    }

    /// Removes and gives the write `id`; a successful running write that is not a
    /// [`SaveTarget::Copy`] also removes canceled writes of its document.
    fn finish_id(&mut self, id: WriteId) -> Option<Write<D>> {
        let completes_running = matches!(&self.pending, Some(Pending::Writing(write)) if write.id == id);
        let finished = self.take_id(id)?;
        if completes_running && finished.target != SaveTarget::Copy {
            self.canceled_writes.retain(|write| write.key != finished.key);
        }
        Some(finished)
    }

    /// Removes the canceled write `id` that the app never started. The running write and the
    /// watcher stay unchanged. An id that is not a canceled write has no effect.
    pub fn abandoned(&mut self, id: WriteId) {
        self.canceled_writes.retain(|write| write.id != id);
    }

    /// The write failed; the flow is free again. The app shows [`SAVE_FAILED`]. The running write of
    /// `key` is the one that failed, else the oldest write of `key` whose save was canceled;
    /// [`failed_id`](Self::failed_id) names the write.
    pub fn failed(&mut self, key: &D) {
        if matches!(&self.pending, Some(Pending::Writing(write)) if write.key == *key) {
            self.pending = None;
        } else if let Some(at) = self.canceled_writes.iter().position(|write| write.key == *key) {
            self.canceled_writes.remove(at);
        }
    }

    /// The write `id` failed: [`failed`](Self::failed) for that write alone. Another outstanding
    /// write, of any document or file, stays as it is.
    pub fn failed_id(&mut self, id: WriteId) {
        let _ = self.take_id(id);
    }

    /// Records the version a finished write left at `path`: with the finished write's target and
    /// comparison when the flow held it (its [`Compare::StampOnly`] wins over `compare`), else as a
    /// Save As with `compare`. A Copy records nothing.
    fn record(watch: &mut FileWatch<D>, key: D, path: &Path, finished: Option<&Write<D>>, compare: Compare) {
        let target = finished.map_or(SaveTarget::As, |write| write.target);
        let compare = if finished.is_some_and(|write| write.compare == Compare::StampOnly) { Compare::StampOnly } else { compare };
        match (target, compare) {
            (SaveTarget::Copy, _) => {}
            (_, Compare::Bytes) => watch.known_now(key, path),
            (_, Compare::StampOnly) => watch.known_stamp_only(key, path),
        }
    }

    /// Starts the write of `key` to `path` with a new id.
    fn writing(&mut self, key: D, path: PathBuf, target: SaveTarget, compare: Compare) {
        let id = WriteId(self.next_write);
        self.next_write = self.next_write.wrapping_add(1);
        self.pending = Some(Pending::Writing(Write { id, key, path, target, compare, unasked: false, id_given: AtomicBool::new(false) }));
    }

    /// Removes and gives the write `id`, running or canceled.
    fn take_id(&mut self, id: WriteId) -> Option<Write<D>> {
        if matches!(&self.pending, Some(Pending::Writing(write)) if write.id == id) {
            return match self.pending.take() {
                Some(Pending::Writing(write)) => Some(write),
                _ => None,
            };
        }
        self.canceled_writes.iter().position(|write| write.id == id).map(|at| self.canceled_writes.remove(at))
    }

    /// Removes and gives the write of `key` to `path`: the running write, else the oldest canceled
    /// write to `path`; when no write goes to `path`, the running write of `key`, else its oldest
    /// canceled write.
    fn take_write(&mut self, key: &D, path: &Path) -> Option<Write<D>> {
        let running = |pending: &Option<Pending<D>>, exact: bool| matches!(pending, Some(Pending::Writing(write)) if write.key == *key && (!exact || write.path == path));
        if running(&self.pending, true) {
            return match self.pending.take() {
                Some(Pending::Writing(write)) => Some(write),
                _ => None,
            };
        }
        if let Some(at) = self.canceled_writes.iter().position(|write| write.is(key, path)) {
            return Some(self.canceled_writes.remove(at));
        }
        if running(&self.pending, false) {
            return match self.pending.take() {
                Some(Pending::Writing(write)) => Some(write),
                _ => None,
            };
        }
        self.canceled_writes.iter().position(|write| write.key == *key).map(|at| self.canceled_writes.remove(at))
    }

    /// A save is running: a picker, a comparison of the file on disk, a question or a write.
    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
    }
}

impl<D: Clone + Eq + Hash + Send + 'static> SaveFlow<D> {
    /// Writes `path`, the document's own file, as `file_type` (the save panel's pick), unless another app changed it:
    /// at once when the comparison answers without reading the file, else after
    /// [`take_pick`](Self::take_pick) or [`wait_check`](Self::wait_check) has its answer.
    fn confirm(
        &mut self,
        watch: &FileWatch<D>,
        document: SaveDocument<D>,
        target: SaveTarget,
        path: PathBuf,
        file_type: Option<usize>,
        compare: Compare,
    ) -> SaveStep<D> {
        let mut check = match compare {
            Compare::Bytes => watch.check_disk(&document.key, &path, document.saved.clone()),
            Compare::StampOnly => watch.check_stamp(&document.key, &path),
        };
        match check.answer() {
            Some(differs) => self.decide(document, target, path, file_type, differs, compare),
            None => {
                self.pending = Some(Pending::Checking { document, target, path, file_type, check, unasked: false });
                SaveStep::Picking
            }
        }
    }

    /// The comparison that was running has answered `differs`. Only [`Compare::Bytes`] runs one.
    fn checked(&mut self, differs: bool) -> Option<SaveStep<D>> {
        let Some(Pending::Checking { document, target, path, file_type, unasked, .. }) = self.pending.take() else { return None };
        let step = self.decide(document, target, path, file_type, differs, Compare::Bytes);
        self.note_unasked(unasked);
        Some(step)
    }

    /// Asks about `path` when it `differs` from the version the document came from, else writes it.
    fn decide(
        &mut self,
        document: SaveDocument<D>,
        target: SaveTarget,
        path: PathBuf,
        file_type: Option<usize>,
        differs: bool,
        compare: Compare,
    ) -> SaveStep<D> {
        if differs {
            let key = document.key.clone();
            self.pending = Some(Pending::Asking { document, target, path: path.clone(), file_type, compare });
            return SaveStep::AskChangedOnDisk { key, path };
        }
        self.writing(document.key.clone(), path.clone(), target, compare);
        SaveStep::Write { key: document.key, path, target, file_type }
    }

    fn open_picker(&mut self, files: &dyn Files, document: SaveDocument<D>, target: SaveTarget, compare: Compare) -> SaveStep<D> {
        let mut request =
            PickRequest::save(document.purpose.clone()).file_name(suggested_name(&document)).suggested_extension(document.extension.clone());
        request.filters = document.filters.clone();
        request.directory = document.directory.clone().or_else(|| save_dialog_folder(document.path.as_deref()));
        let ticket = files.pick(request);
        self.pending = Some(Pending::Picking { document, target, ticket, compare });
        SaveStep::Picking
    }
}

/// The name the picker suggests: the document's name with its extension made `extension`. A new
/// document's name ("Untitled-2", "v1.2 notes") gets the extension appended; a document with a
/// file has a real file name, so its extension is replaced.
fn suggested_name<D>(document: &SaveDocument<D>) -> String {
    if document.extension.is_empty() {
        return document.name.clone();
    }
    let suffix = format!(".{}", document.extension);
    let name =
        if document.path.is_some() { Path::new(&document.name).with_extension("").to_string_lossy().into_owned() } else { document.name.clone() };
    if name.to_ascii_lowercase().ends_with(&suffix) { name } else { format!("{name}{suffix}") }
}

/// Whether `path` is the temporary copy an email client opened an attachment from, so that Save
/// asks where to keep the document instead of writing there. Outlook opens one from its cache:
/// `INetCache/Content.Outlook/<random>/<file>` for classic Outlook (`Temporary Internet
/// Files/Content.Outlook/` on older Windows; exactly one folder, then the file) and
/// `Packages/Microsoft.OutlookForWindows_<id>` for the new Outlook; Apple Mail from
/// `Library/Containers/com.apple.mail/Data/Library/Mail Downloads/`. Matched on either separator
/// and in any case, so it is testable on every platform.
// pdfcraft: crates/ui-egui/src/editing/save.rs:226 is_mail_temp_copy
pub fn is_mail_temp_copy(path: &Path) -> bool {
    let p = path.to_string_lossy().replace('\\', "/").to_ascii_lowercase();
    // Outlook's cache holds `<marker><random folder>/<file>`: exactly one folder, then the file.
    let in_outlook_cache = |marker: &str| {
        p.split_once(marker)
            .is_some_and(|(_, rest)| matches!(rest.split('/').collect::<Vec<_>>()[..], [dir, file] if !dir.is_empty() && !file.is_empty()))
    };
    in_outlook_cache("/inetcache/content.outlook/")
        || in_outlook_cache("/temporary internet files/content.outlook/")
        || p.contains("/packages/microsoft.outlookforwindows_")
        || p.contains("/library/containers/com.apple.mail/data/library/mail downloads/")
}

/// The folder a save picker opens in for a document stored at `path`: the document's own
/// folder, as Acrobat and Foxit do. `None` (the picker's remembered folder) for a new document,
/// a path with no parent, or an email attachment's temporary copy. Right for UNC paths too
/// (`\\server\share\dir\f.pdf` gives `\\server\share\dir`).
// pdfcraft: crates/ui-egui/src/editing/save.rs:244 save_dialog_folder
pub fn save_dialog_folder(path: Option<&Path>) -> Option<PathBuf> {
    let path = path.filter(|p| !is_mail_temp_copy(p))?;
    let parent = path.parent()?;
    (!parent.as_os_str().is_empty()).then(|| parent.to_path_buf())
}

/// "Couldn't save {name}: {error}".
pub const SAVE_FAILED: PlatformText = PlatformText { id: "save.failed", english: "Couldn't save “{name}”: {error}" };
/// [`SaveStep::Busy`]. PhotoCraft's wording is for its format options dialogs ("Answer the TIFF,
/// Targa, DDS or JPEG Options before starting another save"); this is the general one.
pub const SAVE_IN_PROGRESS: PlatformText = PlatformText { id: "save.inProgress", english: "Finish the save in progress before starting another." };
/// The status line after a save; `{name}`.
pub const SAVED: PlatformText = PlatformText { id: "save.saved", english: "Saved “{name}”" };
/// Every [`PlatformText`] of the save flow, for the missing-translation report.
pub const TEXTS: &[PlatformText] = &[SAVE_FAILED, SAVE_IN_PROGRESS, SAVED];

#[cfg(test)]
pub(crate) mod comparing_tests {
    //! The step after a comparison that still ran as the panel's answer was taken.

    use craft_ui::testing::trial;

    use super::*;

    /// A flow whose picked path, the document's own file, is being compared, and that kept `unasked` from the answer. The
    /// comparison answers `differs`.
    fn comparing(unasked: bool, differs: bool) -> SaveFlow<u32> {
        let path = PathBuf::from("/plans/own.pdf");
        let document = SaveDocument {
            key: 7,
            name: "own.pdf".into(),
            path: Some(path.clone()),
            extension: "pdf".into(),
            filters: Vec::new(),
            purpose: "document".into(),
            saved: None,
            directory: None,
        };
        let check = DiskCheck::answered(differs);
        let mut flow = SaveFlow::new();
        flow.pending = Some(Pending::Checking { document, target: SaveTarget::As, path, file_type: None, check, unasked: false });
        flow.note_unasked(unasked);
        flow
    }

    // The write after an equal comparison tells the same as the panel's answer, whether the app waits for the comparison
    // or takes its result in a later pass. The write after the changed-on-disk question's Replace is one that was asked
    // about.
    #[trial]
    fn a_compared_own_file_keeps_that_nobody_was_asked_about_its_path() {
        let files = craft_host::ScriptedFiles::default();
        let watch = FileWatch::new(craft_host::Wake::none());
        for (unasked, waits) in [(false, false), (true, false), (false, true), (true, true)] {
            let step = |flow: &mut SaveFlow<u32>| if waits { flow.wait_check() } else { flow.take_pick(&files, &watch) };
            let mut flow = comparing(unasked, false);
            assert!(!flow.write_unasked(), "no write runs yet");
            assert!(matches!(step(&mut flow), Some(SaveStep::Write { .. })), "waits: {waits}");
            assert_eq!(flow.write_unasked(), unasked, "waits: {waits}");

            let mut flow = comparing(unasked, true);
            assert!(matches!(step(&mut flow), Some(SaveStep::AskChangedOnDisk { .. })), "waits: {waits}");
            assert!(matches!(flow.replace(), SaveStep::Write { .. }));
            assert!(!flow.write_unasked(), "the question asked about the file");
        }
    }
}
