//! The store: the suite selection with the lock/revision protocol, and the theme library.

use std::{
    fmt, io,
    path::PathBuf,
    sync::{Arc, OnceLock},
    time::Duration,
};

use craft_theme::{
    AppIconSetId, AppId, Appearance, Contrast, ContrastIntent, IconPackId, IdError, Mode, Size, SuiteChoice, TextSize, ThemeDef, ThemeId, Variants,
    app_icons::{self, AppIconSetDef, MAX_APP_ICONS_BYTES},
    builtins,
    format::{self, ErrorKind, FormatError, FormatErrors, MAX_THEME_BYTES, ThemeFile},
    icon_pack::{self, IconPackDef, MAX_PACK_BYTES},
    resolve,
};
use serde_json::Map;

use crate::{
    SuiteDir,
    backend::{Backend, FileKind, FileStamp, LibraryFile, Lock, LockError, Memory, WriteError},
    copy::{copy_id, edit_top_level, replace_top_level_id},
    selection::{
        Accepted, MAX_SELECTION_BYTES, Scope, SelectionChange, SelectionDoc, SelectionError, ShownBefore, adopt, follow_suite, merge_scoped,
        parse_selection, render_selection, salvage,
    },
};

/// How long a write waits for another app's lock before giving up with [`StoreError::Busy`].
pub const LOCK_TIMEOUT: Duration = Duration::from_secs(2);

/// How the copies an "import as copy" tries are numbered: `<id>-2` up to `<id>-<MAX_COPIES>`.
const MAX_COPIES: u32 = 999;

/// How a [`Store`] writes.
pub struct StoreOptions {
    written_by: String,
    lock_timeout: Duration,
    last: Option<Accepted>,
    #[cfg(not(target_arch = "wasm32"))]
    fs: Option<Box<dyn craft_atomic::AtomicFs + Send + Sync>>,
}

impl StoreOptions {
    /// `written_by` names the app in `selection.json`, such as `"pdfcraft 0.15.0"`.
    pub fn new(written_by: impl Into<String>) -> Self {
        StoreOptions {
            written_by: written_by.into(),
            lock_timeout: LOCK_TIMEOUT,
            last: None,
            #[cfg(not(target_arch = "wasm32"))]
            fs: None,
        }
    }

    /// How long to wait for the suite lock before failing with [`StoreError::Busy`].
    pub fn lock_timeout(mut self, timeout: Duration) -> Self {
        self.lock_timeout = timeout;
        self
    }

    /// The state to show until `selection.json` has been read, and while it is damaged or from a
    /// newer build: the copy the app saved in its own preferences.
    pub fn last_accepted(mut self, last: Accepted) -> Self {
        self.last = Some(last);
        self
    }

    /// The file system writes go through, for fault injection in tests.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn file_system(mut self, fs: Box<dyn craft_atomic::AtomicFs + Send + Sync>) -> Self {
        self.fs = Some(fs);
        self
    }
}

/// Why a write or a library operation didn't happen. Nothing on disk changed, apart from a
/// damaged `selection.json` moved aside.
#[derive(Clone, Debug)]
pub enum StoreError {
    /// Another app held the lock for the whole timeout, or wrote `selection.json` while this
    /// write was in progress. Retry.
    Busy,
    /// The selection changed in another app on a field of the same choice this update also changed. Show `disk`
    /// and offer to apply the user's choice on top of it.
    Conflict {
        /// The state now on disk.
        disk: Box<Accepted>,
        /// Whose choice the change was for.
        scope: Scope,
        /// The change that wasn't applied; "Apply mine" sends it again with `disk` as base.
        mine: SelectionChange,
    },
    /// `selection.json` is from a newer build (the store is read-only) or too large.
    Selection(SelectionError),
    /// The suite folder could not be read or written.
    Io(Arc<io::Error>),
    /// The theme or pack file was refused.
    Format(FormatErrors),
    /// A library file whose `id` isn't its file name (`<id>.json`).
    FileName {
        /// The id the file declares.
        id: FileId,
    },
    /// A library file of this kind has this id already; import it as a copy to keep both.
    IdExists(FileId),
    /// The suite's choice or an app's own uses this theme, in either mode, or a theme they use names this icon pack or
    /// app-icon set.
    InUse(FileId),
    /// No library file of this kind has this id.
    NotFound(FileId),
    /// The library file changed since the caller loaded it: another app saved over it.
    /// Offer to reload it, to overwrite it, or to save as a new one.
    Changed(FileId),
    /// Built-in themes and icon sets can't be changed, deleted or replaced by a file.
    BuiltIn(FileId),
    /// The watch no longer had the result of this change when the client looked, and the
    /// suite's state doesn't show it. Retry.
    Lost,
}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        StoreError::Io(Arc::new(e))
    }
}

/// A library file's id: what [`StoreError`] names.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FileId {
    /// A theme.
    Theme(ThemeId),
    /// An icon pack.
    IconPack(IconPackId),
    /// An app-icon set.
    AppIcons(AppIconSetId),
}

impl FileId {
    /// The kind of file it names.
    pub fn kind(&self) -> FileKind {
        match self {
            FileId::Theme(_) => FileKind::Theme,
            FileId::IconPack(_) => FileKind::IconPack,
            FileId::AppIcons(_) => FileKind::AppIcons,
        }
    }

    /// The id as text, which is also the file name without `.json`.
    pub fn as_str(&self) -> &str {
        match self {
            FileId::Theme(id) => id.as_str(),
            FileId::IconPack(id) => id.as_str(),
            FileId::AppIcons(id) => id.as_str(),
        }
    }
}

impl fmt::Display for FileId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl From<ThemeId> for FileId {
    fn from(id: ThemeId) -> Self {
        FileId::Theme(id)
    }
}

impl From<IconPackId> for FileId {
    fn from(id: IconPackId) -> Self {
        FileId::IconPack(id)
    }
}

impl From<AppIconSetId> for FileId {
    fn from(id: AppIconSetId) -> Self {
        FileId::AppIcons(id)
    }
}

/// Something the app may want to show; the store keeps working with its last accepted state.
#[derive(Clone, Debug)]
pub enum Problem {
    /// `selection.json` is damaged (moved aside on the next write), from a newer build
    /// (read-only) or too large.
    Selection(SelectionError),
    /// `selection.json` could not be read.
    SelectionUnreadable(Arc<io::Error>),
    /// A library folder can't be listed.
    LibraryUnreadable {
        /// The kind of file the folder holds.
        kind: FileKind,
        /// Why it can't be listed.
        error: Arc<io::Error>,
    },
    /// The watcher's worker thread isn't running as it should: it couldn't start, stopped, or
    /// failed during a check. Operations still run, on the calling thread if need be.
    Watcher(&'static str),
    /// A library file that can't be used; `stem` is its name without `.json`.
    File {
        /// The kind of file.
        kind: FileKind,
        /// The file name without `.json`.
        stem: String,
        /// Why the file was refused.
        error: StoreError,
    },
}

/// A parsed theme file and the bytes it came from.
#[derive(Clone, Debug)]
pub struct ThemeRecord {
    /// The parsed theme.
    pub theme: ThemeDef,
    /// Computed on first use and shared with clones and with the [`ThemeEntry`] made from this
    /// record, so parsing and library scans don't resolve every theme.
    warnings: Arc<OnceLock<usize>>,
    /// The file exactly as stored, unknown keys included.
    pub bytes: Arc<[u8]>,
}

impl ThemeRecord {
    /// Parses a user theme file ([`format::parse`]). Its id must be one users can create: the
    /// `craft.` prefix is reserved for built-ins.
    pub fn parse(bytes: &[u8]) -> Result<ThemeRecord, FormatErrors> {
        let file = format::parse(bytes)?;
        if let Err(e) = ThemeId::parse_user(file.theme.id.as_str()) {
            return Err(id_error(ErrorKind::BadId(e)));
        }
        Ok(ThemeRecord { theme: file.theme, warnings: Arc::default(), bytes: Arc::from(bytes) })
    }

