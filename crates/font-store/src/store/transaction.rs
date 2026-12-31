//! The font store's on-disk transaction: the lock, the manifest, staging and committing files.

use std::cell::Cell;
use std::fs::TryLockError;
use std::time::Duration;

use super::folder::{
    BeforeMove, Dir, Folder, STAGE_NAMES, create_staged, find_staged, move_between, open_or_create_folder, open_stage, read_staged,
    remove_empty_stage, remove_stage, remove_staged, sweep_stages,
};
use super::os_fonts::LEDGER;
use super::own::{is_own_source, regular_file_sha256, same_face};
use super::{
    AtomicU64, Error, Family, File, FontFile, FontStore, Index, InstalledFamily, InstalledFile, LOCK, MANIFEST, MAX_MANIFEST_BYTES, Manifest,
    Ordering, Path, PathBuf, REMOVING, STAGING, STALE, SystemTime, Write, io, read_limited, safe_dir, safe_file_name, sha256_hex,
};
use crate::cancel::Cancel;
use crate::index::MAX_FILE_BYTES;
use crate::language_packs::PackRemovalRoot;

mod unfinished;
mod unfinished_installs;
use unfinished::{Record, forget};
pub(super) use unfinished::{WHOLE, forget_failed};
use unfinished_installs::{NewFile, delete_superseded, forget_install, is_waiting, keep_for_user, new_name, note_install, old_name};

const LOCK_POLL: Duration = Duration::from_millis(10);
/// The ledger's name in a removal's stage. Managed file names cannot start with a dot.
pub(super) const LEDGER_BACKUP: &str = ".os-fonts.json";

impl Manifest {
    /// Without entries that aren't safe to act on.
    fn safe(mut self) -> Self {
        self.families
            .retain(|f| safe_dir(&f.dir) && f.files.iter().all(|x| safe_file_name(&x.name)) && f.license_file.as_deref().is_none_or(safe_file_name));
        self.removed.retain(|id| Stage::valid_name(id));
        self.dropped.retain(|id, _| Stage::valid_name(id));
        self
    }

    /// The names in [`REMOVING`] that the manifest says something about. A new removal takes none of them,
    /// or that would count for it.
    pub(super) fn taken_stages(&self) -> Vec<String> {
        self.removed.iter().chain(self.dropped.keys()).cloned().collect()
    }
}

/// The store's lock, held until this is dropped.
pub(crate) struct StoreLock<'a> {
    store: &'a FontStore,
    file: Option<File>,
    settled: Settled,
}

/// What the call that took the lock did as it settled what earlier ones left.
#[derive(Default)]
struct Settled {
    /// It can have changed fonts.
    changed: bool,
    /// The copies in the OS user font folder that it withdrew for removals that were saved.
    withdrawn: Vec<Withdrawn>,
}

/// The copies of one family that were withdrawn for a removal that had stopped.
struct Withdrawn {
    source: String,
    family: String,
    /// The names of their files in the store.
    files: Vec<String>,
}

impl StoreLock<'_> {
    /// Whether taking the lock withdrew copies of the family `name` of `source`, of the store files `files`
    /// when given or of another build of their styles: a removal that is tried again was finished by that.
    pub(super) fn has_withdrawn(&self, source: &str, name: &str, files: Option<&[String]>) -> bool {
        let is_asked =
            |copy: &String| files.is_none_or(|files| files.iter().any(|file| file == copy || (is_own_source(source) && same_face(file, copy))));
        self.withdrawn_files(source, name).any(is_asked)
    }

    /// Whether taking the lock withdrew the copy of the store file `file` of the family `name` of `source`. The
    /// ledger still lists it when it couldn't be saved after that.
    pub(super) fn has_withdrawn_copy(&self, source: &str, name: &str, file: &str) -> bool {
        self.withdrawn_files(source, name).any(|withdrawn| withdrawn == file)
    }

    /// The store files of the family `name` of `source` whose copies went as the lock was taken.
    fn withdrawn_files(&self, source: &str, name: &str) -> impl Iterator<Item = &String> {
        let is_of_family = move |w: &&Withdrawn| w.source == source && w.family.to_lowercase() == name.to_lowercase();
        self.settled.withdrawn.iter().filter(is_of_family).flat_map(|withdrawn| &withdrawn.files)
    }
}

impl Drop for StoreLock<'_> {
    /// Unlocks the store first: a scan can run an app's callback
    /// ([`Catalog::notify_when_ready`](craft_font_catalog::Catalog::notify_when_ready)), which may lock the
    /// store itself.
    fn drop(&mut self) {
        drop(self.file.take());
        if self.settled.changed {
            self.store.rescan();
        }
    }
}

