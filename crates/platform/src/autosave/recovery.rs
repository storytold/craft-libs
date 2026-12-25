//! Where recovery copies go and the folder of copies: sidecars, orphans and removal.

use serde::{Deserialize, Serialize};
#[cfg(not(target_arch = "wasm32"))]
use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;
use std::time::{Duration, SystemTime};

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
/// entries move through `.moving` and `.held` names so a half-done move is finished by the next
/// launch.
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
    /// When the copy was written; recording ownership does not change it.
    pub saved: SystemTime,
    /// The copy's path.
    pub path: PathBuf,
}

/// How long a newest-first restore pass may wait, in total, for recovery ownership
/// contention to clear: one shared budget for every copy the pass tries, so a stuck
/// transaction delays the pass once, not once per copy. The deadline lives here, with
/// the filesystem work it bounds, so a caller that must not read a clock itself (a
/// mapped crate) passes only the [`Duration`] it is willing to wait. A copy reached
/// after the budget runs out still gets one adoption try; see
/// [`RecoveryStore::try_adopt_waiting`].
pub struct AdoptionWait {
    #[cfg(not(target_arch = "wasm32"))]
    deadline: Instant,
}

impl AdoptionWait {
    /// A budget of `wait` from now, shared by every adoption it is passed to.
    pub fn new(wait: Duration) -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self { deadline: Instant::now() + wait }
        }
        #[cfg(target_arch = "wasm32")]
        {
            // No recovery folder on the web, so nothing ever waits on this.
            let _ = wait;
            Self {}
        }
    }

    /// Pauses before another adoption try, for at most the budget left; false when
    /// none is left, so the caller reports the copy busy instead of retrying.
    #[cfg(not(target_arch = "wasm32"))]
    fn pause(&self) -> bool {
        let Some(left) = self.deadline.checked_duration_since(Instant::now()) else { return false };
        if left.is_zero() {
            return false;
        }
        std::thread::sleep(left.min(Duration::from_millis(25)));
        true
    }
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
/// autosave jobs. The folder is created owner-only (0o700 on Unix). [`open`](Self::open) takes an exclusive
/// `instance-<session>-<pid>-<n>.lock`, so [`leftovers`](Self::leftovers) offers only copies whose run is
/// gone, never those of another instance still running (PdfCraft).
#[cfg(not(target_arch = "wasm32"))]
pub struct RecoveryStore {
    dir: PathBuf,
    session: String,
    adopted: std::sync::Mutex<HashMap<u64, String>>,
    /// The name of this run's `instance-<session>-<pid>-<n>.lock`, recorded in every sidecar it writes.
    instance: String,
    lock: std::fs::File,
}

// Release the transaction lock explicitly: closing a descriptor alone can leave it
// held by a child that inherited the descriptor before exec.
#[cfg(not(target_arch = "wasm32"))]
struct OwnershipLock(std::fs::File);

