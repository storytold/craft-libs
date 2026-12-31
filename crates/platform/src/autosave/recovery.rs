//! Where recovery copies go and the folder of copies: sidecars, orphans and removal.

#[cfg(not(target_arch = "wasm32"))]
use craft_atomic::{AtomicFs, NewFilePermissions, RealFs, RenameRetry, WriteOptions, written_but_not_flushed};
use serde::{Deserialize, Serialize};
#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Duration;
use std::time::SystemTime;

#[cfg(not(target_arch = "wasm32"))]
use super::migrate;

/// The recovery folder's name.
pub const RECOVERY_DIR: &str = "Recovery";

/// How the app's settings folder was chosen, which decides where recovery copies go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsMode {
    /// The platform's own folders.
    Platform,
    /// Portable mode or an override folder: everything stays in the settings folder.
    SelfContained,
}

/// The recovery folder. In [`SettingsMode::Platform`]: `%LOCALAPPDATA%\<Folder>\Recovery` on
/// Windows; `$XDG_STATE_HOME/<app_id>/Recovery` on Linux and the BSDs (an absolute
/// `XDG_STATE_HOME` only, else `$HOME/.local/state`); `<config>/Recovery` on macOS. Otherwise, or
/// when those variables are missing, `<config>/Recovery`. `folder` is the Windows folder name
/// ("Photocraft"), `app_id` the XDG one ("photocraft"); `env` reads the environment.
// pc: apps/photocraft/src/app_dirs.rs:94 resolve_recovery
pub fn recovery_dir(
    folder: &str,
    app_id: &str,
    config_dir: Option<&Path>,
    mode: SettingsMode,
    env: impl Fn(&str) -> Option<OsString>,
) -> Option<PathBuf> {
    if mode == SettingsMode::Platform {
        if cfg!(windows) {
            if let Some(local) = env("LOCALAPPDATA").filter(|l| !l.is_empty()) {
                return Some(PathBuf::from(local).join(folder).join(RECOVERY_DIR));
            }
        } else if !cfg!(target_os = "macos") {
            let state = env("XDG_STATE_HOME")
                .map(PathBuf::from)
                .filter(|s| s.is_absolute())
                .or_else(|| env("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".local").join("state")));
            if let Some(state) = state {
                return Some(state.join(app_id).join(RECOVERY_DIR));
            }
        }
    }
    config_dir.map(|d| d.join(RECOVERY_DIR))
}

/// Moves copies from an older recovery folder (`legacy`) into `dir`, so a crash just before an
/// update is still offered. Returns the folder this process uses: `legacy` only when `dir`
/// doesn't exist and nothing can be moving (the move failed, or its lock can't be made). Two
/// launches at once are kept apart by `recovery-migration.lock` beside `dir`, waiting at most 5 s;
/// with a link in place of that file, nothing moves and `dir` is returned. Entries move through
/// `.moving` and `.held` names, and an empty file in the way through a `.checked` name, so a half-done
/// move is finished by the next launch. What moves
/// becomes private, whatever access the older folder gave: the copies, their sidecars and, when it
/// moves as a whole, the folder. On macOS they also lose their access control list. On a Windows
/// volume that keeps no access lists, it stays ordinary.
/// On the same volume a symbolic link moves as a link, and the file it leads to keeps its access.
/// A file or folder that another program makes at a new or old name during the move stays. On a volume
/// without hard links, [`craft_atomic::rename_new`] first makes an empty file at the name, and its
/// documentation says what another program can lose there. An empty file at the name of a copy that a
/// move left unfinished is taken for that one and removed, unless it changed less than a minute ago:
/// then another program can be about to write to it. While it stays, that copy stays in `legacy` for a
/// later launch and the other copies move one by one. When another program wrote a newer copy at the
/// old name meanwhile, the one that was moving gets the key `<key>-1`, or the next free number, and no sidecar. So does
/// one that a later launch finds set aside beside a copy of its key with another extension, unless the sidecar is its own.
/// A copy also stays in `legacy` while `dir` has one of the same key with another extension, and nothing moves one by one
/// while the names in one of the folders can't be read. A copy left under a `.checked` name in `dir` is put back by a
/// later launch, also when `legacy` is gone by then.
// pc: apps/photocraft/src/app_dirs.rs:133 adopt_legacy_recovery, :138 adopt_legacy_recovery_waiting (MIGRATION_LOCK :115, MIGRATION_WAIT :118)
#[cfg(not(target_arch = "wasm32"))]
pub fn adopt_legacy_recovery(legacy: &Path, dir: &Path) -> PathBuf {
    migrate::adopt_waiting(legacy, dir, migrate::WAIT)
}

/// What the sidecar records about a copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct RecoveryMeta {
    /// The document's name ("poster.psd", "Untitled-2").
    pub name: String,
    /// The file it was opened from or last saved to.
    pub original: Option<PathBuf>,
    /// The copy's extension, without the dot ("pcraft").
    pub extension: String,
    /// The edit revision the copy holds.
    pub revision: u64,
    /// The recovered copy needs a password to open. Old sidecars read as `false`.
    #[serde(default)]
    pub protected: bool,
}

/// A copy an earlier run left.
#[derive(Clone, Debug, PartialEq)]
pub struct RecoveryEntry {
    /// The file stem shared by the copy and its sidecar.
    pub key: String,
    /// What the sidecar says about the copy.
    pub meta: RecoveryMeta,
    /// When the copy was written (the sidecar's modification time).
    pub saved: SystemTime,
    /// The copy's path.
    pub path: PathBuf,
}

/// The recovery folder of one app run, after PhotoCraft's and PdfCraft's stores.
///
/// Each copy is `<key>.<extension>` plus `<key>.json`, both written atomically, the copy first.
/// A new document's key is `doc-<session>-<id>`, `<session>` unique to this run (ids restart
/// every launch); a recovered document [adopts](Self::adopt) the key it was loaded from, so its
/// autosaves replace that copy. Nothing is deleted because it was recovered: a second crash
/// before the next autosave loses nothing. Keys are sanitized ([`sanitize_key`]).
///
/// Every method takes `&self`, so the app keeps one store in an `Arc` and shares it with its
/// autosave jobs. New folders and copies are private, also a copy that replaces one that others could
/// read, and an existing folder keeps its permissions. On a Windows volume that keeps no access lists, new folders and copies are ordinary.
/// [`open`](Self::open) takes an exclusive `instance-<session>-<pid>-<n>.lock`, so
/// [`leftovers`](Self::leftovers) offers only copies whose run has ended.
#[cfg(not(target_arch = "wasm32"))]
pub struct RecoveryStore {
    dir: PathBuf,
    session: String,
    adopted: std::sync::Mutex<HashMap<u64, String>>,
    /// The name of this run's `instance-<session>-<pid>-<n>.lock`, recorded in every sidecar it writes.
    instance: String,
    lock: std::fs::File,
}

// The app shares one store with its autosave jobs (`Arc<RecoveryStore>`).
#[cfg(not(target_arch = "wasm32"))]
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<RecoveryStore>();
};

