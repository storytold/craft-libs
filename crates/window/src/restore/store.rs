//! `window.json`: the saved [`Placement`](craft_behavior::placement::Placement) of each window, beside the app's `config.toml`.
//!
//! ```json
//! { "schema_version": 1, "windows": { "main": { ... }, "<key>": { ... } } }
//! ```
//!
//! The folder is chosen by `craft_settings::paths`, so portable installs keep the file in the
//! portable folder and `<APP>_CONFIG_DIR` moves it with `config.toml`. An app whose
//! `craft_settings::Settings` type sets its own `FOLDER_NAME` or portable names opens the store
//! with `Store::for_settings`, or with `Store::for_settings_with` and the location and probe from
//! its `craft_settings::OpenOptions`, which picks the folder its `config.toml` is in. Writes are atomic and
//! private. A file that does not parse is moved aside (`window.broken-<unix-ts>.json`, the
//! `craft_settings::recovery` convention) and the store starts empty. A file with a newer
//! `schema_version` is read but never written. Keys this version does not know are written back
//! unchanged. Two running instances of one app overwrite each other; the last writer wins.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

#[cfg(not(target_arch = "wasm32"))]
use craft_atomic::{AtomicFs, NewFilePermissions, RealFs, RenameRetry, WriteOptions};
#[cfg(not(target_arch = "wasm32"))]
use craft_settings::paths::{self, Location, Portable, Probe};
#[cfg(not(target_arch = "wasm32"))]
use craft_settings::{Settings, recovery};
use serde_json::{Map, Value, json};

use craft_behavior::placement::Placement;

/// The file name beside `config.toml`.
pub const FILE_NAME: &str = "window.json";
/// The `schema_version` this code writes.
pub const SCHEMA_VERSION: u64 = 1;
/// The key of the app's first window.
pub const MAIN: &str = "main";

/// Why a store does not write.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadOnly {
    /// The file has a newer `schema_version` than this code knows.
    NewerSchema(u64),
    /// The file exists but could not be read (permissions, say); it is left alone.
    Unreadable,
}

/// A write [`Store::take_pending`] prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// The file to write.
    pub path: PathBuf,
    /// The file's new contents.
    pub bytes: Vec<u8>,
    /// Pass to [`Store::mark_saved`] after the write succeeded.
    pub generation: u64,
}

#[cfg(not(target_arch = "wasm32"))]
/// Writes `pending` atomically and privately, creating the folder. Needs no access to the store.
/// A file that is in place counts as written. When only its folder could not be flushed, the log says so.
pub fn write_pending(pending: &Pending) -> io::Result<()> {
    write_pending_with(&RealFs, pending)
}

#[cfg(not(target_arch = "wasm32"))]
fn write_pending_with(fs: &dyn AtomicFs, pending: &Pending) -> io::Result<()> {
    if let Some(dir) = pending.path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let options = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private);
    match options.atomic_write_custom(fs, RenameRetry::platform(), &pending.path, &pending.bytes) {
        Err(e) if craft_atomic::written_but_not_flushed(&e) => {
            log::warn!("{e}");
            Ok(())
        }
        written => written,
    }
}

/// The saved placements of an app's windows.
#[derive(Debug)]
pub struct Store {
    path: Option<PathBuf>,
    /// Entries stay raw so one that fails to parse is neither lost nor fatal to the others.
    windows: BTreeMap<String, Value>,
    /// Top-level keys other than `schema_version` and `windows`.
    extra: Map<String, Value>,
    read_only: Option<ReadOnly>,
    /// Counts changes; the store is dirty while it is ahead of `saved`.
    generation: u64,
    saved: u64,
    moved_aside: Option<PathBuf>,
}