impl FontStore {
    /// Scans the catalog again. Never called with the store locked ([`StoreLock`]).
    pub(super) fn rescan(&self) {
        if let Some(catalog) = &self.catalog {
            catalog.rescan();
        }
    }

    pub(crate) fn lock(&self) -> Result<StoreLock<'_>, Error> {
        self.lock_with_cancel(None)
    }

    pub(crate) fn lock_with_cancel(&self, cancel: Option<&Cancel>) -> Result<StoreLock<'_>, Error> {
        if cancel.is_some_and(Cancel::is_cancelled) {
            return Err(Error::Cancelled);
        }
        std::fs::create_dir_all(&self.dir).map_err(io("creating the font store folder"))?;
        let file = self.open_lock().map_err(io("locking the font store"))?;
        self.wait_for_lock(file, cancel)
    }

    /// [`FontStore::lock_with_cancel`] that makes no store folder: `None` when there is none.
    pub(super) fn lock_existing(&self, cancel: Option<&Cancel>) -> Result<Option<StoreLock<'_>>, Error> {
        if cancel.is_some_and(Cancel::is_cancelled) {
            return Err(Error::Cancelled);
        }
        let missing = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
        match self.open_lock() {
            Err(e) if missing(&e) && std::fs::metadata(&self.dir).is_err_and(|e| missing(&e)) => Ok(None),
            file => self.wait_for_lock(file.map_err(io("locking the font store"))?, cancel).map(Some),
        }
    }

    /// Opens the lock file, making it but not the store's folder.
    fn open_lock(&self) -> std::io::Result<File> {
        craft_atomic::open_lock_file(&self.dir.join(LOCK))
    }

    fn wait_for_lock(&self, file: File, cancel: Option<&Cancel>) -> Result<StoreLock<'_>, Error> {
        if let Some(cancel) = cancel {
            loop {
                if cancel.is_cancelled() {
                    return Err(Error::Cancelled);
                }
                match file.try_lock() {
                    Ok(()) => break,
                    Err(TryLockError::WouldBlock) => {
                        #[cfg(test)]
                        if let Some(contended) = &self.lock_contended {
                            let _ = contended.send(true);
                        }
                        std::thread::sleep(LOCK_POLL);
                    }
                    Err(TryLockError::Error(e)) => return Err(io("locking the font store")(e)),
                }
            }
        } else {
            match file.try_lock() {
                Ok(()) => {}
                Err(TryLockError::WouldBlock) => {
                    #[cfg(test)]
                    if let Some(contended) = &self.lock_contended {
                        let _ = contended.send(false);
                    }
                    file.lock().map_err(io("locking the font store"))?;
                }
                Err(TryLockError::Error(e)) => return Err(io("locking the font store")(e)),
            }
        }
        let mut lock = StoreLock { store: self, file: Some(file), settled: Settled::default() };
        self.sweep_committed_pack_removals();
        let some_wait = self.settle_unfinished_installs(&mut lock.settled);
        self.settle_unfinished_removals(&mut lock.settled);
        if some_wait {
            // What waited for a removal that is settled now.
            self.settle_unfinished_installs(&mut lock.settled);
        }
        Ok(lock)
    }

    /// The manifest, without entries that aren't safe to act on. A manifest that can't be read
    /// is kept aside as `manifest.json.bad` and counts as empty.
    pub(super) fn read_manifest(&self) -> Manifest {
        let path = self.dir.join(MANIFEST);
        let Some(bytes) = read_limited(&path, MAX_MANIFEST_BYTES) else { return Manifest::default() };
        let Ok(manifest) = serde_json::from_slice::<Manifest>(&bytes) else {
            let _ = std::fs::rename(&path, self.dir.join("manifest.json.bad"));
            return Manifest::default();
        };
        manifest.safe()
    }

    /// [`FontStore::read_manifest`], with an error for a manifest that can't be read, which stays
    /// as it is. A missing one counts as empty.
    pub(super) fn try_read_manifest(&self) -> Result<Manifest, Error> {
        let path = self.dir.join(MANIFEST);
        let read = || -> std::io::Result<Manifest> {
            if std::fs::metadata(&path)?.len() > MAX_MANIFEST_BYTES {
                return Err(std::io::ErrorKind::FileTooLarge.into());
            }
            Ok(serde_json::from_slice::<Manifest>(&std::fs::read(&path)?)?)
        };
        match read() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Manifest::default()),
            read => read.map(Manifest::safe).map_err(io("reading manifest.json")),
        }
    }

    pub(super) fn write_manifest(&self, manifest: &Manifest) -> Result<(), Error> {
        self.write_manifest_with(manifest, None, None)
    }

    /// [`FontStore::write_manifest`], which also saves the removal whose temporary folder is `saved`. The
    /// folders of earlier ones that are gone leave [`Manifest::removed`] and [`Manifest::dropped`]. `changed`
    /// is the source and name of a family that the caller takes files of out of the manifest, which is noted
    /// there for the removals of it that wait ([`FontStore::note_dropped`]).
    pub(super) fn write_manifest_with(&self, manifest: &Manifest, changed: Option<(&str, &str)>, saved: Option<&Stage>) -> Result<(), Error> {
        let removing = self.dir.join(REMOVING);
        let is_gone = |id: &str| std::fs::symlink_metadata(removing.join(id)).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        let saved = saved.and_then(|stage| stage.dir.file_name()).map(|id| id.to_string_lossy().into_owned());
        let removed = manifest.removed.iter().filter(|id| !is_gone(id)).cloned().collect();
        let dropped = manifest.dropped.iter().filter(|(id, _)| !is_gone(id)).map(|(id, files)| (id.clone(), files.clone())).collect();
        let mut manifest = Manifest { version: 1, families: manifest.families.clone(), removed, dropped };
        if let Some(family) = changed {
            self.note_dropped(&mut manifest, family, saved.as_deref());
        }
        manifest.removed.extend(saved);
        let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| io("saving the manifest")(std::io::Error::other(e)))?;
        self.write_file(MANIFEST, &bytes)
    }

    /// Moves files out of `folder`, each from the first path to the second one, in `stage`, and
    /// records `removal`. When a step fails, everything goes back; what can't go back stays in
    /// `stage`, which the error names. When the process ends before this is through, the next call
    /// that locks the store finishes it or undoes it.
    pub(super) fn commit_removal(
        &self,
        stage: Stage,
        folder: &Folder,
        moving: &[(PathBuf, PathBuf)],
        removal: &Removal<'_>,
        before: BeforeMove<'_>,
    ) -> Result<(), Error> {
        let mut taken = TakenOut::new(folder, &stage)?;
        let record = self.note_removal(removal, moving, &taken.stage, &stage.dir)?;
        let result = taken.take(moving, before).and_then(|()| self.record_removal(&stage, &mut taken, removal, &record));
        if !taken.kept {
            return result.map_err(|error| self.put_removal_back(stage, taken, error));
        }
        // What is at the path of a stage that was renamed isn't the store's.
        if result.is_err() || !taken.stage.in_place() {
            // The record goes, and nothing else keeps the earlier files of the fonts from going back. After an
            // error they are kept, or the record stays until they are. They go also when the manifest isn't flushed: the
            // next call would put them back.
            if result.is_ok()
                && let Err(error) = record.delete_waiting(&self.dir)
            {
                log::warn!("cannot delete the earlier files of the removed fonts: {error}");
            }
            if !taken.needs_record {
                let forget = if result.is_err() && taken.stage.in_place() { forget_failed } else { forget };
                forget(&taken.stage, &stage.dir);
            }
            stage.keep_for_recovery();
            return result;
        }
        // What can't be deleted now stays in the stage with the record, and the next call tries again.
        stage.keep();
        record.finish(&self.dir, &taken.stage, &stage.dir);
        // Closes the stage, which goes once it is empty.
        drop(taken);
        let _ = remove_empty_stage(&stage.dir);
        result
    }

    /// Records the removal of the files in `taken`: an agent's ledger first, then the manifest,
    /// then the user's withdrawal of the copies in the OS user font folder. `taken` is kept once
    /// the manifest on disk no longer lists the files, also when the withdrawal failed and the
    /// earlier manifest can't be saved. Otherwise it goes back with [`FontStore::put_removal_back`].
    /// `record` is the one that [`FontStore::note_removal`] wrote.
    pub(super) fn record_removal(&self, stage: &Stage, taken: &mut TakenOut<'_>, removal: &Removal<'_>, record: &Record) -> Result<(), Error> {
        let Removal { manifest, source, name, copies, .. } = *removal;
        let before = self.read_manifest();
        if let Some(ledger) = self.without_references(source, name, copies)? {
            let backup = stage.dir.join(LEDGER_BACKUP);
            let back_up = || {
                let (mut from, mut to) = (File::open(self.dir.join(LEDGER))?, create_staged(&taken.stage, &backup)?);
                std::io::copy(&mut from, &mut to)?;
                to.set_permissions(from.metadata()?.permissions())
            };
            back_up().map_err(io("backing up the OS font ledger"))?;
            if let Err(e) = self.write_ledger(&ledger) {
                let _ = remove_staged(&taken.stage, &backup);
                return Err(e);
            }
            taken.ledger = Some(backup);
        }
        self.write_manifest_with(manifest, Some((source, name)), Some(stage))?;
        let Err(error) = self.withdraw_for_removal(source, name, copies) else {
            taken.kept = true;
            return Ok(());
        };
        if let Err(restore) = self.write_manifest(&before) {
            // The manifest lists the files as removed, so they stay out, in the stage.
            taken.kept = true;
            taken.needs_record = !record.keep_waiting(&self.dir, &taken.stage, &stage.dir);
            return Err(kept_in(&taken.stage.place(), &error, "restoring manifest.json", std::io::Error::other(restore)));
        }
        Err(error)
    }

    /// After a removal failed with `error`: puts back what it took out and the ledger it replaced,
    /// and gives the error to return.
    pub(super) fn put_removal_back(&self, stage: Stage, taken: TakenOut<'_>, error: Error) -> Error {
        let mut failed = None;
        for (from, to) in taken.moved.iter().rev() {
            if let Err(restore) = taken.put_back(from, to) {
                failed.get_or_insert_with(|| (format!("restoring {}", from.display()), restore));
            }
        }
        if let Some(backup) = &taken.ledger {
            if let Err(restore) = Folder::ByPath(self.dir.clone()).move_in(&taken.stage, backup, &self.dir.join(LEDGER)) {
                failed.get_or_insert_with(|| ("restoring the OS font ledger".to_owned(), restore));
            }
            self.clear_ledger_cache();
        }
        let (place, in_place) = (taken.stage.place(), taken.stage.in_place());
        if failed.is_some() || !in_place || !stage.remove_on_drop.get() {
            // What stays is kept for recovery, not for the next call to put back or delete.
            let forget = if failed.is_some() && in_place { forget_failed } else { forget };
            forget(&taken.stage, &stage.dir);
        }
        // Closes the stage, which is deleted with `stage`.
        drop(taken);
        let Some((what, restore)) = failed else {
            if !in_place {
                stage.keep_for_recovery();
            }
            return error;
        };
        let error = kept_in(&place, &error, &what, restore);
        stage.keep_for_recovery();
        error
    }

    pub(crate) fn write_file(&self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        match self.write_file_flushed(name, bytes) {
            Err(Error::Io { source, .. }) if craft_atomic::written_but_not_flushed(&source) => Ok(()),
            written => written,
        }
    }

    pub(crate) fn write_file_flushed(&self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        std::fs::create_dir_all(&self.dir).map_err(io("creating the font store folder"))?;
        let path = self.dir.join(name);
        #[cfg(test)]
        if let Some(before_write) = &self.before_write {
            before_write(&path);
        }
        // atomic/unflushed: allow(the caller asks whether the file lasts; `write_file` does not)
        craft_atomic::atomic_write(&path, bytes).map_err(io(format!("saving {name}")))
    }

    /// Deletes the old folders in [`STAGING`], and nothing when a link is in its place. One with fonts that
    /// an install that stopped had moved out stays until they are back.
    pub(crate) fn sweep_staging(&self) {
        sweep_stages(&self.dir.join(STAGING), |staging, name, there| {
            let modified = there.modified().map(|t| t.into_std());
            let is_old = modified.is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d > STALE));
            // A link or a file there isn't an install's.
            is_old && !(there.is_dir() && is_waiting(staging, name))
        });
    }
}