    /// Contrast pairs below their minimum in standard contrast, over the modes the theme has.
    /// Advisory: they never block an import or a selection.
    pub fn warnings(&self) -> usize {
        *self.warnings.get_or_init(|| contrast_warnings(&self.theme))
    }
}

fn contrast_warnings(theme: &ThemeDef) -> usize {
    let modes: &[Mode] = match theme.variants {
        Variants::Both => &[Mode::Light, Mode::Dark],
        Variants::LightOnly => &[Mode::Light],
        Variants::DarkOnly => &[Mode::Dark],
    };
    let appearance =
        |mode| Appearance { mode, contrast: Contrast::Standard, size: Size::default(), text_size: TextSize::default(), reduced_motion: false };
    modes.iter().map(|&mode| resolve(theme, appearance(mode), None).warnings.len()).sum()
}

fn id_error(kind: ErrorKind) -> FormatErrors {
    FormatErrors(vec![FormatError { path: vec!["id".to_owned()], kind }])
}

/// A parsed icon pack file and the bytes it came from.
#[derive(Clone, Debug)]
pub struct PackRecord {
    /// The parsed pack.
    pub pack: Arc<IconPackDef>,
    /// The file exactly as stored, unknown keys included.
    pub bytes: Arc<[u8]>,
}

impl PackRecord {
    /// Parses an icon pack file ([`icon_pack::parse`]).
    pub fn parse(bytes: &[u8]) -> Result<PackRecord, FormatErrors> {
        let file = icon_pack::parse(bytes)?;
        Ok(PackRecord { pack: Arc::new(file.pack), bytes: Arc::from(bytes) })
    }
}

/// One library icon pack, as a pack picker lists it.
#[derive(Clone, Debug)]
pub struct PackEntry {
    /// The pack's id.
    pub id: IconPackId,
    /// The pack's display name.
    pub name: String,
    /// The pack's own version number.
    pub version: u32,
    /// How many drawings the pack has.
    pub icons: usize,
    /// The pack file's stamp when it was read.
    pub stamp: FileStamp,
}

impl PackEntry {
    /// An entry for `record`, read with `stamp`.
    pub fn new(record: &PackRecord, stamp: FileStamp) -> Self {
        let p = &record.pack;
        PackEntry { id: p.id.clone(), name: p.name.clone(), version: p.version, icons: p.icons.len(), stamp }
    }
}

/// The icon packs in the library's `icons` folder, by id. The built-in sets are not files.
#[derive(Clone, Debug, Default)]
pub struct PackLibrary {
    /// The valid packs.
    pub entries: Vec<PackEntry>,
    /// Files that could not be used.
    pub problems: Vec<Problem>,
}

/// A parsed app-icon set file and the bytes it came from.
#[derive(Clone, Debug)]
pub struct AppIconsRecord {
    /// The parsed set.
    pub set: Arc<AppIconSetDef>,
    /// The file exactly as stored, unknown keys included.
    pub bytes: Arc<[u8]>,
}

impl AppIconsRecord {
    /// Parses an app-icon set file ([`app_icons::parse`]).
    pub fn parse(bytes: &[u8]) -> Result<AppIconsRecord, FormatErrors> {
        let file = app_icons::parse(bytes)?;
        Ok(AppIconsRecord { set: Arc::new(file.set), bytes: Arc::from(bytes) })
    }
}

/// One library app-icon set, as a set picker lists it.
#[derive(Clone, Debug)]
pub struct AppIconsEntry {
    /// The set's id.
    pub id: AppIconSetId,
    /// The set's display name.
    pub name: String,
    /// The set's own version number.
    pub version: u32,
    /// How many apps the set has an icon for.
    pub apps: usize,
    /// The set file's stamp when it was read.
    pub stamp: FileStamp,
}

impl AppIconsEntry {
    /// An entry for `record`, read with `stamp`.
    pub fn new(record: &AppIconsRecord, stamp: FileStamp) -> Self {
        let set = &record.set;
        AppIconsEntry { id: set.id.clone(), name: set.name.clone(), version: set.version, apps: set.apps.len(), stamp }
    }
}

/// The app-icon sets in the library's `app-icons` folder, by id.
#[derive(Clone, Debug, Default)]
pub struct AppIconsLibrary {
    /// The valid sets.
    pub entries: Vec<AppIconsEntry>,
    /// Files that could not be used.
    pub problems: Vec<Problem>,
}

/// A kind of library file, so that every kind is imported, saved, deleted, listed and watched by one code path.
pub(crate) trait LibraryItem: Clone + Sized {
    /// The id, which is also the file name without `.json`.
    type Id: Clone + PartialEq + fmt::Debug + Into<FileId>;
    /// What a listing shows.
    type Entry: Clone;
    const KIND: FileKind;
    /// Larger files are refused without being parsed.
    const MAX_BYTES: usize;
    /// Validates a file, its id included.
    fn parse(bytes: &[u8]) -> Result<Self, FormatErrors>;
    fn id(&self) -> &Self::Id;
    fn bytes(&self) -> &Arc<[u8]>;
    fn entry(&self, stamp: FileStamp) -> Self::Entry;
    fn id_str(id: &Self::Id) -> &str;
    /// An id users can create: no `craft.` prefix, no device names.
    fn user_id(s: &str) -> Result<Self::Id, IdError>;
    fn is_builtin(id: &Self::Id) -> bool;
    /// Counts one parse of this kind.
    fn count(counts: &mut ParseCounts);
    /// Whether two files of this kind that its parser accepts hold the same content: the same text once each is
    /// parsed and written again, so values and unknown keys count, formatting and key order don't.
    fn same_content(a: &[u8], b: &[u8]) -> bool;
}

impl LibraryItem for ThemeRecord {
    type Id = ThemeId;
    type Entry = ThemeEntry;
    const KIND: FileKind = FileKind::Theme;
    const MAX_BYTES: usize = MAX_THEME_BYTES;
    fn parse(bytes: &[u8]) -> Result<Self, FormatErrors> {
        ThemeRecord::parse(bytes)
    }
    fn id(&self) -> &ThemeId {
        &self.theme.id
    }
    fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }
    fn entry(&self, stamp: FileStamp) -> ThemeEntry {
        ThemeEntry::new(self, stamp)
    }
    fn id_str(id: &ThemeId) -> &str {
        id.as_str()
    }
    fn user_id(s: &str) -> Result<ThemeId, IdError> {
        ThemeId::parse_user(s)
    }
    fn is_builtin(id: &ThemeId) -> bool {
        id.is_builtin()
    }
    fn count(counts: &mut ParseCounts) {
        counts.themes += 1;
    }
    fn same_content(a: &[u8], b: &[u8]) -> bool {
        matches!((format::parse(a).and_then(|f| format::write(&f)), format::parse(b).and_then(|f| format::write(&f))), (Ok(a), Ok(b)) if a == b)
    }
}