impl Store {
    #[cfg(not(target_arch = "wasm32"))]
    /// The store for `app_id` in the folder `craft_settings` picks for a `config.toml` that uses
    /// the suite's defaults: a platform folder named `app_id` and the default portable marker and
    /// folder. An app whose `Settings` type sets its own `FOLDER_NAME`, `PORTABLE_MARKERS` or
    /// `PORTABLE_DIR` opens the store with [`for_settings`](Self::for_settings) instead. In an
    /// isolated or in-memory configuration (`<APP>_CONFIG_DIR` empty) nothing is read or written.
    pub fn open(app_id: &str) -> Self {
        Self::open_with(app_id, &Portable::DEFAULT, &Location::Auto, &Probe::default())
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// [`open`](Self::open) with the app's own portable names, location override and probe. The
    /// platform folder is still named `app_id`; [`for_settings_with`](Self::for_settings_with)
    /// also takes the app's `FOLDER_NAME`.
    pub fn open_with(app_id: &str, portable: &Portable, location: &Location, probe: &Probe) -> Self {
        Self::resolved(paths::resolve(app_id, portable, location, probe))
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// The store in the folder that `craft_settings::SettingsStore<T>` opens with `Location::Auto`
    /// and the default probe: `T`'s `APP_ID`, `FOLDER_NAME`, `PORTABLE_MARKERS` and `PORTABLE_DIR`
    /// choose it, so `window.json` sits beside `config.toml` in portable mode and in the platform
    /// folder. An app that opens its settings with another location or probe passes the same ones
    /// to [`for_settings_with`](Self::for_settings_with).
    pub fn for_settings<T: Settings>() -> Self {
        Self::for_settings_with::<T>(&Location::Auto, &Probe::default())
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// [`for_settings`](Self::for_settings) with the location override and probe the app passes
    /// in its `craft_settings::OpenOptions`.
    pub fn for_settings_with<T: Settings>(location: &Location, probe: &Probe) -> Self {
        let portable = Portable { markers: T::PORTABLE_MARKERS, dir: T::PORTABLE_DIR };
        Self::resolved(paths::resolve_named(T::APP_ID, T::FOLDER_NAME, &portable, location, probe))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn resolved(resolved: paths::Resolved) -> Self {
        match resolved.dir {
            Some(dir) => Self::at(&dir.join(FILE_NAME)),
            None => Self::in_memory(),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// A store backed by the file at `path`. A missing file is an empty store.
    pub fn at(path: &Path) -> Self {
        let mut store = Self { path: Some(path.to_path_buf()), ..Self::in_memory() };
        store.load();
        store
    }

    /// A store that reads and writes nothing: tests, agents, the web.
    pub fn in_memory() -> Self {
        Self { path: None, windows: BTreeMap::new(), extra: Map::new(), read_only: None, generation: 0, saved: 0, moved_aside: None }
    }

    /// The file this store writes, if it has one.
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Where a damaged file was moved to while opening, if one was.
    pub fn moved_aside(&self) -> Option<&Path> {
        self.moved_aside.as_deref()
    }

    /// Why [`save`](Self::save) writes nothing, if so.
    pub fn read_only(&self) -> Option<&ReadOnly> {
        self.read_only.as_ref()
    }

    /// The placement saved under `key`; `None` when absent or not a placement.
    pub fn get(&self, key: &str) -> Option<Placement> {
        serde_json::from_value(self.windows.get(key)?.clone()).ok()
    }

    /// Replaces the placement under `key`. Fields of the old entry that this version does not know
    /// stay. A placement with a non-finite size is ignored. Nothing is written until
    /// [`save`](Self::save) or [`take_pending`](Self::take_pending).
    pub fn set(&mut self, key: &str, placement: &Placement) {
        let Some(placement) = placement.repaired() else { return };
        let Ok(Value::Object(new)) = serde_json::to_value(&placement) else { return };
        let merged = match self.windows.get(key) {
            Some(Value::Object(old)) => {
                let mut m = old.clone();
                m.extend(new);
                m
            }
            _ => new,
        };
        let merged = Value::Object(merged);
        if self.windows.get(key) != Some(&merged) {
            self.windows.insert(key.to_owned(), merged);
            self.generation += 1;
        }
    }

    /// Forgets `key`.
    pub fn remove(&mut self, key: &str) {
        if self.windows.remove(key).is_some() {
            self.generation += 1;
        }
    }

    /// The keys with an entry, in order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.windows.keys().map(String::as_str)
    }

    /// Counts the changes made to the store; a different value means a different content to write.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Whether something changed since the last successful write.
    pub fn is_dirty(&self) -> bool {
        self.generation != self.saved
    }

    /// The write that would bring the file up to date, or `None` when there is nothing to write
    /// (in memory, read-only, or unchanged). Write it with [`write_pending`], without holding any
    /// lock on the store, then report success with [`mark_saved`](Self::mark_saved).
    pub fn take_pending(&self) -> Option<Pending> {
        let path = self.path.clone().filter(|_| self.read_only.is_none() && self.is_dirty())?;
        let mut doc = self.extra.clone();
        doc.insert("schema_version".into(), json!(SCHEMA_VERSION));
        doc.insert("windows".into(), Value::Object(self.windows.clone().into_iter().collect()));
        let mut bytes = serde_json::to_vec_pretty(&Value::Object(doc)).ok()?;
        bytes.push(b'\n');
        Some(Pending { path, bytes, generation: self.generation })
    }

    /// Records that [`Pending::generation`] reached the disk. The store stays dirty if it changed
    /// again meanwhile, and after a failed write (do not call this then), so the next
    /// [`take_pending`](Self::take_pending) retries.
    pub fn mark_saved(&mut self, generation: u64) {
        self.saved = self.saved.max(generation.min(self.generation));
    }

    /// [`take_pending`](Self::take_pending), [`write_pending`] and [`mark_saved`](Self::mark_saved)
    /// in one call. `Ok(true)` when written; `Ok(false)` when there was nothing to write.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn save(&mut self) -> io::Result<bool> {
        let Some(pending) = self.take_pending() else { return Ok(false) };
        write_pending(&pending)?;
        self.mark_saved(pending.generation);
        Ok(true)
    }

    /// On the web there is no file: nothing is written.
    #[cfg(target_arch = "wasm32")]
    pub fn save(&mut self) -> io::Result<bool> {
        Ok(false)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load(&mut self) {
        let Some(path) = self.path.clone() else { return };
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return,
            // Invalid UTF-8 is damage; anything else may be transient, so leave the file be.
            Err(e) if e.kind() == io::ErrorKind::InvalidData => return self.start_over(&path),
            Err(_) => {
                self.read_only = Some(ReadOnly::Unreadable);
                return;
            }
        };
        let Some(mut doc) = serde_json::from_str::<Value>(&text).ok().and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        }) else {
            return self.start_over(&path);
        };
        let Some(version) = doc.remove("schema_version").and_then(|v| v.as_u64()) else {
            return self.start_over(&path);
        };
        // A newer file is never judged by this version's shape rules, so never moved aside.
        if version > SCHEMA_VERSION {
            self.read_only = Some(ReadOnly::NewerSchema(version));
            if let Some(Value::Object(m)) = doc.remove("windows") {
                self.windows = m.into_iter().collect();
            }
            self.extra = doc;
            return;
        }
        let Some(Value::Object(windows)) = doc.remove("windows") else {
            return self.start_over(&path);
        };
        self.windows = windows.into_iter().collect();
        self.extra = doc;
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn start_over(&mut self, path: &Path) {
        match recovery::move_aside(path) {
            Ok(to) => self.moved_aside = Some(to),
            // Cannot rename it away: do not overwrite what we could not set aside.
            Err(_) => self.read_only = Some(ReadOnly::Unreadable),
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use craft_behavior::placement::{Defaults, place};
    use craft_behavior::{Monitor, MonitorKey};

    fn sample(x: i32) -> Placement {
        let m = Monitor::new(MonitorKey::new("DP-1", [1920, 1080]), [0, 0], [1920, 1080], 1.0);
        let mut p = place(None, &[m], Some(0), &Defaults::new([800.0, 600.0], [300.0, 200.0]));
        p.position_px = Some([x, 10]);
        p
    }

    fn siblings(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        names
    }

    /// Settings with their own platform folder name and portable names.
    #[derive(serde::Serialize, serde::Deserialize, Default, Clone, PartialEq)]
    struct OwnNames;

    impl Settings for OwnNames {
        const APP_ID: &'static str = "ownnames";
        const FOLDER_NAME: &'static str = "OwnNames";
        const SCHEMA_VERSION: u32 = 1;
        const PORTABLE_MARKERS: &'static [&'static str] = &["ownnames.portable"];
        const PORTABLE_DIR: &'static str = "OwnNamesData";
    }

    fn probe(root: &Path, config_dir_env: Option<&str>) -> Probe {
        let config_dir_env = config_dir_env.map(str::to_owned);
        Probe {
            env: Box::new(move |name| config_dir_env.clone().filter(|_| name == "OWNNAMES_CONFIG_DIR").map(Into::into)),
            exe_dir: Some(root.join("exe")),
            platform_config_dir: Some(root.join("platform")),
        }
    }

    /// The folder `SettingsStore<OwnNames>` opens with the same location and probe.
    fn settings_dir(root: &Path, location: &Location, config_dir_env: Option<&str>) -> Option<PathBuf> {
        let options = craft_settings::OpenOptions::<OwnNames>::new(location.clone()).probe(probe(root, config_dir_env));
        craft_settings::SettingsStore::open_with(options).1.dir
    }

    fn window_store(root: &Path, location: &Location, config_dir_env: Option<&str>) -> Store {
        Store::for_settings_with::<OwnNames>(location, &probe(root, config_dir_env))
    }

    #[test]
    fn for_settings_writes_beside_config_toml_in_a_portable_folder_with_its_own_names() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("exe")).unwrap();
        std::fs::write(root.path().join("exe").join("ownnames.portable"), "").unwrap();
        let settings = settings_dir(root.path(), &Location::Auto, None).unwrap();
        assert!(settings.starts_with(root.path().join("exe")), "the settings are portable: {settings:?}");

        let mut store = window_store(root.path(), &Location::Auto, None);
        assert_eq!(store.path().and_then(Path::parent), Some(settings.as_path()));
        store.set(MAIN, &sample(3));
        assert!(store.save().unwrap());
        assert_eq!(Store::at(&settings.join(FILE_NAME)).get(MAIN), Some(sample(3)));
        assert!(!root.path().join("platform").exists(), "nothing is written outside the portable folder");
    }

    #[test]
    fn for_settings_uses_the_settings_folder_name_on_the_platform() {
        let root = tempfile::tempdir().unwrap();
        let settings = settings_dir(root.path(), &Location::Auto, None).unwrap();
        assert!(settings.starts_with(root.path().join("platform")), "no portable marker: {settings:?}");
        let store = window_store(root.path(), &Location::Auto, None);
        assert_eq!(store.path().and_then(Path::parent), Some(settings.as_path()));
    }

    #[test]
    fn for_settings_follows_the_location_and_the_config_dir_variable() {
        let root = tempfile::tempdir().unwrap();
        let chosen = Location::Dir(root.path().join("chosen"));
        let settings = settings_dir(root.path(), &chosen, None).unwrap();
        assert_eq!(window_store(root.path(), &chosen, None).path().and_then(Path::parent), Some(settings.as_path()));

        let from_env = root.path().join("from-env");
        let env = from_env.to_str().unwrap();
        assert_eq!(settings_dir(root.path(), &Location::Auto, Some(env)), Some(from_env.clone()));
        assert_eq!(window_store(root.path(), &Location::Auto, Some(env)).path().and_then(Path::parent), Some(from_env.as_path()));

        assert_eq!(settings_dir(root.path(), &Location::Memory, None), None);
        assert_eq!(window_store(root.path(), &Location::Memory, None).path(), None);
    }

    #[test]
    fn for_settings_reads_and_writes_nothing_when_the_settings_are_isolated() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(settings_dir(root.path(), &Location::Auto, Some("")), None);
        let mut store = window_store(root.path(), &Location::Auto, Some(""));
        assert_eq!(store.path(), None);
        store.set(MAIN, &sample(4));
        assert!(!store.save().unwrap());
    }

    #[test]
    fn corrupt_file_is_moved_aside_and_the_store_starts_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        std::fs::write(&path, "{ not json").unwrap();
        let mut s = Store::at(&path);
        assert!(s.get(MAIN).is_none() && s.read_only().is_none());
        let aside = s.moved_aside().unwrap().to_path_buf();
        assert_eq!(std::fs::read_to_string(aside).unwrap(), "{ not json");
        assert!(!path.exists());
        s.set(MAIN, &sample(1));
        s.save().unwrap();
        assert!(Store::at(&path).get(MAIN).is_some());
        assert_eq!(siblings(dir.path()).len(), 2);
    }