/// The family's manifest entry after installing `files`, merged into `manifest`.
pub(super) fn merge_entry(
    manifest: &mut Manifest,
    index: &Index,
    family: &Family,
    files: &[&FontFile],
    initial_choice: Option<bool>,
) -> InstalledFamily {
    let pos = match manifest.families.iter().position(|f| f.is(&family.source, &family.family)) {
        Some(p) => p,
        None => {
            manifest.families.push(InstalledFamily {
                family: family.family.clone(),
                source: family.source.clone(),
                dir: family.dir().to_string(),
                license: family.license.clone(),
                license_file: None,
                files: Vec::new(),
                available_to_all: initial_choice,
            });
            manifest.families.len() - 1
        }
    };
    let Some(entry) = manifest.families.get_mut(pos) else { return InstalledFamily::empty() };
    entry.license.clone_from(&family.license);
    let commit = index.source_of(family).map(|s| s.commit.clone()).unwrap_or_default();
    if let Some(name) = family.license_file_name() {
        entry.license_file = Some(name.to_string());
    }
    for f in files {
        entry.files.retain(|x| x.name != f.file_name());
        entry.files.push(InstalledFile {
            name: f.file_name().to_string(),
            path: f.path.clone(),
            size: f.size,
            sha256: f.sha256.clone(),
            commit: commit.clone(),
            postscript: f.postscript.clone(),
        });
    }
    entry.files.sort_by(|a, b| a.name.cmp(&b.name));
    let entry = entry.clone();
    manifest.families.sort_by_key(|f| (f.family.to_lowercase(), f.source.clone()));
    entry
}

