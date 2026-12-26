//! The font store's on-disk transaction: the lock, the manifest, staging and committing files.

use std::fs::TryLockError;
use std::time::Duration;

use super::folder::{
    BeforeMove, Dir, Folder, STAGE_NAMES, create_staged, find_staged, move_staged, open_or_create_folder, open_stage, put_back, remove_stage,
    remove_staged, sweep_stages,
};
use super::os_fonts::LEDGER;
use super::{
    AtomicU64, Error, Family, File, FontFile, FontStore, Index, InstalledFamily, InstalledFile, LOCK, MANIFEST, MAX_MANIFEST_BYTES, Manifest,
    Ordering, Path, PathBuf, STAGING, STALE, SystemTime, Write, io, read_limited, safe_dir, safe_file_name,
};
use crate::cancel::Cancel;
use crate::language_packs::PackRemovalRoot;

const LOCK_POLL: Duration = Duration::from_millis(10);
/// The ledger's name in a removal's stage. Managed file names cannot start with a dot.
pub(super) const LEDGER_BACKUP: &str = ".os-fonts.json";

impl Manifest {
    /// Without entries that aren't safe to act on.
    fn safe(mut self) -> Self {
        self.families
            .retain(|f| safe_dir(&f.dir) && f.files.iter().all(|x| safe_file_name(&x.name)) && f.license_file.as_deref().is_none_or(safe_file_name));
        self
    }
}

impl FontStore {
    pub(super) fn rescan(&self) {
        if let Some(catalog) = &self.catalog {
            catalog.rescan();
        }
    }

    pub(crate) fn lock(&self) -> Result<File, Error> {
        self.lock_with_cancel(None)
    }

    pub(crate) fn lock_with_cancel(&self, cancel: Option<&Cancel>) -> Result<File, Error> {
        if cancel.is_some_and(Cancel::is_cancelled) {
            return Err(Error::Cancelled);
        }
        std::fs::create_dir_all(&self.dir).map_err(io("creating the font store folder"))?;
        let file = self.open_lock().map_err(io("locking the font store"))?;
        self.wait_for_lock(file, cancel)
    }