impl LibraryItem for PackRecord {
    type Id = IconPackId;
    type Entry = PackEntry;
    const KIND: FileKind = FileKind::IconPack;
    const MAX_BYTES: usize = MAX_PACK_BYTES;
    fn parse(bytes: &[u8]) -> Result<Self, FormatErrors> {
        PackRecord::parse(bytes)
    }
    fn id(&self) -> &IconPackId {
        &self.pack.id
    }
    fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }
    fn entry(&self, stamp: FileStamp) -> PackEntry {
        PackEntry::new(self, stamp)
    }
    fn id_str(id: &IconPackId) -> &str {
        id.as_str()
    }
    fn user_id(s: &str) -> Result<IconPackId, IdError> {
        IconPackId::parse_user(s)
    }
    fn is_builtin(id: &IconPackId) -> bool {
        id.is_builtin()
    }
    fn count(counts: &mut ParseCounts) {
        counts.packs += 1;
    }
    fn same_content(a: &[u8], b: &[u8]) -> bool {
        matches!((icon_pack::parse(a).and_then(|f| icon_pack::write(&f)), icon_pack::parse(b).and_then(|f| icon_pack::write(&f))), (Ok(a), Ok(b)) if a == b)
    }
}

impl LibraryItem for AppIconsRecord {
    type Id = AppIconSetId;
    type Entry = AppIconsEntry;
    const KIND: FileKind = FileKind::AppIcons;
    const MAX_BYTES: usize = MAX_APP_ICONS_BYTES;
    fn parse(bytes: &[u8]) -> Result<Self, FormatErrors> {
        AppIconsRecord::parse(bytes)
    }
    fn id(&self) -> &AppIconSetId {
        &self.set.id
    }
    fn bytes(&self) -> &Arc<[u8]> {
        &self.bytes
    }
    fn entry(&self, stamp: FileStamp) -> AppIconsEntry {
        AppIconsEntry::new(self, stamp)
    }
    fn id_str(id: &AppIconSetId) -> &str {
        id.as_str()
    }
    fn user_id(s: &str) -> Result<AppIconSetId, IdError> {
        AppIconSetId::parse_user(s)
    }
    fn is_builtin(id: &AppIconSetId) -> bool {
        id.is_builtin()
    }
    fn count(counts: &mut ParseCounts) {
        counts.app_icons += 1;
    }
    fn same_content(a: &[u8], b: &[u8]) -> bool {
        matches!((app_icons::parse(a).and_then(|f| app_icons::write(&f)), app_icons::parse(b).and_then(|f| app_icons::write(&f))), (Ok(a), Ok(b)) if a == b)
    }
}

/// A file in another format, such as the pilot's `craft-theme`: the library skips it.
pub(crate) fn is_other_schema(error: &StoreError) -> bool {
    matches!(error, StoreError::Format(e) if matches!(e.file_level(), Some(ErrorKind::OtherSchema { .. })))
}

/// A built-in theme by id.
pub(crate) fn builtin(id: &ThemeId) -> Option<&'static ThemeDef> {
    builtins().iter().find(|t| t.id == *id)
}

/// One library theme, as a theme picker lists it, with what a preview card resolves.
#[derive(Clone, Debug)]
pub struct ThemeEntry {
    /// The theme's id.
    pub id: ThemeId,
    /// The theme's display name.
    pub name: String,
    /// The theme's own version number.
    pub version: u32,
    /// The parsed theme; [`ThemeDef::variants`] says which modes it has.
    pub theme: ThemeDef,
    warnings: Arc<OnceLock<usize>>,
    /// A low-contrast theme is labelled so in the picker.
    pub contrast_intent: ContrastIntent,
    /// The theme file's stamp when it was read.
    pub stamp: FileStamp,
}

impl ThemeEntry {
    /// [`ThemeRecord::warnings`], computed on first use.
    pub fn warnings(&self) -> usize {
        *self.warnings.get_or_init(|| contrast_warnings(&self.theme))
    }

    /// An entry for `record`, read with `stamp`.
    pub fn new(record: &ThemeRecord, stamp: FileStamp) -> Self {
        let t = &record.theme;
        ThemeEntry {
            id: t.id.clone(),
            name: t.name.clone(),
            version: t.version,
            theme: t.clone(),
            warnings: Arc::clone(&record.warnings),
            contrast_intent: t.contrast_intent,
            stamp,
        }
    }
}

/// The user themes in the library folder, by id. Built-ins come from [`craft_theme::builtins`];
/// files in another theme format are skipped.
#[derive(Clone, Debug, Default)]
pub struct Library {
    /// The valid themes.
    pub entries: Vec<ThemeEntry>,
    /// Files that could not be used.
    pub problems: Vec<Problem>,
}

/// A successful import.
#[derive(Clone, Debug)]
pub struct Imported {
    /// The stored theme; for a copy, with its new id.
    pub record: ThemeRecord,
    /// The selection after the import.
    pub accepted: Accepted,
    /// The library icon pack the theme names when the library has no such pack: the theme draws the default icons
    /// until the pack is added.
    pub missing_pack: Option<IconPackId>,
    /// The library app-icon set the theme names when the library has no such set: apps show their shipped icons
    /// until the set is added.
    pub missing_app_icons: Option<AppIconSetId>,
    /// The sets the file carried that were added to the library, with the ids they got: a set whose id was taken by
    /// other content is added as a copy, and the stored theme names the copy. Sets the library already had are not
    /// listed.
    pub installed: Vec<FileId>,
    /// The library already held this theme under its id with the same content: nothing was written for it.
    pub already: bool,
}

/// A successful import of an icon pack.
#[derive(Clone, Debug)]
pub struct ImportedPack {
    /// The stored pack; for a copy, with its new id.
    pub record: PackRecord,
    /// The selection after the import.
    pub accepted: Accepted,
}

/// A successful import of an app-icon set.
#[derive(Clone, Debug)]
pub struct ImportedAppIcons {
    /// The stored set; for a copy, with its new id.
    pub record: AppIconsRecord,
    /// The selection after the import.
    pub accepted: Accepted,
}

/// A successful save of a theme ([`ThemeRecord`]) or an icon pack ([`PackRecord`]).
#[derive(Clone, Debug)]
pub struct Saved<R = ThemeRecord> {
    /// The stored file.
    pub record: R,
    /// The new file's stamp: the `expected` stamp for the next save.
    pub stamp: FileStamp,
    /// The selection after the save.
    pub accepted: Accepted,
}

/// How many times the store has parsed each kind of file, for tests that check work is not
/// repeated.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParseCounts {
    /// Parses of `selection.json`.
    pub selection: u64,
    /// Parses of theme files.
    pub themes: u64,
    /// Parses of icon pack files.
    pub packs: u64,
    /// Parses of app-icon set files.
    pub app_icons: u64,
    /// Library files in another format (the pilot's `craft-theme`), counted in `themes`, `packs` or `app_icons` too.
    pub other_schema: u64,
}

/// The last bytes of `selection.json` this store saw and what they parsed to, so unchanged bytes
/// are never parsed twice.
struct Seen {
    bytes: Option<Vec<u8>>,
    parsed: Parsed,
}

/// What `selection.json` parsed to; `None` for a missing file.
type Parsed = Result<Option<SelectionDoc>, SelectionError>;

/// `selection.json` as read under the lock.
struct DiskState {
    raw: Map<String, serde_json::Value>,
    accepted: Accepted,
    bytes: Option<Vec<u8>>,
    /// Damaged or too large: moved aside by the write that replaces it, if one happens.
    damaged: bool,
}