/// A temporary folder, deleted when dropped unless kept for recovery.
pub(crate) struct Stage {
    pub(crate) dir: PathBuf,
    remove_on_drop: Cell<bool>,
    recovery_cleanup: Option<PackRemovalRoot>,
}

impl Stage {
    pub(crate) fn new(store: &Path) -> Result<Self, Error> {
        Self::in_dir(&store.join(STAGING))
    }

    pub(crate) fn in_dir(staging: &Path) -> Result<Self, Error> {
        Self::in_dir_excluding(staging, &[])
    }

    pub(crate) fn in_dir_excluding(staging: &Path, excluded: &[String]) -> Result<Self, Error> {
        Self::create_in(staging, excluded, Self::names())
    }

    fn names() -> impl Iterator<Item = String> {
        static N: AtomicU64 = AtomicU64::new(0);
        std::iter::repeat_with(|| format!("{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)))
    }

    /// A Language pack recovery stage, created and opened through the retained recovery folder.
    /// `staging` is that folder's display path.
    pub(crate) fn recovery_in(staging: &Path, excluded: &[String], root: PackRemovalRoot) -> Result<Self, Error> {
        let stage = Self::create_with(staging, excluded, Self::names(), |name| root.create_stage(name))?;
        stage.keep_for_recovery().with_recovery_cleanup(root)
    }

    pub(crate) fn valid_name(name: &str) -> bool {
        name.split_once('-').is_some_and(|(pid, counter)| pid.parse::<u32>().is_ok() && counter.parse::<u64>().is_ok())
    }

    /// Allow distinct receipt exclusions in addition to 1,000 filesystem candidates.
    /// Bound total iterator reads too, including repeated excluded or malformed names.
    pub(crate) fn create_in(staging: &Path, excluded: &[String], names: impl Iterator<Item = String>) -> Result<Self, Error> {
        let parent = open_or_create_folder(staging).map_err(io("creating a temporary folder"))?;
        Self::create_with(staging, excluded, names, |name| parent.create_dir(Path::new(name)))
    }

    /// Take the first free name that `create` makes a folder for; `staging` is the display parent.
    fn create_with(
        staging: &Path,
        excluded: &[String],
        names: impl Iterator<Item = String>,
        mut create: impl FnMut(&str) -> std::io::Result<()>,
    ) -> Result<Self, Error> {
        // A folder of that name may be another process's (PID namespaces in Flatpak or
        // containers repeat ids) or a stale one: never touched here, the next name is taken
        // (`sweep_staging` handles ordinary download staging, not recovery folders).
        let mut last = None;
        let mut candidates = 0;
        let excluded: std::collections::HashSet<&str> = excluded.iter().map(String::as_str).collect();
        for name in names.take(1000usize.saturating_add(excluded.len())) {
            if !Self::valid_name(&name) || excluded.contains(name.as_str()) {
                continue;
            }
            if candidates == 1000 {
                break;
            }
            candidates += 1;
            match create(&name) {
                Ok(()) => return Ok(Self { dir: staging.join(name), remove_on_drop: Cell::new(true), recovery_cleanup: None }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => return Err(io("creating a temporary folder")(e)),
            }
        }
        Err(io("creating a temporary folder")(last.unwrap_or_else(|| std::io::Error::other("no free name"))))
    }

    /// The caller places recovery data outside the ordinary download staging sweep.
    pub(crate) fn keep_for_recovery(self) -> Self {
        self.keep();
        self
    }

    /// The folder isn't deleted when this is dropped.
    fn keep(&self) {
        self.remove_on_drop.set(false);
    }

    /// Recovery stages delete through a retained capability, never through their display path.
    pub(crate) fn with_recovery_cleanup(mut self, root: PackRemovalRoot) -> Result<Self, Error> {
        let id = self
            .dir
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| Self::valid_name(name))
            .ok_or_else(|| io("opening the Language pack recovery stage")(std::io::Error::other("invalid recovery ID")))?;
        self.recovery_cleanup = Some(root.with_stage(id).map_err(io("opening the Language pack recovery stage"))?);
        self.remove_on_drop.set(true);
        Ok(self)
    }

    /// Borrow the capability used for recovery moves, rollback, and eventual cleanup.
    pub(crate) fn recovery_root(&self) -> std::io::Result<&PackRemovalRoot> {
        self.recovery_cleanup.as_ref().ok_or_else(|| std::io::Error::other("missing recovery capability"))
    }

    /// Writes a verified download as `<name>.part`, which no font scan picks up.
    pub(super) fn write(&self, name: &str, bytes: &[u8]) -> Result<Staged, Error> {
        let path = self.dir.join(format!("{name}.part"));
        let write = || -> std::io::Result<()> {
            let mut f = create_staged(&open_stage(&self.dir)?, &path)?;
            f.write_all(bytes)?;
            f.sync_all()
        };
        write().map_err(io(format!("saving {name}")))?;
        Ok(Staged { name: name.to_owned(), path, sha256: sha256_hex(bytes) })
    }
}

/// A file [`Stage::write`] wrote, and the name it gets in a family folder.
pub(super) struct Staged {
    pub(super) name: String,
    pub(super) path: PathBuf,
    sha256: String,
}

impl Drop for Stage {
    /// Recovery cleanup uses its retained capability; ordinary download staging keeps its policy.
    fn drop(&mut self) {
        if self.remove_on_drop.get() {
            if let Some(root) = self.recovery_cleanup.take() {
                if let Some(id) = self.dir.file_name().and_then(|name| name.to_str()).filter(|name| Self::valid_name(name))
                    && let Some(parent) = self.dir.parent()
                {
                    let _ = root.remove_stage(id, parent);
                }
            } else {
                let _ = remove_stage(&self.dir);
            }
        }
    }
}

/// The error of a removal that failed with `error`, and whose files stay in `stage` because
/// `what` failed with `restore`.
fn kept_in(stage: &str, error: &Error, what: &str, restore: std::io::Error) -> Error {
    io(format!("Font removal failed ({error}). Backups are kept for recovery in {stage}. Failed while {what}"))(restore)
}

/// What a removal records once the family's files are out of its folder.
pub(super) struct Removal<'a> {
    /// The manifest without the files.
    pub(super) manifest: &'a Manifest,
    pub(super) source: &'a str,
    pub(super) name: &'a str,
    /// The family's folder in the store.
    pub(super) dir: &'a str,
    /// The files that `manifest` no longer lists.
    pub(super) unlisted: &'a [String],
    /// The store files whose copies in the OS user font folder go too; `None` for all.
    pub(super) copies: Option<&'a [String]>,
}

/// Files moved out of a family folder. [`FontStore::put_removal_back`] puts them back.
pub(super) struct TakenOut<'a> {
    folder: &'a Folder,
    /// The temporary folder, held open so that the files can go back from it.
    pub(super) stage: Dir,
    /// Where each file was, and where it went.
    moved: Vec<(PathBuf, PathBuf)>,
    /// The ledger as it was, once the removal replaced it.
    ledger: Option<PathBuf>,
    /// The files stay out.
    pub(super) kept: bool,
    /// The removal failed, and its record has to stay: an earlier file of the fonts isn't kept yet.
    pub(super) needs_record: bool,
}