    /// [`FontStore::lock_with_cancel`] that makes no store folder: `None` when there is none.
    pub(super) fn lock_existing(&self, cancel: Option<&Cancel>) -> Result<Option<File>, Error> {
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

    fn wait_for_lock(&self, file: File, cancel: Option<&Cancel>) -> Result<File, Error> {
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
                            let _ = contended.send(());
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
                        let _ = contended.send(());
                    }
                    file.lock().map_err(io("locking the font store"))?;
                }
                Err(TryLockError::Error(e)) => return Err(io("locking the font store")(e)),
            }
        }
        self.sweep_committed_pack_removals();
        Ok(file)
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
        let manifest = Manifest { version: 1, families: manifest.families.clone() };
        let bytes = serde_json::to_vec_pretty(&manifest).map_err(|e| io("saving the manifest")(std::io::Error::other(e)))?;
        self.write_file(MANIFEST, &bytes)
    }

    /// Moves files out of `folder`, each from the first path to the second one, in `stage`, and
    /// records `removal`. When a step fails, everything goes back; what can't go back stays in
    /// `stage`, which the error names.
    pub(super) fn commit_removal(
        &self,
        stage: Stage,
        folder: &Folder,
        moving: &[(PathBuf, PathBuf)],
        removal: &Removal<'_>,
        before: BeforeMove<'_>,
    ) -> Result<(), Error> {
        let mut taken = TakenOut::new(folder, &stage)?;
        let result = taken.take(moving, before).and_then(|()| self.record_removal(&stage, &mut taken, removal));
        if !taken.kept {
            return result.map_err(|error| self.put_removal_back(stage, taken, error));
        }
        let in_place = taken.stage.in_place();
        // Closes the stage, which moves below.
        drop(taken);
        // What is at the path of a stage that was renamed isn't the store's.
        if result.is_err() || !in_place {
            stage.keep_for_recovery();
            return result;
        }
        // Committed removals can be swept like install stages if cleanup is interrupted.
        if let Ok(cleanup) = Stage::new(&self.dir) {
            // Windows doesn't move a folder while a file in it is mapped, but it moves the files.
            if move_staged((&stage.dir, STAGE_NAMES - 1), (&cleanup.dir.join("removal"), STAGE_NAMES)).is_err() {
                for (_, to) in moving {
                    let _ = to.file_name().map(|name| move_staged((to, STAGE_NAMES), (&cleanup.dir.join(name), STAGE_NAMES)));
                }
            }
        }
        result
    }

    /// Records the removal of the files in `taken`: an agent's ledger first, then the manifest,
    /// then the user's withdrawal of the copies in the OS user font folder. `taken` is kept once
    /// the manifest on disk no longer lists the files, also when the withdrawal failed and the
    /// earlier manifest can't be saved. Otherwise it goes back with [`FontStore::put_removal_back`].
    pub(super) fn record_removal(&self, stage: &Stage, taken: &mut TakenOut<'_>, removal: &Removal<'_>) -> Result<(), Error> {
        let Removal { manifest, source, name, copies } = *removal;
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
        self.write_manifest(manifest)?;
        let Err(error) = self.withdraw_for_removal(source, name, copies) else {
            taken.kept = true;
            return Ok(());
        };
        if let Err(restore) = self.write_manifest(&before) {
            // The manifest lists the files as removed, so they stay out, in the stage.
            taken.kept = true;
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

    /// Deletes the old folders in [`STAGING`], and nothing when a link is in its place.
    pub(crate) fn sweep_staging(&self) {
        sweep_stages(&self.dir.join(STAGING), |stage| {
            let modified = stage.modified().map(|t| t.into_std());
            modified.is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|d| d > STALE))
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
    remove_on_drop: bool,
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
                Ok(()) => return Ok(Self { dir: staging.join(name), remove_on_drop: true, recovery_cleanup: None }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
                Err(e) => return Err(io("creating a temporary folder")(e)),
            }
        }
        Err(io("creating a temporary folder")(last.unwrap_or_else(|| std::io::Error::other("no free name"))))
    }

    /// The caller places recovery data outside the ordinary download staging sweep.
    pub(crate) fn keep_for_recovery(mut self) -> Self {
        self.remove_on_drop = false;
        self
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
        self.remove_on_drop = true;
        Ok(self)
    }

    /// Borrow the capability used for recovery moves, rollback, and eventual cleanup.
    pub(crate) fn recovery_root(&self) -> std::io::Result<&PackRemovalRoot> {
        self.recovery_cleanup.as_ref().ok_or_else(|| std::io::Error::other("missing recovery capability"))
    }

    /// Writes a verified download as `<name>.part`, which no font scan picks up.
    pub(super) fn write(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, Error> {
        let path = self.dir.join(format!("{name}.part"));
        let write = || -> std::io::Result<()> {
            let mut f = create_staged(&open_stage(&self.dir)?, &path)?;
            f.write_all(bytes)?;
            f.sync_all()
        };
        write().map_err(io(format!("saving {name}")))?;
        Ok(path)
    }
}

impl Drop for Stage {
    /// Recovery cleanup uses its retained capability; ordinary download staging keeps its policy.
    fn drop(&mut self) {
        if self.remove_on_drop {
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
}

impl<'a> TakenOut<'a> {
    pub(super) fn new(folder: &'a Folder, stage: &Stage) -> Result<Self, Error> {
        let stage = open_stage(&stage.dir).map_err(io("opening the temporary folder"))?;
        Ok(Self { folder, stage, moved: Vec::new(), ledger: None, kept: false })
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

    fn put_back(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        // A link never goes back over something that took its place.
        let link = matches!(self.folder, Folder::ByPath(_)) && find_staged(&self.stage, to).is_ok_and(|m| m.is_symlink());
        if link { put_back(&self.stage, to, from) } else { self.folder.move_in(&self.stage, to, from) }
    }
}

/// Staged files moved into a family folder, undone unless kept.
pub(super) struct Commit {
    folder: Folder,
    /// The temporary folder, held open so that the replaced files can go back from it.
    stage: Dir,
    created_folder: bool,
    /// Each file moved in, and where the file it replaced went.
    moved: Vec<(PathBuf, Option<PathBuf>)>,
    kept: bool,
}

impl Commit {
    pub(super) fn apply(mut folder: Folder, stage: &Path, staged: &[(String, PathBuf)], before: BeforeMove<'_>) -> Result<Self, Error> {
        let opened = open_stage(stage).map_err(io("opening the temporary folder"))?;
        let created_folder = folder.create().map_err(io("creating the family folder"))?;
        let mut commit = Self { folder, stage: opened, created_folder, moved: Vec::new(), kept: false };
        for (name, from) in staged {
            let dest = commit.folder.path().join(name);
            before(from, &dest).map_err(io(format!("installing {name}")))?;
            let backup = if commit.folder.find(&dest).is_ok() {
                let b = stage.join(format!("{name}.old"));
                commit.folder.move_out(&dest, &commit.stage, &b).map_err(io(format!("replacing {name}")))?;
                Some(b)
            } else {
                None
            };
            if let Err(e) = commit.folder.move_in(&commit.stage, from, &dest) {
                if let Some(b) = &backup {
                    let _ = commit.folder.move_in(&commit.stage, b, &dest);
                }
                return Err(io(format!("installing {name}"))(e));
            }
            commit.moved.push((dest, backup));
        }
        Ok(commit)
    }

    /// Whether the folder is still the one at its path, so that a reader finds the files.
    pub(super) fn in_place(&self) -> bool {
        self.folder.in_place()
    }

    /// Keeps the files, and gives the folder back.
    pub(super) fn keep(mut self) -> Folder {
        self.kept = true;
        self.take_folder()
    }

    pub(super) fn undo(self) {}

    /// Moves `backup`, what the new file `dest` replaced, back over it, so that one of them is always
    /// there. A folder can't take a file's place, and on Windows a link to one can't either: the new
    /// file moves out first then, and comes back if what it replaced still can't. Neither goes over
    /// something made there meanwhile.
    fn restore(&self, backup: &Path, dest: &Path) -> std::io::Result<()> {
        let back = self.folder.move_in(&self.stage, backup, dest);
        // `put_back` goes by the path: on Windows the folder held can't leave it.
        let by_path = cfg!(windows) || matches!(self.folder, Folder::ByPath(_));
        let blocked = back.is_err()
            && by_path
            && find_staged(&self.stage, backup).is_ok_and(|m| !m.is_file())
            && self.folder.find(dest).is_ok_and(|m| m.is_file());
        if !blocked {
            return back;
        }
        let aside = backup.with_extension("new");
        self.folder.move_out(dest, &self.stage, &aside)?;
        put_back(&self.stage, backup, dest).inspect_err(|_| {
            let _ = put_back(&self.stage, &aside, dest);
        })
    }

    fn take_folder(&mut self) -> Folder {
        std::mem::replace(&mut self.folder, Folder::ByPath(PathBuf::new()))
    }
}

impl Drop for Commit {
    fn drop(&mut self) {
        if self.kept {
            return;
        }
        for (dest, backup) in self.moved.iter().rev() {
            let _ = match backup {
                Some(b) => self.restore(b, dest),
                None => self.folder.remove_file(dest),
            };
        }
        if self.created_folder {
            self.take_folder().remove_if_empty();
        }
    }
}
