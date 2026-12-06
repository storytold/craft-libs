//! The editing session of one theme: the saved theme, the draft the edits make, the value a running gesture proposes,
//! and the undo history. Every value a view reads is tracked, so a view keys on it without a hand-kept revision.

use craft_behavior::edit_history::Step;
use craft_behavior::{CancelReason, EditEvent, EditHistory, GestureId, Mixed};
use craft_theme::edit::{Change, Edit, apply};
use craft_theme::format::{self, FormatErrors, ThemeFile};
use craft_theme::{ThemeDef, ThemeId};
use craft_theme_store::FileStamp;
use craft_tracked::Tracked;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::sync::Arc;

/// Where a session's theme comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ThemeSource {
    /// A built-in theme: read-only; it is duplicated before it is edited.
    Builtin,
    /// A library theme whose file has not arrived yet: shown read-only until it does.
    Unloaded,
    /// A library theme, as its file was when it was read.
    #[non_exhaustive]
    Library {
        /// The file's stamp then; a save checks it.
        stamp: FileStamp,
    },
}

/// One edit sent to a session: the steps of a gesture, or a change that is one step by itself. A gesture's steps
/// carry the id of the component's gesture, and steps of a gesture other than the running one are ignored.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum SessionEdit {
    /// A gesture began; `label` names its undo step.
    #[non_exhaustive]
    Begin {
        /// The gesture.
        id: GestureId,
        /// The undo step's name.
        label: Arc<str>,
    },
    /// The gesture proposes `edit`, applied to the draft as it was when the gesture began.
    #[non_exhaustive]
    Update {
        /// The gesture.
        id: GestureId,
        /// The proposed edit.
        edit: Edit,
    },
    /// The gesture ended with its last proposal: one undo step.
    #[non_exhaustive]
    Commit {
        /// The gesture.
        id: GestureId,
    },
    /// The gesture ended without a commit: the draft stays as it was when it began.
    #[non_exhaustive]
    Cancel {
        /// The gesture.
        id: GestureId,
        /// Why it ended.
        reason: CancelReason,
    },
    /// `edit` as one undo step.
    #[non_exhaustive]
    Set {
        /// The edit.
        edit: Edit,
        /// The undo step's name.
        label: Arc<str>,
    },
    /// The draft set back to the saved theme, as one undo step.
    #[non_exhaustive]
    RevertAll {
        /// The undo step's name.
        label: Arc<str>,
    },
    /// `change` set back to the saved value, as one undo step.
    #[non_exhaustive]
    Revert {
        /// The change to revert.
        change: Change,
        /// The undo step's name.
        label: Arc<str>,
    },
}

impl SessionEdit {
    /// Gesture `id` began; `label` names its undo step.
    pub fn begin(id: GestureId, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Begin { id, label: label.into() }
    }

    /// Gesture `id` proposes `edit`.
    pub fn update(id: GestureId, edit: Edit) -> Self {
        SessionEdit::Update { id, edit }
    }

    /// Gesture `id` ended with its last proposal.
    pub fn commit(id: GestureId) -> Self {
        SessionEdit::Commit { id }
    }

    /// Gesture `id` ended without a commit, for `reason`.
    pub fn cancel(id: GestureId, reason: CancelReason) -> Self {
        SessionEdit::Cancel { id, reason }
    }

    /// `edit` as one undo step named `label`.
    pub fn set(edit: Edit, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Set { edit, label: label.into() }
    }

    /// The draft set back to the saved theme, as one undo step named `label`.
    pub fn revert_all(label: impl Into<Arc<str>>) -> Self {
        SessionEdit::RevertAll { label: label.into() }
    }

    /// `change` set back to the saved value, as one undo step named `label`.
    pub fn revert(change: Change, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Revert { change, label: label.into() }
    }
}

/// Why a session refused an edit.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum EditRefused {
    /// The session is read-only: a built-in theme, or a library theme whose file has not arrived.
    ReadOnly,
    /// The result would not be a valid theme ([`ThemeDef::validate`]).
    Invalid(FormatErrors),
}

/// The editing session of one theme.
///
/// - The draft is the committed value: Commit, Set, Revert, undo and redo write it, each once. A gesture's Updates
///   write only the live value, so what keys on the draft (the explanation, the contrast report) does not follow a
///   drag.
/// - [`shown`](Self::shown) is the live value while a gesture runs, else the draft: what a preview shows.
/// - A read-only session refuses every edit.
pub struct ThemeSession {
    source: ThemeSource,
    /// The file the theme was read from, so the draft is written with its unknown keys; none when read-only.
    file: Option<ThemeFile>,
    saved: Tracked<Arc<ThemeDef>>,
    draft: Tracked<Arc<ThemeDef>>,
    live: Tracked<Option<Arc<ThemeDef>>>,
    history: EditHistory<Arc<ThemeDef>>,
    /// The running gesture.
    gesture: Option<GestureId>,
}