impl<'a> TakenOut<'a> {
    pub(super) fn new(folder: &'a Folder, stage: &Stage) -> Result<Self, Error> {
        let stage = open_stage(&stage.dir).map_err(io("opening the temporary folder"))?;
        Ok(Self { folder, stage, moved: Vec::new(), ledger: None, kept: false, needs_record: false })
    }

    /// Moves each file in the folder from the first path to the second; one that isn't there is
    /// skipped. It stops at one that can't be moved.
    pub(super) fn take(&mut self, moving: &[(PathBuf, PathBuf)], before: BeforeMove<'_>) -> Result<(), Error> {
        for (from, to) in moving {
            if self.folder.find(from).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
                continue;
            }
            before(from, to).and_then(|()| self.folder.move_out(from, &self.stage, to)).map_err(io(format!("removing {}", from.display())))?;
            self.moved.push((from.clone(), to.clone()));
        }
        Ok(())
    }

    /// Moves `to` back to `from`, never over something that took its place.
    fn put_back(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        self.folder.put_in(&self.stage, to, from)
    }
}

/// The store that the temporary folder `stage` is in.
fn store_of(stage: &Stage) -> &Path {
    stage.dir.ancestors().nth(STAGE_NAMES).unwrap_or(&stage.dir)
}

/// A file moved into a family folder.
struct MovedIn {
    dest: PathBuf,
    /// Where what it replaced went.
    backup: Option<PathBuf>,
    /// Whether it did move in.
    installed: bool,
    sha256: String,
    /// [`Folder::file_stamp`] of the file once it was moved in.
    stamp: Option<(u64, u64, SystemTime)>,
}

