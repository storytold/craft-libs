//! [`SuiteClient`]: the app side of the suite selection protocol over a [`SuiteWatch`], shared by
//! every app so that none re-implements it.

use std::sync::Arc;

use craft_theme::{AppIconSetId, IconPackId, SuiteChoice, ThemeDef, ThemeId, ThemePair};

use crate::{
    Accepted, FileKind, FileStamp, Op, OpOutput, Problem, SelectionChange, ShownSets, Snapshot, StoreError, SuiteWatch, watch::with_library_theme,
};

/// Saves of one kind of library file, one at a time: the save in flight and the answer not yet taken.
#[derive(Debug)]
struct SaveSlot<Id> {
    /// The request id and the file.
    saving: Option<(u64, Id)>,
    saved: Option<(Id, Result<FileStamp, StoreError>)>,
}

impl<Id> Default for SaveSlot<Id> {
    fn default() -> Self {
        SaveSlot { saving: None, saved: None }
    }
}

impl<Id> SaveSlot<Id> {
    /// Sends `op` for `id` unless a save is in flight; drops an answer not yet taken.
    fn send(&mut self, watch: &SuiteWatch, id: Id, op: Op) -> bool {
        if self.saving.is_some() {
            return false;
        }
        self.saved = None;
        self.saving = Some((watch.request(op), id));
        true
    }

    fn settle(&mut self, snapshot: &Snapshot) {
        let Some((request, _)) = &self.saving else {
            return;
        };
        let request = *request;
        let result = match snapshot.result(request) {
            Some(Ok(OpOutput::Saved(stamp))) => Ok(*stamp),
            Some(Err(error)) => Err(error.clone()),
            // A save's result is always `Saved`.
            Some(Ok(_)) => Err(StoreError::Lost),
            // Pushed out of the snapshot by newer results before this sync.
            None if snapshot.results.first().is_some_and(|(id, _)| *id > request) => Err(StoreError::Lost),
            None => return,
        };
        if let Some((_, id)) = self.saving.take() {
            self.saved = Some((id, result));
        }
    }
}

/// A change sent to the watch and not answered yet.
#[derive(Clone, Debug)]
struct Pending {
    id: u64,
    change: SelectionChange,
}

/// The app's view of the suite: the accepted state, the user's changes on their way, and the
/// notices to show.
///
/// Each frame the app calls [`sync`](Self::sync) (one atomic load unless something changed),
/// shows [`shown`](Self::shown) with its own defaults, and resolves with
/// [`theme`](Self::theme) as the lookup. User picks go to [`change`](Self::change).
///
/// At most one change is in flight. Picks made meanwhile merge into one queued change (a later
/// pick of a field replaces the earlier one), which goes out with the new accepted state as
/// base when the first result arrives, so quick picks never conflict with each other.
///
/// A theme editor saves with [`save_theme`](Self::save_theme), one save at a time, and takes the
/// answer with [`take_saved`](Self::take_saved); icon packs and app-icon sets likewise with
/// [`save_icon_pack`](Self::save_icon_pack) and [`save_app_icons`](Self::save_app_icons),
/// beside a theme save.
pub struct SuiteClient {
    watch: SuiteWatch,
    generation: Option<u64>,
    snapshot: Arc<Snapshot>,
    pending: Option<Pending>,
    queued: Option<SelectionChange>,
    conflict: Option<(Accepted, SelectionChange)>,
    failure: Option<(SelectionChange, StoreError)>,
    theme_save: SaveSlot<ThemeId>,
    pack_save: SaveSlot<IconPackId>,
    app_icons_save: SaveSlot<AppIconSetId>,
    app_theme: Option<ThemePair>,
    /// The library sets last sent with [`Op::Shown`].
    shown: ShownSets,
    /// Open couldn't read `selection.json`: changes wait in the queue for the worker's first
    /// snapshot instead of merging against a state nobody read.
    hold: bool,
    /// What [`shown`](Self::shown) gives changed here since [`sync`](Self::sync) last said so: a change made or sent
    /// again, or the app's own themes named.
    moved: bool,
}

impl SuiteClient {
    /// A client for `watch`, starting from its current snapshot.
    pub fn new(watch: SuiteWatch) -> Self {
        let snapshot = watch.snapshot();
        let app_theme = watch.initial_app_theme().cloned();
        let hold = !watch.selection_read();
        SuiteClient {
            watch,
            generation: None,
            snapshot,
            pending: None,
            queued: None,
            conflict: None,
            failure: None,
            theme_save: SaveSlot::default(),
            pack_save: SaveSlot::default(),
            app_icons_save: SaveSlot::default(),
            app_theme,
            shown: ShownSets::default(),
            hold,
            moved: false,
        }
    }

