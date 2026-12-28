//! Removals whose process ended before they were through. Each removal leaves a record in its
//! temporary folder before it takes a file out. The next call that locks the store reads the record:
//! while the manifest still lists the files they go back, and once it doesn't they are deleted. A
//! folder without a record is one a failed removal or install kept for recovery, and stays.
//!
//! What a removal that stopped can leave, and what the next call does:
//!
//! - Nothing but a part of the record, or no record yet: nothing was taken out, so the temporary folder
//!   goes.
//! - A file, a family's folder or a link that is out: it goes back, also when the folders above its place
//!   are gone. One that never went out, or is back already, is skipped.
//! - Something else in its place, or a place that leads into the temporary folder through a link:
//!   nothing moves or goes, and a later call tries again.
//! - A file that a later call removed while this one waited: it is deleted, and doesn't go back.
//! - An agent's change of the ledger: the entries it took out are listed again, but none that went since,
//!   and none once the user withdrew the family.
//! - A removal that was saved: what is still in the temporary folder is deleted. The manifest names the
//!   folder from the write that saved the removal ([`Manifest::removed`]), and the record says so too
//!   ([`SAVED`]), so that nothing goes back into a family that was installed again.
//!
//! Each step of that can fail. What it leaves, and what the next call does:
//!
//! - [`REMOVING`], a temporary folder or a record can't be read: it stays as it is, and a later call tries
//!   again.
//! - The manifest is missing or can't be read: nothing tells what was saved, so nothing moves or goes, also
//!   for a record that is marked. Nothing here writes the manifest. Its next write leaves out the folders
//!   that are gone.
//! - The record can't be marked: the manifest still names the folder. The mark counts where the manifest
//!   lost the name, as when an app with an earlier version of this crate wrote it.
//! - A file can't be deleted: it stays with the record, and a later call deletes it.
//! - A file can't go back: it stays with the record. A later call skips those that are back.
//! - A file is back, but its name in the temporary folder can't be deleted: the ledger is restored all the
//!   same, the record stays, and a later call deletes that name.
//! - The ledger can't be written: the files are back, and the record and the ledger's backup stay. A later
//!   call lists the entries.
//! - The ledger's backup can't be deleted: it is emptied, and an empty one counts for nothing. When that
//!   fails too, the record stays, and a later call tries again.
//! - The record can't be deleted: it is emptied, and an empty one counts for nothing. When that fails too, a
//!   later call finds nothing else to do for it and tries again. Where a failed removal kept its files, the
//!   later call settles them as if that removal had stopped.
//! - The temporary folder can't be deleted: it is empty, or holds only what was emptied, and a later call
//!   deletes it.
//! - The user withdraws the family and the backup can't be found or emptied: the copies are gone, and the
//!   withdrawal returns the error, so that the user tries again.

use std::cell::LazyCell;

use cap_primitives::fs::Metadata;
use serde::{Deserialize, Serialize};

use super::super::folder::{append_staged, empty_staged, make_again, open_folder, put_back};
use super::super::own::{is_own_source, same_face};
use super::{
    Dir, Error, Folder, FontStore, InstalledFamily, LEDGER_BACKUP, MANIFEST, MAX_MANIFEST_BYTES, Manifest, Path, PathBuf, REMOVING, Removal,
    STAGE_NAMES, Stage, Write, create_staged, find_staged, io, open_stage, read_limited, read_staged, remove_staged, safe_dir, safe_file_name,
};
use crate::store::os_fonts::MAX_LEDGER_BYTES;

/// The record's name in a removal's stage. Managed file names cannot start with a dot.
const RECORD: &str = ".removal.json";
/// What the record gets at its end once the removal was saved. The JSON before it has no line break.
const SAVED: u8 = b'\n';
/// The name a whole family folder, or a link in its place, has in a removal's stage.
pub(in crate::store) const WHOLE: &str = "removed";

/// What a removal takes out of the store.
#[derive(Serialize, Deserialize)]
pub(in crate::store) struct Record {
    source: String,
    family: String,
    /// The family's folder in the store.
    dir: String,
    /// The files the manifest no longer lists once the removal is saved.
    unlisted: Vec<String>,
    /// The files taken out of the folder, which keep their names in the stage. `None` when the
    /// folder itself, or a link in its place, is taken out as [`WHOLE`].
    files: Option<Vec<String>>,
    /// The store files whose entries in the ledger go too; `None` for all of the family.
    copies: Option<Vec<String>>,
    /// The removal was saved ([`SAVED`]).
    #[serde(skip)]
    is_saved: bool,
}

