//! The editing session of one theme document: the saved theme, the draft the edits make, the value a running gesture
//! proposes, the drafts of the library icon pack and app-icon set the theme names (its companions), and the one undo
//! history over all the drafts. Every value a view reads is tracked, so a view keys on it without a hand-kept revision.

mod companion;

use crate::editing::Refusal;
pub use companion::{Companion, CompanionEdit, CompanionFile, CompanionSource};
use companion::{Drafted, Kind, PackKind, SetKind};
use craft_behavior::edit_history::Step;
use craft_behavior::{CancelReason, EditEvent, EditHistory, GestureId, Mixed};
use craft_theme::app_icons::{AppIconSetDef, AppIconsEdit};
use craft_theme::edit::{Change, Edit, Key, apply_all};
use craft_theme::format::{self, FormatErrors, ThemeFile};
use craft_theme::icon_pack::{IconPackDef, PackEdit};
use craft_theme::{ThemeDef, ThemeId};
use craft_theme_store::{FileStamp, Snapshot};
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

impl SessionKey {
    /// The parameters a command that names this document carries: `{"theme": id}` or `{"file": path}`.
    pub fn params(&self) -> serde_json::Value {
        match self {
            SessionKey::Theme(id) => serde_json::json!({ "theme": id.as_str() }),
            SessionKey::File(path) => serde_json::json!({ "file": path.to_string_lossy() }),
        }
    }

    /// The document command parameters name, as [`params`](Self::params) writes them.
    pub fn from_params(params: &serde_json::Value) -> Option<SessionKey> {
        if let Some(path) = params.get("file").and_then(serde_json::Value::as_str) {
            return Some(SessionKey::File(Arc::from(Path::new(path))));
        }
        let id = params.get("theme")?.as_str()?;
        ThemeId::parse(id).ok().map(SessionKey::Theme)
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
        edit: Compound,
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
        edit: Compound,
        /// The undo step's name.
        label: Arc<str>,
    },
    /// The draft set back to the saved theme, as one undo step.
    #[non_exhaustive]
    RevertAll {
        /// The undo step's name.
        label: Arc<str>,
    },
    /// `changes` set back to their saved values, as one undo step.
    #[non_exhaustive]
    Revert {
        /// The changes to revert.
        changes: Vec<Change>,
        /// The undo step's name.
        label: Arc<str>,
    },
    /// A new, empty companion for a theme that names no library file of its kind: the theme names it. A new pack's
    /// base is the built-in set the theme named, so nothing looks different until icons are replaced; a new app-icon
    /// set has no entries, so every app shows its shipped icon. One undo step.
    #[non_exhaustive]
    New {
        /// Which companion.
        companion: Companion,
        /// The undo step's name.
        label: Arc<str>,
    },
    /// `edit` of a companion's draft, as one undo step.
    #[non_exhaustive]
    Companion {
        /// The edit.
        edit: CompanionEdit,
        /// The undo step's name.
        label: Arc<str>,
    },
}

/// The theme edits one change makes, applied in order and validated together as one undo step: a token in both modes,
/// a value and the app section it adds. A refused compound writes nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct Compound(Vec<Edit>);

impl Compound {
    /// The edits, in order.
    pub fn edits(&self) -> &[Edit] {
        &self.0
    }

    /// The values the edits write.
    pub fn keys(&self) -> Vec<Key> {
        self.0.iter().map(Edit::key).collect()
    }
}

impl From<Edit> for Compound {
    fn from(edit: Edit) -> Self {
        Compound(vec![edit])
    }
}

impl From<Vec<Edit>> for Compound {
    fn from(edits: Vec<Edit>) -> Self {
        Compound(edits)
    }
}

impl SessionEdit {
    /// Gesture `id` began; `label` names its undo step.
    pub fn begin(id: GestureId, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Begin { id, label: label.into() }
    }