    /// An in-memory suite, for app constructors, tests and web builds.
    pub fn memory() -> Self {
        Self::new(SuiteWatch::memory())
    }

    /// Takes a new snapshot when the watch has one, handles the answer to the change in flight
    /// and sends the queued one. Returns whether anything the app shows may have changed: a new
    /// snapshot, or a change made through this client since the last `sync`.
    pub fn sync(&mut self) -> bool {
        let moved = std::mem::take(&mut self.moved);
        let generation = self.watch.generation();
        if self.generation == Some(generation) {
            return moved;
        }
        self.generation = Some(generation);
        self.snapshot = self.watch.snapshot();
        if self.hold && generation > 0 {
            self.hold = false;
            if self.pending.is_none()
                && let Some(queued) = self.queued.take()
            {
                self.send(queued);
            }
        }
        self.settle();
        self.theme_save.settle(&self.snapshot);
        self.pack_save.settle(&self.snapshot);
        self.app_icons_save.settle(&self.snapshot);
        true
    }

    /// Saves `bytes` over library theme `id` ([`Store::save_theme`](crate::Store::save_theme)).
    /// `expected` is the file's stamp when the app loaded it, or the stamp the last save of it
    /// returned. One save at a time: while one is in flight this sends nothing and returns false.
    /// The answer of an earlier save not yet taken is dropped.
    pub fn save_theme(&mut self, id: ThemeId, bytes: Arc<[u8]>, expected: FileStamp) -> bool {
        self.theme_save.send(&self.watch, id.clone(), Op::Save { id, bytes, expected })
    }

    /// True while a theme save is in flight.
    pub fn is_saving(&self) -> bool {
        self.theme_save.saving.is_some()
    }

    /// The answer to the last save, once [`sync`](Self::sync) has seen it: the theme and the new
    /// file's stamp, the `expected` stamp for its next save. [`StoreError::Changed`] means
    /// another app saved over the theme since it was loaded; [`StoreError::Lost`] that the answer
    /// was gone before the client looked, and the theme's entry in the snapshot's index shows
    /// what is on disk.
    pub fn take_saved(&mut self) -> Option<(ThemeId, Result<FileStamp, StoreError>)> {
        self.theme_save.saved.take()
    }

    /// Saves `bytes` over library icon pack `id` ([`Store::save_icon_pack`](crate::Store::save_icon_pack)), as
    /// [`save_theme`](Self::save_theme) saves a theme. A pack save and a theme save may be in flight together.
    pub fn save_icon_pack(&mut self, id: IconPackId, bytes: Arc<[u8]>, expected: FileStamp) -> bool {
        self.pack_save.send(&self.watch, id.clone(), Op::SavePack { id, bytes, expected })
    }

    /// True while an icon pack save is in flight.
    pub fn is_saving_pack(&self) -> bool {
        self.pack_save.saving.is_some()
    }

    /// The answer to the last icon pack save, as [`take_saved`](Self::take_saved) gives a theme save's.
    pub fn take_saved_pack(&mut self) -> Option<(IconPackId, Result<FileStamp, StoreError>)> {
        self.pack_save.saved.take()
    }

    /// Saves `bytes` over library app-icon set `id` ([`Store::save_app_icons`](crate::Store::save_app_icons)), as
    /// [`save_theme`](Self::save_theme) saves a theme. It may be in flight with a theme save and a pack save.
    pub fn save_app_icons(&mut self, id: AppIconSetId, bytes: Arc<[u8]>, expected: FileStamp) -> bool {
        self.app_icons_save.send(&self.watch, id.clone(), Op::SaveAppIcons { id, bytes, expected })
    }

    /// True while an app-icon set save is in flight.
    pub fn is_saving_app_icons(&self) -> bool {
        self.app_icons_save.saving.is_some()
    }

    /// The answer to the last app-icon set save, as [`take_saved`](Self::take_saved) gives a theme save's.
    pub fn take_saved_app_icons(&mut self) -> Option<(AppIconSetId, Result<FileStamp, StoreError>)> {
        self.app_icons_save.saved.take()
    }

