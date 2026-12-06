//! The editing session of one theme document: the saved theme, the draft the edits make, the value a running gesture
//! proposes, the draft of the library pack the theme names, and the one undo history over both drafts. Every value a view reads is tracked, so a view keys on it without a hand-kept revision.

use crate::editing::Refusal;
use craft_behavior::edit_history::Step;
use craft_behavior::{CancelReason, EditEvent, EditHistory, GestureId, Mixed};
use craft_theme::edit::{Change, Edit, apply};
use craft_theme::format::{self, ErrorKind, FormatError, FormatErrors, ThemeFile};
use craft_theme::icon_pack::{self, IconPackDef, IconPackFile, PackEdit};
use craft_theme::{IconPackId, ThemeDef, ThemeId};
use craft_theme_store::{FileStamp, PackRecord, Snapshot};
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
    /// A new, empty library pack for a theme that names a built-in set or none: the theme names it, and the set it
    /// named is the pack's base, so nothing looks different until icons are replaced. One undo step.
    #[non_exhaustive]
    NewPack {
        /// The undo step's name.
        label: Arc<str>,
    },
    /// `edit` of the pack draft, as one undo step.
    #[non_exhaustive]
    Pack {
        /// The edit.
        edit: PackEdit,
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

    /// A new pack for the theme, as one undo step named `label`.
    pub fn new_pack(label: impl Into<Arc<str>>) -> Self {
        SessionEdit::NewPack { label: label.into() }
    }

    /// `edit` of the pack draft as one undo step named `label`.
    pub fn pack(edit: PackEdit, label: impl Into<Arc<str>>) -> Self {
        SessionEdit::Pack { edit, label: label.into() }
    }
}

/// Why a session refused an edit.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum EditRefused {
    /// The session is read-only: a built-in theme, or a library theme whose file has not arrived.
    ReadOnly,
    /// A pack edit while the theme names no library pack the session holds.
    NoPack,
    /// A new pack while the theme already names a library pack.
    HasPack,
    /// The result would not be a valid theme ([`ThemeDef::validate`]) or pack ([`IconPackDef::validate`]).
    Invalid(FormatErrors),
}

/// Where the pack a session's draft edits comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PackSource {
    /// A library pack, as its file was when it was read or last saved; a save checks the stamp.
    #[non_exhaustive]
    Library {
        /// The file's stamp then.
        stamp: FileStamp,
    },
    /// The copy a theme file outside the library carries; it is written inside that file.
    Embedded,
    /// A pack made in this session, with no file yet.
    New,
}

impl PackSource {
    /// A library pack whose file had `stamp`.
    pub fn library(stamp: FileStamp) -> Self {
        PackSource::Library { stamp }
    }
}

/// A pack as the session read it: the file (for its unknown keys), where it comes from, and the saved pack.
#[derive(Clone)]
struct PackBase {
    file: IconPackFile,
    source: PackSource,
    saved: Arc<IconPackDef>,
}

impl PackBase {
    fn new(file: IconPackFile, source: PackSource) -> Self {
        PackBase { saved: Arc::new(file.pack.clone()), file, source }
    }
}

/// The document's value in the undo history: the theme and the draft of the pack it names.
#[derive(Clone, PartialEq)]
struct Doc {
    theme: Arc<ThemeDef>,
    pack: Option<Arc<IconPackDef>>,
}

/// The library pack `theme` names; none for a built-in set or no pack.
fn named_pack(theme: &ThemeDef) -> Option<&IconPackId> {
    theme.icon_pack.as_ref().filter(|id| !id.is_builtin())
}

/// `pack` with the version of `saved`, the pack it is a draft of: the version belongs to the file.
fn with_pack_version(mut pack: Arc<IconPackDef>, saved: &Arc<IconPackDef>) -> Arc<IconPackDef> {
    if pack.version != saved.version {
        Arc::make_mut(&mut pack).version = saved.version;
    }
    if *pack == **saved { Arc::clone(saved) } else { pack }
}

