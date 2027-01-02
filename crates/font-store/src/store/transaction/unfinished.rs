//! Removals whose process ended before they were through. Each removal leaves a record in its
//! temporary folder before it takes a file out. The next call that locks the store reads the record:
//! once the removal was saved the files are deleted, and until then they go back. A folder without a
//! record is one a failed removal or install kept for recovery, and stays.
//!
//! Only two things show that a removal was saved: the manifest names its folder ([`Manifest::removed`]), or
//! the record is marked ([`SAVED`]). That the manifest doesn't list the family shows nothing, as one that
//! was lost and started again, or an older copy of it, doesn't either.
//!
//! What a removal that stopped can leave, and what the next call does:
//!
//! - Nothing but a part of the record, or no record yet: nothing was taken out, so the temporary folder
//!   goes.
//! - A file, a family's folder or a link that is out: it goes back, also when the folders above its place
//!   are gone. One that never went out, or is back already, is skipped.
//! - Something else in its place, or a place that leads into the temporary folder through a link:
//!   nothing moves or goes, and a later call tries again.
//! - A file that a later call removed while this one waited: it is deleted, and doesn't go back. The write
//!   that no longer listed it says so in the manifest ([`Manifest::dropped`]), and names the whole folder in
//!   [`Manifest::removed`] when the family went.
//! - An agent's change of the ledger: the entries it took out are listed again, but none that went since,
//!   and none once the user withdrew the family.
//! - A removal that was saved, but whose copies in the OS user font folder may still be there: they are
//!   withdrawn as the removal would have, except those of a file that is installed again. Then the record is
//!   marked.
//! - A removal that was saved: what is still in the temporary folder is deleted. The manifest names the
//!   folder from the write that saved the removal, and the record says so too, so that nothing goes back
//!   into a family that was installed again.
//! - Any of these, and the manifest was lost and started again since: unless the record is marked, the files
//!   go back, and the family is as every other one that the new manifest doesn't list. A file that was
//!   installed again meanwhile stays, and the same one in the temporary folder goes.
//! - Any of these, and an install that had stopped before it still has an earlier file of the same font: that
//!   file goes when this removal was saved, and waits until then (`unfinished_installs`).
//!
//! Each step of that can fail. What it leaves, and what the next call does:
//!
//! - [`REMOVING`], a temporary folder or a record can't be read: it stays as it is, and a later call tries
//!   again.
//! - The manifest is missing or can't be read: nothing tells what was saved, so nothing moves or goes, also
//!   for a record that is marked. Nothing here writes the manifest. Its next write leaves out the folders
//!   that are gone.
//! - The copies in the OS user font folder can't be withdrawn, as by an agent, or by an app that can't change
//!   that folder: everything stays, and a later call tries again. Copies that went before one that can't are
//!   gone, and the catalog is scanned again.
//! - The record can't be marked: the manifest still names the folder. The mark counts where the manifest
//!   lost the name, as when an app with an earlier version of this crate wrote it.
//! - A record can't be read as another call removes the same files: nothing says later that they were removed,
//!   so they go back.
//! - A record is damaged and fonts are in its folder: the folder stays as it is, for the user.
//! - A file can't be deleted: it stays with the record, and a later call deletes it.
//! - A file can't go back: it stays with the record. A later call skips those that are back.
//! - A file is back, but its name in the temporary folder can't be deleted: the ledger is restored all the
//!   same, the record stays, and a later call deletes that name.
//! - The ledger can't be written: the files are back, and the record and the ledger's backup stay. A later
//!   call lists the entries.
//! - The ledger's backup can't be deleted: it is emptied, and an empty one counts for nothing. When that
//!   fails too, the record stays, and a later call tries again.
//! - The manifest is saved, but not flushed: a power loss can bring the earlier one back, which lists the files.
//!   They stay with the record, and a later call flushes the manifest before it deletes anything.
//! - The record can't be deleted: it is emptied, and an empty one counts for nothing. When that fails too, a
//!   later call finds nothing else to do for it and tries again.
//! - A failed removal kept its files, but its record can't be deleted or emptied, or an earlier file of the same
//!   fonts can't be kept yet: the record says that the removal's files are kept ([`KEPT`]), or a file beside its
//!   folder does, and the record stays until that file is too. A later call only tries that. When nothing can say
//!   it, the later call settles the files as if that removal had stopped, and keeps the earlier file first
//!   (`unfinished_installs`).
//! - The temporary folder can't be deleted: it is empty, or holds only what was emptied, and a later call
//!   deletes it.
//! - The user withdraws the family and the backup can't be found or emptied: the copies are gone, and the
//!   withdrawal returns the error, so that the user tries again.