/// Staged files moved into a family folder, undone unless kept.
pub(super) struct Commit<'a> {
    folder: Folder,
    stage: &'a Stage,
    /// The temporary folder, held open so that the replaced files can go back from it.
    opened: Dir,
    created_folder: bool,
    moved: Vec<MovedIn>,
    /// The temporary folder has the record of the install.
    noted: bool,
    kept: bool,
}

impl<'a> Commit<'a> {
    /// Moves each file in `staged` into `folder` under its name. When one can't move, the others are
    /// undone as in [`Commit::undo`].
    pub(super) fn apply(mut folder: Folder, stage: &'a Stage, staged: &[Staged], before: BeforeMove<'_>) -> Result<Self, Error> {
        let opened = open_stage(&stage.dir).map_err(io("opening the temporary folder"))?;
        let created_folder = folder.create().map_err(io("creating the family folder"))?;
        let mut commit = Self { folder, stage, opened, created_folder, moved: Vec::new(), noted: false, kept: false };
        for file in staged {
            if let Err(error) = commit.move_in(file, staged, before) {
                return Err(commit.undo(error));
            }
        }
        Ok(commit)
    }

    /// Moves one of the files `staged` in, and what it replaces out.
    fn move_in(&mut self, Staged { name, path: from, sha256 }: &Staged, staged: &[Staged], before: BeforeMove<'_>) -> Result<(), Error> {
        let dest = self.folder.path().join(name);
        before(from, &dest).map_err(io(format!("installing {name}")))?;
        let mut backup = None;
        if self.folder.find(&dest).is_ok() {
            // So that the replaced file goes back when the process ends before the new one is in.
            if !self.noted {
                // The ones before this one are in the folder already.
                let written = |file: &Staged| find_staged(&self.opened, &file.path).ok()?.modified().ok().map(|time| time.into_std());
                let time = |i: usize, file| self.moved.get(i).map_or_else(|| written(file), |moved| moved.stamp.map(|(_, _, time)| time));
                let files = staged.iter().enumerate().map(|(i, file)| NewFile::new(&file.name, &file.sha256, time(i, file))).collect();
                note_install(store_of(self.stage), &self.folder, files, &self.opened)?;
                self.noted = true;
            }
            let old = self.stage.dir.join(old_name(name));
            self.folder.move_out(&dest, &self.opened, &old).map_err(io(format!("replacing {name}")))?;
            backup = Some(old);
        }
        let result = self.folder.move_in(&self.opened, from, &dest).map_err(io(format!("installing {name}")));
        // Listed also when the move failed, so that the undo puts the backup back.
        let stamp = self.folder.file_stamp(&dest);
        self.moved.push(MovedIn { dest, backup, installed: result.is_ok(), sha256: sha256.clone(), stamp });
        result
    }

