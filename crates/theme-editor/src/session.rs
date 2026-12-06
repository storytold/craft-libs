//! The editing session of one theme: the saved theme, the draft the edits make, the value a running gesture proposes,
//! and the undo history. Every value a view reads is tracked, so a view keys on it without a hand-kept revision.

use crate::editing::Refusal;
use craft_behavior::edit_history::Step;
use craft_behavior::{CancelReason, EditEvent, EditHistory, GestureId, Mixed};
use craft_theme::edit::{Change, Edit, apply};
use craft_theme::format::{self, FormatErrors, ThemeFile};
use craft_theme::{ThemeDef, ThemeId};
use craft_theme_store::FileStamp;
use craft_tracked::Tracked;
use craft_ui::contract::PlainData;
use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::path::Path;
use std::sync::Arc;

/// The document a session edits, which keys it in [`Sessions`]: a built-in or library theme by its id, a theme file
/// outside the library by its path. A file may hold a library theme's id (an exported copy opened back from disk) and
/// still be a document of its own.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, PlainData)]
#[non_exhaustive]
pub enum SessionKey {
    /// A built-in or library theme.
    Theme(ThemeId),
    /// A theme file outside the library.
    File(Arc<Path>),
}

impl From<ThemeId> for SessionKey {
    fn from(id: ThemeId) -> Self {
        SessionKey::Theme(id)
    }
}

impl From<&ThemeId> for SessionKey {
    fn from(id: &ThemeId) -> Self {
        SessionKey::Theme(id.clone())
    }
}

impl From<&SessionKey> for SessionKey {
    fn from(key: &SessionKey) -> Self {
        key.clone()
    }
}

/// Where a session's theme comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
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
    /// A theme file outside the library, as it was when it was read or last saved.
    #[non_exhaustive]
    File {
        /// The file.
        path: Arc<Path>,
        /// The file's stamp then; a save checks it.
        stamp: FileStamp,
    },
}

impl ThemeSource {
    /// A library theme whose file had `stamp`.
    pub fn library(stamp: FileStamp) -> Self {
        ThemeSource::Library { stamp }
    }

    /// The theme file at `path`, which had `stamp`.
    pub fn file(path: impl Into<Arc<Path>>, stamp: FileStamp) -> Self {
        ThemeSource::File { path: path.into(), stamp }
    }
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
/// - The draft's version is the saved theme's: the version belongs to the file, and Save writes the next one.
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
    /// The last edit the session refused, until a later edit is taken.
    refused: Tracked<Option<Refusal>>,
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
            refused: Tracked::new(None),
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

    /// An editable session of the theme file at `path`, parsed as `file`, which had `stamp`.
    pub fn file(file: ThemeFile, path: impl Into<Arc<Path>>, stamp: FileStamp) -> Self {
        let theme = Arc::new(file.theme.clone());
        ThemeSession::new(ThemeSource::file(path, stamp), Some(file), theme)
    }

    /// An editable session from `source` (a library theme or a theme file) whose draft `draft` an earlier run left
    /// over `file`: the draft is one undo step over the saved theme.
    pub(crate) fn restored(file: ThemeFile, source: ThemeSource, draft: ThemeDef) -> Self {
        let theme = Arc::new(file.theme.clone());
        let mut session = ThemeSession::new(source, Some(file), theme);
        session.replace(Arc::new(draft), "Restore draft".into());
        session
    }

    /// The theme's id.
    pub fn id(&self) -> &ThemeId {
        &self.saved.id
    }

    /// The document the session edits.
    pub fn key(&self) -> SessionKey {
        match &self.source {
            ThemeSource::File { path, .. } => SessionKey::File(Arc::clone(path)),
            ThemeSource::Builtin | ThemeSource::Unloaded | ThemeSource::Library { .. } => SessionKey::Theme(self.saved.id.clone()),
        }
    }

    /// Where the theme comes from.
    pub fn source(&self) -> &ThemeSource {
        &self.source
    }

    /// Whether the session refuses every edit.
    pub fn is_read_only(&self) -> bool {
        !matches!(self.source, ThemeSource::Library { .. } | ThemeSource::File { .. })
    }

    /// The stamp of the library file or the theme file when it was read or last saved; none for a read-only session.
    pub fn stamp(&self) -> Option<FileStamp> {
        match &self.source {
            ThemeSource::Library { stamp } | ThemeSource::File { stamp, .. } => Some(*stamp),
            ThemeSource::Builtin | ThemeSource::Unloaded => None,
        }
    }

    /// The theme file of a session from a file outside the library.
    pub fn path(&self) -> Option<&Arc<Path>> {
        match &self.source {
            ThemeSource::File { path, .. } => Some(path),
            ThemeSource::Builtin | ThemeSource::Unloaded | ThemeSource::Library { .. } => None,
        }
    }

    /// The last edit the session refused, until a later edit of it is taken.
    pub fn refused(&self) -> &Tracked<Option<Refusal>> {
        &self.refused
    }

