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
//! - The install failed, and stopped while it had a file out that it took for its new one. When another program
//!   had just put that file there, it goes back. It stays for the user when something else has its place by now.
//!   When it is a copy of the new file, the old one stays for the user first.
//!
//! What a later call does to an old file that still waits ([`WaitingFile`]):
//!
//! - A removal takes the font out of the store: its record names the old file before anything moves. Once the
//!   removal is saved, the old file is deleted with the others. Until the removal is settled, the old file
//!   doesn't move, also when the manifest is missing, and its temporary folder and record stay, so that no
//!   other install gets the folder's name. After a removal that is undone it waits as before.
//! - The removal can't read the install's record: it doesn't name the old file, which goes back later. So does
//!   a folder with a file's name, unless the family's whole folder goes: it isn't the store's.
//! - A removal's record can't be read, or is damaged, when the installs are settled: an old file goes back only
//!   when the manifest lists it. Any other one can be what that removal names, and waits.
//! - The removal was saved, but its copies in the OS user font folder can't go, and the earlier manifest can't
//!   be saved again: the old file moves to the removal's temporary folder, which is kept for the user. One that
//!   can't move is kept for the user where it is, also when that removal's record can't be deleted and still names
//!   it: the install's record is read again before its old files are deleted.
//! - The install's record can't say that such a file is kept: the file gets another name there ([`KEPT`]). When that
//!   can't be done either, the removal's record stays, it is noted that the removal kept its files, and a later call
//!   tries again. Until then the old file doesn't move or go. When nothing can be noted for the removal either, the
//!   later call finds a saved removal whose copies are still listed, and keeps the old file before it finishes that
//!   removal. One that only stopped there looks the same, so its old file is kept too.
//!   The removal's record stays in the same way while the old file is with the removed ones, but its name in the
//!   install's folder can neither be deleted nor noted as one that goes.
//! - The file has that other name and its old one, as when the move between them was cut short: it doesn't go back,
//!   and the old name is deleted. When another file has the old name, both stay for the user, also one that was to be
//!   deleted. The record says so. While it can't, a removal that names the old file waits, and deletes that file once
//!   the other one is gone.
//! - The install's record is damaged and an old file is still beside it: nothing tells whether that file is kept for
//!   the user, so it stays, and so does its temporary folder.
//! - The removal was saved, but its temporary folder was renamed: the old file is deleted, and the record goes.
//! - Another install puts the font in its place and is through: the old file is deleted, but no folder with a
//!   file's name. When that install stops before this, the old file waits as before.
//!
//! An old file that is to be deleted or kept, but is still in the temporary folder, must not go back later: a
//! line at the end of the install's record says so ([`Out`]), which needs no right to change the folder. The next
//! calls try again to delete one. When the line for one that is to be deleted can't be written either, the file waits
//! as before.
//!
//! An install that fails and can't put a file back keeps it for the user in the same way, when it can't move to
//! [`REMOVING`](super::REMOVING) either.
//!
//! An install that stopped after a removal did isn't named in the removal's record. It is settled first, as
//! what it moved out can be the file that keeps the removal waiting.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use super::super::folder::{append_staged, move_new_between, open_folder, rename_staged};
use super::super::own::regular_file_sha256;
use super::unfinished::{is_staged, kept_by_removals, named_by_removals, put_file_back, remove_or_empty};
use super::{
    Dir, Error, Folder, FontStore, MAX_FILE_BYTES, MAX_MANIFEST_BYTES, Path, PathBuf, STAGE_NAMES, STAGING, Settled, Stage, SystemTime, Write,
    create_staged, find_staged, io, open_stage, read_staged, remove_staged, safe_dir, safe_file_name, sha256_hex,
};

/// The record's name in an install's stage. Managed file names cannot start with a dot.
const RECORD: &str = ".install.json";
/// The ending of the name that a replaced file has in an install's stage.
const OLD: &str = ".old";
/// The ending of the name that a new file has in an install's stage while the install takes it out again.
const NEW: &str = ".new";
/// The ending that a name in an install's stage gets when the file stays for the user and the record can't say so.
/// No call puts such a file back or deletes it, and its folder stays while it is there.
const KEPT: &str = ".kept";