    #[test]
    fn newer_schema_is_read_but_never_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut doc = json!({ "schema_version": 2, "windows": {}, "future": [1] });
        doc["windows"][MAIN] = serde_json::to_value(sample(7)).unwrap();
        let text = serde_json::to_string(&doc).unwrap();
        std::fs::write(&path, &text).unwrap();
        let mut s = Store::at(&path);
        assert_eq!(s.read_only(), Some(&ReadOnly::NewerSchema(2)));
        assert_eq!(s.get(MAIN), Some(sample(7)));
        s.set(MAIN, &sample(8));
        assert!(!s.save().unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        assert_eq!(siblings(dir.path()), [FILE_NAME]);
    }

    #[test]
    fn unknown_keys_survive_a_write() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut doc = json!({ "schema_version": 1, "note": {"a": 1}, "windows": { "odd": {"unexpected": true} } });
        doc["windows"][MAIN] = serde_json::to_value(sample(1)).unwrap();
        std::fs::write(&path, doc.to_string()).unwrap();
        let mut s = Store::at(&path);
        assert!(s.get("odd").is_none());
        s.set(MAIN, &sample(2));
        s.save().unwrap();
        let v: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(v["note"], json!({"a": 1}));
        assert_eq!(v["windows"]["odd"], json!({"unexpected": true}));
        assert_eq!(Store::at(&path).get(MAIN), Some(sample(2)));
    }

    /// The real file system with every folder flush failing.
    struct NoDirSync;

    impl AtomicFs for NoDirSync {
        fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> io::Result<std::fs::File> {
            RealFs.create_new(path, permissions)
        }
        fn sync(&self, file: &std::fs::File) -> io::Result<()> {
            RealFs.sync(file)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            RealFs.rename(from, to)
        }
        fn hard_link(&self, from: &Path, to: &Path) -> io::Result<()> {
            RealFs.hard_link(from, to)
        }
        fn remove(&self, path: &Path) -> io::Result<()> {
            RealFs.remove(path)
        }
        fn sync_dir(&self, _: &Path) -> io::Result<()> {
            Err(io::Error::other("folder flush failed"))
        }
        fn set_permissions(&self, file: &std::fs::File, perms: std::fs::Permissions) -> io::Result<()> {
            RealFs.set_permissions(file, perms)
        }
        #[cfg(unix)]
        fn set_group(&self, file: &std::fs::File, gid: u32) -> io::Result<()> {
            RealFs.set_group(file, gid)
        }
    }

    #[test]
    fn placements_in_a_folder_that_cannot_be_flushed_are_saved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(FILE_NAME);
        let mut s = Store::at(&path);
        s.set(MAIN, &sample(3));
        write_pending_with(&NoDirSync, &s.take_pending().unwrap()).unwrap();
        assert_eq!(Store::at(&path).get(MAIN), Some(sample(3)));
    }
}
