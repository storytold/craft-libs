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

use serde::{Deserialize, Serialize};

use super::super::folder::open_folder;
use super::super::own::regular_file_sha256;
use super::unfinished::put_file_back;
use super::{
    Dir, Error, Folder, FontStore, MAX_MANIFEST_BYTES, Path, STAGE_NAMES, STAGING, Stage, Staged, Write, create_staged, find_staged, io, open_stage,
    read_staged, remove_staged, safe_dir, safe_file_name,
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

    /// Puts back each old file that nothing replaced, from the temporary folder at `dir`, open as `stage`.
    /// Gives how many went back, and the first error once the others are back.
    fn put_back(&self, store: &Path, stage: &Dir, dir: &Path) -> (usize, std::io::Result<()>) {
        let path = store.join(&self.dir);
        let folder = if self.is_own { Folder::hold(&path) } else { Ok(Folder::ByPath(path.clone())) };
        let mut folder = match folder {
            Ok(folder) => folder,
            Err(error) => return (0, Err(error)),
        };
        let (mut count, mut result) = (0, Ok(()));
        for file in &self.files {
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
        let dir = folder.path().strip_prefix(store).map_err(std::io::Error::other)?.to_string_lossy().into_owned();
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
    // One whose record can't be read stays too.
    staging.open_dir(name).is_ok_and(|stage| !matches!(Record::read(&stage), Ok(None)))
}

impl FontStore {
    /// Puts back what each install whose process ended had moved out and not replaced, and tells whether
    /// any file went back. Called only with the store locked, so no install that left a record is still
    /// moving files.
    pub(super) fn settle_unfinished_installs(&self) -> bool {
        let staging = self.dir.join(STAGING);
        let Ok(stages) = open_folder(&staging, STAGE_NAMES - 1) else { return false };
        let mut changed = false;
        for id in stages.names().unwrap_or_default() {
            let Some(id) = id.to_str().filter(|id| Stage::valid_name(id)) else { continue };
            let dir = staging.join(id);
            let Ok(stage) = open_stage(&dir) else { continue };
            let Ok(Some(record)) = Record::read(&stage) else { continue };
            let (count, result) = record.put_back(&self.dir, &stage, &dir);
            changed |= count > 0;
            match result {
                Ok(()) => forget_install(&stage),
                // The record stays, so the next call tries again.
                Err(error) => log::warn!("cannot put back the fonts of the unfinished installation in {}: {error}", dir.display()),
            }
        }
        changed
    }
}