/// The name the file that `name` replaces has in an install's stage.
pub(super) fn old_name(name: &str) -> String {
    format!("{name}{OLD}")
}

/// The name the new file `name` has in an install's stage when it is taken out again.
pub(super) fn new_name(name: &str) -> String {
    format!("{name}{NEW}")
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
pub(super) struct NewFile {
    name: String,
    sha256: String,
    /// When it was written, which tells it from a copy that another program puts in its place. Records of earlier
    /// versions of this crate don't have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    written: Option<SystemTime>,
    /// Set when the file that this one replaced doesn't go back any more.
    #[serde(skip)]
    out: Option<Out>,
}

impl NewFile {
    pub(super) fn new(name: &str, sha256: &str, written: Option<SystemTime>) -> Self {
        Self { name: name.to_owned(), sha256: sha256.to_owned(), written, out: None }
    }

    /// Whether the file at `path` in the temporary folder open as `stage` is this one.
    fn is_at(&self, stage: &Dir, path: &Path) -> std::io::Result<bool> {
        let written = find_staged(stage, path)?.modified().ok().map(|time| time.into_std());
        Ok((self.written.is_none() || written == self.written) && self.has_bytes_of(stage, path)?)
    }

    /// Whether the file at `path` in the temporary folder open as `stage` has the same bytes.
    fn has_bytes_of(&self, stage: &Dir, path: &Path) -> std::io::Result<bool> {
        Ok(read_staged(stage, path, MAX_FILE_BYTES)?.is_some_and(|bytes| sha256_hex(&bytes) == self.sha256))
    }
}

/// What becomes of an old file that doesn't go back. The record gets a line at its end for it: a line break, a space
/// for each file listed before it, and [`Out::end`]. An app with an earlier version of this crate still reads the
/// record, as JSON can have that space after it. The JSON itself has no line break.
#[derive(Clone, Copy, PartialEq)]
enum Out {
    /// It is deleted once that is possible.
    Goes,
    /// It stays in the temporary folder for the user.
    Kept,
}

impl Out {
    /// The last byte of its line.
    fn end(self) -> u8 {
        match self {
            Self::Goes => b'\r',
            Self::Kept => b'\t',
        }
    }

    /// What the last byte `end` of a line says.
    fn of(end: u8) -> Option<Self> {
        [Self::Goes, Self::Kept].into_iter().find(|out| out.end() == end)
    }
}

impl Record {
    /// `None` when there is none, or one that isn't safe to act on.
    fn read(stage: &Dir) -> std::io::Result<Option<Self>> {
        let bytes = match read_staged(stage, Path::new(RECORD), MAX_MANIFEST_BYTES) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read?,
        };
        let record = bytes.and_then(|bytes| Self::parse(&bytes));
        Ok(record.filter(|record| safe_dir(&record.dir) && record.files.iter().all(|file| safe_file_name(&file.name))))
    }

    /// A line that was cut short, and has only spaces, says nothing. Any other one that isn't as [`Out`] says makes the
    /// record a damaged one.
    fn parse(bytes: &[u8]) -> Option<Self> {
        let mut lines = bytes.split(|byte| *byte == b'\n');
        let mut record: Self = serde_json::from_slice(lines.next()?).ok()?;
        for line in lines {
            let index = line.iter().take_while(|byte| **byte == b' ').count();
            match line[index..] {
                [] => {}
                [end] => record.files.get_mut(index)?.out = Some(Out::of(end)?),
                _ => return None,
            }
        }
        Some(record)
    }

    /// The names of the files whose old one stays for the user.
    fn kept(&self) -> impl Iterator<Item = &str> {
        self.files.iter().filter(|file| file.out == Some(Out::Kept)).map(|file| file.name.as_str())
    }

    /// Whether the temporary folder open as `stage` still has an old file. Once [`Record::put_back`] gave no error and
    /// held none back, only one that stays for the user is left.
    fn has_any_old(&self, stage: &Dir) -> bool {
        self.files.iter().any(|file| has_old(stage, &file.name))
    }

    /// Puts back each old file that nothing replaced, from the temporary folder at `dir`, open as `stage`, but
    /// none that `is_held` is true for or that doesn't go back any more ([`Out`], [`KEPT`]). Gives how many went back,
    /// and the first error once the others are back.
    fn put_back(&self, store: &Path, stage: &Dir, dir: &Path, is_held: &dyn Fn(&str) -> bool) -> (usize, std::io::Result<()>) {
        let (mut count, mut result) = (0, Ok(()));
        // These don't need the family's folder, which can be gone or something else by now.
        for file in self.files.iter().filter(|file| file.out == Some(Out::Goes) && !is_held(&file.name)) {
            result = result.and(drop_unless_kept(stage, dir, &file.name));
        }
        let mut stays = HashSet::new();
        for NewFile { name, .. } in self.files.iter().filter(|file| file.out.is_none()) {
            let is_kept = settle_kept_name(stage, dir, name);
            if !matches!(is_kept, Ok(false)) {
                stays.insert(name.as_str());
            }
            result = result.and(is_kept.map(drop));
        }
        let path = store.join(&self.dir);
        let folder = if self.is_own { Folder::hold(&path) } else { Ok(Folder::ByPath(path.clone())) };
        let mut folder = match folder {
            Ok(folder) => folder,
            Err(error) => return (0, Err(error)),
        };
        // Before the old files, as it was in their place last.
        for file in &self.files {
            if file.out.is_none() {
                let is_kept = match is_copy_over_old(stage, dir, file) {
                    // The copy waits until the old file can be kept.
                    Ok(true) if is_held(&file.name) => continue,
                    Ok(true) => keep_for_user(stage, &dir.join(old_name(&file.name))).map(|()| true),
                    other => other,
                };
                if !matches!(is_kept, Ok(false)) {
                    stays.insert(file.name.as_str());
                }
                if let Err(error) = is_kept {
                    // The copy waits with it.
                    result = result.and(Err(error));
                    continue;
                }
            }
            let (is_back, settled) = put_theirs_back(&mut folder, stage, dir, &path, file);
            count += usize::from(is_back);
            result = result.and(settled);
        }
        for file in self.files.iter().filter(|file| file.out.is_none() && !stays.contains(file.name.as_str()) && !is_held(&file.name)) {
            let (old, place) = (dir.join(old_name(&file.name)), path.join(&file.name));
            let is_replaced = regular_file_sha256(&folder, &place).is_ok_and(|there| there.as_ref() == Some(&file.sha256));
            let settled = match find_staged(stage, &old) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => Err(e),
                Ok(_) if is_replaced => Ok(()),
                Ok(_) => put_file_back(&mut folder, stage, &old, &place).inspect(|()| count += 1),
            };
            // While another file keeps the record, this one would go back once its place is free.
            result = result.and(settled.and_then(|()| drop_for_good(stage, &file.name)));
        }
        (count, result)
    }
}