    fn settle(&mut self) {
        let Some(pending) = &self.pending else {
            return;
        };
        let result = match self.snapshot.result(pending.id) {
            Some(result) => Some(result.clone()),
            // Not run yet, unless newer results have pushed it out of the snapshot.
            None if self.snapshot.results.first().is_some_and(|(id, _)| *id > pending.id) => None,
            None => return,
        };
        let Some(pending) = self.pending.take() else {
            return;
        };
        let accepted = &self.snapshot.accepted.suite;
        match result {
            Some(Err(StoreError::Conflict { disk, mine })) => self.conflict = Some((disk, mine)),
            Some(Err(error)) => self.failure = Some((pending.change, error)),
            // More than RESULTS_KEPT other results arrived between two syncs. The accepted
            // state is the only evidence left: a change it doesn't show may have failed.
            None if pending.change.applied_to(accepted) != *accepted => self.failure = Some((pending.change, StoreError::Lost)),
            Some(Ok(_)) | None => {}
        }
        if let Some(queued) = self.queued.take() {
            self.send(queued);
        }
    }

    /// The user changed fields of the suite's selection. Notices about earlier changes are cleared.
    pub fn change(&mut self, change: SelectionChange) {
        self.dismiss();
        self.submit(change);
    }

    fn submit(&mut self, change: SelectionChange) {
        if change.is_empty() {
            return;
        }
        self.moved = true;
        if self.pending.is_none() && !self.hold {
            self.send(change);
            return;
        }
        self.queued = Some(match self.queued.take() {
            None => change,
            Some(queued) => queued.then(change),
        });
    }

    fn send(&mut self, change: SelectionChange) {
        let base = self.snapshot.accepted.clone();
        let id = self.watch.request(Op::Update { base, change: change.clone() });
        self.pending = Some(Pending { id, change });
    }

    /// Whether the suite's selection has been read: false from an open that couldn't read
    /// `selection.json` until the worker's first snapshot. Until then [`accepted`](Self::accepted)
    /// is no one's choice, and changes wait in the queue.
    pub fn selection_read(&self) -> bool {
        !self.hold
    }

    /// The suite choice to show: the accepted one with the changes on their way applied. A
    /// picked library theme the snapshot hasn't loaded yet shows in its slot only once it has,
    /// so the app never falls back to its own palette in between.
    pub fn shown(&self) -> SuiteChoice {
        let accepted = &self.snapshot.accepted.suite;
        let mut shown = accepted.clone();
        if let Some(pending) = &self.pending {
            shown = pending.change.applied_to(&shown);
        }
        if let Some(queued) = &self.queued {
            shown = queued.applied_to(&shown);
        }
        if shown.theme_light.as_ref().is_some_and(|id| self.is_loading(id)) {
            shown.theme_light = accepted.theme_light.clone();
        }
        if shown.theme_dark.as_ref().is_some_and(|id| self.is_loading(id)) {
            shown.theme_dark = accepted.theme_dark.clone();
        }
        shown
    }

    /// A built-in or a loaded library theme, for
    /// [`resolve_selection`](craft_theme::resolve_selection)'s `lookup`.
    pub fn theme(&self, id: &ThemeId) -> Option<ThemeDef> {
        self.snapshot.theme(id)
    }

    /// Whether [`theme`](Self::theme) has `id`, without copying it.
    pub fn has_theme(&self, id: &ThemeId) -> bool {
        self.snapshot.has_theme(id)
    }

    /// Any built-in or library theme, for a preview card ([`Snapshot::preview`]).
    pub fn preview(&self, id: &ThemeId) -> Option<ThemeDef> {
        self.snapshot.preview(id)
    }

    /// Whether `id` is a library theme in the suite's library, loaded or not.
    pub fn in_library(&self, id: &ThemeId) -> bool {
        self.snapshot.in_library(id)
    }

    /// True while `id` is a library theme the snapshot hasn't loaded yet: one just picked for the
    /// suite or named with [`set_app_theme`](Self::set_app_theme), with no problem reported for
    /// it. An app showing its own theme keeps its current look while this is true.
    pub fn is_loading(&self, id: &ThemeId) -> bool {
        !id.is_builtin() && !self.snapshot.has_theme(id) && self.is_requested(id) && !self.has_problem(id)
    }