    /// Gesture `id` proposes `edit`.
    pub fn update(id: GestureId, edit: impl Into<Compound>) -> Self {
        SessionEdit::Update { id, edit: edit.into() }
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
    pub fn set(edit: impl Into<Compound>, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Set { edit: edit.into(), label: label.into() }
    }

    /// The draft set back to the saved theme, as one undo step named `label`.
    pub fn revert_all(label: impl Into<Arc<str>>) -> Self {
        SessionEdit::RevertAll { label: label.into() }
    }

    /// `change` set back to the saved value, as one undo step named `label`.
    pub fn revert(change: Change, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Revert { changes: vec![change], label: label.into() }
    }

    /// `changes` set back to their saved values, as one undo step named `label`.
    pub fn revert_changes(changes: Vec<Change>, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Revert { changes, label: label.into() }
    }

    /// A new pack for the theme, as one undo step named `label`.
    pub fn new_pack(label: impl Into<Arc<str>>) -> Self {
        SessionEdit::New { companion: Companion::IconPack, label: label.into() }
    }

    /// `edit` of the pack draft as one undo step named `label`.
    pub fn pack(edit: PackEdit, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Companion { edit: CompanionEdit::IconPack(edit), label: label.into() }
    }

    /// A new app-icon set for the theme, as one undo step named `label`.
    pub fn new_app_icons(label: impl Into<Arc<str>>) -> Self {
        SessionEdit::New { companion: Companion::AppIcons, label: label.into() }
    }

    /// `edit` of the app-icon set draft as one undo step named `label`.
    pub fn app_icons(edit: AppIconsEdit, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Companion { edit: CompanionEdit::AppIcons(edit), label: label.into() }
    }
}

/// Why a session refused an edit.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum EditRefused {
    /// The session is read-only: a built-in theme, or a library theme whose file has not arrived.
    ReadOnly,
    /// An edit of a companion while the theme names no library file of its kind that the session holds.
    NoCompanion(Companion),
    /// A new companion while the theme already names a library file of its kind.
    HasCompanion(Companion),
    /// The result would not be a valid theme ([`ThemeDef::validate`]), pack ([`IconPackDef::validate`]) or app-icon
    /// set ([`AppIconSetDef::validate`]).
    Invalid(FormatErrors),
}

/// What the document commands read of a session: whether it has changes, and whether an undo or a redo would change
/// it. The session writes it with each change, so a reader keys on its revision instead of comparing the drafts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PlainData)]
#[non_exhaustive]
pub struct SessionStatus {
    /// The theme draft or a companion's draft has changes, or a companion has no file yet.
    pub dirty: bool,
    /// An undo would change the drafts.
    pub can_undo: bool,
    /// A redo would change the drafts.
    pub can_redo: bool,
}

/// The document's value in the undo history: the theme and the drafts of the companions it names.
#[derive(Clone, PartialEq)]
struct Doc {
    theme: Arc<ThemeDef>,
    pack: Option<Arc<IconPackDef>>,
    icons: Option<Arc<AppIconSetDef>>,
}

impl Doc {
    /// Whether `other` holds the same drafts: the session writes a draft only with a value that differs.
    fn same(&self, other: &Doc) -> bool {
        fn same<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
        }
        Arc::ptr_eq(&self.theme, &other.theme) && same(&self.pack, &other.pack) && same(&self.icons, &other.icons)
    }
}

/// The editing session of one document: a theme and the library icon pack and app-icon set it names.
///
/// - The draft is the committed value: Commit, Set, Revert, undo and redo write it, each once. A gesture's Updates
///   write only the live value, so what keys on the draft (the explanation, the contrast report) does not follow a
///   drag.
/// - [`shown`](Self::shown) is the live value while a gesture runs, else the draft: what a preview shows.
/// - Each companion's draft belongs to the library file of its kind the theme draft names; one undo history covers
///   them all. A companion's saved version comes from the library, from the theme file that carries it, or from the
///   session that made it.
/// - A read-only session refuses every edit.
/// - The drafts' versions are the saved ones: the version belongs to the file, and Save writes the next one.
pub struct ThemeSession {
    source: ThemeSource,
    /// The file the theme was read from, so the draft is written with its unknown keys; none when read-only.
    file: Option<ThemeFile>,
    saved: Tracked<Arc<ThemeDef>>,
    draft: Tracked<Arc<ThemeDef>>,
    live: Tracked<Option<Arc<ThemeDef>>>,
    /// The icon pack the theme draft names.
    packs: Drafted<PackKind>,
    /// The app-icon set the theme draft names.
    sets: Drafted<SetKind>,
    history: EditHistory<Doc>,
    /// The running gesture.
    gesture: Option<GestureId>,
    /// The last edit the session refused, until a later edit is taken.
    refused: Tracked<Option<Refusal>>,
    status: Tracked<SessionStatus>,
    /// An edit or an undo or redo step changed the drafts since [`take_edited`](Self::take_edited) last ran.
    edited: bool,
}