#[cfg(not(target_arch = "wasm32"))]
impl Drop for OwnershipLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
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
        Self::open_with(dir, |_| {})
    }

    fn open_with(dir: impl Into<PathBuf>, before_lock: impl FnOnce(&Path)) -> std::io::Result<Self> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static STORES: AtomicU64 = AtomicU64::new(0);
        let dir = dir.into();
        create_private_dir(&dir)?;
        let n = STORES.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let session = format!("{nanos:x}_{pid:x}_{n:x}");
        // The session string is in the name: a PID namespace can hand a new run its crashed
        // predecessor's PID and counter.
        let instance = format!("instance-{nanos:x}-{pid:x}-{n:x}.lock");
        let path = dir.join(&instance);
        // Discovery only sees the published instance name. Lock a unique, hidden
        // temporary file first, then publish that same locked file in this directory.
        let pending = dir.join(format!(".{instance}.craft_tmp"));
        let lock = std::fs::OpenOptions::new().read(true).write(true).create_new(true).open(&pending)?;
        before_lock(&path);
        if let Err(e) = lock.try_lock() {
            drop(lock);
            let _ = std::fs::remove_file(&pending);
            return Err(match e {
                std::fs::TryLockError::Error(e) => e,
                std::fs::TryLockError::WouldBlock => std::io::Error::new(std::io::ErrorKind::WouldBlock, "the instance lock is held"),
            });
        }
        // Refuse a pre-existing marker. Cooperating openers use the same
        // exclusive pending name, and a published name is unique to its run.
        let published = match std::fs::symlink_metadata(&path) {
            Ok(_) => Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the instance marker already exists")),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::rename(&pending, &path),
            Err(e) => Err(e),
        };
        if let Err(e) = published {
            let _ = lock.unlock();
            drop(lock);
            let _ = std::fs::remove_file(&pending);
            return Err(e);
        }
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
    /// since the store opened.
    // pdfcraft: crates/ui-egui/src/persist/recovery.rs:215 (create_dir before the write)
    pub fn write(&self, id: u64, meta: &RecoveryMeta, bytes: &[u8]) -> std::io::Result<()> {
        create_private_dir(&self.dir)?;
        let key = self.key(id);
        let mut meta = meta.clone();
        meta.extension = sanitize_extension(&meta.extension);
        let copy = self.dir.join(format!("{key}.{}", meta.extension));
        let sidecar = Sidecar { meta, instance: Some(self.instance.clone()) };
        let json = serde_json::to_vec(&sidecar).map_err(std::io::Error::other)?;

        if json.len() as u64 > MAX_SIDECAR {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "recovery metadata exceeds the sidecar size limit"));
        }

        let sidecar_path = self.dir.join(format!("{key}.json"));
        reject_symlinked_sidecar(&sidecar_path)?;
        reject_linked_copy(&sidecar_path, &copy)?;
        craft_atomic::atomic_write(&copy, bytes).or_else(|e| if craft_atomic::written_but_not_flushed(&e) { Ok(()) } else { Err(e) })?;
        craft_atomic::atomic_write(&sidecar_path, &json).or_else(|e| if craft_atomic::written_but_not_flushed(&e) { Ok(()) } else { Err(e) })
    }

    /// Serializes changes to recovery ownership across instances.
    ///
    /// The lock file stays in place: unlinking it would let another
    /// process lock a different file while this one is still held.
    fn ownership_lock(&self) -> std::io::Result<OwnershipLock> {
        create_private_dir(&self.dir)?;

        let lock = std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(self.dir.join(".recovery-ownership.lock"))?;

        match lock.try_lock() {
            Ok(()) => Ok(OwnershipLock(lock)),
            Err(std::fs::TryLockError::WouldBlock) => Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "recovery ownership is being changed")),
            Err(std::fs::TryLockError::Error(err)) => Err(err),
        }
    }

    /// Rejects entries which no longer describe an available copy.
    /// Call while holding the ownership lock.
    fn require_leftover(&self, entry: &RecoveryEntry) -> std::io::Result<()> {
        let files = std::fs::read_dir(&self.dir)
            .map(|read| {
                read.flatten()
                    .filter_map(|file| {
                        let name = file.file_name();
                        let (key, ext) = name.to_str()?.split_once('.')?;
                        (key == entry.key && !is_lock_extension(ext)).then(|| (ext.to_owned(), file.path()))
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if self.leftover_for_key(entry.key.clone(), &files).as_ref() == Some(entry) {
            Ok(())
        } else {
            Err(std::io::Error::new(std::io::ErrorKind::NotFound, "the recovery copy is no longer available"))
        }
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
    /// under its key with what the file system knows.
    // pc: crates/format/src/autosave.rs:361 recover
    pub fn leftovers(&self) -> Vec<RecoveryEntry> {
        let Ok(read) = std::fs::read_dir(&self.dir) else { return Vec::new() };
        // Per key: the copies and whether a sidecar exists.
        let mut keys: HashMap<String, Vec<(String, PathBuf)>> = HashMap::new();
        for e in read.flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            let Some((stem, ext)) = name.split_once('.') else { continue };
            if stem.is_empty() || is_lock_extension(ext) || sanitize_key(stem) != stem {
                continue;
            }
            keys.entry(stem.to_owned()).or_default().push((ext.to_owned(), e.path()));
        }
        let mut out: Vec<_> = keys.into_iter().filter_map(|(key, files)| self.leftover_for_key(key, &files)).collect();
        out.sort_by(|a, b| b.saved.cmp(&a.saved).then_with(|| a.key.cmp(&b.key)));
        out
    }

    /// The same selection and ownership rules serve discovery and single-key revalidation.
    fn leftover_for_key(&self, key: String, files: &[(String, PathBuf)]) -> Option<RecoveryEntry> {
        // `json` is reserved in any case: a legacy payload under `.JSON` must
        // not be offered as a copy, or recording ownership through the
        // lowercase sidecar name would replace that very file on a
        // case-insensitive folder. The exact sidecar name wins when both exist.
        let sidecar = files.iter().find(|(ext, _)| ext == "json").or_else(|| files.iter().find(|(ext, _)| is_sidecar_extension(ext))).map(|(_, p)| p);
        let copies: Vec<&(String, PathBuf)> = files.iter().filter(|(ext, _)| !is_sidecar_extension(ext)).collect();
        let parsed = sidecar.and_then(|p| read_sidecar(p));
        if let Some((side, _)) = &parsed
            && side.instance.as_deref().is_some_and(|i| i == self.instance || self.held_by_another(i, true))
        {
            return None;
        }
        match parsed {
            Some((side, saved)) => {
                let wanted = format!("{key}.{}", side.meta.extension);
                let path =
                    copies.iter().map(|(_, p)| p).find(|p| p.file_name().is_some_and(|n| *n == *wanted)).or_else(|| copies.first().map(|(_, p)| p));
                path.map(|path| RecoveryEntry { key, meta: side.meta, saved, path: path.clone() })
            }
            // No sidecar: the copy may be a first write in progress. It is a leftover only
            // when it is not this run's and no other instance is alive to be writing it.
            None if self.owns_key(&key) || self.other_instance_alive() => None,
            None => copies.first().map(|(ext, path)| {
                let saved = std::fs::metadata(path).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
                let meta = RecoveryMeta { name: key.clone(), original: None, extension: ext.clone(), revision: 0, protected: false };
                RecoveryEntry { key: key.clone(), meta, saved, path: path.clone() }
            }),
        }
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
        names.iter().any(|n| n.starts_with("instance-") && n.ends_with(".lock") && *n != self.instance && self.held_by_another(n, false))
    }

    /// Whether `instance` (a name read from an untrusted sidecar) is the lock of another run that
    /// is still alive. An unlocked file referenced by a sidecar
    /// may be removed; a discovered instance file may still be awaiting
    /// its first lock acquisition.
    fn held_by_another(&self, instance: &str, remove_stale: bool) -> bool {
        let plain = instance.starts_with("instance-")
            && instance.ends_with(".lock")
            && instance.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
            && !instance.contains("..");
        if !plain {
            return false;
        }
        let path = self.dir.join(instance);
        let Ok(file) = std::fs::OpenOptions::new().read(true).write(true).open(&path) else { return false };
        match file.try_lock() {
            Err(std::fs::TryLockError::WouldBlock) => true,
            Ok(()) => {
                let _ = file.unlock();
                drop(file);

                // Directory discovery must not unlink a lock
                // that is about to be acquired.
                if remove_stale {
                    let _ = std::fs::remove_file(&path);
                }

                false
            }
            // No file locks on this file system: offered, as if the run were gone.
            Err(std::fs::TryLockError::Error(_)) => false,
        }
    }

    /// Document `id` was recovered from `entry`: its autosaves go to
    /// `entry.key` from now on.
    ///
    /// Ownership is recorded before returning, without rewriting the
    /// recovery payload. Returns an error if another instance has
    /// taken the copy or if ownership cannot be recorded.
    ///
    /// The error kind separates a copy that is gone from one that is
    /// merely busy: `NotFound` when `entry` is no longer available
    /// (another instance took or removed it), and `WouldBlock` for
    /// temporary contention — another ownership transaction still
    /// running, or the sidecar write finding its file locked — which
    /// says nothing about this copy. A caller restoring newest-first
    /// retries or defers a `WouldBlock` instead of falling through
    /// to an older copy.
    ///
    /// Callers must handle failure before treating the recovered
    /// document as owning this snapshot or marking it autosaved.
    // pc: crates/format/src/autosave.rs:367 adopt
    pub fn try_adopt(&self, id: u64, entry: &RecoveryEntry) -> std::io::Result<()> {
        self.adopt_with(id, entry, craft_atomic::atomic_write)
    }

    /// [`Self::try_adopt`], waiting out temporary contention: a `WouldBlock` is
    /// retried until it clears or the shared `wait` budget runs out, calling
    /// `on_busy` for each busy try, and only then reported as `WouldBlock`, so a
    /// newest-first caller defers this copy instead of restoring an older one in
    /// its place. Every other result, success or failure, returns at once. The
    /// budget belongs to the restore pass, not to this copy: pass the same
    /// [`AdoptionWait`] for every copy, and a copy reached after it runs out still
    /// gets its one try before `WouldBlock` is reported.
    pub fn try_adopt_waiting(&self, id: u64, entry: &RecoveryEntry, wait: &AdoptionWait, mut on_busy: impl FnMut()) -> std::io::Result<()> {
        loop {
            match self.try_adopt(id, entry) {
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    on_busy();
                    if !wait.pause() {
                        return Err(error);
                    }
                }
                result => return result,
            }
        }
    }

    /// Tries to adopt `entry` for document `id`, like [`Self::try_adopt`], but drops the
    /// result: it does not confirm that the document owns the copy. When adoption fails,
    /// the document keeps autosaving under a key of this run and `entry` stays where it is.
    #[deprecated(note = "use try_adopt, which reports whether the document owns the copy")]
    pub fn adopt(&self, id: u64, entry: &RecoveryEntry) {
        let _ = self.try_adopt(id, entry);
    }

    fn adopt_with(&self, id: u64, entry: &RecoveryEntry, write_sidecar: impl FnOnce(&Path, &[u8]) -> std::io::Result<()>) -> std::io::Result<()> {
        let _ownership = self.ownership_lock()?;

        if sanitize_key(&entry.key) != entry.key {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "recovery key contains path components"));
        }

        {
            let adopted = self.adopted.lock().unwrap_or_else(std::sync::PoisonError::into_inner);

            if let Some(key) = adopted.get(&id) {
                if key == &entry.key {
                    return self.require_owned_copy(entry);
                }
                return Err(std::io::Error::new(std::io::ErrorKind::AlreadyExists, "the document already owns a recovery copy"));
            }
        }

        self.require_leftover(entry)?;

        let sidecar = Sidecar { meta: entry.meta.clone(), instance: Some(self.instance.clone()) };

        let json = serde_json::to_vec(&sidecar).map_err(std::io::Error::other)?;

        if json.len() as u64 > MAX_SIDECAR {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidData, "recovery ownership metadata exceeds the sidecar size limit"));
        }

        let sidecar_path = self.dir.join(format!("{}.json", entry.key));
        reject_symlinked_sidecar(&sidecar_path)?;
        reject_linked_copy(&sidecar_path, &entry.path)?;
        // A sidecar another process holds refuses the atomic rename as a
        // transient lock (on Windows a sharing violation, whose kind keeps
        // no raw code). Report the documented WouldBlock so a newest-first
        // caller defers this copy instead of restoring an older one in its
        // place. A permanent refusal — a read-only sidecar, which the
        // writer refuses before the rename — is not contention and keeps
        // its kind, as does a read-only sidecar on Windows, where the
        // rename itself is refused.
        match write_sidecar(&sidecar_path, &json) {
            Ok(()) => {}
            Err(e) if craft_atomic::written_but_not_flushed(&e) => {}
            Err(e) if craft_atomic::locked_by_another(&e) && !std::fs::metadata(&sidecar_path).is_ok_and(|m| m.permissions().readonly()) => {
                return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, "the recovery sidecar is locked"));
            }
            Err(e) => return Err(e),
        }
        // Recording ownership is not an edit: keep the time the copy was saved, which
        // is what leftover ordering trusts. Best effort, retried once and logged
        // when it still fails; ownership is already recorded either way.
        let restore_saved = || std::fs::OpenOptions::new().write(true).open(&sidecar_path).and_then(|file| file.set_modified(entry.saved));
        if let Err(first) = restore_saved()
            && let Err(second) = restore_saved()
        {
            log::warn!(
                "recovery: could not restore the saved time of {} after recording ownership ({first}; retry: {second}); it may look newer than it is",
                sidecar_path.display()
            );
        }

        self.adopted.lock().unwrap_or_else(std::sync::PoisonError::into_inner).insert(id, entry.key.clone());

        Ok(())
    }

    /// Checks the current ownership and payload on an adoption retry. A write since
    /// adoption may have changed the extension, so the current sidecar is authoritative;
    /// the original filename also covers a recovered copy whose extension did not match.
    fn require_owned_copy(&self, entry: &RecoveryEntry) -> std::io::Result<()> {
        let missing = || std::io::Error::new(std::io::ErrorKind::NotFound, "the owned recovery copy is no longer available");
        let (side, _) = read_sidecar(&self.dir.join(format!("{}.json", entry.key)))
            .filter(|(side, _)| side.instance.as_deref() == Some(self.instance.as_str()))
            .ok_or_else(missing)?;
        let wanted = format!("{}.{}", entry.key, side.meta.extension);
        let found = std::fs::read_dir(&self.dir)?.flatten().any(|file| {
            let name = file.file_name();
            let Some((key, ext)) = name.to_str().and_then(|n| n.split_once('.')) else { return false };
            key == entry.key
                && !is_sidecar_extension(ext)
                && !is_lock_extension(ext)
                && (name == wanted.as_str() || entry.path.file_name() == Some(name.as_os_str()))
                && file.file_type().is_ok_and(|kind| kind.is_file())
        });
        if found { Ok(()) } else { Err(missing()) }
    }

    /// Deletes a leftover the user discarded.
    ///
    /// Returns an error if another instance owns the copy or
    /// the supplied leftover is no longer current: `NotFound` for a
    /// leftover that is no longer available, `WouldBlock` for
    /// temporary contention, as
    /// [`Self::try_adopt`] describes.
    pub fn remove(&self, entry: &RecoveryEntry) -> std::io::Result<()> {
        if sanitize_key(&entry.key) != entry.key {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "recovery key contains path components"));
        }
        let _ownership = self.ownership_lock()?;

        if !self.owns_key(&entry.key) {
            self.require_leftover(entry)?;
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

/// The sidecar on disk: [`RecoveryMeta`] plus the lock name of the run that wrote it.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Serialize, Deserialize)]
pub(super) struct Sidecar {
    #[serde(flatten)]
    meta: RecoveryMeta,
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

/// Refuses a sidecar that is a symbolic link. `atomic_write` saves through a link,
/// replacing the file it names, so writing ownership or metadata to a linked sidecar
/// could replace the recovery copy itself.
#[cfg(not(target_arch = "wasm32"))]
fn reject_symlinked_sidecar(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the recovery sidecar is a symbolic link"))
        }
        Ok(_) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn reject_linked_copy(sidecar: &Path, copy: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(copy).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the recovery copy is a symbolic link"));
    }
    // The same file under two names that differ only in case, on a
    // case-insensitive folder: writing the sidecar would replace the copy.
    // Canonical names agree only where the folder folds case (or the names
    // already agree), so distinct files on a case-sensitive folder pass.
    if let (Ok(sidecar_name), Ok(copy_name)) = (std::fs::canonicalize(sidecar), std::fs::canonicalize(copy))
        && sidecar_name == copy_name
    {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the recovery sidecar is the copy itself"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let (Ok(a), Ok(b)) = (std::fs::metadata(sidecar), std::fs::metadata(copy))
            && a.dev() == b.dev()
            && a.ino() == b.ino()
        {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "the recovery sidecar is hardlinked to the copy"));
        }
    }
    Ok(())
}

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
    if s.is_empty() || is_sidecar_extension(&s) || is_lock_extension(&s) { "bin".into() } else { s }
}

