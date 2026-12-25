//! [`SuiteClient`]: the app side of the suite selection protocol over a [`SuiteWatch`], shared by
//! every app so that none re-implements it.

use std::sync::Arc;

use craft_theme::{AppDefaults, AppIconSetId, AppId, IconPackId, SuiteChoice, ThemeDef, ThemeId};

use crate::{
    Accepted, AppearanceDraft, FileKind, FileStamp, Op, OpOutput, Problem, Scope, SelectionChange, ShownBefore, ShownSets, Snapshot, StoreError,
    SuiteWatch, Target,
    selection::{adopt, follow_suite, merge_scoped},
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
    op: PendingOp,
}

/// A change to the selection on its way: sent, queued, or failed ([`SuiteClient::failure`]).
#[derive(Clone, Debug, PartialEq)]
pub enum PendingOp {
    /// Fields written to a scope's choice ([`Op::Update`]).
    Update(Scope, SelectionChange),
    /// The app's own choice removed, so it follows the suite ([`Op::FollowSuite`]).
    FollowSuite(AppId),
    /// The app adopts the suite ([`Op::Adopt`]): the app, its defaults as a choice with every field set, and what it
    /// showed before.
    Adopt(AppId, SuiteChoice, ShownBefore),
}

/// The changes committing `draft` for `app` makes, in order: the app's own choice cleared when the draft asks for
/// "Same as All Apps", then the change written to the draft's target.
fn draft_ops(app: &AppId, draft: AppearanceDraft) -> impl Iterator<Item = PendingOp> {
    let scope = match draft.target {
        Target::ThisApp => Scope::App(app.clone()),
        Target::AllApps => Scope::Suite,
    };
    let follow = draft.same_as_all_apps.then(|| PendingOp::FollowSuite(app.clone()));
    follow.into_iter().chain(std::iter::once(PendingOp::Update(scope, draft.change)))
}

impl PendingOp {
    /// `state` after the store applies this change. Base and disk alike: no conflict is possible.
    fn applied_to(&self, state: Accepted) -> Accepted {
        match self {
            PendingOp::Update(scope, change) => merge_scoped(&state, &state, scope, change).unwrap_or(state),
            PendingOp::FollowSuite(app) => follow_suite(&state, app),
            PendingOp::Adopt(app, defaults, before) => adopt(&state, app, defaults, before),
        }
    }
}

/// The app's view of the suite: the accepted state, the user's changes on their way, and the
/// notices to show.
///
/// Each frame the app calls [`sync`](Self::sync) (one atomic load unless something changed),
/// shows [`shown`](Self::shown) for its own [`Scope::App`] with its own defaults, and resolves with
/// [`theme`](Self::theme) as the lookup. User picks go to [`change`](Self::change), for the app's own choice or, in a
/// theme manager, the suite's or another app's.
///
/// At most one change is in flight. Picks in a row for one scope made meanwhile merge into one queued change (a later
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
    /// Changes waiting for the one in flight, in order; picks in a row for one scope merge into one.
    queued: Vec<PendingOp>,
    conflict: Option<(Accepted, Scope, SelectionChange)>,
    failure: Option<(PendingOp, StoreError)>,
    theme_save: SaveSlot<ThemeId>,
    pack_save: SaveSlot<IconPackId>,
    app_icons_save: SaveSlot<AppIconSetId>,
    /// The library sets last sent with [`Op::Shown`].
    shown: ShownSets,
    /// Open couldn't read `selection.json`: changes wait in the queue for the worker's first
    /// snapshot instead of merging against a state nobody read.
    hold: bool,
    /// What [`shown`](Self::shown) gives changed here since [`sync`](Self::sync) last said so: a change made or sent
    /// again.
    moved: bool,
}

impl SuiteClient {
    /// A client for `watch`, starting from its current snapshot.
    pub fn new(watch: SuiteWatch) -> Self {
        let snapshot = watch.snapshot();
        let hold = !watch.selection_read();
        SuiteClient {
            watch,
            generation: None,
            snapshot,
            pending: None,
            queued: Vec::new(),
            conflict: None,
            failure: None,
            theme_save: SaveSlot::default(),
            pack_save: SaveSlot::default(),
            app_icons_save: SaveSlot::default(),
            shown: ShownSets::default(),
            hold,
            moved: false,
        }
    }

    /// An in-memory suite, for app constructors and tests.
    pub fn memory() -> Self {
        Self::new(SuiteWatch::memory())
    }