#[cfg(not(target_arch = "wasm32"))]
impl RecoveryStore {
    // pc: crates/format/src/autosave.rs:348 RecoveryStore::new; pdfcraft: crates/ui-egui/src/persist/recovery.rs:103 claim
    /// Opens the store in `dir`, creating the folder with private permissions, and locks an
    /// instance file in it that marks this run as alive. Removes orphaned temporary files that
    /// are older than the store's age limit.
    pub fn open(dir: impl Into<PathBuf>) -> std::io::Result<Self> {
        let dir = dir.into();
        create_private_dir(&dir)?;
        let InstanceLock { session, instance, lock } = lock_instance(&dir, |_| {})?;
        sweep_temp_files(&dir, ORPHAN_AGE);
        Ok(Self { dir, session, adopted: std::sync::Mutex::new(HashMap::new()), instance, lock })
    }

    /// The recovery folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The key document `id` autosaves under.
    // pc: crates/format/src/autosave.rs:380 (doc-<session>-<id>)
    pub fn key(&self, id: u64) -> String {
        let adopted = self.adopted.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        adopted.get(&id).cloned().unwrap_or_else(|| format!("doc-{}-{id}", self.session))
    }

    /// Writes a copy of document `id`; call from a job. Makes the folder again if it was removed
    /// since the store opened. A copy that is in place counts as written when only the flush of the folder failed: the
    /// log then warns that it may not survive a power loss. [`write_reported`](Self::write_reported) returns that instead.
    pub fn write(&self, id: u64, meta: &RecoveryMeta, bytes: &[u8]) -> std::io::Result<()> {
        self.write_logged(&RealFs, id, meta, bytes)
    }