/// Whether `ext` names a sidecar, in any case: `json` is reserved, so a
/// differently-cased name is never a copy (see `leftover_for_key`).
#[cfg(not(target_arch = "wasm32"))]
fn is_sidecar_extension(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("json")
}

/// Whether `ext` names a lock file, in any case, as `json` is reserved.
#[cfg(not(target_arch = "wasm32"))]
fn is_lock_extension(ext: &str) -> bool {
    ext.eq_ignore_ascii_case("lock")
}

/// Removes every file of `key` (copy, sidecar, whatever extension the copy had).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn remove_key(dir: &Path, key: &str) -> std::io::Result<()> {
    let mut result = Ok(());
    for e in std::fs::read_dir(dir)?.flatten() {
        let name = e.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.split_once('.').is_some_and(|(stem, ext)| stem == key && !is_lock_extension(ext))
            && let Err(err) = std::fs::remove_file(e.path())
            && err.kind() != std::io::ErrorKind::NotFound
        {
            result = Err(err);
        }
    }
    result
}

/// Creates `dir` readable by its owner only (0o700 on Unix).
#[cfg(not(target_arch = "wasm32"))]
pub(super) fn create_private_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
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
mod native_tests {
    use super::*;

    #[test]
    fn discovery_cannot_steal_a_new_instance_marker() {
        let dir = craft_testkit::TempDir::new("recovery-instance-publish").expect("temp dir");
        let mut held = None;
        let store = RecoveryStore::open_with(dir.path(), |published| {
            if let Ok(probe) = std::fs::OpenOptions::new().read(true).write(true).open(published) {
                probe.try_lock().expect("probe acquires the still-unlocked visible marker");
                held = Some(probe);
            }
        })
        .expect("opening must not lose to a discovery probe");
        assert!(held.is_none(), "discovery must not see an unlocked marker");
        let path = store.dir.join(&store.instance);
        let probe = std::fs::OpenOptions::new().read(true).write(true).open(&path).expect("published marker");
        assert!(matches!(probe.try_lock(), Err(std::fs::TryLockError::WouldBlock)));
        drop(probe);
        drop(store);
        assert!(!path.exists());
        assert_eq!(std::fs::read_dir(dir.path()).expect("directory").count(), 0);
    }

