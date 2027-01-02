//! The in-memory store: load once, read every frame, save while the application runs.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use web_time::Instant;

use toml_edit::DocumentMut;

use crate::Settings;
use crate::document::{self, merge_changes, merge_into, set_schema_version};
use crate::error::{LoadReport, ReadOnlyReason, SaveStatus, SectionError, SettingsError, Source, TickResult};
#[cfg(not(target_arch = "wasm32"))]
use crate::files::DiskFiles;
#[cfg(target_arch = "wasm32")]
use crate::files::LocalStorageFiles;
use crate::files::SettingsFiles;
use crate::migrate::{self, LegacyFile, Upgrade};
use crate::paths::{self, Location, Portable, Probe};
use crate::recovery::backup_path;

mod sections;

pub use sections::SharedSettings;

/// The settings file name.
pub const CONFIG_FILE: &str = "config.toml";

/// Largest `config.toml` the store reads. A larger file is left untouched and the store is read-only.
pub const MAX_CONFIG_BYTES: u64 = 16 << 20;

/// How long after the last change a save is attempted.
pub const DEFAULT_DEBOUNCE: Duration = Duration::from_millis(500);

/// First retry delay after a failed save; each failure doubles it, up to [`MAX_RETRY_DELAY`].
pub const FIRST_RETRY_DELAY: Duration = Duration::from_secs(1);

/// Longest wait between retries.
pub const MAX_RETRY_DELAY: Duration = Duration::from_secs(30);

/// What a load does with a `config.toml` that is not TOML.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Damaged {
    /// Move it aside, so the next save starts a good file (an opened store).
    MoveAside,
    /// Leave it where it is (a read).
    Leave,
}

/// How to open a store.
pub struct OpenOptions<T> {
    /// Where the settings live.
    pub location: Location,
    /// Older files to import when there is no `config.toml` yet.
    pub legacy: Vec<LegacyFile<T>>,
    /// Quiet period after a change before saving.
    pub debounce: Duration,
    /// What the folder rules look at.
    pub probe: Probe,
    /// How the files are read and written ([`DiskFiles`] by default). The store reads and writes
    /// `config.toml`, its backup and the damaged-file rename only through it.
    pub files: Arc<dyn SettingsFiles>,
}

impl<T> Default for OpenOptions<T> {
    fn default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        let files: Arc<dyn SettingsFiles> = Arc::new(DiskFiles);
        // localStorage holds about 5 MB per site.
        #[cfg(target_arch = "wasm32")]
        let files: Arc<dyn SettingsFiles> = Arc::new(LocalStorageFiles::new(4 << 20));
        Self { location: Location::Auto, legacy: Vec::new(), debounce: DEFAULT_DEBOUNCE, probe: Probe::default(), files }
    }
}

impl<T> OpenOptions<T> {
    /// Options for `location`.
    pub fn new(location: Location) -> Self {
        Self { location, ..Self::default() }
    }

    /// Older files to import on first run.
    pub fn legacy(mut self, files: Vec<LegacyFile<T>>) -> Self {
        self.legacy = files;
        self
    }

    /// Quiet period after a change before saving.
    pub fn debounce(mut self, debounce: Duration) -> Self {
        self.debounce = debounce;
        self
    }

    /// What the folder rules look at.
    pub fn probe(mut self, probe: Probe) -> Self {
        self.probe = probe;
        self
    }

    /// Routes the store's file access through `files` (an app's own I/O, browser storage).
    pub fn files(mut self, files: Arc<dyn SettingsFiles>) -> Self {
        self.files = files;
        self
    }
}