    /// Takes the watch's latest snapshot, handles the answer to the change in flight and sends the
    /// queued one. A watch without a worker answers each change inside the request and wakes no
    /// one, so the client takes snapshots until it holds the latest: the queued changes go out and
    /// are answered within this call. Returns whether anything the app shows may have changed: a
    /// new snapshot, or a change made through this client since the last `sync`.
    pub fn sync(&mut self) -> bool {
        let mut changed = std::mem::take(&mut self.moved);
        loop {
            let generation = self.watch.generation();
            if self.generation == Some(generation) {
                return changed;
            }
            changed = true;
            self.generation = Some(generation);
            self.snapshot = self.watch.snapshot();
            if self.hold && generation > 0 {
                self.hold = false;
                if self.pending.is_none() {
                    self.send_next();
                }
            }
            self.settle();
            self.theme_save.settle(&self.snapshot);
            self.pack_save.settle(&self.snapshot);
            self.app_icons_save.settle(&self.snapshot);
        }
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
        let accepted = &self.snapshot.accepted;
        let Pending { op, .. } = pending;
        match result {
            Some(Err(StoreError::Conflict { disk, scope, mine })) => self.conflict = Some((*disk, scope, mine)),
            Some(Err(error)) => self.failure = Some((op, error)),
            // More than RESULTS_KEPT other results arrived between two syncs. The accepted
            // state is the only evidence left: a change it doesn't show may have failed.
            None if op.applied_to(accepted.clone()) != *accepted => self.failure = Some((op, StoreError::Lost)),
            Some(Ok(_)) | None => {}
        }
        self.send_next();
    }

    /// The user changed fields of `scope`'s choice: an app's Appearance menu and page change its own
    /// ([`Scope::App`]), a theme manager the suite's or any app's. Notices about earlier changes are cleared.
    pub fn change(&mut self, scope: Scope, change: SelectionChange) {
        self.dismiss();
        self.submit(PendingOp::Update(scope, change));
    }

    /// The app's own choice is removed: it follows the suite in every field ([`Op::FollowSuite`]). Never conflicts.
    /// Changes made before and after keep their order. Notices about earlier changes are cleared.
    pub fn follow_suite(&mut self, app: AppId) {
        self.dismiss();
        self.submit(PendingOp::FollowSuite(app));
    }

    /// `app` adopts the suite on its first start with it ([`Op::Adopt`]): its own choice gets every field it showed
    /// `before`, its `defaults` for the rest, and the suite marks it adopted ([`Accepted::adopted`]), in one write
    /// after the suite has been read. Nothing is sent once the read state marks `app` adopted, so an app calls this on
    /// every start. Never conflicts; a failure shows as [`failure`](Self::failure).
    pub fn adopt(&mut self, app: AppId, defaults: &AppDefaults, before: ShownBefore) {
        if self.adopted(&app) {
            return;
        }
        let defaults = SuiteChoice::from(SuiteChoice::default().with_defaults(defaults));
        self.submit(PendingOp::Adopt(app, defaults, before));
    }

    /// Whether the suite's accepted state marks `app` adopted ([`adopt`](Self::adopt)): its earlier look is in
    /// `selection.json`, so the app may drop the preferences it kept that look in. False until the suite has been read.
    pub fn adopted(&self, app: &AppId) -> bool {
        self.accepted().adopted.contains(app)
    }

    /// Applies an Appearance group's draft for `app`: its own choice is cleared first when the draft asks for
    /// "Same as All Apps", then the change is written to the draft's target. All Apps also clears the fields it sets from
    /// every app's own choice.
    pub fn commit(&mut self, app: &AppId, draft: AppearanceDraft) {
        self.dismiss();
        for op in draft_ops(app, draft) {
            self.submit(op);
        }
    }

    /// The choice `app` would show with `draft` committed ([`commit`](Self::commit)), changes on their way included,
    /// without writing anything: what an Appearance group's rows and an app's preview of the draft show.
    pub fn shown_with(&self, app: &AppId, draft: &AppearanceDraft) -> SuiteChoice {
        draft_ops(app, draft.clone()).fold(self.expected(), |state, op| op.applied_to(state)).choice(&Scope::App(app.clone()))
    }

    fn submit(&mut self, op: PendingOp) {
        if matches!(&op, PendingOp::Update(_, change) if change.is_empty()) {
            return;
        }
        self.moved = true;
        if self.pending.is_none() && !self.hold {
            self.send(op);
            return;
        }
        // Only into the last change: a suite change clears app fields, so changes of different scopes keep their order.
        match (self.queued.last_mut(), op) {
            (Some(PendingOp::Update(queued_scope, queued)), PendingOp::Update(scope, change)) if *queued_scope == scope => {
                *queued = std::mem::take(queued).then(change)
            }
            (_, op) => self.queued.push(op),
        }
    }

    fn send_next(&mut self) {
        if !self.queued.is_empty() {
            let op = self.queued.remove(0);
            self.send(op);
        }
    }

    fn send(&mut self, op: PendingOp) {
        let request = match &op {
            PendingOp::Update(scope, change) => Op::Update { base: self.snapshot.accepted.clone(), scope: scope.clone(), change: change.clone() },
            PendingOp::FollowSuite(app) => Op::FollowSuite(app.clone()),
            PendingOp::Adopt(app, defaults, before) => Op::Adopt { app: app.clone(), defaults: defaults.clone(), before: before.clone() },
        };
        let id = self.watch.request(request);
        self.pending = Some(Pending { id, op });
    }

    /// Shows the library theme `id` in the apps' theme menus and pages, or hides it ([`Op::ShowInApps`]). Returns the
    /// request id; the result is in a later snapshot's [`results`](Snapshot::results).
    pub fn show_in_apps(&mut self, id: ThemeId, shown: bool) -> u64 {
        self.watch.request(Op::ShowInApps { theme: id, shown })
    }