    #[test]
    fn a_colliding_instance_marker_is_not_replaced() {
        let dir = craft_testkit::TempDir::new("recovery-instance-collision").expect("temp dir");
        let result = RecoveryStore::open_with(dir.path(), |published| {
            std::fs::write(published, b"existing").expect("existing marker");
        });
        assert!(matches!(result, Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists));
        let files = std::fs::read_dir(dir.path()).expect("directory").collect::<Result<Vec<_>, _>>().expect("files");
        assert_eq!(files.len(), 1);
        assert_eq!(std::fs::read(files[0].path()).expect("marker preserved"), b"existing");
    }

    #[test]
    fn waiting_adoption_retries_until_contention_clears_and_stops_at_the_shared_deadline() {
        let dir = craft_testkit::TempDir::new("recovery-adopt-waiting").expect("temp dir");
        let initial = RecoveryStore::open(dir.path()).expect("store");
        let meta = RecoveryMeta { name: "recovered.psd".into(), original: None, extension: "pcraft".into(), revision: 1, protected: false };
        initial.write(1, &meta, b"original recovery").expect("write");
        let key = initial.key(1);
        drop(initial);
        let store = std::sync::Arc::new(RecoveryStore::open(dir.path()).expect("adopter"));
        let entry = store.leftovers().into_iter().find(|e| e.key == key).expect("leftover");
        // Another instance's ownership transaction is running: adoption waits for
        // it instead of reporting the copy unavailable, and succeeds once it ends.
        let guard = store.ownership_lock().expect("ownership transaction");
        let (busy_tx, busy_rx) = std::sync::mpsc::channel();
        let waiting = {
            let store = std::sync::Arc::clone(&store);
            let entry = entry.clone();
            std::thread::spawn(move || {
                let wait = AdoptionWait::new(Duration::from_secs(30));
                store.try_adopt_waiting(7, &entry, &wait, move || {
                    let _ = busy_tx.send(());
                })
            })
        };
        busy_rx.recv().expect("adoption met the busy transaction");
        drop(guard);
        waiting.join().expect("waiting thread").expect("adoption after contention clears");
        assert_eq!(store.key(7), key);
        // The same budget, already spent, gives a busy copy one try and then
        // WouldBlock: it never waits again per copy.
        let guard = store.ownership_lock().expect("ownership transaction");
        let spent = AdoptionWait::new(Duration::ZERO);
        let mut busy = 0;
        let result = store.try_adopt_waiting(8, &entry, &spent, || busy += 1);
        assert!(matches!(result, Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock), "{result:?}");
        assert_eq!(busy, 1, "one try, no retry, once the shared wait is spent");
        drop(guard);
    }