/// Whether what the install took out as its new `file` is another program's copy with the same bytes, and the old file is
/// there too. That one is kept for the user before the copy goes back to the family's folder: from then on nothing tells
/// the copy from the install's own file, for which the old one goes.
fn is_copy_over_old(stage: &Dir, dir: &Path, file: &NewFile) -> std::io::Result<bool> {
    let taken = dir.join(new_name(&file.name));
    Ok(has_old(stage, &file.name) && is_staged(stage, &taken)? && !file.is_at(stage, &taken)? && file.has_bytes_of(stage, &taken)?)
}

/// Puts what an install had taken out as its new `file` back into the family's folder at `path`, open as `folder`, when
/// it is another program's, and tells whether it went back, also when its name in the temporary folder can't be deleted.
/// It stays for the user where something else has its place. The new file itself stays in the temporary folder at `dir`,
/// open as `stage`, and goes with it.
fn put_theirs_back(folder: &mut Folder, stage: &Dir, dir: &Path, path: &Path, file: &NewFile) -> (bool, std::io::Result<()>) {
    let (taken, place) = (dir.join(new_name(&file.name)), path.join(&file.name));
    match is_staged(stage, &taken).and_then(|is_there| Ok(is_there && !file.is_at(stage, &taken)?)) {
        Ok(true) => {}
        other => return (false, other.map(drop)),
    }
    let was_there = std::fs::symlink_metadata(&place).is_ok();
    match put_file_back(folder, stage, &taken, &place) {
        Ok(()) => {
            // It can have both names now. While the second one stays, only the first call put it back.
            let dropped = drop_old(stage, &taken);
            (!was_there || dropped.is_ok(), dropped)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => (false, keep_for_user(stage, &taken)),
        Err(error) => (false, Err(error)),
    }
}

/// A file that an install which stopped had moved out, and that waits in the install's temporary folder.
#[derive(PartialEq, Serialize, Deserialize)]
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

    /// Moves the file, if it is still there, to the temporary folder open as `to`, under the name it has. One that
    /// can't move, or has nowhere to, is kept where it is ([`keep_for_user`]). An error when it could still go back
    /// from there, or be deleted without another name.
    fn keep(&self, store: &Path, to: Option<&Dir>) -> std::io::Result<()> {
        let dir = store.join(STAGING).join(&self.stage);
        let stage = match open_stage(&dir) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            opened => opened?,
        };
        if !has_old(&stage, &self.name) {
            return Ok(());
        }
        let old = dir.join(old_name(&self.name));
        let Some(to) = to else { return keep_for_user(&stage, &old) };
        if let Err(error) = move_new_between(&stage, &old, to) {
            log::warn!("cannot move the earlier file of {} from {} to the removed fonts: {error}", self.name, self.stage);
            return keep_for_user(&stage, &old);
        }
        // It can have both names now, and the one here must not go back.
        drop_old(&stage, &old).or_else(|error| {
            log::warn!("cannot delete the earlier file of {} in {}, which is with the removed fonts too: {error}", self.name, self.stage);
            note_goes(&stage, &self.name)
        })
    }
}

