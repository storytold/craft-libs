//! The files a theme names beside itself and that its document edits with it: the library icon pack and the app-icon
//! set. Each kind is a [`Kind`]; everything a session does with a companion's draft is written once, on [`Drafted`].

use super::{Doc, ThemeSession};
use craft_theme::app_icons::{self, AppIconSetDef, AppIconSetFile, AppIconsEdit};
use craft_theme::format::{ErrorKind, FormatError, FormatErrors, ThemeFile};
use craft_theme::icon_pack::{self, IconPackDef, IconPackFile, PackEdit};
use craft_theme::{AppIconSetId, IconPackId, ThemeDef, ThemeId};
use craft_theme_store::{FileStamp, Snapshot};
use craft_tracked::Tracked;
use std::collections::BTreeMap;
use std::sync::Arc;

/// A file a theme names beside itself, which the theme document edits with it. The order is the order Save writes them
/// in, before the theme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[non_exhaustive]
pub enum Companion {
    /// The library icon pack.
    IconPack,
    /// The library app-icon set.
    AppIcons,
}

impl Companion {
    /// Every companion, in the order Save writes them.
    pub const ALL: [Companion; 2] = [Companion::IconPack, Companion::AppIcons];

    /// The companion in words, as notes and dialogs name it.
    pub fn noun(self) -> &'static str {
        match self {
            Companion::IconPack => "icon pack",
            Companion::AppIcons => "app-icon set",
        }
    }
}

/// Where the companion a session's draft edits comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum CompanionSource {
    /// A library file, as it was when it was read or last saved; a save checks the stamp.
    #[non_exhaustive]
    Library {
        /// The file's stamp then.
        stamp: FileStamp,
    },
    /// The copy a theme file outside the library carries; it is written inside that file.
    Embedded,
    /// Made in this session, with no file yet.
    New,
}

impl CompanionSource {
    /// A library file that had `stamp`.
    pub fn library(stamp: FileStamp) -> Self {
        CompanionSource::Library { stamp }
    }
}

/// A companion's file: what Save writes and a draft record keeps.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum CompanionFile {
    /// An icon pack file.
    IconPack(IconPackFile),
    /// An app-icon set file.
    AppIcons(AppIconSetFile),
}

impl CompanionFile {
    /// Which companion the file is.
    pub fn companion(&self) -> Companion {
        match self {
            CompanionFile::IconPack(_) => Companion::IconPack,
            CompanionFile::AppIcons(_) => Companion::AppIcons,
        }
    }

    /// The id, which is also the library file name.
    pub fn id(&self) -> &str {
        match self {
            CompanionFile::IconPack(file) => file.pack.id.as_str(),
            CompanionFile::AppIcons(file) => file.set.id.as_str(),
        }
    }

    /// The display name.
    pub fn name(&self) -> &str {
        match self {
            CompanionFile::IconPack(file) => &file.pack.name,
            CompanionFile::AppIcons(file) => &file.set.name,
        }
    }

    /// The file's text.
    pub fn write(&self) -> Result<String, FormatErrors> {
        match self {
            CompanionFile::IconPack(file) => icon_pack::write(file),
            CompanionFile::AppIcons(file) => app_icons::write(file),
        }
    }

    /// The file text `bytes` read as `companion`.
    #[cfg(feature = "drafts")]
    pub(crate) fn parse(companion: Companion, bytes: &[u8]) -> Result<CompanionFile, FormatErrors> {
        match companion {
            Companion::IconPack => icon_pack::parse(bytes).map(CompanionFile::IconPack),
            Companion::AppIcons => app_icons::parse(bytes).map(CompanionFile::AppIcons),
        }
    }

    /// The file with the id `id` (the one the store gave a new file); none when `id` is not a user id of its kind.
    pub(crate) fn with_id(mut self, id: &str) -> Option<CompanionFile> {
        match &mut self {
            CompanionFile::IconPack(file) => file.pack.id = IconPackId::parse_user(id).ok()?,
            CompanionFile::AppIcons(file) => file.set.id = AppIconSetId::parse_user(id).ok()?,
        }
        Some(self)
    }