impl Record {
    /// `in_ledger` are the family's store files in the ledger. A caller can name any others, so only these
    /// are written.
    fn new(store: &Path, removal: &Removal<'_>, moving: &[(PathBuf, PathBuf)], in_ledger: Vec<String>) -> Self {
        let folder = store.join(removal.dir);
        let name = |(from, _): &(PathBuf, PathBuf)| {
            if *from == folder {
                return None;
            }
            from.file_name().map(|name| name.to_string_lossy().into_owned())
        };
        Self {
            source: removal.source.to_owned(),
            family: removal.name.to_owned(),
            dir: removal.dir.to_owned(),
            unlisted: removal.unlisted.to_vec(),
            files: moving.iter().map(name).collect(),
            copies: removal.copies.map(|copies| in_ledger.into_iter().filter(|name| copies.contains(name)).collect()),
            is_saved: false,
        }
    }

    /// Writes the record in the temporary folder at `dir`, open as `stage`.
    pub(super) fn save(&self, stage: &Dir, dir: &Path) -> Result<(), Error> {
        let write = || -> std::io::Result<()> {
            let mut file = create_staged(stage, &dir.join(RECORD))?;
            file.write_all(&serde_json::to_vec(self)?)?;
            file.sync_all()
        };
        write().map_err(io("recording the removal"))
    }