    /// Records `refusal` as the last refused edit, or clears it; the tracked value is written only when it changes.
    pub(crate) fn set_refused(&mut self, refusal: Option<Refusal>) {
        if *self.refused != refusal {
            *self.refused = refusal;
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

    /// Writes the draft when `after` differs from it, so an edit that changes nothing moves no revision. The draft
    /// takes the saved theme's version.
    fn write_draft(&mut self, after: Arc<ThemeDef>) {
        let after = self.with_saved_version(after);
        if *self.draft != after {
            *self.draft = after;
        }
    }

    /// `theme` with the saved theme's version: a value from before the last save (an undo step, a gesture that ran
    /// across it) carries the version it had then.
    fn with_saved_version(&self, mut theme: Arc<ThemeDef>) -> Arc<ThemeDef> {
        if theme.version != self.saved.version {
            Arc::make_mut(&mut theme).version = self.saved.version;
        }
        if *theme == **self.saved { Arc::clone(&*self.saved) } else { theme }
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
        *self.draft = self.with_saved_version(now);
        true
    }

    /// The draft as theme file text, with the unknown keys of the file it was read from.
    pub fn draft_file(&self) -> Result<String, FormatErrors> {
        self.file_of((**self.draft).clone()).and_then(|file| format::write(&file))
    }

    /// `theme` as a file with the unknown keys of the file the session's theme was read from.
    pub(crate) fn file_of(&self, theme: ThemeDef) -> Result<ThemeFile, FormatErrors> {
        let mut file = match &self.file {
            Some(file) => file.clone(),
            None => format::to_file(&theme)?,
        };
        file.theme = theme;
        // A set stays embedded only while the theme still names it.
        if file.embedded.icon_pack.as_ref().map(|pack| &pack.pack.id) != file.theme.icon_pack.as_ref() {
            file.embedded.icon_pack = None;
        }
        if file.embedded.app_icons.as_ref().map(|set| &set.set.id) != file.theme.app_icons.as_ref() {
            file.embedded.app_icons = None;
        }
        Ok(file)
    }

    /// What Save writes: the draft with the next version, as a file and as its text.
    pub fn to_save(&self) -> Result<(ThemeFile, String), FormatErrors> {
        let mut theme = (**self.draft).clone();
        theme.version = self.saved.version.saturating_add(1);
        let file = self.file_of(theme)?;
        let text = format::write(&file)?;
        Ok((file, text))
    }

    /// Takes a finished save: `file`, from `source`, is the saved theme. The draft becomes it unless an edit came in
    /// while the save ran; the history stays.
    pub fn saved_as(&mut self, file: ThemeFile, source: ThemeSource) {
        let saved = Arc::new(file.theme.clone());
        self.source = source;
        self.file = Some(file);
        *self.saved = saved;
        let draft = self.with_saved_version(Arc::clone(&*self.draft));
        if !Arc::ptr_eq(&draft, &*self.draft) {
            *self.draft = draft;
        }
    }

    /// Takes the file as it is now, whatever the draft holds (the Reload answer to a conflict): `file` from `source`
    /// becomes the saved theme and the draft, and the history starts again.
    pub fn take_disk(&mut self, file: ThemeFile, source: ThemeSource) {
        let theme = Arc::new(file.theme.clone());
        self.source = source;
        self.file = Some(file);
        self.history = EditHistory::new(&theme);
        self.gesture = None;
        self.end_live();
        self.set_refused(None);
        *self.saved = Arc::clone(&theme);
        *self.draft = theme;
    }

    /// Drops the draft: the saved theme becomes the draft and the history starts again (after Save As took the draft
    /// to another theme).
    pub fn drop_draft(&mut self) {
        let saved = Arc::clone(&*self.saved);
        self.history = EditHistory::new(&saved);
        self.gesture = None;
        self.end_live();
        self.set_refused(None);
        if !Arc::ptr_eq(&*self.draft, &saved) {
            *self.draft = saved;
        }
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
        self.take_disk(file, ThemeSource::Library { stamp });
        true
    }
}

/// The sessions of the documents opened in this run, one per [`SessionKey`]. A session stays for the run, so a draft
/// keeps its edits and history while another document is shown. A theme id names a built-in or library theme's
/// session.
#[derive(Default)]
pub struct Sessions(BTreeMap<SessionKey, ThemeSession>);

impl Sessions {
    /// The session of `key`.
    pub fn get(&self, key: impl Into<SessionKey>) -> Option<&ThemeSession> {
        self.0.get(&key.into())
    }

    /// The session of `key`, to edit.
    pub fn get_mut(&mut self, key: impl Into<SessionKey>) -> Option<&mut ThemeSession> {
        self.0.get_mut(&key.into())
    }

    /// Opens `session`. An existing session of its document stays unless it is read-only and `session` is editable
    /// (a library theme's file arrived): a draft restored or opened earlier keeps its edits.
    pub fn open(&mut self, session: ThemeSession) -> &mut ThemeSession {
        match self.0.entry(session.key()) {
            Entry::Occupied(mut kept) => {
                if kept.get().is_read_only() && !session.is_read_only() {
                    kept.insert(session);
                }
                kept.into_mut()
            }
            Entry::Vacant(place) => place.insert(session),
        }
    }

    /// Opens `session` in place of any session of its document (a file written over by Save As).
    pub fn replace(&mut self, session: ThemeSession) -> &mut ThemeSession {
        match self.0.entry(session.key()) {
            Entry::Occupied(mut kept) => {
                kept.insert(session);
                kept.into_mut()
            }
            Entry::Vacant(place) => place.insert(session),
        }
    }

    /// Drops the session of `key`.
    pub fn remove(&mut self, key: impl Into<SessionKey>) {
        self.0.remove(&key.into());
    }

    /// Every session, by document.
    pub fn iter(&self) -> impl Iterator<Item = &ThemeSession> {
        self.0.values()
    }
}