    /// Whether `theme` names this file.
    pub(crate) fn is_named_by(&self, theme: &ThemeDef) -> bool {
        match self {
            CompanionFile::IconPack(file) => PackKind::named(theme) == Some(&file.pack.id),
            CompanionFile::AppIcons(file) => SetKind::named(theme) == Some(&file.set.id),
        }
    }

    /// `theme` naming this file in place of the companion of its kind it named.
    pub(crate) fn name_in(&self, theme: &mut ThemeDef) {
        match self {
            CompanionFile::IconPack(file) => PackKind::set_named(theme, file.pack.id.clone()),
            CompanionFile::AppIcons(file) => SetKind::set_named(theme, file.set.id.clone()),
        }
    }
}

/// One edit of a companion's draft.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub enum CompanionEdit {
    /// An edit of the icon pack.
    IconPack(PackEdit),
    /// An edit of the app-icon set.
    AppIcons(AppIconsEdit),
}

/// The suite's loaded copy of a library file: its value, its text and its stamp.
pub(super) type LibraryCopy<'a, Def> = (&'a Arc<Def>, &'a [u8], FileStamp);

/// What one kind of companion is: its types, how a theme names it, and how its file is read, written, edited and
/// found in the suite.
pub(super) trait Kind: Sized {
    const COMPANION: Companion;
    /// What a new companion's id is: the theme's slug and this.
    const SUFFIX: &'static str;
    type Id: Clone + Ord;
    type Def: Clone + PartialEq + craft_tracked::PlainData;
    type File: Clone;
    type Edit;

    /// The library file `theme` names; none for a built-in id or none.
    fn named(theme: &ThemeDef) -> Option<&Self::Id>;
    fn set_named(theme: &mut ThemeDef, id: Self::Id);
    fn id(def: &Self::Def) -> &Self::Id;
    fn set_id(def: &mut Self::Def, id: Self::Id);
    fn parse_id(text: &str) -> Option<Self::Id>;
    fn version(def: &Self::Def) -> u32;
    fn set_version(def: &mut Self::Def, version: u32);
    fn def(file: &Self::File) -> &Self::Def;
    fn def_mut(file: &mut Self::File) -> &mut Self::Def;
    fn to_file(def: &Self::Def) -> Result<Self::File, FormatErrors>;
    fn validate(def: &Self::Def) -> Result<(), FormatErrors>;
    fn apply(def: &Self::Def, edit: &Self::Edit) -> Result<Self::Def, FormatErrors>;
    /// The empty companion a theme gets when it names none, with id `id`.
    fn fresh(theme: &ThemeDef, id: Self::Id) -> Self::Def;
    fn embedded(file: &mut ThemeFile) -> &mut Option<Self::File>;
    /// The suite's loaded copy of the library file `id`: its value, its text and its stamp.
    fn library<'a>(snapshot: &'a Snapshot, id: &Self::Id) -> Option<LibraryCopy<'a, Self::Def>>;
    fn parse(bytes: &[u8]) -> Result<Self::File, FormatErrors>;
    fn wrap(file: Self::File) -> CompanionFile;
    #[cfg(feature = "drafts")]
    fn unwrap(file: CompanionFile) -> Option<Self::File>;
    fn of(session: &ThemeSession) -> &Drafted<Self>;
    fn of_mut(session: &mut ThemeSession) -> &mut Drafted<Self>;
    fn part(doc: &mut Doc) -> &mut Option<Arc<Self::Def>>;
}

/// The icon pack.
pub(super) struct PackKind;

impl Kind for PackKind {
    const COMPANION: Companion = Companion::IconPack;
    const SUFFIX: &'static str = "-icons";
    type Id = IconPackId;
    type Def = IconPackDef;
    type File = IconPackFile;
    type Edit = PackEdit;