/// Keeps the files `waiting` for the user, in the temporary folder open as `to`, or where they are without one and
/// when they can't move. Tells whether no later call deletes any of them or puts it back.
pub(super) fn keep_waiting(store: &Path, waiting: &[WaitingFile], to: Option<&Dir>) -> bool {
    let mut are_kept = true;
    for file in waiting {
        if let Err(error) = file.keep(store, to) {
            log::warn!("cannot record that the earlier file of {} in {} is kept: {error}", file.name, file.stage);
            are_kept = false;
        }
    }
    are_kept
}

/// Makes sure that no later call puts back or deletes the file at `path`, in the temporary folder open as `stage`: the
/// record says so for a replaced file ([`Out::Kept`]). Where it can't, the file gets another name ([`KEPT`]), which
/// needs no room on the disk and no record. An error when its first name is still there then: the file would go back
/// from it once the user took the other one.
pub(super) fn keep_for_user(stage: &Dir, path: &Path) -> std::io::Result<()> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if name.strip_suffix(OLD).is_some_and(|name| add_line(stage, name, Out::Kept).is_ok()) {
        return Ok(());
    }
    if !has_kept_name(stage, path) {
        rename_staged(stage, &name, &format!("{name}{KEPT}"))?;
    }
    drop_old(stage, path)
}

/// The path that the file at `path` in an install's stage gets when it is kept without a record ([`KEPT`]).
fn kept_path(path: &Path) -> PathBuf {
    path.with_file_name(format!("{}{KEPT}", path.file_name().unwrap_or_default().to_string_lossy()))
}

/// Whether the file at `path`, in the temporary folder open as `stage`, has the name that keeps it ([`KEPT`]) as a
/// second one, so that nothing is lost when `path` goes.
fn has_kept_name(stage: &Dir, path: &Path) -> bool {
    let folder = Folder::ByPath(path.parent().unwrap_or(path).to_path_buf());
    folder.has_second_name(stage, path, &kept_path(path))
}

/// Settles the old file of `name`, in the temporary folder at `dir`, open as `stage`, when something there has the name
/// that keeps it ([`KEPT`]), and tells whether something has. The move to that name can have been cut short, so that the
/// file has both names: the old one is deleted. Any other file with the old name stays for the user, too.
fn settle_kept_name(stage: &Dir, dir: &Path, name: &str) -> std::io::Result<bool> {
    let old = dir.join(old_name(name));
    if !is_staged(stage, &kept_path(&old))? {
        return Ok(false);
    }
    if has_kept_name(stage, &old) {
        drop_for_good(stage, name)?;
    } else if is_staged(stage, &old)? {
        add_line(stage, name, Out::Kept)?;
    }
    Ok(true)
}