/// An application's settings, with the file they came from.
///
/// With no folder (an empty `<APP>_CONFIG_DIR`, or [`Location::Memory`]) the store keeps
/// everything in memory: `get`/`update` work as usual, nothing is read or written.
pub struct SettingsStore<T: Settings> {
    dir: Option<PathBuf>,
    path: Option<PathBuf>,
    doc: DocumentMut,
    /// The common ancestor of the three-way merge in `save`: the document as last read or
    /// written, or as it would be saved after recovery.
    base: DocumentMut,
    files: Arc<dyn SettingsFiles>,
    value: T,
    read_only: Option<String>,
    dirty: bool,
    written: bool,
    last_change: Option<Instant>,
    debounce: Duration,
    failures: u32,
    retry_at: Option<Instant>,
    /// The file's contents as last read or written. Compared by content, not mtime, so an edit
    /// within the same second (coarse timestamps on FAT, HFS+, network shares) is still seen.
    seen_text: Option<String>,
    /// Set when a save merged another instance's changes into this store's value; see
    /// [`SettingsStore::take_merged_change`].
    merged_change: bool,
    /// Files that were damaged on disk at save time and moved aside; see [`SettingsStore::take_moved_aside`].
    moved_aside: Vec<PathBuf>,
    /// Values of an outside edit that a save could not take in; see [`SettingsStore::take_reset_values`].
    reset_values: Vec<SectionError>,
}

impl<T: Settings> std::fmt::Debug for SettingsStore<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SettingsStore")
            .field("path", &self.path)
            .field("read_only", &self.read_only)
            .field("dirty", &self.dirty)
            .finish_non_exhaustive()
    }
}

impl<T: Settings> SettingsStore<T> {
    /// Opens the store for `location`. Never fails: problems come back in the report.
    pub fn open(location: Location) -> (Self, LoadReport) {
        Self::open_with(OpenOptions::new(location))
    }

    /// Opens a store in `dir`, for settings that travel with a folder such as a library.
    pub fn open_at(dir: impl Into<PathBuf>) -> (Self, LoadReport) {
        Self::open(Location::Dir(dir.into()))
    }

    /// Opens the store with full options.
    pub fn open_with(options: OpenOptions<T>) -> (Self, LoadReport) {
        let portable = Portable { markers: T::PORTABLE_MARKERS, dir: T::PORTABLE_DIR };
        let resolved = paths::resolve_named(T::APP_ID, T::FOLDER_NAME, &portable, &options.location, &options.probe);
        let (mut store, mut report) = Self::unloaded(resolved.clone(), options.files, options.debounce);

        let (Some(dir), Some(path)) = (store.dir.clone(), store.path.clone()) else {
            return (store, report);
        };
        if let Err(e) = store.files.create_dir(&dir) {
            store.load_best_effort(&mut report);
            store.set_read_only(&mut report, ReadOnlyReason::DirUnavailable(e));
            return (store, report);
        }
        if let Err(e) = store.files.check_writable(&dir) {
            store.load_best_effort(&mut report);
            store.set_read_only(&mut report, ReadOnlyReason::DirNotWritable(e));
            return (store, report);
        }
        store.load(&path, &options.legacy, Damaged::MoveAside, &mut report);
        // Write back the recovered settings only if the file still needs them.
        if report.restored_from.is_some() && !store.is_read_only() {
            let lock = store.files.lock(&path);
            let needed = matches!(store.contents(&path), Ok(Contents::Blank | Contents::Damaged | Contents::Missing));
            if needed {
                if let Err(e) = store.save_locked(&path) {
                    log::warn!("settings: the values from the backup are not written back: {e}");
                }
                report.broken_moved_to = store.moved_aside.pop();
                report.section_errors.extend(store.take_reset_values());
            }
            // A program that takes no lock can replace the file after that look by one that this build must not overwrite.
            // The save then makes the store read-only, and loading the file again puts the reason in the report.
            if !needed || store.is_read_only() {
                // Loading can take the lock to move a damaged file aside.
                drop(lock);
                (store, report) = Self::unloaded(resolved, store.files, store.debounce);
                store.load(&path, &options.legacy, Damaged::MoveAside, &mut report);
            }
        }
        (store, report)
    }

    /// The settings [`open_with`](Self::open_with) would load from `options`, read without opening a store: for a
    /// second process, or a read before the application's store opens. It takes the same load path, and touches
    /// nothing on disk: no folder is created, none is probed by writing (a portable folder that its permissions show as read-only falls back to the platform
    /// folder, as in `open_with`), a
    /// blank or damaged `config.toml` reads as its backup, or as defaults without a good one, and stays where it is, and with no `config.toml` the legacy files are
    /// imported in memory only.
    pub fn read(options: &OpenOptions<T>) -> (T, LoadReport) {
        let portable = Portable { markers: T::PORTABLE_MARKERS, dir: T::PORTABLE_DIR };
        let resolved = paths::resolve_unprobed(T::APP_ID, T::FOLDER_NAME, &portable, &options.location, &options.probe);
        let (mut store, mut report) = Self::unloaded(resolved, options.files.clone(), options.debounce);
        if let Some(path) = store.path.clone() {
            store.load(&path, &options.legacy, Damaged::Leave, &mut report);
        }
        (std::mem::take(&mut store.value), report)
    }