    fn named(theme: &ThemeDef) -> Option<&IconPackId> {
        theme.icon_pack.as_ref().filter(|id| !id.is_builtin())
    }
    fn set_named(theme: &mut ThemeDef, id: IconPackId) {
        theme.icon_pack = Some(id);
    }
    fn id(def: &IconPackDef) -> &IconPackId {
        &def.id
    }
    fn set_id(def: &mut IconPackDef, id: IconPackId) {
        def.id = id;
    }
    fn parse_id(text: &str) -> Option<IconPackId> {
        IconPackId::parse_user(text).ok()
    }
    fn version(def: &IconPackDef) -> u32 {
        def.version
    }
    fn set_version(def: &mut IconPackDef, version: u32) {
        def.version = version;
    }
    fn def(file: &IconPackFile) -> &IconPackDef {
        &file.pack
    }
    fn def_mut(file: &mut IconPackFile) -> &mut IconPackDef {
        &mut file.pack
    }
    fn to_file(def: &IconPackDef) -> Result<IconPackFile, FormatErrors> {
        icon_pack::to_file(def)
    }
    fn validate(def: &IconPackDef) -> Result<(), FormatErrors> {
        def.validate()
    }
    fn apply(def: &IconPackDef, edit: &PackEdit) -> Result<IconPackDef, FormatErrors> {
        icon_pack::apply(def, edit)
    }
    /// The pack's base is the built-in set the theme names, so nothing looks different until icons are replaced.
    fn fresh(theme: &ThemeDef, id: IconPackId) -> IconPackDef {
        IconPackDef {
            id,
            name: format!("{} icons", theme.name),
            version: 1,
            base: theme.icon_pack.clone().filter(IconPackId::is_builtin),
            stroke_width: None,
            icons: BTreeMap::new(),
        }
    }
    fn embedded(file: &mut ThemeFile) -> &mut Option<IconPackFile> {
        &mut file.embedded.icon_pack
    }
    fn library<'a>(snapshot: &'a Snapshot, id: &IconPackId) -> Option<LibraryCopy<'a, IconPackDef>> {
        let record = snapshot.active_packs.iter().find(|record| record.pack.id == *id)?;
        let stamp = snapshot.packs.iter().find(|entry| entry.id == *id)?.stamp;
        Some((&record.pack, &record.bytes, stamp))
    }
    fn parse(bytes: &[u8]) -> Result<IconPackFile, FormatErrors> {
        icon_pack::parse(bytes)
    }
    fn wrap(file: IconPackFile) -> CompanionFile {
        CompanionFile::IconPack(file)
    }
    #[cfg(feature = "drafts")]
    fn unwrap(file: CompanionFile) -> Option<IconPackFile> {
        match file {
            CompanionFile::IconPack(file) => Some(file),
            CompanionFile::AppIcons(_) => None,
        }
    }
    fn of(session: &ThemeSession) -> &Drafted<Self> {
        &session.packs
    }
    fn of_mut(session: &mut ThemeSession) -> &mut Drafted<Self> {
        &mut session.packs
    }
    fn part(doc: &mut Doc) -> &mut Option<Arc<IconPackDef>> {
        &mut doc.pack
    }
}

/// The app-icon set.
pub(super) struct SetKind;

impl Kind for SetKind {
    const COMPANION: Companion = Companion::AppIcons;
    const SUFFIX: &'static str = "-app-icons";
    type Id = AppIconSetId;
    type Def = AppIconSetDef;
    type File = AppIconSetFile;
    type Edit = AppIconsEdit;

