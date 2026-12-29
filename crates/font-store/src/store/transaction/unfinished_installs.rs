//! Installs whose process ended while they replaced files. An install that replaces a file moves the old one
//! to its temporary folder, moves the new one in, saves the manifest, and then deletes the temporary folder.
//! Before it moves the first old file out it writes a record there.
//!
//! What an install that stopped can leave, and what the next call that locks the store does. None of it
//! depends on the manifest, so a manifest that is lost or was started again changes nothing here:
//!
//! - No record, or a part of one: nothing was moved out, and the folder goes with the old ones.
//! - An old file is out and nothing is in its place: it goes back.
//! - The new file is in: it stays, whether or not the manifest was saved, and the old one is deleted. The
//!   family's next install writes the manifest again.
//! - Something else is in the place, or the old file can't go back: it stays in the temporary folder, which
//!   isn't deleted while the record is there, and a later call tries again.
//!
//! What a later call does to an old file that still waits ([`WaitingFile`]):
//!
//! - A removal takes the font out of the store: its record names the old file before anything moves. Once the
//!   removal is saved, the old file is deleted with the others. Until the removal is settled, the old file
//!   doesn't move, also when the manifest is missing, and its temporary folder and record stay, so that no
//!   other install gets the folder's name. After a removal that is undone it waits as before.
//! - The removal can't read the install's record: it doesn't name the old file, which goes back later. So does
//!   a folder with a file's name, unless the family's whole folder goes: it isn't the store's.
//! - A removal's record can't be read when the installs are settled: an old file goes back only when the
//!   manifest lists it. Any other one can be what that removal names, and waits.
//! - The removal was saved, but its copies in the OS user font folder can't go, and the earlier manifest can't
//!   be saved again: the old file moves to the removal's temporary folder, which is kept for the user.
//! - Another install puts the font in its place and is through: the old file is deleted, but no folder with a
//!   file's name. When that install stops before this, the old file waits as before.
//!
//! An install that stopped after a removal did isn't named in the removal's record. It is settled first, as
//! what it moved out can be the file that keeps the removal waiting.

use serde::{Deserialize, Serialize};

use super::super::folder::{move_new_between, open_folder};
use super::super::own::regular_file_sha256;
use super::unfinished::put_file_back;
use super::{
    Dir, Error, Folder, FontStore, MAX_MANIFEST_BYTES, Path, PathBuf, STAGE_NAMES, STAGING, Settled, Stage, Staged, Write, create_staged,
    find_staged, io, open_stage, read_staged, remove_staged, safe_dir, safe_file_name,
};

/// The record's name in an install's stage. Managed file names cannot start with a dot.
const RECORD: &str = ".install.json";

/// The name the file that `name` replaces has in an install's stage.
pub(super) fn old_name(name: &str) -> String {
    format!("{name}.old")
}

/// The files an install moves into a family's folder.
#[derive(Serialize, Deserialize)]
struct Record {
    /// The family's folder in the store.
    dir: String,
    /// Whether the family is an app's, whose folder isn't reached through a link.
    is_own: bool,
    files: Vec<NewFile>,
}

#[derive(Serialize, Deserialize)]
struct NewFile {
    name: String,
    sha256: String,
}

impl Record {
    /// `None` when there is none, or one that isn't safe to act on.
    fn read(stage: &Dir) -> std::io::Result<Option<Self>> {
        let bytes = match read_staged(stage, Path::new(RECORD), MAX_MANIFEST_BYTES) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read?,
        };
        let record = bytes.and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok());
        Ok(record.filter(|record| safe_dir(&record.dir) && record.files.iter().all(|file| safe_file_name(&file.name))))
    }

    /// Puts back each old file that nothing replaced, from the temporary folder at `dir`, open as `stage`, but
    /// none that `is_held` is true for. Gives how many went back, and the first error once the others are back.
    fn put_back(&self, store: &Path, stage: &Dir, dir: &Path, is_held: &dyn Fn(&str) -> bool) -> (usize, std::io::Result<()>) {
        let path = store.join(&self.dir);
        let folder = if self.is_own { Folder::hold(&path) } else { Ok(Folder::ByPath(path.clone())) };
        let mut folder = match folder {
            Ok(folder) => folder,
            Err(error) => return (0, Err(error)),
        };
        let (mut count, mut result) = (0, Ok(()));
        for file in self.files.iter().filter(|file| !is_held(&file.name)) {
            let (old, place) = (dir.join(old_name(&file.name)), path.join(&file.name));
            let is_replaced = regular_file_sha256(&folder, &place).is_ok_and(|there| there.as_ref() == Some(&file.sha256));
            let settled = match find_staged(stage, &old) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => Err(e),
                Ok(_) if is_replaced => Ok(()),
                Ok(_) => put_file_back(&mut folder, stage, &old, &place).inspect(|()| count += 1),
            };
            // While another file keeps the record, this one would go back once its place is free.
            result = result.and(settled.and_then(|()| drop_old(stage, &old)));
        }
        (count, result)
    }
}