/// Deletes the old file of `name` ([`drop_for_good`]), in the temporary folder at `dir`, open as `stage`. One beside
/// another file with the name that would keep it stays ([`settle_kept_name`]).
fn drop_unless_kept(stage: &Dir, dir: &Path, name: &str) -> std::io::Result<()> {
    if settle_kept_name(stage, dir, name)? { Ok(()) } else { drop_for_good(stage, name) }
}

/// The files that wait to go back into the family folder `dir` of the store, and that `is_asked` is true
/// for: it gets the name there, and whether it is a folder with a file's name. Those of an install whose
/// record can't be read are left out, and so are those that stay for the user, or can by what a removal's record
/// says ([`kept_by_removals`]).
pub(super) fn waiting_files(store: &Path, dir: &str, is_asked: &dyn Fn(&str, bool) -> bool) -> Vec<WaitingFile> {
    let mut waiting = Vec::new();
    let kept = kept_by_removals(store);
    for Stopped { id, stage, record, .. } in stopped_installs(store).filter(|install| Path::new(&install.record.dir) == Path::new(dir)) {
        let is_wanted = |name: &String| match find_staged(&stage, Path::new(&old_name(name))) {
            Ok(there) => is_asked(name, there.is_dir()),
            Err(e) => e.kind() != std::io::ErrorKind::NotFound && is_asked(name, false),
        };
        let wanted = record.files.into_iter().filter(|file| file.out != Some(Out::Kept)).map(|file| file.name).filter(is_wanted);
        waiting.extend(wanted.map(|name| WaitingFile { stage: id.clone(), name }).filter(|file| !kept.contains(file)));
    }
    waiting
}

/// Deletes the files `waiting`, which then don't go back, but none that stays for the user. Gives the first error
/// once the others are gone.
pub(super) fn delete_waiting(store: &Path, waiting: &[WaitingFile]) -> std::io::Result<()> {
    let of_one_install = waiting.chunk_by(|file, next| file.stage == next.stage);
    of_one_install.map(|files| delete_from_install(store, files)).fold(Ok(()), std::io::Result::and)
}

/// Deletes the files `waiting`, all of one install, that are still there ([`drop_unless_kept`]), unless the install's
/// record says by now that they stay for the user: a removal's record can name one from before that. Without a record
/// that says something they stay too, and one that can't be read is an error, so that a later call tries again.
fn delete_from_install(store: &Path, waiting: &[WaitingFile]) -> std::io::Result<()> {
    let Some(first) = waiting.first() else { return Ok(()) };
    let dir = store.join(STAGING).join(&first.stage);
    let stage = match open_stage(&dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        opened => opened?,
    };
    let left: Vec<&str> = waiting.iter().map(|file| file.name.as_str()).filter(|name| has_old(&stage, name)).collect();
    if left.is_empty() {
        return Ok(());
    }
    let Some(record) = Record::read(&stage)? else { return Ok(()) };
    let kept: HashSet<&str> = record.kept().collect();
    let goes = left.into_iter().filter(|name| !kept.contains(name));
    goes.map(|name| drop_unless_kept(&stage, &dir, name)).fold(Ok(()), std::io::Result::and)
}

/// Whether the temporary folder open as `stage` has the old file of `name`, or can't tell.
fn has_old(stage: &Dir, name: &str) -> bool {
    !find_staged(stage, Path::new(&old_name(name))).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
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

/// Deletes the old file of `name` from the temporary folder open as `stage`, if it is there. One that can't be
/// deleted now doesn't go back either, and the next call that locks the store tries again.
fn drop_for_good(stage: &Dir, name: &str) -> std::io::Result<()> {
    drop_old(stage, Path::new(&old_name(name))).inspect_err(|_| {
        if let Err(error) = note_goes(stage, name) {
            log::warn!("cannot record that the replaced file of {name} does not go back: {error}");
        }
    })
}

/// Notes in the record in the temporary folder open as `stage` that the old file of `name` is to be deleted. Without
/// a record nothing goes back.
fn note_goes(stage: &Dir, name: &str) -> std::io::Result<()> {
    match add_line(stage, name, Out::Goes) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        noted => noted,
    }
}