/// The editing session of one document: a theme and the library pack it names.
///
/// - The draft is the committed value: Commit, Set, Revert, undo and redo write it, each once. A gesture's Updates
///   write only the live value, so what keys on the draft (the explanation, the contrast report) does not follow a
///   drag.
/// - [`shown`](Self::shown) is the live value while a gesture runs, else the draft: what a preview shows.
/// - The pack draft belongs to the pack the theme draft names; one undo history covers both. A pack's saved version
///   comes from the library, from the theme file that carries it, or from the session that made it.
/// - A read-only session refuses every edit.
/// - The drafts' versions are the saved ones: the version belongs to the file, and Save writes the next one.
pub struct ThemeSession {
    source: ThemeSource,
    /// The file the theme was read from, so the draft is written with its unknown keys; none when read-only.
    file: Option<ThemeFile>,
    saved: Tracked<Arc<ThemeDef>>,
    draft: Tracked<Arc<ThemeDef>>,
    live: Tracked<Option<Arc<ThemeDef>>>,
    /// The draft of the library pack the theme draft names, once the session holds that pack.
    pack: Tracked<Option<Arc<IconPackDef>>>,
    /// The saved version of the pack the theme draft names.
    pack_saved: Tracked<Option<Arc<IconPackDef>>>,
    /// Every pack the session read or made, by id, so an undo back to an earlier pack finds its saved version.
    pack_bases: BTreeMap<IconPackId, PackBase>,
    history: EditHistory<Doc>,
    /// The running gesture.
    gesture: Option<GestureId>,
    /// The last edit the session refused, until a later edit is taken.
    refused: Tracked<Option<Refusal>>,
}