/// A file that an install which stopped had moved out, and that waits in the install's temporary folder.
#[derive(Serialize, Deserialize)]
pub(super) struct WaitingFile {
    /// The name of the temporary folder in [`STAGING`].
    stage: String,
    /// The file's name in the family's folder.
    name: String,
}

impl WaitingFile {
    /// Whether both names can be part of a path.
    pub(super) fn is_safe(&self) -> bool {
        Stage::valid_name(&self.stage) && safe_file_name(&self.name)
    }

    /// Deletes the file, if it is there.
    fn delete(&self, store: &Path) -> std::io::Result<()> {
        let dir = store.join(STAGING).join(&self.stage);
        match open_stage(&dir) {
            Ok(stage) => drop_old(&stage, &dir.join(old_name(&self.name))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    }

    /// Moves the file, under its name in the temporary folder, to the one open as `to`.
    fn move_to(&self, store: &Path, to: &Dir) -> std::io::Result<()> {
        let dir = store.join(STAGING).join(&self.stage);
        let (stage, old) = (open_stage(&dir)?, dir.join(old_name(&self.name)));
        move_new_between(&stage, &old, to)?;
        drop_old(&stage, &old)
    }
}

/// Moves the files `waiting` to the temporary folder open as `to`, which is kept for the user. One that can't
/// move stays, and goes back later.
pub(super) fn keep_waiting(store: &Path, waiting: &[WaitingFile], to: &Dir) {
    for file in waiting {
        if let Err(error) = file.move_to(store, to) {
            log::warn!("cannot keep the earlier file of {} with the removed fonts: {error}", file.name);
        }
    }
}

/// The files that wait to go back into the family folder `dir` of the store, and that `is_asked` is true
/// for: it gets the name there, and whether it is a folder with a file's name. Those of an install whose
/// record can't be read are left out.
pub(super) fn waiting_files(store: &Path, dir: &str, is_asked: &dyn Fn(&str, bool) -> bool) -> Vec<WaitingFile> {
    let mut waiting = Vec::new();
    for Stopped { id, stage, record, .. } in stopped_installs(store).filter(|install| Path::new(&install.record.dir) == Path::new(dir)) {
        let is_wanted = |name: &String| match find_staged(&stage, Path::new(&old_name(name))) {
            Ok(there) => is_asked(name, there.is_dir()),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound && is_asked(name, false),
        };
        let wanted = record.files.into_iter().map(|file| file.name).filter(is_wanted);
        waiting.extend(wanted.map(|name| WaitingFile { stage: id.clone(), name }));
    }
    waiting
}

/// Deletes the files `waiting`, which then don't go back. Gives the first error once the others are gone.
pub(super) fn delete_waiting(store: &Path, waiting: &[WaitingFile]) -> std::io::Result<()> {
    waiting.iter().map(|file| file.delete(store)).fold(Ok(()), std::io::Result::and)
}

/// An install that stopped, and left its record.
struct Stopped {
    /// The name of its temporary folder.
    id: String,
    /// The path of that folder, and the folder held open.
    dir: PathBuf,
    stage: Dir,
    record: Record,
}

/// The installs that stopped, but none whose record can't be read. With the store locked, no other install
/// has a record.
fn stopped_installs(store: &Path) -> impl Iterator<Item = Stopped> + use<> {
    let staging = store.join(STAGING);
    let names = open_folder(&staging, STAGE_NAMES - 1).and_then(|stages| stages.names()).unwrap_or_default();
    names.into_iter().filter_map(move |id| {
        let id = id.into_string().ok().filter(|id| Stage::valid_name(id))?;
        let dir = staging.join(&id);
        let stage = open_stage(&dir).ok()?;
        let record = Record::read(&stage).ok()??;
        Some(Stopped { id, dir, stage, record })
    })
}

/// The path of `folder` in the store.
fn dir_in(store: &Path, folder: &Folder) -> std::io::Result<String> {
    Ok(folder.path().strip_prefix(store).map_err(std::io::Error::other)?.to_string_lossy().into_owned())
}

/// Once an install put the files `names` into `folder` and is through: deletes what earlier ones that stopped
/// had moved out of their places. An app's install brings the whole family, so there each such file goes.
pub(super) fn delete_superseded(store: &Path, folder: &Folder, names: &[&str]) {
    let is_own = !matches!(folder, Folder::ByPath(_));
    let is_superseded = |name: &str, is_folder: bool| !is_folder && (is_own || names.contains(&name));
    let deleted = dir_in(store, folder).and_then(|dir| delete_waiting(store, &waiting_files(store, &dir, &is_superseded)));
    if let Err(error) = deleted {
        log::warn!("cannot delete the replaced fonts of an unfinished installation: {error}");
    }
}

/// Deletes what is at `old` in the temporary folder open as `stage`, if it is there: a replaced file, or a
/// folder with a file's name.
fn drop_old(stage: &Dir, old: &Path) -> std::io::Result<()> {
    match find_staged(stage, old) {
        Ok(there) if there.is_dir() => stage.remove_dir_all(Path::new(old.file_name().unwrap_or_default())),
        Ok(_) => remove_staged(stage, old),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

/// Records that `staged` move into `folder`, in the temporary folder open as `stage`, before the first of
/// them replaces something there.
pub(super) fn note_install(store: &Path, folder: &Folder, staged: &[Staged], stage: &Dir) -> Result<(), Error> {
    let write = || -> std::io::Result<()> {
        let dir = dir_in(store, folder)?;
        let files = staged.iter().map(|file| NewFile { name: file.name.clone(), sha256: file.sha256.clone() }).collect();
        let record = Record { dir, is_own: !matches!(folder, Folder::ByPath(_)), files };
        let mut file = create_staged(stage, Path::new(RECORD))?;
        file.write_all(&serde_json::to_vec(&record)?)?;
        file.sync_all()
    };
    write().map_err(io("recording the installation"))
}

/// Deletes the record in the temporary folder open as `stage`, which the next sweep of old ones can then
/// delete.
pub(super) fn forget_install(stage: &Dir) {
    if let Err(error) = remove_staged(stage, Path::new(RECORD))
        && error.kind() != std::io::ErrorKind::NotFound
    {
        log::warn!("cannot delete the record of a font installation: {error}");
    }
}

/// Whether the temporary folder `name` in `staging` can hold files that go back, so that it isn't deleted
/// for its age.
pub(super) fn is_waiting(staging: &Dir, name: &Path) -> bool {
    // One that can't be opened, or whose record can't be read, stays too: that can pass.
    match staging.open_dir(name) {
        Ok(stage) => !matches!(Record::read(&stage), Ok(None)),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

impl FontStore {
    /// Puts back what each install whose process ended had moved out and not replaced, and notes in `settled`
    /// that a file went back. What a removal that waits names stays, and what it may name when its record can't
    /// be read: a file that the manifest doesn't list. The result tells whether there is such a removal. Called
    /// only with the store locked, so no install that left a record is still moving files.
    pub(super) fn settle_unfinished_installs(&self, settled: &mut Settled) -> bool {
        let (named, are_all_read) = self.named_by_removals();
        let manifest = if are_all_read { None } else { self.manifest_on_disk() };
        for Stopped { id, dir, stage, record } in stopped_installs(&self.dir) {
            let held: Vec<&str> = named.iter().filter(|file| file.stage == id).map(|file| file.name.as_str()).collect();
            let mut families = manifest.iter().flat_map(|manifest| &manifest.families);
            let family = families.find(|family| Path::new(&family.dir) == Path::new(&record.dir));
            let is_listed = |name: &str| family.is_some_and(|family| family.files.iter().any(|file| file.name == name));
            let is_held = |name: &str| held.contains(&name) || !(are_all_read || is_listed(name));
            let (count, result) = record.put_back(&self.dir, &stage, &dir, &is_held);
            settled.changed |= count > 0;
            match result {
                Ok(()) if held.is_empty() && are_all_read => forget_install(&stage),
                Ok(()) => {}
                // The record stays, so the next call tries again.
                Err(error) => log::warn!("cannot put back the fonts of the unfinished installation in {}: {error}", dir.display()),
            }
        }
        !named.is_empty() || !are_all_read
    }
}