    /// A store at `resolved` holding the defaults, before anything is read.
    fn unloaded(resolved: paths::Resolved, files: Arc<dyn SettingsFiles>, debounce: Duration) -> (Self, LoadReport) {
        let path = resolved.dir.as_ref().map(|d| d.join(CONFIG_FILE));
        let report = LoadReport {
            dir: resolved.dir.clone(),
            rule: resolved.rule.to_string(),
            warning: resolved.warning.clone(),
            source: Source::Defaults,
            broken_moved_to: None,
            damaged: None,
            restored_from: None,
            section_errors: Vec::new(),
            migrated_from: None,
            read_only: None,
        };
        let store = Self {
            dir: resolved.dir,
            path,
            doc: document::new_document(T::SCHEMA_VERSION),
            base: default_document::<T>(),
            files,
            value: T::default(),
            read_only: None,
            dirty: false,
            written: false,
            last_change: None,
            debounce,
            failures: 0,
            retry_at: None,
            seen_text: None,
            moved_aside: Vec::new(),
            reset_values: Vec::new(),
            merged_change: false,
        };
        (store, report)
    }

    /// The configuration folder; `None` when the store is in memory only.
    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// The `config.toml` path; `None` when the store is in memory only.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// True when the store reads and writes a file; false when it is in memory only.
    pub fn is_persistent(&self) -> bool {
        self.path.is_some()
    }

    /// The current settings. In memory; cheap to call every frame.
    pub fn get(&self) -> &T {
        &self.value
    }

    /// True when the store will not write the file; the load report says why.
    pub fn is_read_only(&self) -> bool {
        self.read_only.is_some()
    }