impl ThemeSession {
    fn new(source: ThemeSource, file: Option<ThemeFile>, theme: Arc<ThemeDef>) -> Self {
        let mut pack_bases = BTreeMap::new();
        // Only a theme file outside the library carries a pack; its own copy is the pack's saved version.
        if let Some(pack) = file.as_ref().and_then(|file| file.embedded.icon_pack.clone()) {
            pack_bases.insert(pack.pack.id.clone(), PackBase::new(pack, PackSource::Embedded));
        }
        let pack_saved = named_pack(&theme).and_then(|id| pack_bases.get(id)).map(|base: &PackBase| Arc::clone(&base.saved));
        let doc = Doc { theme: Arc::clone(&theme), pack: pack_saved.clone() };
        ThemeSession {
            source,
            file,
            history: EditHistory::new(&doc),
            draft: Tracked::new(Arc::clone(&theme)),
            saved: Tracked::new(theme),
            live: Tracked::new(None),
            pack: Tracked::new(pack_saved.clone()),
            pack_saved: Tracked::new(pack_saved),
            pack_bases,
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
    /// over `file`, with the draft of the pack it names over that pack's saved version when the pack had changes: the
    /// drafts are one undo step over the saved versions.
    pub(crate) fn restored(file: ThemeFile, source: ThemeSource, draft: ThemeDef, pack: Option<RestoredPack>) -> Self {
        let theme = Arc::new(file.theme.clone());
        let mut session = ThemeSession::new(source, Some(file), theme);
        let pack = pack.map(|RestoredPack { base, source, draft }| {
            session.pack_bases.insert(base.pack.id.clone(), PackBase::new(base, source));
            Arc::new(draft)
        });
        let pack = pack.or_else(|| (*session.pack).clone());
        session.replace(Doc { theme: Arc::new(draft), pack }, "Restore draft".into());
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

    /// The draft of the library pack the theme draft names; none while the theme names a built-in set or no pack, or
    /// the session does not hold the pack yet.
    pub fn pack(&self) -> &Tracked<Option<Arc<IconPackDef>>> {
        &self.pack
    }

    /// The saved version of the pack the theme draft names, which the pack draft differs from.
    pub fn pack_saved(&self) -> &Tracked<Option<Arc<IconPackDef>>> {
        &self.pack_saved
    }

    /// Where the pack the theme draft names comes from, once the session holds it.
    pub fn pack_source(&self) -> Option<&PackSource> {
        named_pack(&self.draft).and_then(|id| self.pack_bases.get(id)).map(|base| &base.source)
    }

    /// Whether the theme draft differs from the saved theme.
    pub fn is_theme_dirty(&self) -> bool {
        !Arc::ptr_eq(&*self.draft, &*self.saved) && **self.draft != **self.saved
    }

    /// Whether the pack draft differs from the pack's saved version, or the pack has no file yet.
    pub fn is_pack_dirty(&self) -> bool {
        match (&*self.pack, &*self.pack_saved) {
            (Some(draft), Some(saved)) => (!Arc::ptr_eq(draft, saved) && **draft != **saved) || self.pack_source() == Some(&PackSource::New),
            _ => false,
        }
    }

    /// Whether the document has changes: the theme draft or the pack draft.
    pub fn is_dirty(&self) -> bool {
        self.is_theme_dirty() || self.is_pack_dirty()
    }

    /// A count that moves with every write of the theme draft or the pack draft: the document's revision.
    pub fn revision(&self) -> u64 {
        self.draft.revision().count + self.pack.revision().count
    }

    /// The document as the history holds it.
    fn doc(&self) -> Doc {
        Doc { theme: Arc::clone(&*self.draft), pack: (*self.pack).clone() }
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
                self.history.record(&EditEvent::begin(id, Mixed::Same(self.doc()), label, None));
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
                        Some(theme) => {
                            let after = Doc { theme, pack: (*self.pack).clone() };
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
                let after = apply(&self.draft, &edit).map_err(EditRefused::Invalid)?;
                self.replace(Doc { theme: Arc::new(after), pack: (*self.pack).clone() }, label);
            }
            SessionEdit::RevertAll { label } => {
                if self.is_dirty() {
                    let saved = Doc { theme: Arc::clone(&*self.saved), pack: (*self.pack_saved).clone() };
                    self.replace(saved, label);
                }
            }
            SessionEdit::Revert { change, label } => {
                let after = change.revert(&self.draft).map_err(EditRefused::Invalid)?;
                self.replace(Doc { theme: Arc::new(after), pack: (*self.pack).clone() }, label);
            }
            SessionEdit::NewPack { label } => {
                if named_pack(&self.draft).is_some() {
                    return Err(EditRefused::HasPack);
                }
                let pack = self.new_pack().map_err(EditRefused::Invalid)?;
                let mut theme = Arc::clone(&*self.draft);
                Arc::make_mut(&mut theme).icon_pack = Some(pack.id.clone());
                let pack = Arc::new(pack);
                self.pack_bases.insert(
                    pack.id.clone(),
                    PackBase { file: icon_pack::to_file(&pack).map_err(EditRefused::Invalid)?, source: PackSource::New, saved: Arc::clone(&pack) },
                );
                self.replace(Doc { theme, pack: Some(pack) }, label);
            }
            SessionEdit::Pack { edit, label } => {
                let pack = (*self.pack).clone().ok_or(EditRefused::NoPack)?;
                let after = icon_pack::apply(&pack, &edit).map_err(EditRefused::Invalid)?;
                self.replace(Doc { theme: Arc::clone(&*self.draft), pack: Some(Arc::new(after)) }, label);
            }
        }
        Ok(())
    }

    /// The empty pack New pack makes: id `<theme-slug>-icons` (with `-2`, `-3`… past ids the session already holds; the
    /// store gives a free one at Save), named after the theme, whose base is the built-in set the theme names.
    fn new_pack(&self) -> Result<IconPackDef, FormatErrors> {
        /// The longest slug that leaves room for `-icons` and a `-<n>` within an id's 64 bytes.
        const STEM: usize = 52;
        let theme = &**self.draft;
        let mut stem = crate::document::slug(&theme.name).map_or_else(|| "theme".to_owned(), |slug| slug.as_str().to_owned());
        stem.truncate(STEM);
        let stem = format!("{}-icons", stem.trim_end_matches('-'));
        let id = (1..=self.pack_bases.len() + 1)
            .map(|n| if n == 1 { stem.clone() } else { format!("{stem}-{n}") })
            .filter_map(|text| IconPackId::parse_user(&text).ok())
            .find(|id| !self.pack_bases.contains_key(id))
            .ok_or_else(|| FormatErrors(vec![FormatError { path: vec!["id".to_owned()], kind: ErrorKind::BadValue { expected: "a pack id" } }]))?;
        let pack = IconPackDef {
            id,
            name: format!("{} icons", theme.name),
            version: 1,
            base: theme.icon_pack.clone().filter(IconPackId::is_builtin),
            stroke_width: None,
            icons: BTreeMap::new(),
        };
        pack.validate()?;
        Ok(pack)
    }

    /// Makes `after` the document as one undo step named `label`, ending a running gesture.
    fn replace(&mut self, after: Doc, label: Arc<str>) {
        self.gesture = None;
        self.end_live();
        self.history.record(&EditEvent::set(Mixed::Same(self.doc()), after.clone(), label, None));
        self.write_doc(after);
    }

    /// Makes `doc` the drafts, writing each tracked value only when it changes, so an edit that changes nothing moves
    /// no revision. The theme draft takes the saved theme's version; the pack draft is the draft of the pack the theme
    /// names (that pack's saved version when `doc` holds none of it) and takes its saved version.
    fn write_doc(&mut self, doc: Doc) {
        let theme = self.with_saved_version(doc.theme);
        let base = named_pack(&theme).and_then(|id| self.pack_bases.get(id));
        let saved = base.map(|base| Arc::clone(&base.saved));
        let pack = base.map(|base| match doc.pack.filter(|pack| pack.id == base.saved.id) {
            Some(pack) => with_pack_version(pack, &base.saved),
            None => Arc::clone(&base.saved),
        });
        if *self.draft != theme {
            *self.draft = theme;
        }
        if *self.pack != pack {
            *self.pack = pack;
        }
        if *self.pack_saved != saved {
            *self.pack_saved = saved;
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

    /// Steps the drafts back or forward, ending a running gesture. False when there is nowhere to go.
    pub fn step(&mut self, step: Step) -> bool {
        let mut now = self.doc();
        if !self.history.step(&mut now, step) {
            return false;
        }
        self.gesture = None;
        self.end_live();
        self.write_doc(now);
        true
    }

    /// Takes the library pack the theme draft names from `snapshot` once the suite has loaded it (the host asks for it
    /// with [`SuiteClient::set_shown_packs`](craft_theme_store::SuiteClient::set_shown_packs)), as that pack's saved
    /// version. A theme file's own copy, a pack the session made and a pack draft with changes keep theirs; a clean
    /// draft of an older version of the file becomes the new one. Returns whether the session changed.
    pub fn take_packs(&mut self, snapshot: &Snapshot) -> bool {
        let Some(id) = named_pack(&self.draft) else { return false };
        let record = snapshot.active_packs.iter().find(|record| record.pack.id == *id);
        let stamp = snapshot.packs.iter().find(|entry| entry.id == *id).map(|entry| entry.stamp);
        match (record, stamp) {
            (Some(record), Some(stamp)) => self.take_pack(record, stamp),
            _ => false,
        }
    }

    fn take_pack(&mut self, record: &PackRecord, stamp: FileStamp) -> bool {
        let id = &record.pack.id;
        if named_pack(&self.draft) != Some(id) {
            return false;
        }
        match self.pack_bases.get(id).map(|base| &base.source) {
            Some(PackSource::Embedded | PackSource::New) => return false,
            Some(PackSource::Library { stamp: held }) if *held == stamp || self.is_pack_dirty() => return false,
            _ => {}
        }
        let Ok(file) = icon_pack::parse(&record.bytes) else { return false };
        self.pack_bases.insert(id.clone(), PackBase { file, source: PackSource::library(stamp), saved: Arc::clone(&record.pack) });
        self.write_doc(Doc { theme: Arc::clone(&*self.draft), pack: None });
        true
    }

    /// The draft as theme file text, with the unknown keys of the file it was read from.
    pub fn draft_file(&self) -> Result<String, FormatErrors> {
        self.file_of((**self.draft).clone()).and_then(|file| format::write(&file))
    }

    /// `theme` as a file with the unknown keys of the file the session's theme was read from. A theme file outside the
    /// library carries the draft of the pack the theme names.
    pub(crate) fn file_of(&self, theme: ThemeDef) -> Result<ThemeFile, FormatErrors> {
        let mut file = match &self.file {
            Some(file) => file.clone(),
            None => format::to_file(&theme)?,
        };
        file.theme = theme;
        if self.path().is_some()
            && let Some(pack) = self.pack_file(false)
            && file.theme.icon_pack.as_ref() == Some(&pack.pack.id)
        {
            file.embedded.icon_pack = Some(pack);
        }
        // A set stays embedded only while the theme still names it.
        if file.embedded.icon_pack.as_ref().map(|pack| &pack.pack.id) != file.theme.icon_pack.as_ref() {
            file.embedded.icon_pack = None;
        }
        if file.embedded.app_icons.as_ref().map(|set| &set.set.id) != file.theme.app_icons.as_ref() {
            file.embedded.app_icons = None;
        }
        Ok(file)
    }

    /// The pack draft as a file with the unknown keys of the pack's file; with the next version when `next` and the
    /// pack has a file.
    fn pack_file(&self, next: bool) -> Option<IconPackFile> {
        let pack = (*self.pack).as_ref()?;
        let base = self.pack_bases.get(&pack.id)?;
        let mut file = base.file.clone();
        file.pack = (**pack).clone();
        if next && base.source != PackSource::New {
            file.pack.version = base.saved.version.saturating_add(1);
        }
        Some(file)
    }

    /// The pack draft as a theme file outside the library carries it: what Save As to another folder embeds.
    pub(crate) fn embedded_pack(&self) -> Option<IconPackFile> {
        self.pack_file(false)
    }

    /// What Save writes: the draft with the next version, as a file and as its text. A theme file outside the library
    /// carries the pack draft, with the pack's next version when it has changes.
    pub fn to_save(&self) -> Result<(ThemeFile, String), FormatErrors> {
        let mut theme = (**self.draft).clone();
        theme.version = self.saved.version.saturating_add(1);
        let mut file = self.file_of(theme)?;
        if file.embedded.icon_pack.is_some() && self.is_pack_dirty() {
            file.embedded.icon_pack = self.pack_file(true);
        }
        let text = format::write(&file)?;
        Ok((file, text))
    }

    /// What Save writes to the library pack the theme names, when the pack draft has changes or no file yet: the
    /// pack with its next version (a new pack keeps its first), as a file and as its text. None for a theme file
    /// outside the library, which carries its pack.
    pub fn pack_to_save(&self) -> Option<Result<(IconPackFile, String), FormatErrors>> {
        if self.path().is_some() || !self.is_pack_dirty() {
            return None;
        }
        let file = self.pack_file(true)?;
        Some(icon_pack::write(&file).map(|text| (file, text)))
    }

    /// Takes a finished pack save: `file`, from `source`, is the pack's saved version. The pack draft becomes it
    /// unless an edit came in while the save ran; the history stays. A pack the store gave another id (a new pack
    /// whose id was taken) replaces the pack the draft names, in the theme draft too.
    pub fn saved_pack(&mut self, file: IconPackFile, source: PackSource) {
        let id = file.pack.id.clone();
        let mut theme = Arc::clone(&*self.draft);
        let mut pack = (*self.pack).clone();
        if let Some(named) = named_pack(&theme).cloned()
            && named != id
            && self.pack_bases.get(&named).is_some_and(|base| base.source == PackSource::New)
        {
            self.pack_bases.remove(&named);
            Arc::make_mut(&mut theme).icon_pack = Some(id.clone());
            pack = Some(Arc::new(file.pack.clone()));
        }
        self.pack_bases.insert(id, PackBase::new(file, source));
        self.write_doc(Doc { theme, pack });
    }

    /// Takes a finished save: `file`, from `source`, is the saved theme, and the pack it carries the pack's saved
    /// version. The drafts become them unless an edit came in while the save ran; the history stays.
    pub fn saved_as(&mut self, file: ThemeFile, source: ThemeSource) {
        let saved = Arc::new(file.theme.clone());
        if let Some(pack) = file.embedded.icon_pack.clone() {
            self.pack_bases.insert(pack.pack.id.clone(), PackBase::new(pack, PackSource::Embedded));
        }
        self.source = source;
        self.file = Some(file);
        *self.saved = saved;
        self.write_doc(self.doc());
    }

    /// Takes the file as it is now, whatever the drafts hold (the Reload answer to a conflict): `file` from `source`
    /// becomes the saved theme and the draft, the pack draft goes back to its saved version, and the history starts
    /// again.
    pub fn take_disk(&mut self, file: ThemeFile, source: ThemeSource) {
        let theme = Arc::new(file.theme.clone());
        if let Some(pack) = file.embedded.icon_pack.clone() {
            self.pack_bases.insert(pack.pack.id.clone(), PackBase::new(pack, PackSource::Embedded));
        }
        self.source = source;
        self.file = Some(file);
        *self.saved = Arc::clone(&theme);
        self.restart(theme);
    }

    /// Drops the drafts: the saved theme and the saved pack become the drafts and the history starts again (after Save
    /// As took the draft to another theme).
    pub fn drop_draft(&mut self) {
        let saved = Arc::clone(&*self.saved);
        self.restart(saved);
    }

    /// Makes `theme` the draft with the saved version of the pack it names, and starts the history again.
    fn restart(&mut self, theme: Arc<ThemeDef>) {
        self.gesture = None;
        self.end_live();
        self.set_refused(None);
        self.write_doc(Doc { theme, pack: None });
        self.history = EditHistory::new(&self.doc());
    }

    /// The saved theme as theme file text, with the unknown keys of its file.
    pub(crate) fn saved_file(&self) -> Result<String, FormatErrors> {
        match &self.file {
            Some(file) => format::write(file),
            None => format::to_file(&self.saved).and_then(|file| format::write(&file)),
        }
    }

    /// The pack the draft names, with changes or no file yet, as the draft record keeps it: the saved version's file,
    /// where it comes from, and the draft. None while the pack draft has no changes.
    pub(crate) fn pack_record(&self) -> Option<(&IconPackFile, &PackSource, &IconPackDef)> {
        if !self.is_pack_dirty() {
            return None;
        }
        let pack = (*self.pack).as_deref()?;
        let base = self.pack_bases.get(&pack.id)?;
        Some((&base.file, &base.source, pack))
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

/// A pack draft a draft record restores: the pack's saved version as a file, where it comes from, and the draft.
pub(crate) struct RestoredPack {
    pub(crate) base: IconPackFile,
    pub(crate) source: PackSource,
    pub(crate) draft: IconPackDef,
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