    /// Marks the library or built-in theme `id` as a favourite of every app, or unmarks it ([`Op::Favorite`]). Returns
    /// the request id; the result is in a later snapshot's [`results`](Snapshot::results).
    pub fn favorite(&mut self, id: ThemeId, on: bool) -> u64 {
        self.watch.request(Op::Favorite(id, on))
    }

    /// Whether the suite's selection has been read: false from an open that couldn't read
    /// `selection.json` until the worker's first snapshot. Until then [`accepted`](Self::accepted)
    /// is no one's choice, and changes wait in the queue.
    pub fn selection_read(&self) -> bool {
        !self.hold
    }

    /// The choice `scope` shows ([`Accepted::choice`]: an app's own over the suite's): the accepted state with the
    /// changes on their way applied. A picked library theme the snapshot hasn't loaded yet shows in its slot only once
    /// it has, so the app never falls back to its own palette in between.
    pub fn shown(&self, scope: &Scope) -> SuiteChoice {
        let accepted = self.snapshot.accepted.choice(scope);
        let mut shown = self.expected().choice(scope);
        if shown.theme_light.as_ref().is_some_and(|id| self.is_loading(id)) {
            shown.theme_light = accepted.theme_light.clone();
        }
        if shown.theme_dark.as_ref().is_some_and(|id| self.is_loading(id)) {
            shown.theme_dark = accepted.theme_dark.clone();
        }
        shown
    }

    /// The accepted state with the change in flight and the queued ones applied, as the store will apply them.
    fn expected(&self) -> Accepted {
        let pending = self.pending.iter().map(|p| &p.op);
        pending.chain(self.queued.iter()).fold(self.snapshot.accepted.clone(), |state, op| op.applied_to(state))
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

    /// True while `id` is a library theme the snapshot hasn't loaded yet: one just picked, with no problem reported for
    /// it. An app keeps its current look while this is true.
    pub fn is_loading(&self, id: &ThemeId) -> bool {
        !id.is_builtin() && !self.snapshot.has_theme(id) && self.is_requested(id) && !self.has_problem(id)
    }

    fn is_requested(&self, id: &ThemeId) -> bool {
        let picked = |op: &PendingOp| matches!(op, PendingOp::Update(_, change) if change.picked().any(|p| p == id));
        self.pending.as_ref().is_some_and(|p| picked(&p.op)) || self.queued.iter().any(picked)
    }

    fn has_problem(&self, id: &ThemeId) -> bool {
        self.snapshot.problems.iter().any(|p| matches!(p, Problem::File { kind: FileKind::Theme, stem, .. } if stem == id.as_str()))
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
        self.pending.is_some() || !self.queued.is_empty()
    }

    /// The last change another app's choice blocked: the suite's state, whose choice the change was for, and the
    /// user's change. Show "Changed in another Craft app; your choice wasn't applied" with "Apply mine".
    pub fn conflict(&self) -> Option<&(Accepted, Scope, SelectionChange)> {
        self.conflict.as_ref()
    }

    /// The last change that failed and the reason. Show it with "Retry". The reason is
    /// [`StoreError::Lost`] when the change's result was gone before the client saw it and the
    /// suite's state doesn't show the change.
    pub fn failure(&self) -> Option<&(PendingOp, StoreError)> {
        self.failure.as_ref()
    }

    /// Sends the change from the last conflict again, on the state the suite has now.
    pub fn apply_mine(&mut self) {
        if let Some((_, scope, mine)) = self.conflict.take() {
            self.submit(PendingOp::Update(scope, mine));
        }
    }

    /// Sends the last failed change again.
    pub fn retry(&mut self) {
        if let Some((op, _)) = self.failure.take() {
            self.submit(op);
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

    /// What the Appearance group of `app` needs, owned so it can outlive the borrow of the client: the suite's choice,
    /// the app's own entry and what the app shows, each with the changes on their way applied.
    pub fn app_view(&self, app: &AppId) -> SuiteView {
        let scope = Scope::App(app.clone());
        SuiteView {
            app: app.clone(),
            suite: self.shown(&Scope::Suite),
            own: self.expected().entry(&scope),
            shown: self.shown(&scope),
            snapshot: Arc::clone(&self.snapshot),
            importing: false,
        }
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

/// One app's choice as the Appearance group sees it: [`SuiteClient::app_view`], from the latest snapshot.
#[derive(Clone)]
pub struct SuiteView {
    /// The app.
    pub app: AppId,
    /// The suite's choice, which every app follows where its own entry leaves a field unset.
    pub suite: SuiteChoice,
    /// The fields the app's own entry holds, changes on their way included; empty when the app follows the suite.
    pub own: SuiteChoice,
    /// The choice the app shows: its own over the suite's.
    pub shown: SuiteChoice,
    /// The suite folder's library of themes.
    pub snapshot: Arc<Snapshot>,
    /// An import the app started is running; the group's Import Theme… waits for it. [`SuiteClient::app_view`] gives
    /// `false`: the app's suite follow, which runs imports, sets it.
    pub importing: bool,
}