    /// The native Windows contract the locked-marker publication relies on: a
    /// marker is renamed into place while its handle is open and locked, another
    /// store then sees that instance as alive (its copies are not offered and the
    /// marker cannot be locked), and dropping the store removes the marker so
    /// the copy is offered again, leaving no marker or pending file behind.
    #[cfg(windows)]
    #[test]
    fn a_locked_instance_marker_is_published_contended_and_cleaned_up() {
        let dir = craft_testkit::TempDir::new("recovery-instance-windows").expect("temp dir");
        let store = RecoveryStore::open(dir.path()).expect("store publishes its locked marker");
        let meta = RecoveryMeta { name: "recovered.psd".into(), original: None, extension: "pcraft".into(), revision: 1, protected: false };
        store.write(1, &meta, b"original recovery").expect("write");
        let key = store.key(1);
        let marker = dir.path().join(&store.instance);
        assert!(marker.is_file(), "the locked marker was renamed into place");
        let probe = std::fs::OpenOptions::new().read(true).write(true).open(&marker).expect("published marker");
        assert!(matches!(probe.try_lock(), Err(std::fs::TryLockError::WouldBlock)), "the published marker is held locked");
        drop(probe);
        let observer = RecoveryStore::open(dir.path()).expect("observer");
        assert!(observer.leftovers().iter().all(|e| e.key != key), "a live instance's copy is not offered");
        drop(observer);
        drop(store);
        assert!(!marker.exists(), "dropping the store removes its marker");
        let next = RecoveryStore::open(dir.path()).expect("next store");
        assert!(next.leftovers().iter().any(|e| e.key == key), "the copy is offered once its instance is gone");
        drop(next);
        let names: Vec<String> =
            std::fs::read_dir(dir.path()).expect("directory").flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
        assert!(
            names.iter().all(|name| !name.starts_with("instance-") && !name.ends_with(".craft_tmp")),
            "no marker or pending file is left behind: {names:?}"
        );
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn ownership_transaction_releases_lock_even_with_a_duplicated_descriptor() {
        let dir = craft_testkit::TempDir::new("recovery-ownership").expect("temp dir");
        let store = RecoveryStore::open(dir.path()).expect("store");
        let guard = store.ownership_lock().expect("lock");
        // A fork before exec can keep a duplicate of this descriptor alive.
        let inherited = guard.0.try_clone().expect("duplicate descriptor");
        assert!(matches!(store.ownership_lock(), Err(err) if err.kind() == std::io::ErrorKind::WouldBlock));
        drop(guard);
        let next = store.ownership_lock().expect("completed transaction releases ownership despite duplicate");
        drop(next);
        drop(inherited);
    }

    struct FlushFails;

    impl craft_atomic::AtomicFs for FlushFails {
        fn create_new(&self, path: &Path, permissions: craft_atomic::NewFilePermissions) -> std::io::Result<std::fs::File> {
            craft_atomic::AtomicFs::create_new(&craft_atomic::RealFs, path, permissions)
        }
        fn sync(&self, file: &std::fs::File) -> std::io::Result<()> {
            craft_atomic::AtomicFs::sync(&craft_atomic::RealFs, file)
        }
        fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            craft_atomic::AtomicFs::rename(&craft_atomic::RealFs, from, to)
        }
        fn hard_link(&self, from: &Path, to: &Path) -> std::io::Result<()> {
            craft_atomic::AtomicFs::hard_link(&craft_atomic::RealFs, from, to)
        }
        fn remove(&self, path: &Path) -> std::io::Result<()> {
            craft_atomic::AtomicFs::remove(&craft_atomic::RealFs, path)
        }
        fn sync_dir(&self, _dir: &Path) -> std::io::Result<()> {
            Err(std::io::Error::other("injected post-rename directory flush failure"))
        }
        fn set_permissions(&self, file: &std::fs::File, perms: std::fs::Permissions) -> std::io::Result<()> {
            craft_atomic::AtomicFs::set_permissions(&craft_atomic::RealFs, file, perms)
        }
        fn set_group(&self, file: &std::fs::File, gid: u32) -> std::io::Result<()> {
            craft_atomic::AtomicFs::set_group(&craft_atomic::RealFs, file, gid)
        }
    }