    /// `None` when there is none, or one that isn't safe to act on.
    fn read(stage: &Dir, dir: &Path) -> std::io::Result<Option<Self>> {
        match read_staged(stage, &dir.join(RECORD), MAX_MANIFEST_BYTES) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            read => Ok(read?.and_then(|bytes| Self::parse(&bytes))),
        }
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut record: Self = serde_json::from_slice(bytes).ok()?;
        record.is_saved = bytes.ends_with(&[SAVED]);
        let mut names = record.files.iter().flatten().chain(&record.unlisted);
        let safe = safe_dir(&record.dir) && names.all(|name| safe_file_name(name));
        safe.then_some(record)
    }

    /// The manifest's entry of the family while the removal isn't saved; `None` once it is.
    fn unsaved<'m>(&self, manifest: &'m Manifest) -> Option<&'m InstalledFamily> {
        let family = manifest.families.iter().find(|f| f.is(&self.source, &self.family))?;
        // A folder or a link goes out with the whole entry.
        let whole = self.files.is_none() || self.unlisted.is_empty();
        let listed = whole || family.files.iter().any(|f| self.unlisted.contains(&f.name));
        listed.then_some(family)
    }

    /// Whether the manifest listed the file `name` when this removal began, and `family`, its entry now,
    /// doesn't: a later removal took it out. An earlier build of an app's style goes with the file
    /// that was listed for the style.
    fn is_removed_later(&self, family: &InstalledFamily, name: &String) -> bool {
        let of_its_style = || self.unlisted.iter().find(|file| is_own_source(&self.source) && same_face(file, name));
        let was_listed = self.unlisted.iter().find(|file| *file == name).or_else(of_its_style);
        was_listed.is_some_and(|file| !family.files.iter().any(|f| f.name == *file))
    }

    /// Whether the removal takes the entry of the store file `name` out of the ledger.
    fn takes_entry_out(&self, name: &String) -> bool {
        self.copies.as_ref().is_none_or(|copies| copies.contains(name))
    }

    /// Whether what the removal took out, `there` in its stage, is the store's to delete. A folder with a
    /// file's name isn't, and only a link goes out of an app's family whole.
    fn is_the_stores(&self, there: &Metadata) -> bool {
        if self.files.is_some() { !there.is_dir() } else { there.is_symlink() || !is_own_source(&self.source) }
    }

    /// Deletes what the removal, which was saved, took out of the store, in its stage at `dir`, open as
    /// `stage`, and tells whether nothing of it is left there. The record says so from the start, and goes
    /// last: the next call that locks the store tries again what can't be deleted now.
    pub(in crate::store) fn finish(&self, stage: &Dir, dir: &Path) -> bool {
        if !self.is_saved
            && let Err(error) = append_staged(stage, &dir.join(RECORD), &[SAVED])
        {
            log::warn!("cannot mark the font removal in {} as saved: {error}", dir.display());
        }
        let whole = [WHOLE.to_owned()];
        let mut is_gone = true;
        for name in self.files.as_deref().unwrap_or(&whole) {
            let staged = dir.join(name);
            let removed = match find_staged(stage, &staged) {
                Ok(there) if !self.is_the_stores(&there) => Ok(()),
                Ok(there) if there.is_dir() => stage.remove_dir_all(Path::new(name)),
                Ok(_) => remove_staged(stage, &staged),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(e) => Err(e),
            };
            if let Err(error) = removed {
                log::warn!("cannot delete the removed fonts in {}: {error}", dir.display());
                is_gone = false;
            }
        }
        if !is_gone {
            return false;
        }
        if let Err(error) = remove_or_empty(stage, &dir.join(LEDGER_BACKUP)) {
            log::warn!("cannot delete the OS font ledger's backup in {}: {error}", dir.display());
            return false;
        }
        forget(stage, dir);
        true
    }

    /// Once [`Record::put_back`] put everything back, deletes the names that files and links can still have in
    /// the stage at `dir`, open as `stage` ([`Dir::rename_new`]).
    fn drop_second_names(&self, stage: &Dir, dir: &Path) -> std::io::Result<()> {
        for name in self.files.as_deref().unwrap_or(&[WHOLE.to_owned()]) {
            let staged = dir.join(name);
            if is_staged(stage, &staged)? {
                remove_staged(stage, &staged)?;
            }
        }
        Ok(())
    }

    /// Moves what is in the stage at `dir`, open as `stage`, back into the store, never over
    /// something that took its place. A file that a later removal took out of the manifest is deleted
    /// instead. The first error is returned once the others are back.
    fn put_back(&self, store: &Path, family: &InstalledFamily, stage: &Dir, dir: &Path) -> std::io::Result<()> {
        let path = store.join(&self.dir);
        let Some(files) = &self.files else {
            // Only a link goes out of an app's family whole. The files in a folder there aren't the store's.
            let is_removed = |name: &&String| !is_own_source(&self.source) && self.is_removed_later(family, name);
            return put_folder_back(stage, &dir.join(WHOLE), &path, self.unlisted.iter().filter(is_removed));
        };
        // The files a link leads to aren't the store's.
        let mut folder = if is_own_source(&self.source) { Folder::hold(&path)? } else { Folder::ByPath(path.clone()) };
        let mut result = Ok(());
        for name in files.iter().rev() {
            let staged = dir.join(name);
            let back = is_staged(stage, &staged).and_then(|there| match (there, self.is_removed_later(family, name)) {
                (false, _) => Ok(()),
                (true, true) => remove_staged(stage, &staged),
                (true, false) => put_file_back(&mut folder, stage, &staged, &path.join(name)),
            });
            result = result.and(back);
        }
        result
    }
}

/// Moves `staged`, in the temporary folder open as `stage`, back to `to` in `folder`, which is made again
/// if it is gone. The file can have both names afterwards, also when an earlier move back was cut short
/// ([`Record::drop_second_names`]).
fn put_file_back(folder: &mut Folder, stage: &Dir, staged: &Path, to: &Path) -> std::io::Result<()> {
    folder.make_again(stage)?;
    match folder.put_in(stage, staged, to) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && folder.has_second_name(stage, staged, to) => Ok(()),
        moved => moved,
    }
}

/// Moves `staged`, a family's folder or a link in its place, in the temporary folder open as `stage`,
/// back to `path`. The folder above it is made again if it is gone. The files named in `removed` are
/// deleted from the folder first, and what a link leads to stays. A move back that was cut short can leave
/// an empty folder at `path`, which gives way, or the same link, which stays.
fn put_folder_back<'a>(stage: &Dir, staged: &Path, path: &Path, removed: impl Iterator<Item = &'a String>) -> std::io::Result<()> {
    if !is_staged(stage, staged)? {
        return Ok(());
    }
    if let Some(above) = path.parent() {
        make_again(above, stage)?;
    }
    if find_staged(stage, staged)?.is_symlink() {
        let is_same = std::fs::read_link(path).is_ok_and(|target| std::fs::read_link(staged).is_ok_and(|staged| staged == target));
        return if is_same { Ok(()) } else { put_back(stage, staged, path) };
    }
    remove_from_staged_folder(stage, removed)?;
    if std::fs::symlink_metadata(path).is_ok_and(|there| there.is_dir()) {
        // Fails, and leaves the folder, when it holds anything.
        let _ = std::fs::remove_dir(path);
    }
    put_back(stage, staged, path)
}