    /// Drains the paths where damaged `config.toml` contents were kept when a save replaced the file.
    /// The built-in file backends keep a copy on success and leave `config.toml` in place on failure.
    /// Failed saves add no path. See [`LoadReport::broken_moved_to`].
    pub fn take_moved_aside(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.moved_aside)
    }

    /// Drains the values that a save could not take in. A save merges the changes that another program or a hand edit
    /// made to `config.toml` while the store was open with this store's own; a value of the merged file that `T` cannot
    /// read is listed here. The file is written with this store's value in its place if this store changed it, otherwise
    /// with the default (or, for a map's entry, without it). A list that merges entry by entry keeps its readable
    /// entries if the resulting list fits, and is listed once. A value that the merge itself replaces by this store's
    /// change is not listed, so an empty list does not mean that the whole edit could be read. Failed saves add nothing.
    /// Values reset when the store opens are in [`LoadReport::section_errors`].
    pub fn take_reset_values(&mut self) -> Vec<SectionError> {
        std::mem::take(&mut self.reset_values)
    }

    /// True once a save merged another instance's changes into [`SettingsStore::get`]; drains
    /// the flag. Apply the new value where it shows (for a preferences window, `reload` it).
    pub fn take_merged_change(&mut self) -> bool {
        std::mem::take(&mut self.merged_change)
    }

    /// True when changes are waiting to be saved.
    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Changes the settings. Returns true, and schedules a save, only if the value changed.
    pub fn update(&mut self, f: impl FnOnce(&mut T)) -> bool {
        let mut next = self.value.clone();
        f(&mut next);
        self.set(next)
    }

    /// Replaces the settings. Returns true, and schedules a save, only if the value changed.
    pub fn set(&mut self, value: T) -> bool {
        if value == self.value {
            return false;
        }
        self.value = value;
        self.mark_changed(Instant::now());
        true
    }

    /// Changes the settings as loaded rather than as edited: for values that come from another file
    /// this process reads (a custom dictionary's words), not from the user. The change applies to the
    /// value and to the merge base alike, so it schedules no save, leaves [`SettingsStore::is_dirty`]
    /// as it was, and a later save does not count it as this store's change: another instance's edit
    /// of the same keys is kept. Returns true only if the value changed.
    pub fn update_loaded(&mut self, f: impl FnOnce(&mut T)) -> bool {
        let mut next = self.value.clone();
        f(&mut next);
        if next == self.value {
            return false;
        }
        // Only the keys this change touched move in the base; a pending edit of other keys stays ours.
        if let (Some(before), Some(after)) = (value_document(&self.value), value_document(&next)) {
            merge_changes::<T>(&before, &after, &mut self.base);
        }
        self.value = next;
        true
    }

    /// Like [`SettingsStore::update`] with an explicit clock, for tests.
    pub fn update_at(&mut self, now: Instant, f: impl FnOnce(&mut T)) -> bool {
        let mut next = self.value.clone();
        f(&mut next);
        if next == self.value {
            return false;
        }
        self.value = next;
        self.mark_changed(now);
        true
    }

    /// Saves pending changes once the debounce or retry delay has passed. Call every frame
    /// and again at `next_deadline`, so an idle application still saves.
    pub fn tick(&mut self, now: Instant) -> TickResult {
        if !self.dirty || self.read_only.is_some() {
            return TickResult { status: SaveStatus::Idle, next_deadline: None };
        }
        let due = match (self.retry_at, self.last_change) {
            (Some(retry), _) => retry,
            (None, Some(changed)) => changed + self.debounce,
            (None, None) => now,
        };
        if now < due {
            return TickResult { status: SaveStatus::Pending, next_deadline: Some(due) };
        }
        match self.save() {
            Ok(()) => TickResult { status: SaveStatus::Saved, next_deadline: None },
            Err(e) => {
                self.failures = self.failures.saturating_add(1);
                let delay = retry_delay(self.failures);
                self.retry_at = Some(now + delay);
                TickResult { status: SaveStatus::Failed(e), next_deadline: Some(now + delay) }
            }
        }
    }

    /// Saves now. Writes the file even when nothing changed if it does not exist yet, so users
    /// can find it. Call on exit.
    pub fn flush(&mut self) -> Result<(), SettingsError> {
        if let Some(why) = &self.read_only {
            return Err(SettingsError::ReadOnly(why.clone()));
        }
        let Some(path) = &self.path else {
            return Ok(());
        };
        if !self.dirty && (self.written || self.files.read(path).is_ok_and(|text| text.is_some())) {
            return Ok(());
        }
        self.save()
    }

    fn mark_changed(&mut self, now: Instant) {
        // An in-memory store has nothing to save, so it never becomes dirty.
        self.dirty = self.path.is_some();
        self.last_change = Some(now);
    }

    fn set_read_only(&mut self, report: &mut LoadReport, reason: ReadOnlyReason) {
        self.read_only = Some(reason.to_string());
        report.read_only = Some(reason);
    }

    /// Reads the file if it happens to be readable, or its backup when the file is blank or damaged, so a
    /// read-only store still shows the user's values instead of defaults.
    fn load_best_effort(&mut self, report: &mut LoadReport) {
        let Some(path) = &self.path else {
            return;
        };
        let backup = backup_path(path);
        let (mut doc, text, restored_from) = match self.contents(path) {
            Ok(Contents::Good(doc, text)) => (*doc, text, None),
            Ok(own @ (Contents::Blank | Contents::Damaged)) => match self.contents(&backup) {
                Ok(Contents::Good(doc, text)) => (*doc, text, Some(backup)),
                _ if matches!(own, Contents::Blank) => (DocumentMut::new(), String::new(), None),
                _ => return,
            },
            Ok(Contents::Missing) | Err(_) => return,
        };
        let base = doc.clone();
        // A failed migration leaves the document half-upgraded; show defaults instead.
        let Ok(upgraded) = migrate::upgrade::<T>(&mut doc) else {
            return;
        };
        let (value, errors) = document::deserialize_sections::<T>(&doc);
        self.value = value;
        self.doc = doc;
        self.base = base;
        self.seen_text = Some(text);
        report.source = Source::File;
        report.restored_from = restored_from;
        report.section_errors = errors;
        if let Upgrade::Migrated { from } = upgraded {
            report.migrated_from = Some(from);
        }
    }

    /// Loads `config.toml` at `path`, or with none the first of the `legacy` files that imports. An imported or
    /// upgraded value marks the store dirty, so an opened store saves it.
    fn load(&mut self, path: &Path, legacy: &[LegacyFile<T>], damaged: Damaged, report: &mut LoadReport) {
        match self.contents(path) {
            Ok(Contents::Good(doc, text)) => self.adopt(*doc, &text, report),
            Ok(Contents::Blank) => {
                if !self.restore(path, report) {
                    self.adopt(DocumentMut::new(), "", report);
                }
            }
            Ok(Contents::Damaged) => {
                report.damaged = Some(path.to_path_buf());
                if !self.restore(path, report) && damaged == Damaged::MoveAside {
                    self.move_damaged_aside(path, report);
                }
            }
            Ok(Contents::Missing) => {
                if let Some((value, errors, from)) = migrate::import_legacy(&*self.files, legacy, &mut report.section_errors) {
                    self.value = value;
                    self.dirty = true;
                    report.source = Source::Legacy(from);
                    report.section_errors.extend(errors);
                }
            }
            Err(e) => self.set_read_only(report, ReadOnlyReason::Unreadable(e)),
        }
    }

    /// Takes the values from the backup of the blank or damaged file at `path` and marks the store dirty, so an
    /// opened store writes them back; that save moves a damaged file aside. A backup that exists but cannot be used
    /// makes the store read-only, so no later save replaces it. `false` when there is no backup, or it is blank or
    /// damaged too.
    fn restore(&mut self, path: &Path, report: &mut LoadReport) -> bool {
        let backup = backup_path(path);
        match self.contents(&backup) {
            Ok(Contents::Good(doc, text)) => {
                self.adopt(*doc, &text, report);
                // A failed migration keeps the defaults.
                if report.source == Source::File {
                    // A good file written during recovery takes precedence over the backup.
                    let mut base = self.doc.clone();
                    if merge_into(&mut base, &self.value).is_ok() {
                        set_schema_version(&mut base, T::SCHEMA_VERSION);
                        self.base = base;
                    }
                    self.seen_text = None;
                    report.restored_from = Some(backup);
                    self.dirty = true;
                }
                true
            }
            Ok(_) => false,
            Err(e) => {
                self.set_read_only(report, ReadOnlyReason::Unreadable(backup_unreadable(&e)));
                true
            }
        }
    }

    /// Moves the damaged file at `path` aside. The files' lock is held and the file read again first, because another
    /// process may have replaced it by a good one, which is loaded.
    fn move_damaged_aside(&mut self, path: &Path, report: &mut LoadReport) {
        let _lock = self.files.lock(path);
        match self.contents(path) {
            Ok(Contents::Damaged) => match self.files.move_aside(path) {
                Ok(moved) => report.broken_moved_to = Some(moved),
                Err(e) => self.set_read_only(report, ReadOnlyReason::CannotMoveAside(e)),
            },
            Ok(Contents::Good(doc, text)) => self.adopt(*doc, &text, report),
            Ok(Contents::Missing | Contents::Blank) => {}
            Err(e) => self.set_read_only(report, ReadOnlyReason::Unreadable(e)),
        }
    }

    /// Upgrades and repairs `doc`, parsed from `text`, and takes the values from it.
    fn adopt(&mut self, mut doc: DocumentMut, text: &str, report: &mut LoadReport) {
        let base = doc.clone();
        match migrate::upgrade::<T>(&mut doc) {
            Ok(Upgrade::Current) => {}
            Ok(Upgrade::Migrated { from }) => {
                report.migrated_from = Some(from);
                self.dirty = true;
            }
            Ok(Upgrade::Newer { file }) => self.set_read_only(report, ReadOnlyReason::NewerSchema { file, app: T::SCHEMA_VERSION }),
            Err(e) => {
                self.set_read_only(report, ReadOnlyReason::Migration(e));
                return;
            }
        }
        // A value the file holds that the type cannot read is taken out, and the file is saved again with its default.
        let (value, errors) = document::repair_sections::<T>(&mut doc);
        if !errors.is_empty() {
            self.dirty = true;
        }
        self.value = value;
        self.doc = doc;
        self.base = base;
        self.seen_text = Some(text.to_owned());
        report.source = Source::File;
        report.section_errors = errors;
    }

    fn save(&mut self) -> Result<(), SettingsError> {
        if let Some(why) = &self.read_only {
            return Err(SettingsError::ReadOnly(why.clone()));
        }
        let Some(path) = self.path.clone() else {
            self.dirty = false;
            return Ok(());
        };
        // Held from the disk check to the write, so another process saving at the same moment waits instead of
        // writing over the changes this save merges in.
        let _lock = self.files.lock(&path);
        self.save_locked(&path)
    }

    /// The save itself, for a store that can write. The caller holds the files' lock.
    fn save_locked(&mut self, path: &Path) -> Result<(), SettingsError> {
        let (on_disk, theirs) = self.check_disk(path)?;
        // The merge is staged on a copy and only kept once the file is written, so a save that fails leaves the
        // document, the value and the baseline as they were, and the next save merges the disk again.
        let mut doc = self.doc.clone();
        merge_into(&mut doc, &self.value).map_err(|e| SettingsError::Serialize(e.to_string()))?;
        set_schema_version(&mut doc, T::SCHEMA_VERSION);
        let merged = theirs.map(|mut theirs| {
            let (value, errors) = document::merge_and_repair::<T>(&self.base, &doc, &mut theirs);
            (theirs, value, errors)
        });
        let text = document::render(merged.as_ref().map_or(&doc, |(theirs, ..)| theirs));
        // A file over the limit would not be read back at the next start; keep the old file.
        if text.len() as u64 > MAX_CONFIG_BYTES {
            return Err(SettingsError::Io(too_large()));
        }
        match on_disk {
            OnDisk::Keep => self.files.write(path, &text)?,
            OnDisk::Backup(old) => {
                self.files.write_backup(path, &old)?;
                self.files.write(path, &text)?;
            }
            OnDisk::MoveAside => self.moved_aside.push(self.files.replace_damaged(path, &text)?),
        }
        self.doc = doc;
        if let Some((theirs, value, errors)) = merged {
            let (ours, _) = document::deserialize_sections::<T>(&self.doc);
            // The merged document is what is on disk now. Taking the value from it keeps the next
            // save from writing this store's old values over the other instance's keys.
            self.doc = theirs;
            if value != ours {
                self.merged_change = true;
            }
            self.value = value;
            self.reset_values.extend(errors);
        }
        self.base = self.doc.clone();
        self.seen_text = Some(text);
        self.dirty = false;
        self.written = true;
        self.failures = 0;
        self.retry_at = None;
        Ok(())
    }

    /// Looks at the file on disk just before a save. Returns what the save does with it once the
    /// new text is ready (back it up when it parses and is not blank, move it aside, or keep it),
    /// and its document, upgraded to this build's schema, when another instance or a hand edit
    /// changed it since this store last read or wrote it.
    ///
    /// The caller of `save_locked` holds the files' lock ([`SettingsFiles::lock`]) across this check
    /// and the write. `save_locked` merges this store's changes since its base into the disk document
    /// ([`merge_changes`]), so the other writer's comments, unknown keys and settings survive.
    /// The lock is advisory and waits a bounded time; past that the save goes ahead. A file that no longer parses is moved aside (the edit
    /// is kept, the previous backup stays), and a file from a newer build, one whose migration
    /// fails, or one larger than [`MAX_CONFIG_BYTES`] makes the store read-only instead of
    /// overwriting it, the same as at startup.
    fn check_disk(&mut self, path: &Path) -> Result<(OnDisk, Option<DocumentMut>), SettingsError> {
        let (mut doc, text) = match self.contents(path) {
            Ok(Contents::Good(doc, text)) => (*doc, text),
            // A blank file parses as an empty document, and adopting that below would replace this store's document,
            // with every comment and unknown key the app does not manage. It is not an edit to adopt: keep what this
            // store loaded, and leave the file and its backup alone.
            Ok(Contents::Missing | Contents::Blank) => return Ok((OnDisk::Keep, None)),
            Ok(Contents::Damaged) => return Ok((OnDisk::MoveAside, None)),
            // Same as at startup: leave the oversized file untouched and stop saving.
            Err(e) if e.kind() == io::ErrorKind::FileTooLarge => {
                let why = ReadOnlyReason::Unreadable(e).to_string();
                self.read_only = Some(why.clone());
                return Err(SettingsError::ReadOnly(why));
            }
            Err(e) => return Err(e.into()),
        };
        let changed = self.seen_text.as_deref() != Some(text.as_str());
        if changed {
            match migrate::upgrade::<T>(&mut doc) {
                Ok(Upgrade::Newer { file }) => {
                    let why = ReadOnlyReason::NewerSchema { file, app: T::SCHEMA_VERSION }.to_string();
                    self.read_only = Some(why.clone());
                    return Err(SettingsError::ReadOnly(why));
                }
                Ok(_) => {}
                // Same as at startup: leave the outside file untouched and stop saving.
                Err(e) => {
                    let why = ReadOnlyReason::Migration(e).to_string();
                    self.read_only = Some(why.clone());
                    return Err(SettingsError::ReadOnly(why));
                }
            }
        }
        Ok((OnDisk::Backup(text), changed.then_some(doc)))
    }

    /// Reads and parses the settings file or backup at `path`. An error is a failed read, not a damaged file.
    fn contents(&self, path: &Path) -> io::Result<Contents> {
        let text = match self.read_file(path) {
            Ok(Some(text)) => text,
            Ok(None) => return Ok(Contents::Missing),
            // Not UTF-8, as when a file is cut off inside a character.
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return Ok(Contents::Damaged),
            Err(e) => return Err(e),
        };
        if text.trim().is_empty() {
            return Ok(Contents::Blank);
        }
        Ok(match document::parse(&text) {
            Ok(doc) => Contents::Good(Box::new(doc), text),
            Err(_) => Contents::Damaged,
        })
    }

    /// Reads the file at `path` through the store's files. Text larger than [`MAX_CONFIG_BYTES`]
    /// fails with `ErrorKind::FileTooLarge`, from any [`SettingsFiles`]; `DiskFiles` stops
    /// reading at the limit, so an oversized file is not read into memory.
    fn read_file(&self, path: &Path) -> io::Result<Option<String>> {
        let text = self.files.read(path)?;
        if text.as_ref().is_some_and(|text| text.len() as u64 > MAX_CONFIG_BYTES) {
            return Err(too_large());
        }
        Ok(text)
    }
}