impl ThemeSession {
    fn new(source: ThemeSource, file: Option<ThemeFile>, theme: Arc<ThemeDef>) -> Self {
        ThemeSession {
            source,
            file,
            history: EditHistory::new(&theme),
            draft: Tracked::new(Arc::clone(&theme)),
            saved: Tracked::new(theme),
            live: Tracked::new(None),
            gesture: None,
        }
    }

    /// A read-only session of the built-in theme `theme`.
    pub fn builtin(theme: Arc<ThemeDef>) -> Self {
        ThemeSession::new(ThemeSource::Builtin, None, theme)
    }

    /// A read-only session of a library theme shown before its file arrives.
    pub fn read_only(theme: Arc<ThemeDef>) -> Self {
        ThemeSession::new(ThemeSource::Unloaded, None, theme)
    }

    /// An editable session of the library theme parsed as `file`, whose file had `stamp`.
    pub fn library(file: ThemeFile, stamp: FileStamp) -> Self {
        let theme = Arc::new(file.theme.clone());
        ThemeSession::new(ThemeSource::Library { stamp }, Some(file), theme)
    }

    /// A library session whose draft `draft` an earlier run left over `file`: the draft is one undo step over the
    /// saved theme.
    pub(crate) fn restored(file: ThemeFile, stamp: FileStamp, draft: ThemeDef) -> Self {
        let mut session = ThemeSession::library(file, stamp);
        session.replace(Arc::new(draft), "Restore draft".into());
        session
    }

    /// The theme's id.
    pub fn id(&self) -> &ThemeId {
        &self.saved.id
    }

    /// Where the theme comes from.
    pub fn source(&self) -> &ThemeSource {
        &self.source
    }

    /// Whether the session refuses every edit.
    pub fn is_read_only(&self) -> bool {
        !matches!(self.source, ThemeSource::Library { .. })
    }

    /// The library file's stamp when it was read; none for a read-only session.
    pub fn stamp(&self) -> Option<FileStamp> {
        match self.source {
            ThemeSource::Library { stamp } => Some(stamp),
            ThemeSource::Builtin | ThemeSource::Unloaded => None,
        }
    }

    /// The theme as saved.
    pub fn saved(&self) -> &Tracked<Arc<ThemeDef>> {
        &self.saved
    }

    /// The committed draft.
    pub fn draft(&self) -> &Tracked<Arc<ThemeDef>> {
        &self.draft
    }

    /// The value the running gesture proposes; none between gestures.
    pub fn live(&self) -> &Tracked<Option<Arc<ThemeDef>>> {
        &self.live
    }

    /// The live value while a gesture runs, else the draft.
    pub fn shown(&self) -> &Arc<ThemeDef> {
        self.live.as_ref().unwrap_or(&*self.draft)
    }

    /// Whether the draft differs from the saved theme.
    pub fn is_dirty(&self) -> bool {
        !Arc::ptr_eq(&*self.draft, &*self.saved) && **self.draft != **self.saved
    }

    /// Takes in `edit`. A refused Update keeps the last live value; any other refused edit changes nothing.
    pub fn edit(&mut self, edit: SessionEdit) -> Result<(), EditRefused> {
        if self.is_read_only() {
            return Err(EditRefused::ReadOnly);
        }
        match edit {
            SessionEdit::Begin { id, label } => {
                self.end_live();
                self.gesture = Some(id);
                self.history.record(&EditEvent::begin(id, Mixed::Same(Arc::clone(&*self.draft)), label, None));
            }
            SessionEdit::Update { id, edit } => {
                if self.gesture == Some(id) {
                    let proposed = apply(&self.draft, &edit).map_err(EditRefused::Invalid)?;
                    *self.live = Some(Arc::new(proposed));
                }
            }
            SessionEdit::Commit { id } => {
                if self.gesture == Some(id) {
                    self.gesture = None;
                    match self.live.edit(Option::take) {
                        Some(after) => {
                            self.history.record(&EditEvent::commit(id, Mixed::Same(Arc::clone(&*self.draft)), Arc::clone(&after)));
                            self.write_draft(after);
                        }
                        None => self.history.record(&EditEvent::cancel(id, CancelReason::Refused, None)),
                    }
                }
            }
            SessionEdit::Cancel { id, reason } => {
                if self.gesture == Some(id) {
                    self.gesture = None;
                    self.end_live();
                    self.history.record(&EditEvent::cancel(id, reason, None));
                }
            }
            SessionEdit::Set { edit, label } => {
                let after = apply(&self.draft, &edit).map_err(EditRefused::Invalid)?;
                self.replace(Arc::new(after), label);
            }
            SessionEdit::RevertAll { label } => {
                if self.is_dirty() {
                    self.replace(Arc::clone(&*self.saved), label);
                }
            }
            SessionEdit::Revert { change, label } => {
                let after = change.revert(&self.draft).map_err(EditRefused::Invalid)?;
                self.replace(Arc::new(after), label);
            }
        }
        Ok(())
    }