/// Deletes the files `names` from the family's folder in the temporary folder open as `stage`. One that
/// isn't there is skipped, and so is a folder with a file's name, which isn't the store's.
fn remove_from_staged_folder<'a>(stage: &Dir, names: impl Iterator<Item = &'a String>) -> std::io::Result<()> {
    let mut names = names.map(Path::new).peekable();
    if names.peek().is_none() {
        return Ok(());
    }
    // Closed at the end: Windows doesn't move a folder that is held open.
    let folder = stage.open_dir(Path::new(WHOLE))?;
    for name in names {
        if is_staged(&folder, name)? && !find_staged(&folder, name)?.is_dir() {
            remove_staged(&folder, name)?;
        }
    }
    Ok(())
}

/// Whether something is at `path` in the temporary folder open as `stage`.
fn is_staged(stage: &Dir, path: &Path) -> std::io::Result<bool> {
    match find_staged(stage, path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Deletes the record in the temporary folder at `dir`, open as `stage`, which then stays as it is.
pub(in crate::store) fn forget(stage: &Dir, dir: &Path) {
    if let Err(error) = remove_or_empty(stage, &dir.join(RECORD)) {
        log::warn!("cannot delete the record of the font removal in {}: {error}", dir.display());
    }
}

/// Deletes the store's own file at `path` in the temporary folder open as `stage`, if it is there. One that
/// can't be deleted is emptied, and no call acts on an empty one.
fn remove_or_empty(stage: &Dir, path: &Path) -> std::io::Result<()> {
    if remove_staged(stage, path).is_ok() || matches!(is_staged(stage, path), Ok(false)) {
        return Ok(());
    }
    empty_staged(stage, path)
}

/// Whether the temporary folder open as `stage` holds nothing but a record and an emptied backup of the
/// ledger, or nothing at all. A backup that isn't empty is one a failed removal kept.
fn holds_nothing_kept(stage: &Dir) -> bool {
    let is_emptied = || find_staged(stage, Path::new(LEDGER_BACKUP)).is_ok_and(|backup| backup.is_file() && backup.len() == 0);
    stage.names().is_ok_and(|names| names.iter().all(|name| name == RECORD || (name == LEDGER_BACKUP && is_emptied())))
}

impl FontStore {
    /// Records `removal`, which moves the files in `moving`, in the temporary folder at `dir`, open as
    /// `stage`, before the first one moves.
    pub(in crate::store) fn note_removal(
        &self,
        removal: &Removal<'_>,
        moving: &[(PathBuf, PathBuf)],
        stage: &Dir,
        dir: &Path,
    ) -> Result<Record, Error> {
        let record = Record::new(&self.dir, removal, moving, self.shared_store_files(removal.source, removal.name)?);
        record.save(stage, dir)?;
        Ok(record)
    }

    /// Finishes or undoes each removal whose process ended before it was through. Called only with the
    /// store locked, so no removal that left a record is still running.
    pub(super) fn settle_unfinished_removals(&self) {
        let removing = self.dir.join(REMOVING);
        let Ok(stages) = open_folder(&removing, STAGE_NAMES - 1) else { return };
        let on_disk = LazyCell::new(|| self.manifest_on_disk());
        let mut changed = false;
        for id in stages.names().unwrap_or_default() {
            let Some(id) = id.to_str().filter(|id| Stage::valid_name(id)) else { continue };
            let dir = removing.join(id);
            let Ok(stage) = open_stage(&dir) else { continue };
            let Ok(record) = Record::read(&stage, &dir) else { continue };
            if record.is_none() && !holds_nothing_kept(&stage) {
                continue;
            }
            // Without it nothing tells whether a removal was saved.
            let Some(manifest) = &*on_disk else { break };
            let Some(record) = record else {
                let _ = remove_staged(&stage, &dir.join(LEDGER_BACKUP));
                forget(&stage, &dir);
                drop(stage);
                let _ = stages.remove_dir(Path::new(id));
                continue;
            };
            // Once saved, it stays saved, also when the family was installed again.
            let is_saved = record.is_saved || manifest.removed.iter().any(|saved| saved == id);
            let Some(family) = record.unsaved(manifest).filter(|_| !is_saved) else {
                if record.finish(&stage, &dir) {
                    drop(stage);
                    let _ = stages.remove_dir(Path::new(id));
                }
                continue;
            };
            changed = true;
            if let Err(error) = self.undo_removal(&record, family, &stage, &dir) {
                // The record stays, so the next call tries again.
                log::warn!("cannot undo the unfinished font removal in {}: {error}", dir.display());
                continue;
            }
            drop(stage);
            let _ = stages.remove_dir(Path::new(id));
        }
        if changed {
            self.rescan();
        }
    }

    /// The manifest; `None` when there is none or it can't be read.
    fn manifest_on_disk(&self) -> Option<Manifest> {
        let bytes = read_limited(&self.dir.join(MANIFEST), MAX_MANIFEST_BYTES)?;
        Some(serde_json::from_slice::<Manifest>(&bytes).ok()?.safe())
    }

    /// As the user withdraws the family, with the store locked: a removal of it that is undone later no
    /// longer lists it in the ledger again. An error, once the others are done, when that can't be made
    /// sure of for one of the temporary folders.
    pub(in crate::store) fn forget_ledger_backups(&self, source: &str, name: &str) -> Result<(), Error> {
        let removing = self.dir.join(REMOVING);
        let failed = |dir: &Path| io(format!("withdrawing {name} for good, past the unfinished font removal in {}", dir.display()));
        let stages = match open_folder(&removing, STAGE_NAMES - 1) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            opened => opened.map_err(failed(&removing))?,
        };
        // A removal that was saved is never undone.
        let saved = self.manifest_on_disk().map(|manifest| manifest.removed).unwrap_or_default();
        let forget_in = |id: &str, dir: &Path| -> std::io::Result<()> {
            // The store makes only folders here.
            if saved.iter().any(|saved| saved == id) || !stages.find(Path::new(id))?.is_dir() {
                return Ok(());
            }
            let stage = open_stage(dir)?;
            let is_of_family = |record: Record| !record.is_saved && record.source == source && record.family.to_lowercase() == name.to_lowercase();
            if Record::read(&stage, dir)?.is_some_and(is_of_family) { remove_or_empty(&stage, &dir.join(LEDGER_BACKUP)) } else { Ok(()) }
        };
        let mut result = Ok(());
        for id in stages.names().map_err(failed(&removing))? {
            let Some(id) = id.to_str().filter(|id| Stage::valid_name(id)) else { continue };
            let dir = removing.join(id);
            result = result.and(forget_in(id, &dir).map_err(failed(&dir)));
        }
        result
    }

    /// Puts back the files of a removal that was not saved, and the references an agent's removal
    /// took out of the ledger, then empties the stage.
    fn undo_removal(&self, record: &Record, family: &InstalledFamily, stage: &Dir, dir: &Path) -> Result<(), Error> {
        record.put_back(&self.dir, family, stage, dir).map_err(io(format!("restoring {}", record.dir)))?;
        let backup = dir.join(LEDGER_BACKUP);
        if is_staged(stage, &backup).map_err(io("reading the OS font ledger's backup"))? {
            let bytes = read_staged(stage, &backup, MAX_LEDGER_BYTES).map_err(io("reading the OS font ledger's backup"))?;
            let is_back = |name: &String| record.takes_entry_out(name) && !record.is_removed_later(family, name);
            self.relist_in_ledger(&bytes.unwrap_or_default(), &record.source, &record.family, &is_back)?;
            remove_or_empty(stage, &backup).map_err(io("deleting the OS font ledger's backup"))?;
        }
        record.drop_second_names(stage, dir).map_err(io("deleting what is back from the temporary folder"))?;
        forget(stage, dir);
        Ok(())
    }
}