    fn is_requested(&self, id: &ThemeId) -> bool {
        let picked = |c: &SelectionChange| c.picked().any(|p| p == id);
        let own = self.app_theme.as_ref().is_some_and(|p| p.light == *id || p.dark == *id);
        own || self.pending.as_ref().is_some_and(|p| picked(&p.change)) || self.queued.as_ref().is_some_and(picked)
    }

    fn has_problem(&self, id: &ThemeId) -> bool {
        self.snapshot.problems.iter().any(|p| matches!(p, Problem::File { kind: FileKind::Theme, stem, .. } if stem == id.as_str()))
    }

    /// The themes the app uses for its own choice ([`AppChoice::theme`](craft_theme::AppChoice)),
    /// or `None` for the suite's. Sent to the watch only when it changes; a pair of built-ins
    /// counts as `None`.
    pub fn set_app_theme(&mut self, themes: Option<ThemePair>) {
        let themes = with_library_theme(themes);
        if themes != self.app_theme {
            self.moved = true;
            self.app_theme = themes.clone();
            self.watch.request(Op::AppTheme(themes));
        }
    }

    /// The library sets the app shows besides its themes' own, such as those an open draft names: the watch follows
    /// them in [`Snapshot::active_packs`](crate::Snapshot::active_packs) and
    /// [`Snapshot::active_app_icons`](crate::Snapshot::active_app_icons). Sent to the watch only when they change.
    pub fn set_shown(&mut self, shown: ShownSets) {
        if shown != self.shown {
            self.shown = shown.clone();
            self.watch.request(Op::Shown(shown));
        }
    }

    /// The state the suite last confirmed.
    pub fn accepted(&self) -> &Accepted {
        &self.snapshot.accepted
    }

    /// True while a change is on its way.
    pub fn is_pending(&self) -> bool {
        self.pending.is_some() || self.queued.is_some()
    }

    /// The last change another app's choice blocked: the suite's state and the user's change.
    /// Show "Changed in another Craft app; your choice wasn't applied" with "Apply mine".
    pub fn conflict(&self) -> Option<&(Accepted, SelectionChange)> {
        self.conflict.as_ref()
    }

    /// The last change that failed, with the reason. Show it with "Retry". The reason is
    /// [`StoreError::Lost`] when the change's result was gone before the client saw it and the
    /// suite's state doesn't show the change.
    pub fn failure(&self) -> Option<&(SelectionChange, StoreError)> {
        self.failure.as_ref()
    }

    /// Sends the change from the last conflict again, on the state the suite has now.
    pub fn apply_mine(&mut self) {
        if let Some((_, mine)) = self.conflict.take() {
            self.submit(mine);
        }
    }

    /// Sends the last failed change again.
    pub fn retry(&mut self) {
        if let Some((change, _)) = self.failure.take() {
            self.submit(change);
        }
    }

    /// Clears the conflict and failure notices.
    pub fn dismiss(&mut self) {
        self.conflict = None;
        self.failure = None;
    }

    /// Files the suite can't use right now; each has a `Display` for the app's notice.
    pub fn problems(&self) -> &[Problem] {
        &self.snapshot.problems
    }

    /// What a page that only reads the suite needs, owned so it can outlive the borrow of the client.
    pub fn view(&self) -> SuiteView {
        SuiteView { shown: self.shown(), snapshot: Arc::clone(&self.snapshot) }
    }

    /// The latest snapshot of the suite folder.
    pub fn snapshot(&self) -> &Arc<Snapshot> {
        &self.snapshot
    }

    /// The folder the library's theme files are in; `None` for a suite in memory ([`SuiteWatch::library_folder`]).
    pub fn library_folder(&self) -> Option<&std::path::Path> {
        self.watch.library_folder()
    }

    /// Whether `path` names a file directly in the library folder ([`SuiteWatch::is_library_file`]).
    pub fn is_library_file(&self, path: &std::path::Path) -> bool {
        self.watch.is_library_file(path)
    }

    /// For the other operations: import, delete, export (of themes, icon packs and app-icon sets), rescan.
    pub fn watch(&self) -> &SuiteWatch {
        &self.watch
    }
}

#[cfg(test)]
pub(crate) mod tests;

/// The suite as a reading page sees it: [`SuiteClient::shown`] and the latest snapshot, as of [`SuiteClient::view`].
#[derive(Clone)]
pub struct SuiteView {
    /// The suite choice to show.
    pub shown: SuiteChoice,
    /// The suite folder's library of themes.
    pub snapshot: Arc<Snapshot>,
}