    fn named(theme: &ThemeDef) -> Option<&AppIconSetId> {
        theme.app_icons.as_ref().filter(|id| !id.is_builtin())
    }
    fn set_named(theme: &mut ThemeDef, id: AppIconSetId) {
        theme.app_icons = Some(id);
    }
    fn id(def: &AppIconSetDef) -> &AppIconSetId {
        &def.id
    }
    fn set_id(def: &mut AppIconSetDef, id: AppIconSetId) {
        def.id = id;
    }
    fn parse_id(text: &str) -> Option<AppIconSetId> {
        AppIconSetId::parse_user(text).ok()
    }
    fn version(def: &AppIconSetDef) -> u32 {
        def.version
    }
    fn set_version(def: &mut AppIconSetDef, version: u32) {
        def.version = version;
    }
    fn def(file: &AppIconSetFile) -> &AppIconSetDef {
        &file.set
    }
    fn def_mut(file: &mut AppIconSetFile) -> &mut AppIconSetDef {
        &mut file.set
    }
    fn to_file(def: &AppIconSetDef) -> Result<AppIconSetFile, FormatErrors> {
        app_icons::to_file(def)
    }
    fn validate(def: &AppIconSetDef) -> Result<(), FormatErrors> {
        def.validate()
    }
    fn apply(def: &AppIconSetDef, edit: &AppIconsEdit) -> Result<AppIconSetDef, FormatErrors> {
        app_icons::apply(def, edit)
    }
    /// A set with no entries: every app shows its shipped icon until one is replaced.
    fn fresh(theme: &ThemeDef, id: AppIconSetId) -> AppIconSetDef {
        AppIconSetDef { id, name: format!("{} app icons", theme.name), version: 1, apps: BTreeMap::new() }
    }
    fn embedded(file: &mut ThemeFile) -> &mut Option<AppIconSetFile> {
        &mut file.embedded.app_icons
    }
    fn library<'a>(snapshot: &'a Snapshot, id: &AppIconSetId) -> Option<LibraryCopy<'a, AppIconSetDef>> {
        let record = snapshot.active_app_icon_set(id)?;
        let stamp = snapshot.app_icon_sets.iter().find(|entry| entry.id == *id)?.stamp;
        Some((&record.set, &record.bytes, stamp))
    }
    fn parse(bytes: &[u8]) -> Result<AppIconSetFile, FormatErrors> {
        app_icons::parse(bytes)
    }
    fn wrap(file: AppIconSetFile) -> CompanionFile {
        CompanionFile::AppIcons(file)
    }
    #[cfg(feature = "drafts")]
    fn unwrap(file: CompanionFile) -> Option<AppIconSetFile> {
        match file {
            CompanionFile::AppIcons(file) => Some(file),
            CompanionFile::IconPack(_) => None,
        }
    }
    fn of(session: &ThemeSession) -> &Drafted<Self> {
        &session.sets
    }
    fn of_mut(session: &mut ThemeSession) -> &mut Drafted<Self> {
        &mut session.sets
    }
    fn part(doc: &mut Doc) -> &mut Option<Arc<AppIconSetDef>> {
        &mut doc.icons
    }
}

/// A companion as the session read or made it: the file (for its unknown keys), where it comes from, and the saved
/// value.
struct Base<K: Kind> {
    file: K::File,
    source: CompanionSource,
    saved: Arc<K::Def>,
}

impl<K: Kind> Base<K> {
    fn new(file: K::File, source: CompanionSource) -> Self {
        Base { saved: Arc::new(K::def(&file).clone()), file, source }
    }
}

/// The draft of the companion of kind `K` the theme draft names, its saved value, and every companion of the kind the
/// session read or made, by id, so an undo back to an earlier one finds its saved value.
pub(super) struct Drafted<K: Kind> {
    /// The draft; none while the theme names no library file of the kind or the session does not hold it yet.
    pub(super) draft: Tracked<Option<Arc<K::Def>>>,
    /// The saved value of the companion the theme draft names, which the draft differs from.
    pub(super) saved: Tracked<Option<Arc<K::Def>>>,
    bases: BTreeMap<K::Id, Base<K>>,
    /// New companions the store saved under another id (theirs was taken), by the id they had: the undo history still
    /// names that one.
    renamed: BTreeMap<K::Id, K::Id>,
}

impl<K: Kind> Drafted<K> {
    /// The companion `theme` names, from the copy `file` carries (only a theme file outside the library carries one;
    /// it is the companion's saved value).
    pub(super) fn new(file: Option<&ThemeFile>, theme: &ThemeDef) -> Self {
        let mut drafted = Drafted { draft: Tracked::new(None), saved: Tracked::new(None), bases: BTreeMap::new(), renamed: BTreeMap::new() };
        if let Some(file) = file {
            drafted.take_embedded(file);
        }
        let saved = drafted.base_of(theme).map(|base| Arc::clone(&base.saved));
        drafted.draft = Tracked::new(saved.clone());
        drafted.saved = Tracked::new(saved);
        drafted
    }

    fn base_of(&self, theme: &ThemeDef) -> Option<&Base<K>> {
        K::named(theme).and_then(|id| self.bases.get(id))
    }

    /// The base of the draft.
    fn base(&self) -> Option<&Base<K>> {
        self.draft.as_ref().and_then(|draft| self.bases.get(K::id(draft)))
    }