impl ThemeSession {
    fn new(source: ThemeSource, file: Option<ThemeFile>, theme: Arc<ThemeDef>) -> Self {
        let packs = Drafted::new(file.as_ref(), &theme);
        let sets = Drafted::new(file.as_ref(), &theme);
        let doc = Doc { theme: Arc::clone(&theme), pack: (*packs.draft).clone(), icons: (*sets.draft).clone() };
        let mut session = ThemeSession {
            source,
            file,
            history: EditHistory::new(&doc),
            draft: Tracked::new(Arc::clone(&theme)),
            saved: Tracked::new(theme),
            live: Tracked::new(None),
            packs,
            sets,
            gesture: None,
            refused: Tracked::new(None),
            status: Tracked::default(),
            edited: false,
        };
        session.settle();
        session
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
    /// over `file`, with the drafts of the companions it names that had changes over their saved versions: the drafts
    /// are one undo step over the saved versions.
    pub(crate) fn restored(file: ThemeFile, source: ThemeSource, draft: ThemeDef, companions: Vec<RestoredCompanion>) -> Option<Self> {
        let theme = Arc::new(file.theme.clone());
        let mut session = ThemeSession::new(source, Some(file), theme);
        let mut doc = session.doc();
        doc.theme = Arc::new(draft);
        for RestoredCompanion { base, source, draft } in companions {
            match base.companion() {
                Companion::IconPack => doc.pack = Some(session.packs.restore(base, source, draft)?),
                Companion::AppIcons => doc.icons = Some(session.sets.restore(base, source, draft)?),
            }
        }
        session.replace(doc, "Restore draft".into());
        Some(session)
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

    /// The draft of the library pack the theme draft names; none while the theme names a built-in set or no pack, or
    /// the session does not hold the pack yet.
    pub fn pack(&self) -> &Tracked<Option<Arc<IconPackDef>>> {
        &self.packs.draft
    }

    /// The saved version of the pack the theme draft names, which the pack draft differs from.
    pub fn pack_saved(&self) -> &Tracked<Option<Arc<IconPackDef>>> {
        &self.packs.saved
    }

    /// The draft of the library app-icon set the theme draft names; none while the theme names none, or the session
    /// does not hold the set yet.
    pub fn app_icons(&self) -> &Tracked<Option<Arc<AppIconSetDef>>> {
        &self.sets.draft
    }

    /// The saved version of the app-icon set the theme draft names, which the set draft differs from.
    pub fn app_icons_saved(&self) -> &Tracked<Option<Arc<AppIconSetDef>>> {
        &self.sets.saved
    }

    /// Where the companion `companion` the theme draft names comes from, once the session holds it.
    pub fn source_of(&self, companion: Companion) -> Option<&CompanionSource> {
        match companion {
            Companion::IconPack => self.packs.source(),
            Companion::AppIcons => self.sets.source(),
        }
    }

    /// Whether the theme draft differs from the saved theme.
    pub fn is_theme_dirty(&self) -> bool {
        !Arc::ptr_eq(&*self.draft, &*self.saved) && **self.draft != **self.saved
    }

    /// Whether the pack draft differs from the pack's saved version, or the pack has no file yet.
    pub fn is_pack_dirty(&self) -> bool {
        self.packs.is_dirty()
    }

    /// Whether the app-icon set draft differs from the set's saved version, or the set has no file yet.
    pub fn is_app_icons_dirty(&self) -> bool {
        self.sets.is_dirty()
    }

    /// Whether the document has changes: the theme draft or a companion's draft.
    pub fn is_dirty(&self) -> bool {
        self.status.dirty
    }

    /// Whether the document has changes and whether an undo or a redo would change it, written with each change.
    pub fn status(&self) -> &Tracked<SessionStatus> {
        &self.status
    }

    /// Writes the status from the drafts and the history, when it changed: after every change of either.
    fn settle(&mut self) {
        let status = SessionStatus {
            dirty: self.is_theme_dirty() || self.is_pack_dirty() || self.is_app_icons_dirty(),
            can_undo: self.history.can_undo(),
            can_redo: self.history.can_redo(),
        };
        if *self.status != status {
            *self.status = status;
        }
    }

    /// A count that moves with every write of the theme draft or a companion's draft: the document's revision.
    pub fn revision(&self) -> u64 {
        self.draft.revision().count + self.packs.draft.revision().count + self.sets.draft.revision().count
    }

    /// The document as the history holds it.
    fn doc(&self) -> Doc {
        Doc { theme: Arc::clone(&*self.draft), pack: (*self.packs.draft).clone(), icons: (*self.sets.draft).clone() }
    }

    /// Takes in `edit`. A refused Update keeps the last live value; any other refused edit changes nothing.
    pub fn edit(&mut self, edit: SessionEdit) -> Result<(), EditRefused> {
        if self.is_read_only() {
            return Err(EditRefused::ReadOnly);
        }
        let before = self.doc();
        match edit {
            SessionEdit::Begin { id, label } => {
                self.end_live();
                self.gesture = Some(id);
                self.history.record(&EditEvent::begin(id, Mixed::Same(self.doc()), label, None));
            }
            SessionEdit::Update { id, edit } => {
                if self.gesture == Some(id) {
                    let proposed = apply_all(&self.draft, edit.edits()).map_err(EditRefused::Invalid)?;
                    *self.live = Some(Arc::new(proposed));
                }
            }
            SessionEdit::Commit { id } => {
                if self.gesture == Some(id) {
                    self.gesture = None;
                    match self.live.edit(Option::take) {
                        Some(theme) => {
                            let after = Doc { theme, ..self.doc() };
                            self.history.record(&EditEvent::commit(id, Mixed::Same(self.doc()), after.clone()));
                            self.write_doc(after);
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
                let after = apply_all(&self.draft, edit.edits()).map_err(EditRefused::Invalid)?;
                self.replace(Doc { theme: Arc::new(after), ..self.doc() }, label);
            }
            SessionEdit::RevertAll { label } => {
                if self.is_dirty() {
                    let saved = Doc { theme: Arc::clone(&*self.saved), pack: (*self.packs.saved).clone(), icons: (*self.sets.saved).clone() };
                    self.replace(saved, label);
                }
            }
            SessionEdit::Revert { changes, label } => {
                let after = craft_theme::edit::revert_changes(&self.draft, &changes).map_err(EditRefused::Invalid)?;
                self.replace(Doc { theme: Arc::new(after), ..self.doc() }, label);
            }
            SessionEdit::New { companion: Companion::IconPack, label } => self.new_companion::<PackKind>(label)?,
            SessionEdit::New { companion: Companion::AppIcons, label } => self.new_companion::<SetKind>(label)?,
            SessionEdit::Companion { edit: CompanionEdit::IconPack(edit), label } => self.companion_edit::<PackKind>(&edit, label)?,
            SessionEdit::Companion { edit: CompanionEdit::AppIcons(edit), label } => self.companion_edit::<SetKind>(&edit, label)?,
        }
        // A gesture's Begin and Cancel change the history alone.
        self.settle();
        self.edited |= !self.doc().same(&before);
        Ok(())
    }

    /// Whether an edit or an undo or redo step changed the drafts since the last call: the session's edit event, which
    /// a host takes once per pass. Saves, reloads and the library's companions are not edits.
    pub fn take_edited(&mut self) -> bool {
        std::mem::take(&mut self.edited)
    }

    /// A new, empty companion of kind `K` that the theme names, as one undo step.
    fn new_companion<K: Kind>(&mut self, label: Arc<str>) -> Result<(), EditRefused> {
        if K::named(&self.draft).is_some() {
            return Err(EditRefused::HasCompanion(K::COMPANION));
        }
        let mut doc = self.doc();
        let def = K::of_mut(self).add_new(&doc.theme).map_err(EditRefused::Invalid)?;
        K::set_named(Arc::make_mut(&mut doc.theme), K::id(&def).clone());
        *K::part(&mut doc) = Some(def);
        self.replace(doc, label);
        Ok(())
    }

    /// `edit` of the draft of the companion of kind `K`, as one undo step.
    fn companion_edit<K: Kind>(&mut self, edit: &K::Edit, label: Arc<str>) -> Result<(), EditRefused> {
        let draft = (*K::of(self).draft).clone().ok_or(EditRefused::NoCompanion(K::COMPANION))?;
        let after = K::apply(&draft, edit).map_err(EditRefused::Invalid)?;
        let mut doc = self.doc();
        *K::part(&mut doc) = Some(Arc::new(after));
        self.replace(doc, label);
        Ok(())
    }

    /// Makes `after` the document as one undo step named `label`, ending a running gesture.
    fn replace(&mut self, after: Doc, label: Arc<str>) {
        self.gesture = None;
        self.end_live();
        self.history.record(&EditEvent::set(Mixed::Same(self.doc()), after.clone(), label, None));
        self.write_doc(after);
    }

    /// Makes `doc` the drafts, writing each tracked value only when it changes, so an edit that changes nothing moves
    /// no revision. The theme draft takes the saved theme's version; each companion's draft is the draft of the
    /// library file of its kind the theme names (that file's saved version when `doc` holds none of it) and takes its
    /// saved version. A new companion the store saved under another id is named by that id.
    fn write_doc(&mut self, mut doc: Doc) {
        self.packs.follow_renames(&mut doc);
        self.sets.follow_renames(&mut doc);
        let theme = self.with_saved_version(doc.theme);
        self.packs.normalise(&theme, doc.pack);
        self.sets.normalise(&theme, doc.icons);
        if *self.draft != theme {
            *self.draft = theme;
        }
        self.settle();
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
        self.status.can_undo
    }

    /// The theme draft an undo would return to: the draft before the latest step.
    pub fn undo_theme(&self) -> Option<&Arc<ThemeDef>> {
        self.history.undo_value().map(|doc| &doc.theme)
    }

    /// A redo would change the draft.
    pub fn can_redo(&self) -> bool {
        self.status.can_redo
    }

    /// Steps the drafts back or forward, ending a running gesture. False when there is nowhere to go.
    pub fn step(&mut self, step: Step) -> bool {
        let mut now = self.doc();
        if !self.history.step(&mut now, step) {
            return false;
        }
        let before = self.doc();
        self.gesture = None;
        self.end_live();
        self.write_doc(now);
        self.edited |= !self.doc().same(&before);
        true
    }

    /// Takes the library pack and app-icon set the theme draft names from `snapshot` once the suite has loaded them
    /// (the host asks for them with [`SuiteClient::set_shown`](craft_theme_store::SuiteClient::set_shown)), as their
    /// saved versions. A theme file's own copy, a companion the session made and a draft with changes keep theirs; a
    /// clean draft of an older version of the file becomes the new one. Returns whether the session changed.
    pub fn take_library_sets(&mut self, snapshot: &Snapshot) -> bool {
        let packs = self.take_library::<PackKind>(snapshot);
        let sets = self.take_library::<SetKind>(snapshot);
        packs || sets
    }

    fn take_library<K: Kind>(&mut self, snapshot: &Snapshot) -> bool {
        let theme = Arc::clone(&*self.draft);
        if !K::of_mut(self).take_library(&theme, snapshot) {
            return false;
        }
        let mut doc = self.doc();
        *K::part(&mut doc) = None;
        self.write_doc(doc);
        true
    }

    /// The draft as theme file text, with the unknown keys of the file it was read from.
    pub fn draft_file(&self) -> Result<String, FormatErrors> {
        self.file_of((**self.draft).clone()).and_then(|file| format::write(&file))
    }

    /// `theme` as a file with the unknown keys of the file the session's theme was read from. A theme file outside the
    /// library carries the drafts of the companions the theme names.
    pub(crate) fn file_of(&self, theme: ThemeDef) -> Result<ThemeFile, FormatErrors> {
        let mut file = self.saved_file_of(theme)?;
        if self.path().is_some() {
            self.embed_drafts(&mut file);
        }
        Ok(file)
    }

    /// `theme` as a file with the unknown keys of the file the session's theme was read from, carrying the saved
    /// companions that file carries (what Duplicate copies).
    pub(crate) fn saved_file_of(&self, theme: ThemeDef) -> Result<ThemeFile, FormatErrors> {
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

    /// Puts into `file` the draft of each companion its theme names: what Save As to another folder embeds.
    pub(crate) fn embed_drafts(&self, file: &mut ThemeFile) {
        self.packs.embed(file);
        self.sets.embed(file);
    }

    /// What Save writes: the draft with the next version, as a file and as its text. A theme file outside the library
    /// carries the companions' drafts, each with its next version when it has changes.
    pub fn to_save(&self) -> Result<(ThemeFile, String), FormatErrors> {
        let mut theme = (**self.draft).clone();
        theme.version = self.saved.version.saturating_add(1);
        let mut file = self.file_of(theme)?;
        self.packs.embed_next(&mut file);
        self.sets.embed_next(&mut file);
        let text = format::write(&file)?;
        Ok((file, text))
    }

    /// What Save writes to the library next: the first companion after `after` (from the first when none), in
    /// [`Companion::ALL`]'s order, whose draft has changes or no file yet, with its next version (a new one keeps its
    /// first), and where its saved version comes from. None for a theme file outside the library, which carries its
    /// companions.
    pub fn next_to_save(&self, after: Option<Companion>) -> Option<(CompanionFile, CompanionSource)> {
        if self.path().is_some() {
            return None;
        }
        Companion::ALL.into_iter().filter(|companion| after.is_none_or(|after| *companion > after)).find_map(|companion| match companion {
            Companion::IconPack => self.packs.to_save(),
            Companion::AppIcons => self.sets.to_save(),
        })
    }

    /// Takes a finished companion save: `file`, from `source`, is that companion's saved version. Its draft becomes it
    /// unless an edit came in while the save ran; the history stays. A new companion the store gave another id (its
    /// id was taken) is replaced by the saved one, in the theme draft too.
    pub fn saved_companion(&mut self, file: CompanionFile, source: CompanionSource) {
        let mut doc = self.doc();
        match file {
            CompanionFile::IconPack(file) => self.packs.saved(&mut doc, file, source),
            CompanionFile::AppIcons(file) => self.sets.saved(&mut doc, file, source),
        }
        self.write_doc(doc);
    }

    /// Takes a finished save: `file`, from `source`, is the saved theme, and the companions it carries their saved
    /// versions. The drafts become them unless an edit came in while the save ran; the history stays.
    pub fn saved_as(&mut self, file: ThemeFile, source: ThemeSource) {
        let saved = Arc::new(file.theme.clone());
        self.packs.take_embedded(&file);
        self.sets.take_embedded(&file);
        self.source = source;
        self.file = Some(file);
        *self.saved = saved;
        self.write_doc(self.doc());
    }

    /// Takes the file as it is now, whatever the drafts hold (the Reload answer to a conflict): `file` from `source`
    /// becomes the saved theme and the draft, the companions' drafts go back to their saved versions, and the history starts
    /// again.
    pub fn take_disk(&mut self, file: ThemeFile, source: ThemeSource) {
        let theme = Arc::new(file.theme.clone());
        self.packs.take_embedded(&file);
        self.sets.take_embedded(&file);
        self.source = source;
        self.file = Some(file);
        *self.saved = Arc::clone(&theme);
        self.restart(theme);
    }

    /// Drops the drafts: the saved theme and the companions' saved versions become the drafts and the history starts again (after Save
    /// As took the draft to another theme).
    pub fn drop_draft(&mut self) {
        let saved = Arc::clone(&*self.saved);
        self.restart(saved);
    }

    /// Makes `theme` the draft with the saved versions of the companions it names, and starts the history again.
    fn restart(&mut self, theme: Arc<ThemeDef>) {
        self.gesture = None;
        self.end_live();
        self.set_refused(None);
        self.write_doc(Doc { theme, pack: None, icons: None });
        self.history = EditHistory::new(&self.doc());
        self.settle();
    }

    /// The saved theme as theme file text, with the unknown keys of its file.
    pub(crate) fn saved_file(&self) -> Result<String, FormatErrors> {
        match &self.file {
            Some(file) => format::write(file),
            None => format::to_file(&self.saved).and_then(|file| format::write(&file)),
        }
    }

    /// The companion `companion` the draft names, with changes or no file yet, as the draft record keeps it: its saved
    /// version's file, where that comes from, and the draft as a file. None while its draft has no changes.
    pub(crate) fn companion_record(&self, companion: Companion) -> Option<(CompanionFile, CompanionSource, CompanionFile)> {
        match companion {
            Companion::IconPack => self.packs.record(),
            Companion::AppIcons => self.sets.record(),
        }
    }

    /// Takes a newer version of the library file: `file` with `stamp` becomes the saved theme and the draft, and the
    /// history starts again. Refused, and nothing changes, while the document is dirty, a gesture runs or the session
    /// is read-only.
    pub fn reload(&mut self, file: ThemeFile, stamp: FileStamp) -> bool {
        if self.is_read_only() || self.is_dirty() || self.gesture.is_some() {
            return false;
        }
        self.take_disk(file, ThemeSource::Library { stamp });
        true
    }
}

/// A companion's draft a draft record restores: its saved version's file, where that comes from, and the draft as a
/// file.
pub(crate) struct RestoredCompanion {
    pub(crate) base: CompanionFile,
    pub(crate) source: CompanionSource,
    pub(crate) draft: CompanionFile,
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