    /// [`write`](Self::write) through `fs`.
    fn write_logged(&self, fs: &dyn AtomicFs, id: u64, meta: &RecoveryMeta, bytes: &[u8]) -> std::io::Result<()> {
        if let Some(unflushed) = self.write_with(fs, id, meta, bytes)? {
            // Not the error itself: its message has the path, and a home folder is named after its user.
            let why = unflushed.get_ref().and_then(|error| error.source()).map_or_else(|| unflushed.kind().to_string(), ToString::to_string);
            log::warn!("a recovery copy was written, but its folder could not be flushed, so it may not survive a power loss ({why})");
        }
        Ok(())
    }

    /// [`write`](Self::write) for a caller that tells its user when a copy may not survive a power loss, and logs nothing.
    /// `Ok(None)` is a copy that is written with its sidecar and no flush failed. A file system that can't flush folders
    /// at all counts as no failure, as in [`craft_atomic::atomic_write`]. `Ok(Some(error))` is a copy that is written
    /// with its sidecar too, so a later run's [`leftovers`](Self::leftovers) offers it, but whose folder could not be
    /// flushed. `error` is the first such failure, and its message has the path of the file.
    pub fn write_reported(&self, id: u64, meta: &RecoveryMeta, bytes: &[u8]) -> std::io::Result<Option<std::io::Error>> {
        self.write_with(&RealFs, id, meta, bytes)
    }

    /// [`write_reported`](Self::write_reported) through `fs`.
    // pdfcraft: crates/ui-egui/src/persist/recovery.rs:215 (create_dir before the write)
    fn write_with(&self, fs: &dyn AtomicFs, id: u64, meta: &RecoveryMeta, bytes: &[u8]) -> std::io::Result<Option<std::io::Error>> {
        create_private_dir(&self.dir)?;
        let key = self.key(id);
        let mut meta = meta.clone();
        meta.extension = sanitize_extension(&meta.extension);
        let copy = self.dir.join(format!("{key}.{}", meta.extension));
        // An adopted copy can come from a folder where others could read it.
        let private = WriteOptions::default().with_new_file_permissions(NewFilePermissions::Private).with_private_replacement(true);
        let write = |path: &Path, bytes: &[u8]| match private.atomic_write_custom(fs, RenameRetry::platform(), path, bytes) {
            Err(e) if written_but_not_flushed(&e) => Ok(Some(e)),
            written => written.map(|()| None),
        };
        let unflushed = write(&copy, bytes)?;
        let sidecar = Sidecar { meta, instance: Some(self.instance.clone()) };
        let json = serde_json::to_vec(&sidecar).map_err(std::io::Error::other)?;
        let sidecar_unflushed = write(&self.dir.join(format!("{key}.json")), &json)?;
        Ok(unflushed.or(sidecar_unflushed))
    }