/// What a settings file or its backup holds; see [`SettingsStore::contents`].
enum Contents {
    /// There is no file.
    Missing,
    /// Nothing but white space.
    Blank,
    /// Not UTF-8 or not TOML.
    Damaged,
    /// The parsed document and its text.
    Good(Box<DocumentMut>, String),
}

/// What a save does with the file on disk before writing; see [`SettingsStore::check_disk`].
enum OnDisk {
    /// Missing or blank: leave it, and leave the previous backup alone.
    Keep,
    /// Parses: copy it to the backup.
    Backup(String),
    /// Does not parse: move it aside so the edit is kept.
    MoveAside,
}

/// The `ErrorKind::FileTooLarge` error for a file larger than [`MAX_CONFIG_BYTES`].
pub(crate) fn too_large() -> io::Error {
    io::Error::new(io::ErrorKind::FileTooLarge, format!("file is larger than {MAX_CONFIG_BYTES} bytes"))
}

/// `e`, from reading the backup, with a message that says which file it is about.
fn backup_unreadable(e: &io::Error) -> io::Error {
    io::Error::new(e.kind(), format!("it is blank or damaged, and its backup cannot be read: {e}"))
}

/// What a store with no file holds as its base: the defaults, so only a change from them counts
/// as this store's change when another instance creates the file first.
fn default_document<T: Settings>() -> DocumentMut {
    let mut doc = document::new_document(T::SCHEMA_VERSION);
    // Defaults that don't serialize leave the base empty, which makes every key ours.
    let _ = merge_into(&mut doc, &T::default());
    doc
}

/// `value` serialised as a fresh document; `None` when it does not serialise.
fn value_document<T: Settings>(value: &T) -> Option<DocumentMut> {
    let mut doc = document::new_document(T::SCHEMA_VERSION);
    merge_into(&mut doc, value).ok()?;
    Some(doc)
}

/// Exponential backoff: 1 s, 2 s, 4 s, … capped at [`MAX_RETRY_DELAY`].
pub fn retry_delay(failures: u32) -> Duration {
    let exp = failures.saturating_sub(1).min(16);
    (FIRST_RETRY_DELAY * 2u32.saturating_pow(exp)).min(MAX_RETRY_DELAY)
}