    #[test]
    fn adoption_reports_a_locked_sidecar_as_would_block() {
        let dir = craft_testkit::TempDir::new("recovery-adopt-locked").expect("temp dir");
        let initial = RecoveryStore::open(dir.path()).expect("store");
        let meta = RecoveryMeta { name: "recovered.psd".into(), original: None, extension: "pcraft".into(), revision: 1, protected: false };
        initial.write(1, &meta, b"original recovery").expect("write");
        let key = initial.key(1);
        drop(initial);
        let store = RecoveryStore::open(dir.path()).expect("adopter");
        let entry = store.leftovers().into_iter().find(|e| e.key == key).expect("leftover");
        // A sidecar another process holds without delete sharing: the atomic
        // writer's rename is refused, which it reports as locked by another.
        struct RenameRefused;
        impl craft_atomic::AtomicFs for RenameRefused {
            fn create_new(&self, path: &Path, permissions: craft_atomic::NewFilePermissions) -> std::io::Result<std::fs::File> {
                craft_atomic::AtomicFs::create_new(&craft_atomic::RealFs, path, permissions)
            }
            fn sync(&self, file: &std::fs::File) -> std::io::Result<()> {
                craft_atomic::AtomicFs::sync(&craft_atomic::RealFs, file)
            }
            fn rename(&self, _from: &Path, _to: &Path) -> std::io::Result<()> {
                Err(std::io::Error::new(std::io::ErrorKind::PermissionDenied, "injected: sidecar is locked"))
            }
            fn hard_link(&self, from: &Path, to: &Path) -> std::io::Result<()> {
                craft_atomic::AtomicFs::hard_link(&craft_atomic::RealFs, from, to)
            }
            fn remove(&self, path: &Path) -> std::io::Result<()> {
                craft_atomic::AtomicFs::remove(&craft_atomic::RealFs, path)
            }
            fn sync_dir(&self, dir: &Path) -> std::io::Result<()> {
                craft_atomic::AtomicFs::sync_dir(&craft_atomic::RealFs, dir)
            }
            fn set_permissions(&self, file: &std::fs::File, perms: std::fs::Permissions) -> std::io::Result<()> {
                craft_atomic::AtomicFs::set_permissions(&craft_atomic::RealFs, file, perms)
            }
            fn set_group(&self, file: &std::fs::File, gid: u32) -> std::io::Result<()> {
                craft_atomic::AtomicFs::set_group(&craft_atomic::RealFs, file, gid)
            }
        }
        let result = store.adopt_with(7, &entry, |path, bytes| {
            let result = craft_atomic::atomic_write_custom(&RenameRefused, craft_atomic::RenameRetry::platform(), path, bytes);
            let error = result.as_ref().expect_err("injected refused rename");
            assert!(craft_atomic::locked_by_another(error), "{error}");
            result
        });
        assert!(matches!(result, Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock), "{result:?}");
        assert_ne!(store.key(7), key, "a refused adoption does not claim the key");
        assert_eq!(std::fs::read(&entry.path).expect("payload"), b"original recovery");
    }