    /// Where the draft's companion comes from.
    pub(super) fn source(&self) -> Option<&CompanionSource> {
        self.base().map(|base| &base.source)
    }

    /// Whether the draft differs from its saved value, or has no file yet.
    pub(super) fn is_dirty(&self) -> bool {
        match (&*self.draft, &*self.saved) {
            (Some(draft), Some(saved)) => (!Arc::ptr_eq(draft, saved) && **draft != **saved) || self.source() == Some(&CompanionSource::New),
            _ => false,
        }
    }

    /// Makes `doc` name the saved companion in place of a new one the store saved under another id, in the theme and
    /// in the part: an undo step from before that save names the new one's id.
    pub(super) fn follow_renames(&self, doc: &mut Doc) {
        let Some(new) = K::named(&doc.theme).cloned() else { return };
        let Some(saved) = self.renamed.get(&new) else { return };
        K::set_named(Arc::make_mut(&mut doc.theme), saved.clone());
        if let Some(part) = K::part(doc).as_mut().filter(|part| *K::id(part) == new) {
            K::set_id(Arc::make_mut(part), saved.clone());
        }
    }

    /// Makes `part` the draft of the companion `theme` names, or that companion's saved value when `part` is another
    /// one or none, with the saved version number; writes each tracked value only when it changes.
    pub(super) fn normalise(&mut self, theme: &ThemeDef, part: Option<Arc<K::Def>>) {
        let base = self.base_of(theme);
        let saved = base.map(|base| Arc::clone(&base.saved));
        let draft = base.map(|base| match part.filter(|part| K::id(part) == K::id(&base.saved)) {
            Some(mut part) => {
                if K::version(&part) != K::version(&base.saved) {
                    K::set_version(Arc::make_mut(&mut part), K::version(&base.saved));
                }
                if *part == *base.saved { Arc::clone(&base.saved) } else { part }
            }
            None => Arc::clone(&base.saved),
        });
        if *self.draft != draft {
            *self.draft = draft;
        }
        if *self.saved != saved {
            *self.saved = saved;
        }
    }

    /// A new empty companion for `theme`, held as a base with no file: id `<theme-slug><suffix>`, with `-2`, `-3`…
    /// past ids the session holds or held (the store gives a free one at Save).
    pub(super) fn add_new(&mut self, theme: &ThemeDef) -> Result<Arc<K::Def>, FormatErrors> {
        /// The longest stem with its suffix that leaves room for a `-<n>` within an id's 64 bytes.
        const STEM: usize = 58;
        let mut stem = ThemeId::slug(&theme.name).map_or_else(|| "theme".to_owned(), |slug| slug.as_str().to_owned());
        stem.truncate(STEM - K::SUFFIX.len());
        let stem = format!("{}{}", stem.trim_end_matches('-'), K::SUFFIX);
        let id = (1..=self.bases.len() + self.renamed.len() + 1)
            .map(|n| if n == 1 { stem.clone() } else { format!("{stem}-{n}") })
            .filter_map(|text| K::parse_id(&text))
            .find(|id| !self.bases.contains_key(id) && !self.renamed.contains_key(id))
            .ok_or_else(|| FormatErrors(vec![FormatError { path: vec!["id".to_owned()], kind: ErrorKind::BadValue { expected: "an id" } }]))?;
        let def = K::fresh(theme, id.clone());
        K::validate(&def)?;
        let file = K::to_file(&def)?;
        let def = Arc::new(def);
        self.bases.insert(id, Base { file, source: CompanionSource::New, saved: Arc::clone(&def) });
        Ok(def)
    }

    /// Takes the suite's loaded copy of the library file `theme` names as its saved value. A theme file's own copy, a
    /// companion the session made and a draft with changes keep theirs; a clean draft of an older version of the file
    /// becomes the new one. Returns whether the base changed.
    pub(super) fn take_library(&mut self, theme: &ThemeDef, snapshot: &Snapshot) -> bool {
        let Some(id) = K::named(theme) else { return false };
        let Some((def, bytes, stamp)) = K::library(snapshot, id) else { return false };
        match self.bases.get(id).map(|base| &base.source) {
            Some(CompanionSource::Embedded | CompanionSource::New) => return false,
            Some(CompanionSource::Library { stamp: held }) if *held == stamp || self.is_dirty() => return false,
            _ => {}
        }
        let Ok(file) = K::parse(bytes) else { return false };
        self.bases.insert(id.clone(), Base { file, source: CompanionSource::library(stamp), saved: Arc::clone(def) });
        true
    }