use std::cell::LazyCell;
use std::collections::BTreeSet;

use cap_primitives::fs::Metadata;
use serde::{Deserialize, Serialize};

use super::super::folder::{append_staged, empty_staged, make_again, open_folder, put_back};
use super::super::own::{is_own_source, same_face};
use super::unfinished_installs::{WaitingFile, delete_waiting, keep_waiting, waiting_files};
use super::{
    Dir, Error, Folder, FontStore, InstalledFamily, LEDGER_BACKUP, MANIFEST, MAX_MANIFEST_BYTES, Manifest, Path, PathBuf, REMOVING, Removal,
    STAGE_NAMES, Settled, Stage, Withdrawn, Write, create_staged, find_staged, io, open_stage, read_limited, read_staged, remove_staged, safe_dir,
    safe_file_name,
};
use crate::index::MAX_FILE_BYTES;
use crate::language_packs::flush_record;
use crate::store::Caller;
use crate::store::os_fonts::MAX_LEDGER_BYTES;

/// The record's name in a removal's stage. Managed file names cannot start with a dot.
const RECORD: &str = ".removal.json";
/// What the record gets at its end once the removal was saved and its copies in the OS user font folder were
/// withdrawn. The JSON before it has no line break.
const SAVED: u8 = b'\n';
/// What the record gets at its end when the removal failed and its files stay for the user, but the record can't go: not
/// each earlier file that waited to go back stays yet, or the record can't be deleted.
const KEPT: u8 = b'\t';
/// The name a whole family folder, or a link in its place, has in a removal's stage.
pub(in crate::store) const WHOLE: &str = "removed";