/// The suite folder (or its in-memory stand-in): the suite selection and the theme library.
///
/// Reads take no lock. Every write takes `selection.lock`, re-reads `selection.json`, merges and
/// writes it with a revision one higher than on disk. Methods block on file I/O and the lock, so
/// apps call them off the UI thread.
pub struct Store {
    backend: Backend,
    written_by: String,
    lock_timeout: Duration,
    accepted: Accepted,
    seen: Option<Seen>,
    too_new: Option<u64>,
    moved_aside: Vec<PathBuf>,
    counts: ParseCounts,
}

impl Store {
    /// Opens the store without touching the disk; call [`Store::load_selection`] next. Nothing is
    /// created until the first write.
    ///
    /// In memory, each store has its own state: open one per process and share it (a
    /// [`SuiteWatch`](crate::SuiteWatch) owns it), or apps in the same process won't see each
    /// other's changes.
    pub fn open(dir: &SuiteDir, options: StoreOptions) -> Store {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(path) = dir.path() {
            let mut options = options;
            let fs = options.fs.take().unwrap_or_else(|| Box::new(craft_atomic::RealFs));
            return Self::over(Backend::Disk(crate::disk::Disk { dir: path.to_path_buf(), fs }), options);
        }
        #[cfg(target_arch = "wasm32")]
        if dir.is_browser() {
            return Self::over(Backend::Browser(crate::browser::Browser::new(Arc::new(craft_settings::LocalStorage))), options);
        }
        Self::over(Backend::Memory(Memory::default()), options)
    }

    /// A store over browser storage `items`, for tests: the store a web build opens, with the page's localStorage.
    #[cfg(test)]
    pub(crate) fn in_browser(items: Arc<dyn craft_settings::Items>, options: StoreOptions) -> Store {
        Self::over(Backend::Browser(crate::browser::Browser::new(items)), options)
    }

    fn over(backend: Backend, options: StoreOptions) -> Store {
        Store {
            backend,
            written_by: options.written_by,
            lock_timeout: options.lock_timeout,
            accepted: options.last.unwrap_or_default(),
            seen: None,
            too_new: None,
            moved_aside: Vec::new(),
            counts: ParseCounts::default(),
        }
    }

    /// `None` in memory.
    pub fn dir(&self) -> Option<PathBuf> {
        self.backend.dir()
    }

    /// The selection as last read or written.
    pub fn accepted(&self) -> &Accepted {
        &self.accepted
    }

    /// True while `selection.json` is from a newer build: every write is refused.
    pub fn is_read_only(&self) -> bool {
        self.too_new.is_some()
    }