    /// Removes document `id`'s copy (saved or closed). After an error the document keeps the copy it adopted, so
    /// another call removes it.
    // pc: crates/format/src/autosave.rs:411 discard
    pub fn discard(&self, id: u64) -> std::io::Result<()> {
        remove_key(&self.dir, &self.key(id))?;
        self.adopted.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&id);
        Ok(())
    }

    /// Copies of runs that are gone, newest first; a copy without a readable sidecar is listed
    /// under its key with what the file system knows, unless it is empty. A folder, a FIFO or another thing with the name
    /// of a copy is not listed, so every path is one that a program can read to its end.
    // pc: crates/format/src/autosave.rs:361 recover
    pub fn leftovers(&self) -> Vec<RecoveryEntry> {
        let Ok(read) = std::fs::read_dir(&self.dir) else { return Vec::new() };
        // Per key: the copies and whether a sidecar exists.
        let mut keys: HashMap<String, Vec<(String, PathBuf)>> = HashMap::new();
        for e in read.flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            let Some((stem, ext)) = name.split_once('.') else { continue };
            if stem.is_empty() || ext == "lock" || sanitize_key(stem) != stem || migrate::is_no_file(&e.path()) {
                continue;
            }
            keys.entry(stem.to_owned()).or_default().push((ext.to_owned(), e.path()));
        }
        let mut out = Vec::new();
        for (key, files) in keys {
            let sidecar = files.iter().find(|(ext, _)| ext == "json").map(|(_, p)| p);
            let copies: Vec<&(String, PathBuf)> = files.iter().filter(|(ext, _)| ext != "json").collect();
            let parsed = sidecar.and_then(|p| read_sidecar(p));
            if let Some((side, _)) = &parsed
                && side.instance.as_deref().is_some_and(|i| i == self.instance || self.held_by_another(i))
            {
                continue;
            }
            let entry = match parsed {
                Some((side, saved)) => {
                    let wanted = format!("{key}.{}", side.meta.extension);
                    let path = copies
                        .iter()
                        .map(|(_, p)| p)
                        .find(|p| p.file_name().is_some_and(|n| *n == *wanted))
                        .or_else(|| copies.first().map(|(_, p)| p));
                    path.map(|path| RecoveryEntry { key, meta: side.meta, saved, path: path.clone() })
                }
                // No sidecar: the copy may be a first write in progress. It is a leftover only
                // when it is not this run's and no other instance is alive to be writing it.
                None if self.owns_key(&key) || self.other_instance_alive() => None,
                // An empty file is no copy: `write` and `adopt_legacy_recovery` can leave one only when they are cut short.
                None => copies.iter().find(|(_, path)| !migrate::is_empty_file(path)).map(|(ext, path)| {
                    let saved = std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                    let meta = RecoveryMeta { name: key.clone(), original: None, extension: ext.clone(), revision: 0, protected: false };
                    RecoveryEntry { key: key.clone(), meta, saved, path: path.clone() }
                }),
            };
            out.extend(entry);
        }
        out.sort_by(|a, b| b.saved.cmp(&a.saved).then_with(|| a.key.cmp(&b.key)));
        out
    }

    /// Whether `key` is one this run writes: a new document's or an adopted one.
    fn owns_key(&self, key: &str) -> bool {
        let adopted = self.adopted.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        key.starts_with(&format!("doc-{}-", self.session)) || adopted.values().any(|k| k == key)
    }

    /// Whether another run holds its instance lock in this folder.
    fn other_instance_alive(&self) -> bool {
        let Ok(read) = std::fs::read_dir(&self.dir) else { return false };
        let names: Vec<String> = read.flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
        names.iter().any(|n| n.starts_with("instance-") && n.ends_with(".lock") && *n != self.instance && self.held_by_another(n))
    }

    /// Whether `instance` (a name read from an untrusted sidecar) is the lock of another run that
    /// is still alive. A lock nobody holds is a crash's leftover and is removed.
    fn held_by_another(&self, instance: &str) -> bool {
        let plain = instance.starts_with("instance-")
            && instance.ends_with(".lock")
            && instance.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
            && !instance.contains("..");
        if !plain {
            return false;
        }
        let path = self.dir.join(instance);
        // Opened only to write, as `open` does: a run can hold a lock file that can't be read.
        let Ok(file) = craft_atomic::open_existing_lock_file(std::fs::OpenOptions::new().write(true), &path) else { return false };
        match file.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => true,
            Ok(()) => {
                // Removed while the lock is held, so a run that starts sees after its own lock that the file is gone.
                if craft_atomic::is_named_by(&path, &file) {
                    let _ = std::fs::remove_file(&path);
                }
                let _ = file.unlock();
                false
            }
            // No file locks on this file system: offered, as if the run were gone.
            Err(std::fs::TryLockError::Error(_)) => false,
        }
    }

    /// Document `id` was recovered from `entry`: its autosaves go to `entry.key` from now on.
    // pc: crates/format/src/autosave.rs:367 adopt
    pub fn adopt(&self, id: u64, entry: &RecoveryEntry) {
        let key = sanitize_key(&entry.key);
        self.adopted.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id, key);
    }

    /// Deletes a leftover the user discarded.
    pub fn remove(&self, entry: &RecoveryEntry) -> std::io::Result<()> {
        if sanitize_key(&entry.key) != entry.key {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "recovery key contains path components"));
        }
        remove_key(&self.dir, &entry.key)
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for RecoveryStore {
    fn drop(&mut self) {
        let _ = self.lock.unlock();
        let _ = std::fs::remove_file(self.dir.join(&self.instance));
    }
}