    /// The copy a theme file carries becomes that companion's saved value.
    pub(super) fn take_embedded(&mut self, file: &ThemeFile) {
        let mut file = file.clone();
        if let Some(carried) = K::embedded(&mut file).take() {
            self.bases.insert(K::id(K::def(&carried)).clone(), Base::new(carried, CompanionSource::Embedded));
        }
    }

    /// The draft as a file with the unknown keys of its base's file; with the next version when `next` and it has a
    /// file.
    pub(super) fn file(&self, next: bool) -> Option<K::File> {
        let draft = (*self.draft).as_ref()?;
        let base = self.bases.get(K::id(draft))?;
        let mut file = base.file.clone();
        *K::def_mut(&mut file) = (**draft).clone();
        if next && base.source != CompanionSource::New {
            K::set_version(K::def_mut(&mut file), K::version(&base.saved).saturating_add(1));
        }
        Some(file)
    }

    /// Puts the draft into `file` when its theme names it: what a theme file outside the library carries.
    pub(super) fn embed(&self, file: &mut ThemeFile) {
        if let Some(draft) = self.file(false)
            && K::named(&file.theme) == Some(K::id(K::def(&draft)))
        {
            *K::embedded(file) = Some(draft);
        }
    }

    /// Gives the copy `file` carries the next version, when the draft has changes.
    pub(super) fn embed_next(&self, file: &mut ThemeFile) {
        if K::embedded(file).is_some() && self.is_dirty() {
            *K::embedded(file) = self.file(true);
        }
    }

    /// What Save writes, when the draft has changes or no file yet: the draft with its next version (a new one keeps
    /// its first), and where its saved value comes from.
    pub(super) fn to_save(&self) -> Option<(CompanionFile, CompanionSource)> {
        if !self.is_dirty() {
            return None;
        }
        let source = self.source()?.clone();
        Some((K::wrap(self.file(true)?), source))
    }

    /// Takes a finished save: `file`, from `source`, is that companion's saved value. When the store gave a new
    /// companion another id, `doc` names that one in place of the new one, and its draft is the file; undo steps that name
    /// the new one name the saved one from then on.
    pub(super) fn saved(&mut self, doc: &mut Doc, file: K::File, source: CompanionSource) {
        let id = K::id(K::def(&file)).clone();
        if let Some(named) = K::named(&doc.theme).cloned()
            && named != id
            && self.bases.get(&named).is_some_and(|base| base.source == CompanionSource::New)
        {
            self.bases.remove(&named);
            self.renamed.insert(named, id.clone());
            K::set_named(Arc::make_mut(&mut doc.theme), id.clone());
            *K::part(doc) = Some(Arc::new(K::def(&file).clone()));
        }
        self.bases.insert(id, Base::new(file, source));
    }

    /// The draft, while it has changes, as a draft record keeps it: its base's file, where that comes from, and the
    /// draft as a file with the base's unknown keys.
    #[cfg(feature = "drafts")]
    pub(super) fn record(&self) -> Option<(CompanionFile, CompanionSource, CompanionFile)> {
        if !self.is_dirty() {
            return None;
        }
        let base = self.base()?;
        Some((K::wrap(base.file.clone()), base.source.clone(), K::wrap(self.file(false)?)))
    }

    /// Holds `base`, from `source`, as the saved value of its companion, and gives back the draft `draft` carries.
    #[cfg(feature = "drafts")]
    pub(super) fn restore(&mut self, base: CompanionFile, source: CompanionSource, draft: CompanionFile) -> Option<Arc<K::Def>> {
        let (base, draft) = (K::unwrap(base)?, K::unwrap(draft)?);
        let draft = K::def(&draft).clone();
        (K::id(&draft) == K::id(K::def(&base))).then(|| {
            self.bases.insert(K::id(&draft).clone(), Base::new(base, source));
            Arc::new(draft)
        })
    }
}