    /// Damaged `selection.json` files moved aside since the last call.
    pub fn take_moved_aside(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.moved_aside)
    }

    /// How many files of each kind the store has parsed.
    pub fn parse_counts(&self) -> ParseCounts {
        self.counts
    }

    /// Reads `selection.json` (parsing it only when its bytes changed) and returns whether the
    /// accepted state changed. A missing file means no suite selection. A damaged, too new or
    /// too large file keeps the last accepted state and comes back as a problem.
    pub fn load_selection(&mut self) -> Result<bool, Problem> {
        let before = self.accepted.clone();
        match self.read_disk() {
            Err(e) => Err(Problem::SelectionUnreadable(Arc::new(e))),
            Ok((_, Ok(doc))) => {
                self.too_new = None;
                self.accepted = doc.map(|d| d.accepted).unwrap_or_default();
                Ok(self.accepted != before)
            }
            Ok((_, Err(e))) => {
                if let SelectionError::TooNew { schema_version } = e {
                    self.too_new = Some(schema_version);
                }
                Err(Problem::Selection(e))
            }
        }
    }

    /// `selection.json`'s stamp, for cheap change checks; `None` when it doesn't exist.
    pub fn selection_stamp(&self) -> io::Result<Option<FileStamp>> {
        self.backend.selection_stamp()
    }

    /// Writes the fields of `scope`'s choice the user changed. `base` is the accepted state the change was made on.
    /// Fields merge as docs/suite-themes.md describes: a suite change also clears the fields it sets from every app's
    /// own choice, and a library theme it picks becomes shown in the apps. On success returns the new accepted state.
    /// A change with no fields, or one that matches the file, writes nothing. A library theme that no longer exists
    /// is [`StoreError::NotFound`].
    pub fn update(&mut self, base: &Accepted, scope: Scope, change: SelectionChange) -> Result<Accepted, StoreError> {
        if change.is_empty() {
            return Ok(self.accepted.clone());
        }
        let _lock = self.lock()?;
        let disk = self.read_for_write(base)?;
        let Some(merged) = merge_scoped(base, &disk.accepted, &scope, &change) else {
            self.accepted = disk.accepted.clone();
            return Err(StoreError::Conflict { disk: Box::new(disk.accepted), scope, mine: change });
        };
        if merged == disk.accepted {
            self.accepted = disk.accepted.clone();
            return Ok(disk.accepted);
        }
        for theme in change.picked() {
            if !theme.is_builtin() && self.theme_stamp(theme)?.is_none() {
                return Err(StoreError::NotFound(theme.clone().into()));
            }
        }
        let next = Accepted { revision: disk.accepted.revision.saturating_add(1), ..merged };
        self.commit(&disk, next)
    }

    /// Shows the library theme `id` in the apps' theme menus and pages ("Show in apps"), or hides it. Built-ins are
    /// always shown ([`StoreError::BuiltIn`]); showing a theme the library lacks is [`StoreError::NotFound`]; hiding a
    /// theme the suite or an app uses is [`StoreError::InUse`]. A theme already in that state writes nothing.
    pub fn show_in_apps(&mut self, id: &ThemeId, shown: bool) -> Result<Accepted, StoreError> {
        if id.is_builtin() {
            return Err(StoreError::BuiltIn(id.clone().into()));
        }
        let _lock = self.lock()?;
        let base = self.accepted.clone();
        let disk = self.read_for_write(&base)?;
        let mut next = disk.accepted.clone();
        if shown {
            if self.theme_stamp(id)?.is_none() {
                return Err(StoreError::NotFound(id.clone().into()));
            }
            next.shown.insert(id.clone());
        } else {
            if disk.accepted.in_use().contains(id) {
                return Err(StoreError::InUse(id.clone().into()));
            }
            next.shown.remove(id);
        }
        if next == disk.accepted {
            self.accepted = disk.accepted.clone();
            return Ok(disk.accepted);
        }
        next.revision = next.revision.saturating_add(1);
        self.commit(&disk, next)
    }

    /// Removes `app`'s own choice: it follows the suite in every field. Never conflicts; an app with no entry writes
    /// nothing.
    pub fn follow_suite(&mut self, app: &AppId) -> Result<Accepted, StoreError> {
        let _lock = self.lock()?;
        let base = self.accepted.clone();
        let disk = self.read_for_write(&base)?;
        let mut next = follow_suite(&disk.accepted, app);
        if next == disk.accepted {
            self.accepted = disk.accepted.clone();
            return Ok(disk.accepted);
        }
        next.revision = next.revision.saturating_add(1);
        self.commit(&disk, next)
    }

    /// Adopts the suite for `app` on its first start with it: `app` joins [`Accepted::adopted`] and, unless `before` is
    /// [`ShownBefore::Nothing`], its own choice gets every field it showed before, over `defaults` (the app's defaults
    /// as a choice with every field set), with the fields its own choice holds already kept. The mark and the choice are
    /// one write. An app adopted already writes nothing, so a later change or a cleared choice is never pinned again.
    /// Never conflicts.
    pub fn adopt(&mut self, app: &AppId, defaults: &SuiteChoice, before: &ShownBefore) -> Result<Accepted, StoreError> {
        let _lock = self.lock()?;
        let base = self.accepted.clone();
        let disk = self.read_for_write(&base)?;
        let mut next = adopt(&disk.accepted, app, defaults, before);
        if next == disk.accepted {
            self.accepted = disk.accepted.clone();
            return Ok(disk.accepted);
        }
        next.revision = next.revision.saturating_add(1);
        self.commit(&disk, next)
    }

    /// Marks the theme `id` as a favourite of every app, or unmarks it. A library theme the library lacks is
    /// [`StoreError::NotFound`]; a theme already in that state writes nothing.
    pub fn favorite(&mut self, id: &ThemeId, on: bool) -> Result<Accepted, StoreError> {
        let _lock = self.lock()?;
        let base = self.accepted.clone();
        let disk = self.read_for_write(&base)?;
        let mut next = disk.accepted.clone();
        if on {
            if !id.is_builtin() && self.theme_stamp(id)?.is_none() {
                return Err(StoreError::NotFound(id.clone().into()));
            }
            next.favorites.insert(id.clone());
        } else {
            next.favorites.remove(id);
        }
        if next == disk.accepted {
            self.accepted = disk.accepted.clone();
            return Ok(disk.accepted);
        }
        next.revision = next.revision.saturating_add(1);
        self.commit(&disk, next)
    }

    /// Adds a theme file to the library without showing it in the apps ([`import_with`](Self::import_with)).
    pub fn import(&mut self, bytes: &[u8], as_copy: bool) -> Result<Imported, StoreError> {
        self.import_with(bytes, as_copy, false)
    }

    /// Adds a theme file to the library, keeping its bytes exactly. An id that is taken by a file with the same
    /// content writes nothing and sets [`Imported::already`]; one taken by other content gives
    /// [`StoreError::IdExists`]; with `as_copy` the theme gets the first free `<id>-<n>` instead,
    /// and only its `id` changes. Contrast findings never block an import, and neither does a library icon pack
    /// the theme names that isn't installed: [`Imported::missing_pack`] names it.
    ///
    /// A theme file from outside the library may carry the sets it names ([`format::parse_shared`]). Those are added
    /// first, under one lock and in one library change with the theme: a set whose id is free, or taken by a file with
    /// the same content, keeps its id; a set whose id is taken by other content is added as `<id>-<n>`. The stored
    /// theme names the ids the sets got and carries no `embedded` key; nothing else in its bytes changes.
    ///
    /// With `show_in_apps` the same library change adds the theme to [`Accepted::shown`].
    pub fn import_with(&mut self, bytes: &[u8], as_copy: bool, show_in_apps: bool) -> Result<Imported, StoreError> {
        let shared = format::parse_shared(bytes).map_err(StoreError::Format)?;
        let (record, accepted, installed, already) = self.import_theme(bytes, &shared, as_copy, show_in_apps)?;
        let missing_pack = match &record.theme.icon_pack {
            Some(pack) if !pack.is_builtin() && self.pack_stamp(pack)?.is_none() => Some(pack.clone()),
            _ => None,
        };
        let missing_app_icons = match &record.theme.app_icons {
            Some(set) if !set.is_builtin() && self.app_icons_stamp(set)?.is_none() => Some(set.clone()),
            _ => None,
        };
        Ok(Imported { record, accepted, missing_pack, missing_app_icons, installed, already })
    }

    /// Places the theme and the sets it carries under one lock and writes one library change: the library revision
    /// when a file was created, and the theme in `shown` when `show_in_apps`. Nothing is written when there is no change.
    fn import_theme(
        &mut self,
        bytes: &[u8],
        shared: &ThemeFile,
        as_copy: bool,
        show_in_apps: bool,
    ) -> Result<(ThemeRecord, Accepted, Vec<FileId>, bool), StoreError> {
        let _lock = self.lock()?;
        let base = self.accepted.clone();
        let disk = self.read_for_write(&base)?;
        let mut created = Vec::new();
        let placed = self.place_embedded(bytes, shared, as_copy, &mut created);
        let result = placed.and_then(|(record, installed, new)| {
            let mut next = if created.is_empty() { disk.accepted.clone() } else { library_bump(&disk.accepted) };
            if show_in_apps && next.shown.insert(record.theme.id.clone()) && created.is_empty() {
                next.revision = next.revision.saturating_add(1);
            }
            let accepted = if next == disk.accepted { disk.accepted.clone() } else { self.commit(&disk, next)? };
            Ok((record, accepted, installed, !new))
        });
        if result.is_err() {
            for (kind, stem) in created {
                let _ = self.backend.remove_file(kind, &stem);
            }
        }
        result
    }

    /// Places the sets `shared` carries, then the theme naming them; every file created is pushed to `created`.
    fn place_embedded(
        &mut self,
        bytes: &[u8],
        shared: &ThemeFile,
        as_copy: bool,
        created: &mut Vec<(FileKind, String)>,
    ) -> Result<(ThemeRecord, Vec<FileId>, bool), StoreError> {
        let mut installed = Vec::new();
        let mut set_ids = Vec::new();
        if let Some(pack) = &shared.embedded.icon_pack {
            let text = icon_pack::write(pack).map_err(StoreError::Format)?;
            let record = self.parse_counted::<PackRecord>(text.as_bytes()).map_err(StoreError::Format)?;
            let (record, new) = self.place(record, Place::CopyOrReuse)?;
            if new {
                created.push((FileKind::IconPack, record.pack.id.as_str().to_owned()));
                installed.push(FileId::from(record.pack.id.clone()));
            }
            set_ids.push(("icon_pack", record.pack.id.as_str().to_owned()));
        }
        if let Some(set) = &shared.embedded.app_icons {
            let text = app_icons::write(set).map_err(StoreError::Format)?;
            let record = self.parse_counted::<AppIconsRecord>(text.as_bytes()).map_err(StoreError::Format)?;
            let (record, new) = self.place(record, Place::CopyOrReuse)?;
            if new {
                created.push((FileKind::AppIcons, record.set.id.as_str().to_owned()));
                installed.push(FileId::from(record.set.id.clone()));
            }
            set_ids.push(("app_icons", record.set.id.as_str().to_owned()));
        }
        let mut edits: Vec<(&str, Option<&str>)> = set_ids.iter().map(|(key, id)| (*key, Some(id.as_str()))).collect();
        edits.push(("embedded", None));
        let theme = edit_top_level(bytes, &edits).ok_or_else(|| StoreError::Format(id_error(ErrorKind::Missing)))?;
        let record = self.parse_counted::<ThemeRecord>(&theme).map_err(StoreError::Format)?;
        let (record, new) = self.place(record, if as_copy { Place::Copy } else { Place::NewOrReuse })?;
        if new {
            created.push((FileKind::Theme, record.theme.id.as_str().to_owned()));
        }
        Ok((record, installed, new))
    }

    /// Adds an icon pack file to the library's `icons` folder, as [`import`](Self::import) adds a theme.
    pub fn import_icon_pack(&mut self, bytes: &[u8], as_copy: bool) -> Result<ImportedPack, StoreError> {
        let (record, accepted) = self.import_file::<PackRecord>(bytes, as_copy)?;
        Ok(ImportedPack { record, accepted })
    }

    /// Adds an app-icon set file to the library's `app-icons` folder, as [`import`](Self::import) adds a theme.
    pub fn import_app_icons(&mut self, bytes: &[u8], as_copy: bool) -> Result<ImportedAppIcons, StoreError> {
        let (record, accepted) = self.import_file::<AppIconsRecord>(bytes, as_copy)?;
        Ok(ImportedAppIcons { record, accepted })
    }

    fn import_file<R: LibraryItem>(&mut self, bytes: &[u8], as_copy: bool) -> Result<(R, Accepted), StoreError> {
        let record = self.parse_counted::<R>(bytes).map_err(StoreError::Format)?;
        let _lock = self.lock()?;
        let base = self.accepted.clone();
        let disk = self.read_for_write(&base)?;
        let (record, _) = self.place(record, if as_copy { Place::Copy } else { Place::New })?;
        let next = library_bump(&disk.accepted);
        match self.commit(&disk, next) {
            Ok(accepted) => Ok((record, accepted)),
            Err(e) => {
                let _ = self.backend.remove_file(R::KIND, R::id_str(record.id()));
                Err(e)
            }
        }
    }

    /// Writes `record` as a new library file under its id or, when `place` allows, a copy's id. Returns the stored
    /// record and whether a file was created (false when [`Place::CopyOrReuse`] found the content stored).
    fn place<R: LibraryItem>(&mut self, record: R, place: Place) -> Result<(R, bool), StoreError> {
        let id = record.id().clone();
        match self.backend.create_file(R::KIND, R::id_str(&id), record.bytes()) {
            Ok(()) => return Ok((record, true)),
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e.into()),
            Err(_) if place == Place::New => return Err(StoreError::IdExists(id.into())),
            Err(_) => {}
        }
        if let Some(stored) = self.stored_same::<R>(R::id_str(&id), record.bytes(), place)? {
            return Ok((stored, false));
        }
        if place == Place::NewOrReuse {
            return Err(StoreError::IdExists(id.into()));
        }
        for n in 2..=MAX_COPIES {
            let copy = copy_id(R::id_str(&id), n, R::user_id).map_err(|e| StoreError::Format(id_error(ErrorKind::BadId(e))))?;
            let bytes = replace_top_level_id(record.bytes(), R::id_str(&copy)).ok_or_else(|| StoreError::Format(id_error(ErrorKind::Missing)))?;
            let copied = self.parse_counted::<R>(&bytes).map_err(StoreError::Format)?;
            match self.backend.create_file(R::KIND, R::id_str(&copy), &bytes) {
                Ok(()) => return Ok((copied, true)),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if let Some(stored) = self.stored_same::<R>(R::id_str(&copy), &bytes, place)? {
                        return Ok((stored, false));
                    }
                }
                Err(e) => return Err(e.into()),
            }
        }
        Err(StoreError::IdExists(id.into()))
    }

    /// For [`Place::CopyOrReuse`] and [`Place::NewOrReuse`], the library file `stem` when it holds the same content as `bytes`.
    fn stored_same<R: LibraryItem>(&mut self, stem: &str, bytes: &[u8], place: Place) -> Result<Option<R>, StoreError> {
        if !matches!(place, Place::CopyOrReuse | Place::NewOrReuse) {
            return Ok(None);
        }
        match self.backend.read_file(R::KIND, stem, R::MAX_BYTES)? {
            Some(stored) if R::same_content(&stored, bytes) => Ok(Some(self.parse_counted::<R>(&stored).map_err(StoreError::Format)?)),
            _ => Ok(None),
        }
    }

    /// Replaces library theme `id` with `bytes`, keeping them exactly, when its file still has
    /// the stamp `expected` it had when the caller loaded it; otherwise [`StoreError::Changed`]
    /// and the file stays as it is. The file's `id` must be `id`. Built-ins are refused. Like an
    /// import, a save bumps `library_revision`, so watchers list the new file.
    pub fn save_theme(&mut self, id: &ThemeId, bytes: &[u8], expected: FileStamp) -> Result<Saved, StoreError> {
        self.save_file::<ThemeRecord>(id, bytes, expected)
    }

    /// Replaces library icon pack `id` with `bytes`, as [`save_theme`](Self::save_theme) replaces a theme.
    pub fn save_icon_pack(&mut self, id: &IconPackId, bytes: &[u8], expected: FileStamp) -> Result<Saved<PackRecord>, StoreError> {
        self.save_file::<PackRecord>(id, bytes, expected)
    }

    /// Replaces library app-icon set `id` with `bytes`, as [`save_theme`](Self::save_theme) replaces a theme.
    pub fn save_app_icons(&mut self, id: &AppIconSetId, bytes: &[u8], expected: FileStamp) -> Result<Saved<AppIconsRecord>, StoreError> {
        self.save_file::<AppIconsRecord>(id, bytes, expected)
    }

    fn save_file<R: LibraryItem>(&mut self, id: &R::Id, bytes: &[u8], expected: FileStamp) -> Result<Saved<R>, StoreError> {
        if R::is_builtin(id) {
            return Err(StoreError::BuiltIn(id.clone().into()));
        }
        let stem = user_stem::<R>(id)?;
        let record = self.parse_counted::<R>(bytes).map_err(StoreError::Format)?;
        if record.id() != id {
            return Err(StoreError::FileName { id: record.id().clone().into() });
        }
        let _lock = self.lock()?;
        let base = self.accepted.clone();
        let disk = self.read_for_write(&base)?;
        match self.backend.file_stamp(R::KIND, stem)? {
            None => return Err(StoreError::NotFound(id.clone().into())),
            Some(stamp) if stamp != expected => return Err(StoreError::Changed(id.clone().into())),
            Some(_) => {}
        }
        let old = self.backend.read_file(R::KIND, stem, R::MAX_BYTES)?.ok_or_else(|| StoreError::NotFound(id.clone().into()))?;
        // The file goes first, so a watcher that sees the new library revision lists it.
        let stamp = match self.backend.replace_file(R::KIND, stem, record.bytes(), expected) {
            Ok(stamp) => stamp,
            Err(WriteError::Raced) => return Err(StoreError::Changed(id.clone().into())),
            Err(WriteError::Io(e)) => return Err(e.into()),
        };
        match self.commit(&disk, library_bump(&disk.accepted)) {
            Ok(accepted) => Ok(Saved { record, stamp, accepted }),
            Err(e) => {
                // The old bytes go back as a new file, so on disk its stamp is not `expected`
                // any more (it includes the inode): a retry with that stamp gets `Changed`. A
                // file over the size limit was read only in part and is left replaced.
                if old.len() <= R::MAX_BYTES {
                    let _ = self.backend.replace_file(R::KIND, stem, &old, stamp);
                }
                Err(e)
            }
        }
    }

    /// Removes a library theme, and its "Show in apps" mark with it. A theme the suite's choice or an app's own uses,
    /// in either mode, can't be deleted.
    ///
    /// The file is renamed to a hidden name first and removed only once `selection.json` records
    /// the deletion, so a failed write puts it back.
    pub fn delete(&mut self, id: &ThemeId) -> Result<Accepted, StoreError> {
        self.delete_file::<ThemeRecord>(
            id,
            |_, accepted| accepted.in_use().contains(id),
            |next| {
                next.shown.remove(id);
                next.favorites.remove(id);
            },
        )
    }

    /// Removes a library icon pack, as [`delete`](Self::delete) removes a theme. A pack that a theme the suite or an
    /// app uses names can't be deleted; other themes that name it draw the default icons.
    pub fn delete_icon_pack(&mut self, id: &IconPackId) -> Result<Accepted, StoreError> {
        self.delete_file::<PackRecord>(
            id,
            |store, accepted| accepted.in_use().iter().filter_map(|theme| store.theme(theme)).any(|t| t.icon_pack.as_ref() == Some(id)),
            |_| {},
        )
    }

    /// Removes a library app-icon set, as [`delete`](Self::delete) removes a theme. A set that a theme the suite or
    /// an app uses names can't be deleted.
    pub fn delete_app_icons(&mut self, id: &AppIconSetId) -> Result<Accepted, StoreError> {
        self.delete_file::<AppIconsRecord>(
            id,
            |store, accepted| accepted.in_use().iter().filter_map(|theme| store.theme(theme)).any(|t| t.app_icons.as_ref() == Some(id)),
            |_| {},
        )
    }

    /// `in_use` answers, under the lock, whether the selection on disk keeps the file; `forget` drops the file from the
    /// state the deletion writes.
    fn delete_file<R: LibraryItem>(
        &mut self,
        id: &R::Id,
        in_use: impl FnOnce(&mut Self, &Accepted) -> bool,
        forget: impl FnOnce(&mut Accepted),
    ) -> Result<Accepted, StoreError> {
        if R::is_builtin(id) {
            return Err(StoreError::BuiltIn(id.clone().into()));
        }
        let stem = user_stem::<R>(id)?;
        let _lock = self.lock()?;
        let base = self.accepted.clone();
        let disk = self.read_for_write(&base)?;
        if in_use(self, &disk.accepted) {
            return Err(StoreError::InUse(id.clone().into()));
        }
        match self.backend.hide_file(R::KIND, stem) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(StoreError::NotFound(id.clone().into())),
            Err(e) => return Err(e.into()),
        }
        let mut next = library_bump(&disk.accepted);
        forget(&mut next);
        match self.commit(&disk, next) {
            Ok(accepted) => {
                // A leftover hidden file is never listed; the next delete of this id replaces it.
                let _ = self.backend.purge_hidden_file(R::KIND, stem);
                Ok(accepted)
            }
            Err(e) => {
                let _ = self.backend.unhide_file(R::KIND, stem);
                Err(e)
            }
        }
    }

    /// A theme file for sharing: a library theme's stored bytes, or a built-in written out.
    pub fn export(&self, id: &ThemeId) -> Result<Arc<[u8]>, StoreError> {
        if let Some(theme) = builtin(id) {
            let text = format::to_file(theme).and_then(|f| format::write(&f)).map_err(StoreError::Format)?;
            return Ok(Arc::from(text.into_bytes()));
        }
        self.export_file::<ThemeRecord>(id)
    }

    /// An icon pack file's stored bytes, for sharing or for opening it to edit. The built-in sets are not files:
    /// [`StoreError::BuiltIn`].
    pub fn export_icon_pack(&self, id: &IconPackId) -> Result<Arc<[u8]>, StoreError> {
        if id.is_builtin() {
            return Err(StoreError::BuiltIn(id.clone().into()));
        }
        self.export_file::<PackRecord>(id)
    }

    /// An app-icon set file's stored bytes, for sharing or for opening it to edit. No built-in set exists:
    /// a `craft.` id is [`StoreError::BuiltIn`].
    pub fn export_app_icons(&self, id: &AppIconSetId) -> Result<Arc<[u8]>, StoreError> {
        if id.is_builtin() {
            return Err(StoreError::BuiltIn(id.clone().into()));
        }
        self.export_file::<AppIconsRecord>(id)
    }

    fn export_file<R: LibraryItem>(&self, id: &R::Id) -> Result<Arc<[u8]>, StoreError> {
        let bytes = self.backend.read_file(R::KIND, user_stem::<R>(id)?, R::MAX_BYTES)?.ok_or_else(|| StoreError::NotFound(id.clone().into()))?;
        if bytes.len() > R::MAX_BYTES {
            let too_large = FormatError { path: Vec::new(), kind: ErrorKind::TooLarge { len: bytes.len(), limit: R::MAX_BYTES } };
            return Err(StoreError::Format(FormatErrors(vec![too_large])));
        }
        Ok(Arc::from(bytes))
    }

    /// The library's theme files and their stamps, without reading them.
    pub fn library_files(&self) -> io::Result<Vec<LibraryFile>> {
        self.backend.list(FileKind::Theme)
    }

    pub(crate) fn list_kind(&self, kind: FileKind) -> io::Result<Vec<LibraryFile>> {
        self.backend.list(kind)
    }

    /// Reads and parses one library theme.
    pub fn load_theme(&mut self, id: &ThemeId) -> Result<ThemeRecord, StoreError> {
        self.load_file::<ThemeRecord>(id)
    }

    /// Reads and parses one library icon pack.
    pub fn load_icon_pack(&mut self, id: &IconPackId) -> Result<PackRecord, StoreError> {
        self.load_file::<PackRecord>(id)
    }

    /// Reads and parses one library app-icon set.
    pub fn load_app_icons(&mut self, id: &AppIconSetId) -> Result<AppIconsRecord, StoreError> {
        self.load_file::<AppIconsRecord>(id)
    }

    pub(crate) fn load_file<R: LibraryItem>(&mut self, id: &R::Id) -> Result<R, StoreError> {
        self.load_stem::<R>(user_stem::<R>(id)?).and_then(|r| r.ok_or_else(|| StoreError::NotFound(id.clone().into())))
    }

    /// A library theme's stamp; `None` when it doesn't exist.
    pub fn theme_stamp(&self, id: &ThemeId) -> io::Result<Option<FileStamp>> {
        self.file_stamp::<ThemeRecord>(id)
    }

    /// A library icon pack's stamp; `None` when it doesn't exist.
    pub fn pack_stamp(&self, id: &IconPackId) -> io::Result<Option<FileStamp>> {
        self.file_stamp::<PackRecord>(id)
    }

    /// A library app-icon set's stamp; `None` when it doesn't exist.
    pub fn app_icons_stamp(&self, id: &AppIconSetId) -> io::Result<Option<FileStamp>> {
        self.file_stamp::<AppIconsRecord>(id)
    }

    pub(crate) fn file_stamp<R: LibraryItem>(&self, id: &R::Id) -> io::Result<Option<FileStamp>> {
        match user_stem::<R>(id) {
            Ok(stem) => self.backend.file_stamp(R::KIND, stem),
            Err(_) => Ok(None),
        }
    }

    /// A built-in or library theme by id, for
    /// [`resolve_selection`](craft_theme::resolve_selection)'s `lookup`
    /// (`&mut |id| store.theme(id)`).
    pub fn theme(&mut self, id: &ThemeId) -> Option<ThemeDef> {
        match builtin(id) {
            Some(t) => Some(t.clone()),
            None if id.is_builtin() => None,
            None => self.load_theme(id).ok().map(|r| r.theme),
        }
    }

    /// Lists and parses every library theme file. Files that can't be used are problems, not errors;
    /// files in another theme format are skipped.
    pub fn library(&mut self) -> Library {
        let (entries, problems) = self.list_files::<ThemeRecord>();
        Library { entries, problems }
    }

    /// Lists and parses every library icon pack file, as [`library`](Self::library) does themes.
    pub fn icon_packs(&mut self) -> PackLibrary {
        let (entries, problems) = self.list_files::<PackRecord>();
        PackLibrary { entries, problems }
    }

    /// Lists and parses every library app-icon set file, as [`library`](Self::library) does themes.
    pub fn app_icon_sets(&mut self) -> AppIconsLibrary {
        let (entries, problems) = self.list_files::<AppIconsRecord>();
        AppIconsLibrary { entries, problems }
    }

    fn list_files<R: LibraryItem>(&mut self) -> (Vec<R::Entry>, Vec<Problem>) {
        let files = match self.backend.list(R::KIND) {
            Ok(files) => files,
            Err(e) => return (Vec::new(), vec![Problem::LibraryUnreadable { kind: R::KIND, error: Arc::new(e) }]),
        };
        let (mut entries, mut problems) = (Vec::new(), Vec::new());
        for file in files {
            match self.load_stem::<R>(&file.stem) {
                Ok(Some(record)) => entries.push(record.entry(file.stamp)),
                // Removed since the listing.
                Ok(None) => {}
                Err(error) if is_other_schema(&error) => {}
                Err(error) => problems.push(Problem::File { kind: R::KIND, stem: file.stem, error }),
            }
        }
        (entries, problems)
    }

    pub(crate) fn load_stem<R: LibraryItem>(&mut self, stem: &str) -> Result<Option<R>, StoreError> {
        let Some(bytes) = self.backend.read_file(R::KIND, stem, R::MAX_BYTES)? else {
            return Ok(None);
        };
        let record = self.parse_counted::<R>(&bytes).map_err(StoreError::Format)?;
        if R::id_str(record.id()) != stem {
            return Err(StoreError::FileName { id: record.id().clone().into() });
        }
        Ok(Some(record))
    }

    fn parse_counted<R: LibraryItem>(&mut self, bytes: &[u8]) -> Result<R, FormatErrors> {
        R::count(&mut self.counts);
        let parsed = R::parse(bytes);
        if let Err(e) = &parsed
            && matches!(e.file_level(), Some(ErrorKind::OtherSchema { .. }))
        {
            self.counts.other_schema += 1;
        }
        parsed
    }

    fn lock(&self) -> Result<Lock, StoreError> {
        self.backend.lock(self.lock_timeout).map_err(|e| match e {
            LockError::Busy => StoreError::Busy,
            LockError::Io(e) => e.into(),
        })
    }

    /// `selection.json`'s bytes and what they parse to (`None` for a missing file).
    fn read_disk(&mut self) -> io::Result<(Option<Vec<u8>>, Parsed)> {
        let bytes = self.backend.read_selection(MAX_SELECTION_BYTES)?;
        if let Some(seen) = &self.seen
            && seen.bytes == bytes
        {
            return Ok((bytes, seen.parsed.clone()));
        }
        let parsed = match &bytes {
            None => Ok(None),
            Some(b) => {
                self.counts.selection += 1;
                parse_selection(b).map(Some)
            }
        };
        self.seen = Some(Seen { bytes: bytes.clone(), parsed: parsed.clone() });
        Ok((bytes, parsed))
    }

    /// Step 2 of the protocol, under the lock. A damaged or oversized file is left for the write
    /// to move aside, with `base` and the file's salvaged counters standing in for it; a newer
    /// one stops the write.
    fn read_for_write(&mut self, base: &Accepted) -> Result<DiskState, StoreError> {
        let (bytes, parsed) = self.read_disk()?;
        match parsed {
            Ok(Some(doc)) => {
                self.too_new = None;
                Ok(DiskState { raw: doc.raw, accepted: doc.accepted, bytes, damaged: false })
            }
            Ok(None) => {
                self.too_new = None;
                Ok(DiskState { raw: Map::new(), accepted: Accepted::default(), bytes: None, damaged: false })
            }
            Err(SelectionError::Corrupt(_) | SelectionError::TooLarge { .. }) => {
                self.too_new = None;
                Ok(DiskState { raw: Map::new(), accepted: salvage(bytes.as_deref(), base), bytes, damaged: true })
            }
            Err(e) => {
                if let SelectionError::TooNew { schema_version } = e {
                    self.too_new = Some(schema_version);
                }
                Err(StoreError::Selection(e))
            }
        }
    }

    /// Step 4: writes `next` over what `disk` read, keeping keys this build doesn't know. A
    /// damaged file is moved aside only now, and put back if the write fails.
    fn commit(&mut self, disk: &DiskState, next: Accepted) -> Result<Accepted, StoreError> {
        let mut raw = disk.raw.clone();
        let bytes = render_selection(&mut raw, &next, &self.written_by);
        if bytes.len() > MAX_SELECTION_BYTES {
            return Err(StoreError::Selection(SelectionError::TooLarge { len: bytes.len() }));
        }
        let moved = if disk.damaged { self.backend.move_aside_selection()? } else { None };
        let expected = if disk.damaged { None } else { disk.bytes.as_deref() };
        if let Err(e) = self.backend.write_selection(&bytes, expected) {
            if let Some(moved) = &moved {
                let _ = self.backend.restore_selection(moved);
            }
            return Err(match e {
                WriteError::Raced => StoreError::Busy,
                WriteError::Io(e) => e.into(),
            });
        }
        self.moved_aside.extend(moved);
        self.seen = Some(Seen { bytes: Some(bytes), parsed: Ok(Some(SelectionDoc { raw, accepted: next.clone() })) });
        self.accepted = next.clone();
        Ok(next)
    }
}