/// The lock that marks a run as alive.
#[cfg(not(target_arch = "wasm32"))]
struct InstanceLock {
    session: String,
    /// The lock file's name.
    instance: String,
    lock: std::fs::File,
}

/// How many names [`lock_instance`] tries.
#[cfg(not(target_arch = "wasm32"))]
const INSTANCE_TRIES: u32 = 16;

/// Creates and locks an instance file in `dir`. Another run that lists leftovers can take the lock of a file that is
/// not locked yet, and removes the file then. So the lock counts only while the name still leads to the locked file,
/// and each further try takes a new name. `opened` runs with the path after each open.
#[cfg(not(target_arch = "wasm32"))]
fn lock_instance(dir: &Path, mut opened: impl FnMut(&Path)) -> std::io::Result<InstanceLock> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static STORES: AtomicU64 = AtomicU64::new(0);
    let pid = std::process::id();
    for _ in 0..INSTANCE_TRIES {
        let n = STORES.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let session = format!("{nanos:x}_{pid:x}_{n:x}");
        // The session string is in the name: a PID namespace can hand a new run its crashed
        // predecessor's PID and counter.
        let instance = format!("instance-{nanos:x}-{pid:x}-{n:x}.lock");
        let path = dir.join(&instance);
        let lock = craft_atomic::open_lock_file(&path)?;
        opened(&path);
        match lock.try_lock() {
            Ok(()) if craft_atomic::is_named_by(&path, &lock) => return Ok(InstanceLock { session, instance, lock }),
            // The run that looked at the file removes it.
            Ok(()) | Err(std::fs::TryLockError::WouldBlock) => {}
            Err(std::fs::TryLockError::Error(e)) => {
                let _ = std::fs::remove_file(&path);
                return Err(e);
            }
        }
    }
    Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "the instance lock is held"))
}

/// The sidecar on disk: [`RecoveryMeta`] plus the lock name of the run that wrote it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Serialize, Deserialize)]
pub(super) struct Sidecar {
    #[serde(flatten)]
    pub(super) meta: RecoveryMeta,
    #[serde(default)]
    instance: Option<String>,
}

/// A sidecar larger than this is not read.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) const MAX_SIDECAR: u64 = 1 << 20;

/// How long a temp file of an interrupted write must have been left before it is removed, far
/// longer than any write, so another run's write in progress is never touched.
#[cfg(not(target_arch = "wasm32"))]
pub(super) const ORPHAN_AGE: Duration = Duration::from_secs(24 * 60 * 60);