/// Adds the line for the old file of `name` ([`Out`]) to the record in the temporary folder open as `stage`, unless
/// the record has it. [`NotFound`](std::io::ErrorKind::NotFound) when there is no record that lists the file.
fn add_line(stage: &Dir, name: &str, out: Out) -> std::io::Result<()> {
    let files = Record::read(stage)?.map(|record| record.files).unwrap_or_default();
    let listed = files.iter().enumerate().find(|(_, file)| file.name == name);
    let (index, file) = listed.ok_or(std::io::ErrorKind::NotFound)?;
    if file.out == Some(out) {
        return Ok(());
    }
    // The line break comes first: the line before can have been cut short.
    let mut line = vec![b'\n'];
    line.resize(1 + index, b' ');
    line.push(out.end());
    append_staged(stage, Path::new(RECORD), &line)
}

/// Records that `files` move into `folder`, in the temporary folder open as `stage`: before the first of them replaces
/// something there, or before the first one that replaced nothing is taken out again.
pub(super) fn note_install(store: &Path, folder: &Folder, files: Vec<NewFile>, stage: &Dir) -> Result<(), Error> {
    let write = || -> std::io::Result<()> {
        let dir = dir_in(store, folder)?;
        let record = Record { dir, is_own: !matches!(folder, Folder::ByPath(_)), files };
        let mut file = create_staged(stage, Path::new(RECORD))?;
        file.write_all(&serde_json::to_vec(&record)?)?;
        file.sync_all()
    };
    write().map_err(io("recording the installation"))
}

/// Deletes the record in the temporary folder open as `stage`, which the next sweep of old ones can then
/// delete. A record that can't be deleted is emptied, and says nothing.
pub(super) fn forget_install(stage: &Dir) {
    if let Err(error) = remove_or_empty(stage, Path::new(RECORD)) {
        log::warn!("cannot delete the record of a font installation: {error}");
    }
}

/// Whether the temporary folder `name` in `staging` can hold files that go back or stay for the user, so that it
/// isn't deleted for its age.
pub(super) fn is_waiting(staging: &Dir, name: &Path) -> bool {
    // One that can't be opened, or whose record can't be read, stays too: that can pass.
    match staging.open_dir(name) {
        Ok(stage) => !matches!(Record::read(&stage), Ok(None)) || has_damaged_record(&stage) || has_ending(&stage, KEPT),
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Whether the temporary folder open as `stage` has a file whose name ends with `ending`, or can't tell.
fn has_ending(stage: &Dir, ending: &str) -> bool {
    stage.names().map_or(true, |names| names.iter().any(|name| name.to_string_lossy().ends_with(ending)))
}

/// Whether the record in the temporary folder open as `stage`, which says nothing that can be used, was whole
/// once: an old or a new file is out, and the first one moves only after the record is on the disk. An emptied
/// record is one that was deleted ([`forget_install`]).
fn has_damaged_record(stage: &Dir) -> bool {
    let is_there = match find_staged(stage, Path::new(RECORD)) {
        Ok(there) => !there.is_file() || there.len() > 0,
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    is_there && [OLD, NEW].iter().any(|ending| has_ending(stage, ending))
}

impl FontStore {
    /// Puts back what each install whose process ended had moved out and not replaced, and notes in `settled`
    /// that a file went back. What a removal that waits names stays, and what it may name when its record can't
    /// be read: a file that the manifest doesn't list. The result tells whether there is such a removal. Called
    /// only with the store locked, so no install that left a record is still moving files.
    pub(super) fn settle_unfinished_installs(&self, settled: &mut Settled) -> bool {
        let (named, are_all_read) = named_by_removals(&self.dir);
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
                Ok(()) if held.is_empty() && are_all_read && !record.has_any_old(&stage) => forget_install(&stage),
                Ok(()) => {}
                // The record stays, so the next call tries again.
                Err(error) => log::warn!("cannot put back the fonts of the unfinished installation in {}: {error}", dir.display()),
            }
        }
        !named.is_empty() || !are_all_read
    }
}