    #[test]
    fn adoption_reports_a_read_only_sidecar_as_permission_denied() {
        use std::os::unix::fs::PermissionsExt;
        let dir = craft_testkit::TempDir::new("recovery-adopt-readonly").expect("temp dir");
        let initial = RecoveryStore::open(dir.path()).expect("store");
        let meta = RecoveryMeta { name: "recovered.psd".into(), original: None, extension: "pcraft".into(), revision: 1, protected: false };
        initial.write(1, &meta, b"original recovery").expect("write");
        let key = initial.key(1);
        drop(initial);
        let sidecar = dir.path().join(format!("{key}.json"));
        std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o400)).expect("read-only sidecar");
        let store = RecoveryStore::open(dir.path()).expect("adopter");
        let entry = store.leftovers().into_iter().find(|e| e.key == key).expect("leftover");
        // A permanent refusal is not contention: the caller must not wait it out
        // and skip older drafts, it falls back as for an unavailable copy.
        let result = store.try_adopt(7, &entry);
        assert!(matches!(result, Err(ref e) if e.kind() == std::io::ErrorKind::PermissionDenied), "{result:?}");
        assert_ne!(store.key(7), key, "a refused adoption does not claim the key");
        assert_eq!(std::fs::read(&entry.path).expect("payload"), b"original recovery");
        std::fs::set_permissions(&sidecar, std::fs::Permissions::from_mode(0o600)).expect("restore permissions");
    }

    #[test]
    fn adoption_keeps_ownership_when_only_directory_flush_fails() {
        let dir = craft_testkit::TempDir::new("recovery-adopt-flush").expect("temp dir");
        let initial = RecoveryStore::open(dir.path()).expect("store");
        let mut meta = RecoveryMeta { name: "recovered.psd".into(), original: None, extension: "pcraft".into(), revision: 1, protected: false };
        initial.write(1, &meta, b"original recovery").expect("write");
        let key = initial.key(1);
        drop(initial);
        let store = RecoveryStore::open(dir.path()).expect("adopter");
        let entry = store.leftovers().into_iter().find(|e| e.key == key).expect("leftover");
        let result = store.adopt_with(7, &entry, |path, bytes| {
            let result = craft_atomic::atomic_write_custom(&FlushFails, craft_atomic::RenameRetry::platform(), path, bytes);
            let error = result.as_ref().expect_err("injected flush failure");
            assert!(craft_atomic::written_but_not_flushed(error), "{error}");
            result
        });
        let (side, _) = read_sidecar(&dir.path().join(format!("{key}.json"))).expect("written sidecar");
        assert_eq!(side.instance.as_deref(), Some(store.instance.as_str()));
        assert_eq!(std::fs::read(&entry.path).expect("payload"), b"original recovery");
        assert!(result.is_ok(), "written adoption must retain the adopted key: {result:?}");
        assert_eq!(store.key(7), key);
        meta.revision += 1;
        store.write(7, &meta, b"updated recovery").expect("write adopted copy");
        assert_eq!(std::fs::read(&entry.path).expect("updated payload"), b"updated recovery");
        let observer = RecoveryStore::open(dir.path()).expect("observer");
        assert!(observer.leftovers().iter().all(|e| e.key != key));
        store.discard(7).expect("discard adopted copy");
        assert!(!entry.path.exists());
        assert_ne!(store.key(7), key);
    }
}