/// A library file's name without `.json`. Ids a user couldn't create (built-ins, Windows
/// device names) are never looked up on disk.
fn user_stem<R: LibraryItem>(id: &R::Id) -> Result<&str, StoreError> {
    match R::user_id(R::id_str(id)) {
        Ok(_) => Ok(R::id_str(id)),
        Err(_) => Err(StoreError::NotFound(id.clone().into())),
    }
}

/// Where [`Store::place`] may put a file whose id is taken.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Nowhere: [`StoreError::IdExists`].
    New,
    /// Nowhere, unless the file under the id holds the same content, which is then used as it is.
    NewOrReuse,
    /// Under the first free `<id>-<n>`.
    Copy,
    /// Under the first `<id>`, `<id>-<n>` that is free or holds the same content, which is then used as it is.
    CopyOrReuse,
}

fn library_bump(disk: &Accepted) -> Accepted {
    Accepted { revision: disk.revision.saturating_add(1), library_revision: disk.library_revision.saturating_add(1), ..disk.clone() }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            StoreError::Busy => f.write_str("another Craft app is changing the themes; try again"),
            StoreError::Conflict { .. } => f.write_str("changed in another Craft app; your choice wasn't applied"),
            StoreError::Selection(e) => e.fmt(f),
            StoreError::Io(e) => e.fmt(f),
            StoreError::Format(e) => e.fmt(f),
            StoreError::FileName { id } => {
                write!(f, "the {}'s id {id} doesn't match its file name; it should be {id}.json", id.kind().noun())
            }
            StoreError::IdExists(id) => write!(f, "a {} with the id {id} is already installed", id.kind().noun()),
            StoreError::InUse(FileId::Theme(id)) => write!(f, "{id} is in use in the apps; choose another theme there first"),
            StoreError::InUse(id) => {
                write!(f, "a theme in use in the apps uses the {} {id}; choose another theme there first", id.kind().noun())
            }
            StoreError::NotFound(id) => write!(f, "there is no {} {id}", id.kind().noun()),
            StoreError::Changed(id) => write!(f, "{id} was changed in another Craft app since it was opened"),
            StoreError::BuiltIn(id) => write!(f, "{id} is a built-in {}; it can't be changed or deleted", id.kind().noun()),
            StoreError::Lost => f.write_str("the result of this change was lost; it may not have been saved"),
        }
    }
}

impl std::error::Error for StoreError {}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Problem::Selection(e) => e.fmt(f),
            Problem::SelectionUnreadable(e) => write!(f, "can't read the suite theme selection: {e}"),
            Problem::LibraryUnreadable { kind, error } => write!(f, "can't list the {}s in {}/: {error}", kind.noun(), kind.folder()),
            Problem::File { kind, stem, error } => write!(f, "{}/{stem}.json: {error}", kind.folder()),
            Problem::Watcher(what) => f.write_str(what),
        }
    }
}