    /// Whether the folder is still the one at its path, so that a reader finds the files.
    pub(super) fn in_place(&self) -> bool {
        self.folder.in_place()
    }

    /// Keeps the files, and gives the folder back.
    pub(super) fn keep(mut self) -> Folder {
        self.kept = true;
        // A replaced file has no place to go back to any more, also when the new one is removed later.
        forget_install(&self.opened);
        let names: Vec<&str> = self.moved.iter().filter_map(|moved| moved.dest.file_name()?.to_str()).collect();
        delete_superseded(store_of(self.stage), &self.folder, &names);
        self.take_folder()
    }

    /// After an install failed with `error`: takes the new files out, puts back what they replaced,
    /// and gives the error to return. What another program put in a new file's place stays there.
    /// What can't go back is kept in [`REMOVING`], and the error names the path.
    pub(super) fn undo<E: std::fmt::Display + From<Error>>(mut self, error: E) -> E {
        let Some((place, dest, restore)) = self.put_all_back() else { return error };
        let (dest, what) = (dest.display(), "Font installation failed");
        io(format!("{what} ({error}). Files that could not go back are kept for recovery in {place}. Failed while restoring {dest}"))(restore).into()
    }

    /// Undoes the moves, the last one first. Gives where the files are that can't go back, and the
    /// first one's path and error.
    fn put_all_back(&mut self) -> Option<(String, PathBuf, std::io::Error)> {
        self.kept = true;
        self.note_new_files();
        let (mut left, mut first) = (Vec::new(), None);
        for moved in std::mem::take(&mut self.moved).into_iter().rev() {
            for (staged, error) in self.put_back(&moved) {
                left.push(staged);
                first.get_or_insert_with(|| (moved.dest.clone(), error));
            }
        }
        let failed = first.map(|(dest, error)| (self.keep_for_recovery(&left), dest, error));
        if self.created_folder {
            self.take_folder().remove_if_empty();
        }
        failed
    }

    /// Records the new files, unless the record is there already, before the first one is taken out again: the next call
    /// then puts back another program's file that went out with them when the process ends.
    fn note_new_files(&mut self) {
        if self.noted || self.moved.is_empty() {
            return;
        }
        let new_file = |moved: &MovedIn| Some(NewFile::new(moved.dest.file_name()?.to_str()?, &moved.sha256, moved.stamp.map(|(_, _, time)| time)));
        let files = self.moved.iter().filter_map(new_file).collect();
        match note_install(store_of(self.stage), &self.folder, files, &self.opened) {
            Ok(()) => self.noted = true,
            Err(error) => log::warn!("the new fonts are deleted where they are: {error}"),
        }
    }