/// The parsed sidecar with its modification time, if it is a plain readable file.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn read_sidecar(path: &Path) -> Option<(Sidecar, SystemTime)> {
    let meta = std::fs::symlink_metadata(path).ok().filter(|m| m.is_file() && m.len() <= MAX_SIDECAR)?;
    let side: Sidecar = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    Some((side, meta.modified().ok()?))
}

/// An extension safe in a file name: ASCII letters and digits; empty becomes `bin`.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn sanitize_extension(ext: &str) -> String {
    let s: String = ext.chars().filter(char::is_ascii_alphanumeric).collect();
    if s.is_empty() { "bin".into() } else { s }
}

/// Removes every file of `key` (copy, sidecar, whatever extension the copy had).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn remove_key(dir: &Path, key: &str) -> std::io::Result<()> {
    let mut result = Ok(());
    for e in std::fs::read_dir(dir)?.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.split_once('.').is_some_and(|(stem, ext)| stem == key && ext != "lock")
            && let Err(err) = std::fs::remove_file(e.path())
            && err.kind() != std::io::ErrorKind::NotFound
        {
            result = Err(err);
        }
    }
    result
}

/// Creates `dir`, and the folders above it that are missing, readable by its owner only (0o700 on Unix, without an
/// inherited access control list on macOS; on Windows an access list of the user and SYSTEM only, where the volume keeps
/// access lists).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        crate::owner_only::create_private_dir_all_where_kept(dir)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut builder = std::fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir)
    }
}

/// Creates the folder `dir`, which must not exist yet, readable by its owner only, as [`create_private_dir`] does.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn create_new_private_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        crate::owner_only::create_private_dir_where_kept(dir)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(dir)
    }
}

/// Removes temp files of an interrupted atomic write that were last touched `min_age` ago.
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn sweep_temp_files(dir: &Path, min_age: Duration) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for e in read.flatten() {
        let is_temp = e.file_name().to_str().is_some_and(|n| n.starts_with('.') && n.ends_with(".craft_tmp"));
        let old = e
            .metadata()
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age >= min_age);
        if is_temp && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// A key safe as a file stem: ASCII letters, digits, `-` and `_` stay, everything else becomes