/// What a removal takes out of the store.
#[derive(Serialize, Deserialize)]
pub(in crate::store) struct Record {
    source: String,
    family: String,
    /// The family's folder in the store.
    dir: String,
    /// The files the manifest listed, and no longer lists once the removal is saved.
    unlisted: Vec<String>,
    /// The files taken out of the folder, which keep their names in the stage. `None` when the
    /// folder itself, or a link in its place, is taken out as [`WHOLE`].
    files: Option<Vec<String>>,
    /// The store files whose entries in the ledger go too; `None` for all of the family.
    copies: Option<Vec<String>>,
    /// The earlier files of the same fonts that installs which had stopped still had, and that go too.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    waiting: Vec<WaitingFile>,
    /// The removal was saved, and its copies withdrawn ([`SAVED`]).
    #[serde(skip)]
    is_saved: bool,
    /// The removal failed, and its files stay for the user ([`KEPT`]).
    #[serde(skip)]
    is_kept: bool,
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
        let mut record = Self {
            source: removal.source.to_owned(),
            family: removal.name.to_owned(),
            dir: removal.dir.to_owned(),
            unlisted: removal.unlisted.to_vec(),
            files: moving.iter().map(name).collect(),
            copies: removal.copies.map(|copies| in_ledger.into_iter().filter(|name| copies.contains(name)).collect()),
            waiting: Vec::new(),
            is_saved: false,
            is_kept: false,
        };
        record.waiting = waiting_files(store, removal.dir, &|name, is_folder| record.takes_out(name, is_folder));
        record
    }

    /// Keeps the earlier files that waited to go back for the user, with what the removal took out, in the
    /// temporary folder at `dir`, open as `stage`. Tells whether the record has no use any more. Otherwise it says
    /// from now on that the removal's files are kept, and has to stay so that a later call tries again.
    pub(super) fn keep_waiting(&self, store: &Path, stage: &Dir, dir: &Path) -> bool {
        if keep_waiting(store, &self.waiting, Some(stage)) {
            return true;
        }
        if !self.is_kept
            && let Err(error) = mark_kept(stage, dir)
        {
            log::warn!("cannot mark the files of the font removal in {} as kept: {error}", dir.display());
        }
        false
    }

    /// Deletes the earlier files that waited to go back, once the removal was saved.
    pub(super) fn delete_waiting(&self, store: &Path) -> std::io::Result<()> {
        delete_waiting(store, &self.waiting)
    }

    /// Whether what was at `name` in the family's folder goes with the removal: anything in a folder or a link
    /// that goes whole. Else no folder with a file's name, any file of an app's family that goes, and the files
    /// that go, with other builds of the styles of an app's.
    fn takes_out(&self, name: &str, is_folder: bool) -> bool {
        let Some(files) = &self.files else { return true };
        let is_own = is_own_source(&self.source);
        let goes = |file: &String| file == name || (is_own && same_face(file, name));
        !is_folder && ((is_own && self.copies.is_none()) || files.iter().chain(&self.unlisted).any(goes))
    }

    /// Writes the record in the temporary folder at `dir`, open as `stage`.
    pub(super) fn save(&self, stage: &Dir, dir: &Path) -> Result<(), Error> {
        // One can be left of an earlier folder with this name.
        let _ = std::fs::remove_file(kept_mark(dir));
        let write = || -> std::io::Result<()> {
            let mut file = create_staged(stage, &dir.join(RECORD))?;
            file.write_all(&serde_json::to_vec(self)?)?;
            file.sync_all()
        };
        write().map_err(io("recording the removal"))
    }

    /// `None` when there is none, or one that isn't safe to act on.
    fn read(stage: &Dir, dir: &Path) -> std::io::Result<Option<Self>> {
        let mut record = match read_staged(stage, &dir.join(RECORD), MAX_MANIFEST_BYTES) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            read => read?.and_then(|bytes| Self::parse(&bytes)),
        };
        if let Some(record) = &mut record {
            record.is_kept |= !std::fs::symlink_metadata(kept_mark(dir)).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
        }
        Ok(record)
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut record: Self = serde_json::from_slice(bytes).ok()?;
        record.is_saved = bytes.ends_with(&[SAVED]);
        record.is_kept = bytes.ends_with(&[KEPT]);
        let mut names = record.files.iter().flatten().chain(&record.unlisted);
        let safe = safe_dir(&record.dir) && names.all(|name| safe_file_name(name)) && record.waiting.iter().all(WaitingFile::is_safe);
        safe.then_some(record)
    }

    /// The family's entry in `manifest`.
    fn family_in<'m>(&self, manifest: &'m Manifest) -> Option<&'m InstalledFamily> {
        manifest.families.iter().find(|f| f.is(&self.source, &self.family))
    }

    /// Whether each file that this removal was to take out of the manifest went since, `dropped` by later
    /// writes. A folder or a link goes out with the whole entry instead.
    fn is_all_dropped(&self, dropped: &BTreeSet<String>) -> bool {
        self.files.is_some() && !self.unlisted.is_empty() && self.unlisted.iter().all(|name| dropped.contains(name))
    }

    /// Whether the manifest listed the file `name` when this removal began, and a later write `dropped` it.
    /// An earlier build of an app's style goes with the file that was listed for the style.
    fn is_removed_later(&self, dropped: &BTreeSet<String>, name: &String) -> bool {
        let of_its_style = || self.unlisted.iter().find(|file| is_own_source(&self.source) && same_face(file, name));
        let was_listed = self.unlisted.iter().find(|file| *file == name).or_else(of_its_style);
        was_listed.is_some_and(|file| dropped.contains(file))
    }

    /// Whether `now`, the family's entry in the manifest, has the file `name`, or for an app's family another
    /// build of its style: its copy in the OS user font folder is the installed family's.
    fn is_installed_again(&self, now: &InstalledFamily, name: &str) -> bool {
        now.files.iter().any(|f| f.name == name || (is_own_source(&self.source) && same_face(&f.name, name)))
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

    /// Deletes what the removal, which was saved and whose copies were withdrawn, took out of the store, in its
    /// stage at `dir`, open as `stage`, and the earlier files that waited to go back. Tells whether nothing of
    /// it is left. The record says so from the start, and goes last: the next call that locks the store tries
    /// again what can't be deleted now.
    pub(in crate::store) fn finish(&self, store: &Path, stage: &Dir, dir: &Path) -> bool {
        if !self.is_saved {
            // A power loss can still bring the earlier manifest back, which lists the files. The mark, which is
            // flushed on its own, would then delete them.
            if let Err(error) = flush_record(&store.join(MANIFEST)) {
                log::warn!("the removed fonts in {} stay until the manifest is flushed: {error}", dir.display());
                return false;
            }
            if let Err(error) = append_staged(stage, &dir.join(RECORD), &[SAVED]) {
                log::warn!("cannot mark the font removal in {} as saved: {error}", dir.display());
            }
        }
        let whole = [WHOLE.to_owned()];
        let mut is_gone = true;
        if let Err(error) = self.delete_waiting(store) {
            log::warn!("cannot delete the earlier files of the fonts removed in {}: {error}", dir.display());
            is_gone = false;
        }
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
    /// something that took its place. A file that a later write `dropped` from the manifest is deleted
    /// instead. The first error is returned once the others are back.
    fn put_back(&self, store: &Path, dropped: &BTreeSet<String>, stage: &Dir, dir: &Path) -> std::io::Result<()> {
        let path = store.join(&self.dir);
        let Some(files) = &self.files else {
            // Only a link goes out of an app's family whole. The files in a folder there aren't the store's.
            let is_removed = |name: &&String| !is_own_source(&self.source) && self.is_removed_later(dropped, name);
            return put_folder_back(stage, &dir.join(WHOLE), &path, self.unlisted.iter().filter(is_removed));
        };
        // The files a link leads to aren't the store's.
        let mut folder = if is_own_source(&self.source) { Folder::hold(&path)? } else { Folder::ByPath(path.clone()) };
        let mut result = Ok(());
        for name in files.iter().rev() {
            let staged = dir.join(name);
            let back = is_staged(stage, &staged).and_then(|there| match (there, self.is_removed_later(dropped, name)) {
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
/// ([`Record::drop_second_names`]), and so can one whose copy is at `to`, as when it was installed again.
pub(super) fn put_file_back(folder: &mut Folder, stage: &Dir, staged: &Path, to: &Path) -> std::io::Result<()> {
    folder.make_again(stage)?;
    match folder.put_in(stage, staged, to) {
        Err(e)
            if e.kind() == std::io::ErrorKind::AlreadyExists
                && (folder.has_second_name(stage, staged, to) || has_the_same_bytes(folder, stage, staged, to)) =>
        {
            Ok(())
        }
        moved => moved,
    }
}

/// Whether `staged`, in the temporary folder open as `stage`, and `to` in `folder` are regular files with the
/// same bytes. [`Folder::make_again`] comes first, as for [`Folder::has_second_name`].
fn has_the_same_bytes(folder: &Folder, stage: &Dir, staged: &Path, to: &Path) -> bool {
    let there = folder.read_file(to, MAX_FILE_BYTES).ok().flatten();
    there.is_some_and(|there| read_staged(stage, staged, MAX_FILE_BYTES).ok().flatten().is_some_and(|bytes| bytes == there))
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
pub(super) fn is_staged(stage: &Dir, path: &Path) -> std::io::Result<bool> {
    match find_staged(stage, path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Deletes the record in the temporary folder at `dir`, open as `stage`, which then stays as it is.
pub(super) fn forget(stage: &Dir, dir: &Path) {
    match remove_or_empty(stage, &dir.join(RECORD)) {
        Ok(()) => {
            let _ = std::fs::remove_file(kept_mark(dir));
        }
        Err(error) => log::warn!("cannot delete the record of the font removal in {}: {error}", dir.display()),
    }
}

/// [`forget`] after a removal that failed, whose files stay for the user. A record that can't be deleted or emptied says
/// so ([`KEPT`]), or a later call would delete them as those of a removal that had stopped. So does one that can't be
/// looked at.
pub(in crate::store) fn forget_failed(stage: &Dir, dir: &Path) {
    forget(stage, dir);
    let has_record = match find_staged(stage, Path::new(RECORD)) {
        Ok(record) => record.len() > 0,
        Err(error) => error.kind() != std::io::ErrorKind::NotFound,
    };
    if has_record && let Err(error) = mark_kept(stage, dir) {
        log::warn!("cannot mark the files of the font removal in {} as kept: {error}", dir.display());
    }
}

/// The file beside the temporary folder at `dir` that says what [`KEPT`] does, where the record can't be changed. No
/// temporary folder has such a name.
fn kept_mark(dir: &Path) -> PathBuf {
    dir.with_extension("kept")
}

/// Notes that the removal in the temporary folder at `dir`, open as `stage`, failed and its files stay for the user:
/// in its record ([`KEPT`]), or beside the folder ([`kept_mark`]).
fn mark_kept(stage: &Dir, dir: &Path) -> std::io::Result<()> {
    append_staged(stage, &dir.join(RECORD), &[KEPT]).or_else(|_| {
        let removing = open_folder(dir.parent().unwrap_or(dir), STAGE_NAMES - 1)?;
        create_staged(&removing, &kept_mark(dir))?.sync_all()
    })
}

/// Deletes the store's own file at `path` in the temporary folder open as `stage`, if it is there. One that
/// can't be deleted is emptied, and no call acts on an empty one.
pub(super) fn remove_or_empty(stage: &Dir, path: &Path) -> std::io::Result<()> {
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

/// Whether the record in the temporary folder open as `stage`, which says nothing that can be used, was whole
/// once: fonts are out, and the first one moves only after the record is on the disk. An emptied record is one
/// that was deleted ([`remove_or_empty`]).
fn has_damaged_record(stage: &Dir) -> bool {
    let is_there = match find_staged(stage, Path::new(RECORD)) {
        Ok(there) => !there.is_file() || there.len() > 0,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    is_there && !holds_nothing_kept(stage)
}

/// The removals in `store` that have a record, each with its temporary folder's name, and whether each folder and
/// record there could be read. One that couldn't, or is damaged, is left out.
fn stopped_removals(store: &Path) -> (Vec<(String, Record)>, bool) {
    let removing = store.join(REMOVING);
    let names = match open_folder(&removing, STAGE_NAMES - 1).and_then(|stages| stages.names()) {
        Ok(names) => names,
        Err(e) => return (Vec::new(), e.kind() == std::io::ErrorKind::NotFound),
    };
    let (mut stopped, mut are_all_read) = (Vec::new(), true);
    for id in names {
        let Some(id) = id.into_string().ok().filter(|id| Stage::valid_name(id)) else { continue };
        let dir = removing.join(&id);
        let read = open_stage(&dir).and_then(|stage| {
            let record = Record::read(&stage, &dir)?;
            let is_usable = record.is_some() || !has_damaged_record(&stage);
            Ok((record, is_usable))
        });
        match read {
            Ok((record, is_usable)) => {
                stopped.extend(record.map(|record| (id, record)));
                are_all_read &= is_usable;
            }
            Err(_) => are_all_read = false,
        }
    }
    (stopped, are_all_read)
}

/// The files of unfinished installs that wait for a removal which isn't settled, and whether the record of each
/// removal in `store` could be read.
pub(super) fn named_by_removals(store: &Path) -> (Vec<WaitingFile>, bool) {
    let (stopped, are_all_read) = stopped_removals(store);
    (stopped.into_iter().flat_map(|(_, record)| record.waiting).collect(), are_all_read)
}

/// Those of them that stay for the user, or can: a removal that failed has kept them, or one that was saved isn't
/// through with the copies in the OS user font folder, which can be such a one that couldn't be marked. Without the
/// manifest that is any removal which isn't known to be through.
pub(super) fn kept_by_removals(store: &Path) -> Vec<WaitingFile> {
    let removed = LazyCell::new(|| manifest_in(store).map(|manifest| manifest.removed));
    let can_be_saved = |id: &String| (*removed).as_ref().is_none_or(|removed| removed.contains(id));
    let (stopped, _) = stopped_removals(store);
    let keeping = stopped.into_iter().filter(|(id, record)| record.is_kept || (!record.is_saved && can_be_saved(id)));
    keeping.flat_map(|(_, record)| record.waiting).collect()
}

/// The manifest of `store`; `None` when there is none or it can't be read.
fn manifest_in(store: &Path) -> Option<Manifest> {
    let bytes = read_limited(&store.join(MANIFEST), MAX_MANIFEST_BYTES)?;
    Some(serde_json::from_slice::<Manifest>(&bytes).ok()?.safe())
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

    /// Notes in `manifest`, which is about to replace the one on the disk, which files of each removal of the
    /// family `name` of `source` that waits it no longer lists: those went since, and don't come back.
    /// `saving` is the temporary folder of the removal that this write saves. Only the family that the
    /// caller changes is looked at: another one can be missing because the manifest couldn't be read.
    pub(super) fn note_dropped(&self, manifest: &mut Manifest, (source, name): (&str, &str), saving: Option<&str>) {
        let mut waiting = self.waiting_removals(saving);
        waiting.retain(|(_, record)| record.source == source && record.family.to_lowercase() == name.to_lowercase());
        if waiting.is_empty() {
            return;
        }
        let Some(before) = self.manifest_on_disk() else { return };
        for (id, record) in waiting {
            let Some(was) = record.family_in(&before).filter(|_| !manifest.removed.contains(&id)) else { continue };
            let Some(now) = record.family_in(manifest) else {
                manifest.removed.push(id);
                continue;
            };
            let lists = |family: &InstalledFamily, name: &String| family.files.iter().any(|f| f.name == *name);
            let gone: Vec<String> = record.unlisted.iter().filter(|name| lists(was, name) && !lists(now, name)).cloned().collect();
            if !gone.is_empty() {
                manifest.dropped.entry(id).or_default().extend(gone);
            }
        }
    }

    /// The removals that stopped and aren't known to be saved, each with its temporary folder's name, except
    /// `saving` and those that failed and kept their files. One whose record can't be read is left out.
    fn waiting_removals(&self, saving: Option<&str>) -> Vec<(String, Record)> {
        let (mut waiting, _) = stopped_removals(&self.dir);
        waiting.retain(|(id, record)| !record.is_saved && !record.is_kept && Some(id.as_str()) != saving);
        waiting
    }

    /// Finishes or undoes each removal whose process ended before it was through, and adds what that did to
    /// `settled`. Called only with the store locked, so no removal that left a record is still running.
    pub(super) fn settle_unfinished_removals(&self, settled: &mut Settled) {
        let removing = self.dir.join(REMOVING);
        let Ok(stages) = open_folder(&removing, STAGE_NAMES - 1) else { return };
        let on_disk = LazyCell::new(|| self.manifest_on_disk());
        for id in stages.names().unwrap_or_default() {
            let Some(id) = id.to_str().filter(|id| Stage::valid_name(id)) else { continue };
            let dir = removing.join(id);
            let Ok(stage) = open_stage(&dir) else { continue };
            let Ok(record) = Record::read(&stage, &dir) else { continue };
            if record.is_none() && !holds_nothing_kept(&stage) {
                continue;
            }
            if let Some(kept) = record.as_ref().filter(|record| record.is_kept) {
                if kept.keep_waiting(&self.dir, &stage, &dir) {
                    forget(&stage, &dir);
                }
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
            let none = BTreeSet::new();
            let dropped = manifest.dropped.get(id).unwrap_or(&none);
            // Once saved, it stays saved, also when the family was installed again.
            let is_saved = record.is_saved || manifest.removed.iter().any(|saved| saved == id) || record.is_all_dropped(dropped);
            let is_done = if is_saved {
                self.finish_saved_removal(&record, manifest, &stage, &dir, settled)
            } else {
                settled.changed = true;
                let undone = self.undo_removal(&record, dropped, &stage, &dir);
                if let Err(error) = &undone {
                    log::warn!("cannot undo the unfinished font removal in {}: {error}", dir.display());
                }
                undone.is_ok()
            };
            // Otherwise the record stays, so the next call tries again.
            if is_done {
                drop(stage);
                let _ = stages.remove_dir(Path::new(id));
            }
        }
    }

    /// Finishes the removal of `record`, which was saved, in the temporary folder at `dir`, open as `stage`,
    /// and tells whether nothing of it is left there.
    fn finish_saved_removal(&self, record: &Record, manifest: &Manifest, stage: &Dir, dir: &Path, settled: &mut Settled) -> bool {
        // The mark says that the copies are withdrawn already.
        if !record.is_saved {
            // It can have failed at its copies and kept the earlier files, with no way to note that. They are kept
            // now, before anything shows that the removal is through.
            if self.has_copies_left(record) && !keep_waiting(&self.dir, &record.waiting, None) {
                return false;
            }
            let before = self.copies_there();
            match self.withdraw_unfinished(record, manifest) {
                Ok(files) if files.is_empty() => {}
                Ok(files) => {
                    settled.changed = true;
                    settled.withdrawn.push(Withdrawn { source: record.source.clone(), family: record.family.clone(), files });
                }
                Err(error) => {
                    settled.changed |= before.is_ok_and(|before| before.changed());
                    log::warn!("cannot withdraw the copies of the removed fonts in {}: {error}", dir.display());
                    return false;
                }
            }
        }
        record.finish(&self.dir, stage, dir)
    }

    /// Whether the ledger still lists copies that the removal of `record` was to withdraw, also of a file that is
    /// installed again, or can't be read.
    fn has_copies_left(&self, record: &Record) -> bool {
        self.shared_store_files(&record.source, &record.family).map_or(true, |files| files.iter().any(|name| record.takes_entry_out(name)))
    }

    /// Withdraws the copies in the OS user font folder that the removal of `record`, which was saved, can
    /// have left there, and gives the names of their files in the store. The copies of a file that is
    /// installed again stay.
    fn withdraw_unfinished(&self, record: &Record, manifest: &Manifest) -> Result<Vec<String>, Error> {
        let now = record.family_in(manifest);
        let is_left = |name: &String| record.takes_entry_out(name) && !now.is_some_and(|now| record.is_installed_again(now, name));
        let left: Vec<String> = self.shared_store_files(&record.source, &record.family)?.into_iter().filter(is_left).collect();
        if left.is_empty() {
            return Ok(left);
        }
        // `withdraw_for_removal` leaves them where the folder can't be changed.
        if self.caller == Caller::User
            && let Err(reason) = &self.os_fonts
        {
            return Err(Error::Unsupported(reason.clone()));
        }
        self.withdraw_for_removal(&record.source, &record.family, Some(&left))?;
        Ok(left)
    }

    /// The manifest; `None` when there is none or it can't be read.
    pub(super) fn manifest_on_disk(&self) -> Option<Manifest> {
        manifest_in(&self.dir)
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
            let can_be_undone = |record: &Record| !record.is_saved && !record.is_kept;
            let is_of_family = |record: Record| record.source == source && record.family.to_lowercase() == name.to_lowercase();
            let is_asked = Record::read(&stage, dir)?.filter(can_be_undone).is_some_and(is_of_family);
            if is_asked { remove_or_empty(&stage, &dir.join(LEDGER_BACKUP)) } else { Ok(()) }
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
    /// took out of the ledger, but none of a file that a later write `dropped`, then empties the stage.
    fn undo_removal(&self, record: &Record, dropped: &BTreeSet<String>, stage: &Dir, dir: &Path) -> Result<(), Error> {
        // What the manifest says went is deleted, so a power loss must not bring the one before it back.
        if !dropped.is_empty() {
            flush_record(&self.dir.join(MANIFEST)).map_err(io("flushing manifest.json"))?;
        }
        record.put_back(&self.dir, dropped, stage, dir).map_err(io(format!("restoring {}", record.dir)))?;
        let backup = dir.join(LEDGER_BACKUP);
        if is_staged(stage, &backup).map_err(io("reading the OS font ledger's backup"))? {
            let bytes = read_staged(stage, &backup, MAX_LEDGER_BYTES).map_err(io("reading the OS font ledger's backup"))?;
            let is_back = |name: &String| record.takes_entry_out(name) && !record.is_removed_later(dropped, name);
            self.relist_in_ledger(&bytes.unwrap_or_default(), &record.source, &record.family, &is_back)?;
            remove_or_empty(stage, &backup).map_err(io("deleting the OS font ledger's backup"))?;
        }
        record.drop_second_names(stage, dir).map_err(io("deleting what is back from the temporary folder"))?;
        forget(stage, dir);
        Ok(())
    }
}