    /// Makes `after` the draft as one undo step named `label`, ending a running gesture.
    fn replace(&mut self, after: Arc<ThemeDef>, label: Arc<str>) {
        self.gesture = None;
        self.end_live();
        self.history.record(&EditEvent::set(Mixed::Same(Arc::clone(&*self.draft)), Arc::clone(&after), label, None));
        self.write_draft(after);
    }

    /// Writes the draft when `after` differs from it, so an edit that changes nothing moves no revision.
    fn write_draft(&mut self, after: Arc<ThemeDef>) {
        if *self.draft != after {
            *self.draft = after;
        }
    }

    /// Drops the live value, if there is one.
    fn end_live(&mut self) {
        if self.live.is_some() {
            *self.live = None;
        }
    }

    /// An undo would change the draft.
    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    /// A redo would change the draft.
    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    /// Steps the draft back or forward, ending a running gesture. False when there is nowhere to go.
    pub fn step(&mut self, step: Step) -> bool {
        let mut now = Arc::clone(&*self.draft);
        if !self.history.step(&mut now, step) {
            return false;
        }
        self.gesture = None;
        self.end_live();
        *self.draft = now;
        true
    }

    /// The draft as theme file text, with the unknown keys of the file it was read from.
    pub fn draft_file(&self) -> Result<String, FormatErrors> {
        let mut file = match &self.file {
            Some(file) => file.clone(),
            None => format::to_file(&self.draft)?,
        };
        file.theme = (**self.draft).clone();
        format::write(&file)
    }

    /// The saved theme as theme file text, with the unknown keys of its file.
    pub(crate) fn saved_file(&self) -> Result<String, FormatErrors> {
        match &self.file {
            Some(file) => format::write(file),
            None => format::to_file(&self.saved).and_then(|file| format::write(&file)),
        }
    }

    /// Takes a newer version of the library file: `file` with `stamp` becomes the saved theme and the draft, and the
    /// history starts again. Refused, and nothing changes, while the draft is dirty, a gesture runs or the session is
    /// read-only.
    pub fn reload(&mut self, file: ThemeFile, stamp: FileStamp) -> bool {
        if self.is_read_only() || self.is_dirty() || self.gesture.is_some() {
            return false;
        }
        let theme = Arc::new(file.theme.clone());
        self.source = ThemeSource::Library { stamp };
        self.file = Some(file);
        self.history = EditHistory::new(&theme);
        self.end_live();
        *self.saved = Arc::clone(&theme);
        *self.draft = theme;
        true
    }
}

/// The sessions of the themes opened in this run, one per theme id. A session stays for the run, so a draft keeps its
/// edits and history while another theme is shown.
#[derive(Default)]
pub struct Sessions(BTreeMap<ThemeId, ThemeSession>);

impl Sessions {
    /// The session of `id`.
    pub fn get(&self, id: &ThemeId) -> Option<&ThemeSession> {
        self.0.get(id)
    }

    /// The session of `id`, to edit.
    pub fn get_mut(&mut self, id: &ThemeId) -> Option<&mut ThemeSession> {
        self.0.get_mut(id)
    }

    /// Opens `session`. An existing session of its id stays unless it is read-only and `session` is editable (a
    /// library theme's file arrived): a draft restored or opened earlier keeps its edits.
    pub fn open(&mut self, session: ThemeSession) -> &mut ThemeSession {
        match self.0.entry(session.id().clone()) {
            Entry::Occupied(mut kept) => {
                if kept.get().is_read_only() && !session.is_read_only() {
                    kept.insert(session);
                }
                kept.into_mut()
            }
            Entry::Vacant(place) => place.insert(session),
        }
    }

    /// Drops the session of `id`.
    pub fn remove(&mut self, id: &ThemeId) {
        self.0.remove(id);
    }

    /// Every session, by theme id.
    pub fn iter(&self) -> impl Iterator<Item = &ThemeSession> {
        self.0.values()
    }
}