    /// Whether the file that was moved in is still there. One that was edited since isn't the store's to
    /// delete either.
    fn is_ours(&self, MovedIn { dest, installed, sha256, stamp, .. }: &MovedIn) -> bool {
        *installed
            && self.folder.file_stamp(dest) == *stamp
            && regular_file_sha256(&self.folder, dest).is_ok_and(|there| there.as_ref() == Some(sha256))
    }

    /// Moves a new file to the temporary folder, once the record is there, and gives its path there. One that can't
    /// move and that replaced nothing is deleted. Runs `before_move` once it was looked at, and `before_delete` when it
    /// didn't move.
    fn take_new_out(&self, moved: &MovedIn, before_move: &dyn Fn(), before_delete: &dyn Fn()) -> Option<PathBuf> {
        if !self.is_ours(moved) {
            return None;
        }
        before_move();
        let name = moved.dest.file_name().unwrap_or_default().to_string_lossy();
        let new = self.stage.dir.join(new_name(&name));
        if self.noted && self.folder.move_out(&moved.dest, &self.opened, &new).is_ok() {
            return Some(new);
        }
        before_delete();
        // The manifest won't list it. Another program can have replaced it since the first look.
        if moved.backup.is_none() && self.is_ours(moved) {
            let _ = self.folder.remove_file(&moved.dest);
        }
        None
    }

    /// Takes one new file out and puts back what it replaced. Gives each file that can't go back, as
    /// it is in the temporary folder.
    fn put_back(&self, moved: &MovedIn) -> Vec<(PathBuf, std::io::Error)> {
        let MovedIn { dest, backup, sha256, stamp, .. } = moved;
        let mut left = Vec::new();
        let mut aside = self.take_new_out(moved, &|| {}, &|| {});
        // Another program can have put its file there since the first look. The number isn't compared: on
        // some file systems it changes with the name.
        let is_new = |path: &Path| {
            let written = find_staged(&self.opened, path).ok().and_then(|there| there.modified().ok()).map(|time| time.into_std());
            let bytes = read_staged(&self.opened, path, MAX_FILE_BYTES).ok().flatten();
            written == stamp.map(|(_, _, time)| time) && bytes.is_some_and(|bytes| sha256_hex(&bytes) == *sha256)
        };
        if let Some(theirs) = aside.take_if(|new| !is_new(new))
            && let Err(e) = self.folder.put_in(&self.opened, &theirs, dest)
        {
            left.push((theirs, e));
        }
        if let Some(old) = backup
            && let Err(e) = self.folder.put_in(&self.opened, old, dest)
        {
            left.push((old.clone(), e));
            // The new file is better than none, where nothing else is.
            if let Some(new) = &aside {
                let _ = self.folder.put_in(&self.opened, new, dest);
            }
        }
        left
    }

    /// Moves `files` from the temporary folder, which is swept, to one in [`REMOVING`], and tells
    /// where they are. What can't move there is kept where it is ([`keep_for_user`]), and the sweep passes over
    /// the folder until the user took it. No other folder will do: font scans skip only these two.
    fn keep_for_recovery(&self, files: &[PathBuf]) -> String {
        let recovery = Stage::in_dir(&store_of(self.stage).join(REMOVING)).and_then(|stage| {
            let opened = open_stage(&stage.dir).map_err(io("opening the recovery folder"))?;
            Ok((opened, stage))
        });
        let (mut left, mut places) = (files.to_vec(), Vec::new());
        if let Ok((opened, stage)) = recovery {
            left.retain(|file| move_between(&self.opened, file, &opened).is_err());
            let place = opened.place();
            // Closes the folder, which is deleted with `stage` when nothing is in it.
            drop(opened);
            if left.len() < files.len() {
                places.push(place);
                stage.keep();
            }
        }
        if !left.is_empty() {
            self.stage.keep();
            // The record stays: it can say that they are kept, and the next call deletes one with no use.
            let keep = |file: &PathBuf| keep_for_user(&self.opened, file);
            let place = self.opened.place();
            places.push(match left.iter().map(keep).fold(Ok(()), std::io::Result::and) {
                Ok(()) => place,
                Err(error) => {
                    log::warn!("cannot record that the fonts in {place} are kept: {error}");
                    format!("{place} (move them soon: a later call can put them back or delete them)")
                }
            });
        }
        places.join(" and ")
    }

    fn take_folder(&mut self) -> Folder {
        std::mem::replace(&mut self.folder, Folder::ByPath(PathBuf::new()))
    }
}

impl Drop for Commit<'_> {
    fn drop(&mut self) {
        if !self.kept {
            let _ = self.put_all_back();
        }
    }
}

#[cfg(test)]
mod tests;