/// `_`; an empty key becomes `untitled`.
// pc: crates/format/src/autosave.rs:67 sanitize
pub fn sanitize_key(key: &str) -> String {
    let s: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if s.is_empty() { "untitled".into() } else { s }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests fail by panicking")]

    use super::*;

    fn scratch(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("craft-recovery-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    /// The real file system, where the folder flushes counted in `failing` fail; the first is number 1.
    struct FailingFlush {
        failing: std::ops::RangeInclusive<usize>,
        flushes: std::cell::Cell<usize>,
    }

    impl AtomicFs for FailingFlush {
        fn create_new(&self, path: &Path, permissions: NewFilePermissions) -> std::io::Result<std::fs::File> {
            RealFs.create_new(path, permissions)
        }
        fn sync(&self, file: &std::fs::File) -> std::io::Result<()> {
            RealFs.sync(file)
        }
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            RealFs.rename(from, to)
        }
        fn hard_link(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            RealFs.hard_link(from, to)
        }
        fn remove(&self, path: &Path) -> std::io::Result<()> {
            RealFs.remove(path)
        }
        fn sync_dir(&self, _: &Path) -> std::io::Result<()> {
            let flush = self.flushes.get() + 1;
            self.flushes.set(flush);
            if self.failing.contains(&flush) { Err(std::io::Error::other(format!("flush {flush} failed"))) } else { Ok(()) }
        }
        fn set_permissions(&self, file: &std::fs::File, perms: std::fs::Permissions) -> std::io::Result<()> {
            RealFs.set_permissions(file, perms)
        }
        #[cfg(unix)]
        fn set_group(&self, file: &std::fs::File, gid: u32) -> std::io::Result<()> {
            RealFs.set_group(file, gid)
        }
    }

    // The copy and its sidecar are each flushed once.
    #[test]
    fn a_written_copy_whose_folder_flush_fails_is_reported() {
        let dir = scratch("unflushed");
        let store = RecoveryStore::open(&dir).unwrap();
        let meta = RecoveryMeta { name: "a.psd".into(), original: None, extension: "pcraft".into(), revision: 1, protected: false };
        let key = store.key(1);
        for (failing, reported) in [(1..=1, Some((1, "pcraft"))), (2..=2, Some((2, "json"))), (1..=2, Some((1, "pcraft"))), (3..=3, None)] {
            let fs = FailingFlush { failing: failing.clone(), flushes: std::cell::Cell::new(0) };
            let bytes = format!("{failing:?}");
            let unflushed = store.write_with(&fs, 1, &meta, bytes.as_bytes()).unwrap();
            assert_eq!(fs.flushes.get(), 2, "{failing:?}");
            assert_eq!(unflushed.is_some(), reported.is_some(), "{failing:?}: {unflushed:?}");
            if let (Some(error), Some((flush, extension))) = (unflushed, reported) {
                let error = error.into_inner().unwrap().downcast::<craft_atomic::NotFlushed>().unwrap();
                assert_eq!(error.path(), dir.join(format!("{key}.{extension}")), "{failing:?}");
                assert_eq!(std::error::Error::source(&*error).unwrap().to_string(), format!("flush {flush} failed"));
            }
            assert_eq!(std::fs::read(dir.join(format!("{key}.pcraft"))).unwrap(), bytes.as_bytes());
            assert_eq!(read_sidecar(&dir.join(format!("{key}.json"))).unwrap().0.meta, meta);
        }
        assert!(store.write_reported(1, &meta, b"work").unwrap().is_none());
        // `write` gives the caller no error and logs it, without the path of the folder.
        for (failing, logged) in [(2..=2, vec![true]), (3..=3, Vec::new())] {
            let fs = FailingFlush { failing, flushes: std::cell::Cell::new(0) };
            let (written, warnings) = craft_testkit::log::warnings(|| store.write_logged(&fs, 1, &meta, b"work")).unwrap();
            written.unwrap();
            let folder = dir.display().to_string();
            let about: Vec<bool> = warnings.iter().map(|warning| warning.contains("(flush 2 failed)") && !warning.contains(&folder)).collect();
            assert_eq!(about, logged, "{warnings:?}");
        }
        drop(store);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // Another run lists leftovers between the creation of a starting run's lock file and its lock.
    #[test]
    fn a_run_whose_new_lock_file_was_removed_takes_another() {
        let dir = scratch("removed");
        let other = RecoveryStore::open(&dir).unwrap();
        let mut opened = Vec::new();
        let run = lock_instance(&dir, |path| {
            if opened.is_empty() {
                let name = path.file_name().unwrap().to_str().unwrap();
                assert!(!other.held_by_another(name));
                assert!(!path.exists());
            }
            opened.push(path.to_path_buf());
        })
        .unwrap();
        assert!(other.held_by_another(&run.instance), "the starting run holds a lock file that was removed");
        assert_eq!(opened.len(), 2);
        assert_ne!(opened[0], opened[1]);
        drop((run, other));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // The other run still holds the lock when the starting run asks for it.
    #[test]
    fn a_run_whose_new_lock_file_is_looked_at_takes_another() {
        let dir = scratch("looked-at");
        let other = RecoveryStore::open(&dir).unwrap();
        let mut looking = None;
        let run = lock_instance(&dir, |path| {
            if looking.is_none() {
                let file = craft_atomic::open_lock_file(path).unwrap();
                file.try_lock().unwrap();
                looking = Some(file);
            }
        });
        let run = run.unwrap();
        assert!(other.held_by_another(&run.instance));
        drop((run, looking, other));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
