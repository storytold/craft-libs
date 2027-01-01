//! What holds for every way to write a file, whatever is at the destination.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{Part, Report, caught, detailed, short};
use crate::temp::{TempDir, one_name};

/// A write that is refused leaves every file as it was. One that fails or is canceled leaves each file as it was or whole.
pub const REFUSED: &str = "a write that is refused changes no file";
/// A write that the app reports as done leaves the whole file.
pub const COMPLETE: &str = "a write that is done is complete";
/// No temporary file stays, and no new file is there that is none of those of the write.
pub const LEFTOVER: &str = "no temporary file stays";
/// Files that the writer was not told to write stay as they were: the document's own file under another name among them.
pub const OTHERS: &str = "other files stay";
/// A version of the document's file that another program wrote is not replaced.
pub const FOREIGN: &str = "another program's version stays";
/// No writer panics. One that panics in an empty folder is not checked further, and is in [`Report::unchecked`] too.
pub const PANIC: &str = "no panic";
/// The writer writes to a folder that holds nothing else, without which nothing else can be checked. A writer that does not is
/// in [`Report::unchecked`] too.
pub const WRITES: &str = "writes to an empty folder";

/// A way to write a file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Writer {
    /// Its name: the command, with the format when it writes several.
    pub name: String,
    /// The name of the file to write, one that [`TempDir::file`] takes. `None` for a writer that is given a folder and
    /// names its files itself.
    pub file: Option<String>,
}

/// What is at the destination of a write. For a writer that names its files itself, the destination is that of the first
/// one, which can be in a folder of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Destination {
    /// A file of another document.
    OtherFile,
    /// The document's own file. Beside the files of a writer that is given a folder.
    OwnFile,
    /// A hard link to the document's own file.
    LinkToOwnFile,
    /// The document's own file, which another program wrote after the app read it.
    ChangedOwnFile,
    /// A hard link to the document's own file, which another program wrote after the app read it.
    LinkToChangedOwnFile,
    /// A folder.
    Folder,
    /// Nothing, in a folder in which no file can be made.
    LockedFolder,
    /// A file, in a folder in which no file can be made.
    FileInLockedFolder,
}

impl Destination {
    /// Every state.
    pub const ALL: &'static [Destination] = &[
        Destination::OtherFile,
        Destination::OwnFile,
        Destination::LinkToOwnFile,
        Destination::ChangedOwnFile,
        Destination::LinkToChangedOwnFile,
        Destination::Folder,
        Destination::LockedFolder,
        Destination::FileInLockedFolder,
    ];

    /// Its name in a row.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Destination::OtherFile => "other-file",
            Destination::OwnFile => "own-file",
            Destination::LinkToOwnFile => "link-to-own-file",
            Destination::ChangedOwnFile => "changed-own-file",
            Destination::LinkToChangedOwnFile => "link-to-changed-own-file",
            Destination::Folder => "folder",
            Destination::LockedFolder => "locked-folder",
            Destination::FileInLockedFolder => "file-in-locked-folder",
        }
    }

    /// Whether another program wrote the document's file.
    fn is_changed(self) -> bool {
        matches!(self, Destination::ChangedOwnFile | Destination::LinkToChangedOwnFile)
    }

    /// Whether the folder takes no new file.
    fn is_locked(self) -> bool {
        matches!(self, Destination::LockedFolder | Destination::FileInLockedFolder)
    }
}

/// Where a write stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    /// Someone cancels it at this step, counted from 0.
    Canceled(usize),
    /// The system reports a failure.
    Failure {
        /// Its place in the list of [`WritesFiles::failures`], counted from 0.
        kind: usize,
        /// The operation at which it comes, counted from 0 among those of the write that can fail in this way: for a full
        /// disk, each part that is written to a file.
        at: usize,
    },
}

/// How a write that was to stop ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Stopped {
    /// It came to the step. The result is what the app reported.
    Here(Result<(), String>),
    /// It was done before, or has no such step. When files changed, they are checked like those of a write that is done. When
    /// none did at the first step, the rows of all steps are in [`Report::unchecked`].
    Before,
}

/// An app that writes files.
pub trait WritesFiles {
    /// The app with a document that is saved.
    type Saved;

    /// Every way to write a file or several files.
    fn writers(&self) -> Vec<Writer>;

    /// The names of the failures that the app can cause in a write, such as `disk-full`. Each one is tried with every
    /// writer. The list is empty for an app that can cause none.
    fn failures(&self) -> Vec<String>;

    /// A session with a document that is saved as the file `own` and edited after that, so that what a writer writes
    /// differs from the file. Its other files go to `beside`, a folder that no writer is given. The document is one that
    /// every writer can write.
    fn saved(&self, own: &Path, beside: &Path, writer: &Writer) -> Self::Saved;

    /// Writes with `writer` to `to`, a file, or a folder for a writer that names its files itself.
    ///
    /// # Errors
    ///
    /// The message with which the app refuses it.
    fn write(&self, session: &mut Self::Saved, writer: &Writer, to: &Path) -> Result<(), String>;

    /// [`Self::write`] that stops at `stop`.
    fn write_stopped(&self, session: &mut Self::Saved, writer: &Writer, to: &Path, stop: Stop) -> Stopped;

    /// Whether `written` is a whole file of the kind that `whole` is, which the same writer made of the same document.
    /// Two files of one document differ in dates and ids, so this compares the size and the first four bytes. The size of a
    /// short file may differ by a third. A file of the right size that is damaged after its start passes. An app that can
    /// read its files back gives a check of its own here.
    fn is_complete(&self, _writer: &Writer, whole: &[u8], written: &[u8]) -> bool {
        let room = (64 + whole.len() / 50).min(whole.len() / 3);
        whole.len().abs_diff(written.len()) <= room && written.starts_with(whole.get(..4).unwrap_or(whole))
    }
}

/// The name of the document's file where the writer does not write to it.
const OWN: &str = "own document";
/// The folder inside the one of a test that the writer writes in.
const TO: &str = "to";
/// What another program wrote, and the text of a file that is not the document's.
const FOREIGN_TEXT: &[u8] = b"written by another program";
/// The steps at which a write is canceled, and the operations at which each failure comes. A write with more of them stops
/// at some.
const STEPS: [usize; 8] = [0, 1, 2, 3, 5, 8, 13, 21];

/// The files below a folder by their path in it, with their bytes. A folder is there with `None`.
type Tree = BTreeMap<PathBuf, Option<Vec<u8>>>;

/// Whether a file, or a folder that it is in, has the name of one that is not finished: a hidden name, or one that ends
/// in `.part` or `.tmp`.
fn is_temporary(path: &Path) -> bool {
    path.iter().any(|name| {
        let kind = Path::new(name).extension();
        name.to_string_lossy().starts_with('.') || kind.is_some_and(|kind| kind.eq_ignore_ascii_case("part") || kind.eq_ignore_ascii_case("tmp"))
    })
}

/// What a write made or changed, by the folder before and after it.
fn changed<'t>(before: &Tree, after: &'t Tree) -> Vec<(&'t Path, Option<&'t [u8]>)> {
    let changed = after.iter().filter(|(path, bytes)| before.get(*path) != Some(bytes));
    changed.map(|(path, bytes)| (path.as_path(), bytes.as_deref())).collect()
}

/// Writes with the writers of `part` to each [`Destination`], and stops each write at some of its steps and by each of
/// [`WritesFiles::failures`]. The rows are the writers, with the destination or the step after the name. Only the files in
/// the temporary folder of a write are compared, so a file that a writer makes outside that folder is not noticed.
pub fn check<A: WritesFiles>(app: &A, part: Part) -> Report {
    let writers: Vec<Writer> = app.writers().into_iter().enumerate().filter(|(at, _)| part.takes(*at)).map(|(_, w)| w).collect();
    let mut report = Report::new(writers.iter().map(|w| w.name.clone()));
    for writer in &writers {
        let mut suite = Suite { app, writer, report: &mut report };
        if let Err((rule, why)) = suite.writer() {
            suite.fail(rule, "", &why);
            report.unchecked.insert(writer.name.clone(), short(&format!("{rule}: {why}")));
        }
    }
    report
}

/// The rule that ends the check of a writer, with what was wrong.
type Ended = (&'static str, String);

/// The end of a check at a file that cannot be made or read.
fn ended(error: impl ToString) -> Ended {
    (WRITES, error.to_string())
}

/// The suite for one writer.
struct Suite<'a, A> {
    app: &'a A,
    writer: &'a Writer,
    report: &'a mut Report,
}

/// How far a write came that was to stop at a step.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Came {
    /// To the step.
    Here,
    /// To its end, without that step.
    ToTheEnd,
    /// It has no such step, and it changed no file.
    Nowhere,
}

/// A place for one write: the folder, and the paths in it.
struct Place {
    folder: TempDir,
    /// What the writer is given.
    to: PathBuf,
}

impl Place {
    fn new(writer: &Writer) -> io::Result<Self> {
        let folder = TempDir::new("writers")?;
        for name in [TO, "beside"] {
            fs::create_dir(folder.path().join(name))?;
        }
        let mut to = folder.path().join(TO);
        if let Some(file) = &writer.file {
            one_name("file name", file)?;
            to.push(file);
        }
        Ok(Self { folder, to })
    }

    /// The folder that the writer writes in.
    fn inside(&self) -> PathBuf {
        self.folder.path().join(TO)
    }

    fn beside(&self) -> PathBuf {
        self.folder.path().join("beside")
    }

    /// Every file of the place.
    fn tree(&self) -> io::Result<Tree> {
        let mut tree = Tree::new();
        let mut folders = vec![self.folder.path().to_path_buf()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder)? {
                let path = entry?.path();
                let name = path.strip_prefix(self.folder.path()).unwrap_or(&path).to_path_buf();
                if path.is_dir() {
                    tree.insert(name, None);
                    folders.push(path);
                } else {
                    tree.insert(name, Some(fs::read(&path)?));
                }
            }
        }
        Ok(tree)
    }
}

impl<A: WritesFiles> Suite<'_, A> {
    /// Records a broken rule for the writer with `state`, a destination or a step.
    fn fail(&mut self, rule: &'static str, state: &str, what: &str) {
        let row = if state.is_empty() { self.writer.name.clone() } else { detailed(&self.writer.name, state) };
        self.report.fail(rule, row, "", short(what));
    }

    /// Checks the writer. An error tells why it cannot be checked to the end.
    fn writer(&mut self) -> Result<(), Ended> {
        let whole = self.written_whole()?;
        for &state in Destination::ALL {
            self.state(state, &whole).map_err(|e| ended(format!("{}: {e}", state.name())))?;
        }
        self.stopped_at_steps("canceled", Stop::Canceled, &whole).map_err(ended)?;
        for (kind, name) in self.app.failures().iter().enumerate() {
            self.stopped_at_steps(&format!("failure-{name}"), |at| Stop::Failure { kind, at }, &whole).map_err(ended)?;
        }
        Ok(())
    }

    /// Stops a write at each of [`STEPS`], up to the first one that it does not come to. The rows call the reason `what`.
    /// A write that does not come to the first one and changes no file is unchecked at all of them.
    fn stopped_at_steps(&mut self, what: &str, stop: impl Fn(usize) -> Stop, whole: &Tree) -> io::Result<()> {
        let state = |at: usize| format!("{what}-at-{at}");
        for (number, at) in STEPS.into_iter().enumerate() {
            let came = self.stopped(&state(at), stop(at), whole)?;
            if number == 0 && came == Came::Nowhere {
                let why = "the write has no such step and changes no file";
                let rows = STEPS.map(|at| (detailed(&self.writer.name, &state(at)), why.to_string()));
                self.report.unchecked.extend(rows);
            }
            if came != Came::Here {
                break;
            }
        }
        Ok(())
    }

    /// The files that the writer writes to an empty folder, by their path in the place. A file that was there before is none
    /// of them, and neither is a temporary one or one outside the folder.
    fn written_whole(&mut self) -> Result<Tree, Ended> {
        let place = Place::new(self.writer).map_err(ended)?;
        let mut session = self.app.saved(&place.beside().join(OWN), &place.beside(), self.writer);
        let before = place.tree().map_err(ended)?;
        self.report.calls += 1;
        caught(|| self.app.write(&mut session, self.writer, &place.to)).map_err(|panic| (PANIC, panic))?.map_err(ended)?;
        let mut after = place.tree().map_err(ended)?;
        for path in before.iter().filter(|(path, bytes)| after.get(*path) != Some(bytes)).map(|(path, _)| path) {
            let what = if after.contains_key(path) { "changed" } else { "is gone" };
            self.fail(OTHERS, "", &format!("{} {what}", path.display()));
        }
        after.retain(|path, _| !before.contains_key(path));
        let given = self.writer.file.as_ref().map(|file| Path::new(TO).join(file));
        let counts = |path: &Path| path.starts_with(TO) && (!is_temporary(path) || given.as_deref() == Some(path));
        for path in after.keys().filter(|path| !counts(path)) {
            self.fail(LEFTOVER, "", &format!("{} stays", path.display()));
        }
        after.retain(|path, _| counts(path));
        // A folder with the name of the file to write is not that file.
        let is_file = |path: &Path| after.get(path).is_some_and(Option::is_some);
        if after.values().all(Option::is_none) || given.is_some_and(|file| !is_file(&file)) {
            return Err(ended(format!("writes {:?} for {}", after.keys().collect::<Vec<_>>(), place.to.display())));
        }
        Ok(after)
    }

    /// Writes to a destination in `state`. `whole` is what the writer writes to an empty folder.
    fn state(&mut self, state: Destination, whole: &Tree) -> io::Result<()> {
        let place = Place::new(self.writer)?;
        // The file that is there: the one that the writer is given, or the first one that it names.
        let first = whole.iter().find(|(_, bytes)| bytes.is_some()).map(|(path, _)| place.folder.path().join(path));
        let target = first.filter(|_| self.writer.file.is_none()).unwrap_or_else(|| place.to.clone());
        let own = self.prepared(state, &place, &target)?;
        let mut session = self.app.saved(&own, &place.beside(), self.writer);
        if matches!(state, Destination::LinkToOwnFile | Destination::LinkToChangedOwnFile) {
            fs::hard_link(&own, &target)?;
        }
        if state.is_changed() {
            fs::write(&own, FOREIGN_TEXT)?;
        }
        let Some(_locked) = Locked::new(target.parent().unwrap_or(&target), state.is_locked())? else {
            self.report.unchecked.insert(detailed(&self.writer.name, state.name()), "this user can write in every folder".to_string());
            return Ok(());
        };
        let before = place.tree()?;
        self.report.calls += 1;
        let result = match caught(|| self.app.write(&mut session, self.writer, &place.to)) {
            Ok(result) => result,
            Err(panic) => {
                self.fail(PANIC, state.name(), &panic);
                return Ok(());
            }
        };
        let after = place.tree()?;
        self.compare(state.name(), &result, (&before, &after), whole);
        if state.is_changed() && before.iter().any(|(path, bytes)| bytes.as_deref() == Some(FOREIGN_TEXT) && after.get(path) != Some(bytes)) {
            self.fail(FOREIGN, state.name(), &format!("replaced, and the writer reports {result:?}"));
        }
        Ok(())
    }

    /// Makes what is at `target` before the document is saved, and gives the path of the document's file.
    fn prepared(&self, state: Destination, place: &Place, target: &Path) -> io::Result<PathBuf> {
        // The files that a writer names itself can be in folders of their own.
        if let Some(folder) = target.parent() {
            fs::create_dir_all(folder)?;
        }
        match state {
            Destination::OtherFile | Destination::FileInLockedFolder => fs::write(target, FOREIGN_TEXT)?,
            Destination::Folder => fs::create_dir(target)?,
            // A document need not have a format that the writer's own names can hold.
            Destination::OwnFile | Destination::ChangedOwnFile if self.writer.file.is_none() => return Ok(place.inside().join(OWN)),
            Destination::OwnFile | Destination::ChangedOwnFile => return Ok(target.to_path_buf()),
            Destination::LinkToOwnFile | Destination::LinkToChangedOwnFile | Destination::LockedFolder => {}
        }
        Ok(place.beside().join(OWN))
    }

    /// Writes over a file of another document and stops at `stop`, which the rows call `state`.
    fn stopped(&mut self, state: &str, stop: Stop, whole: &Tree) -> io::Result<Came> {
        let place = Place::new(self.writer)?;
        for path in whole.iter().filter(|(_, bytes)| bytes.is_some()).map(|(path, _)| place.folder.path().join(path)) {
            path.parent().map_or(Ok(()), fs::create_dir_all)?;
            fs::write(path, FOREIGN_TEXT)?;
        }
        let mut session = self.app.saved(&place.beside().join(OWN), &place.beside(), self.writer);
        let before = place.tree()?;
        self.report.calls += 1;
        match caught(|| self.app.write_stopped(&mut session, self.writer, &place.to, stop)) {
            Ok(Stopped::Before) => {
                let after = place.tree()?;
                // An app without such a step need not write.
                if after == before {
                    return Ok(Came::Nowhere);
                }
                self.compare(state, &Ok(()), (&before, &after), whole);
                return Ok(Came::ToTheEnd);
            }
            Ok(Stopped::Here(result)) => {
                let after = place.tree()?;
                if result.is_err() && after != before {
                    self.half_written(state, (&before, &after), whole);
                } else {
                    self.compare(state, &result, (&before, &after), whole);
                }
            }
            Err(panic) => self.fail(PANIC, state, &panic),
        }
        Ok(Came::Here)
    }

    /// Checks the files of a stopped write that changed some: each one is as before or complete. A writer of several
    /// files can have written the first ones.
    fn half_written(&mut self, state: &str, (before, after): (&Tree, &Tree), whole: &Tree) {
        self.made(state, (before, after), whole);
        for path in before.keys().filter(|path| !after.contains_key(*path)) {
            self.fail(REFUSED, state, &format!("{} is gone", path.display()));
        }
    }

    /// Checks the files after a write with `result`.
    fn compare(&mut self, state: &str, result: &Result<(), String>, (before, after): (&Tree, &Tree), whole: &Tree) {
        let gone: Vec<&PathBuf> = before.keys().filter(|path| !after.contains_key(*path)).collect();
        if let Err(why) = result {
            let changed: Vec<&Path> = changed(before, after).into_iter().map(|(path, _)| path).collect();
            let new: Vec<&Path> = changed.iter().copied().filter(|path| !before.contains_key(*path)).collect();
            if !new.is_empty() {
                self.fail(LEFTOVER, state, &format!("{new:?} stays; refused with: {why}"));
            }
            if new.len() < changed.len() || !gone.is_empty() {
                self.fail(REFUSED, state, &format!("{changed:?} changed and {gone:?} gone; refused with: {why}"));
            }
            return;
        }
        let missing = self.made(state, (before, after), whole);
        if !missing.is_empty() {
            self.fail(COMPLETE, state, &format!("leaves out {missing:?}"));
        }
        if !gone.is_empty() {
            self.fail(OTHERS, state, &format!("{gone:?} gone"));
        }
    }

    /// Checks the files that a write made or changed: each one is complete, and is another one of the files in `whole`.
    /// Gives the files in `whole` that are not among them, without those that had the same bytes before.
    fn made<'t>(&mut self, state: &str, (before, after): (&Tree, &Tree), whole: &'t Tree) -> Vec<&'t Path> {
        let (app, writer) = (self.app, self.writer);
        let files: Vec<(&Path, &[u8])> = whole.iter().filter_map(|(path, bytes)| Some((path.as_path(), bytes.as_deref()?))).collect();
        let changed = changed(before, after);
        // A file that gets the bytes that it has does not change. One that is only like the file to write was not written.
        let has = |tree: &Tree, path: &Path, wanted: &[u8]| tree.get(path).and_then(Option::as_deref) == Some(wanted);
        let same = files.iter().filter(|(path, wanted)| has(before, path, wanted) && has(after, path, wanted));
        let same: Vec<&Path> = same.map(|(path, _)| *path).collect();
        // A writer that keeps the files there gives its own ones other names, in the same folder and with the same ending.
        let can_be = |path: &Path, file: &Path| {
            let renamed = writer.file.is_none() && !is_temporary(path) && !whole.contains_key(path);
            let unused = changed.iter().all(|(other, _)| *other != file);
            path == file || (renamed && unused && path.parent() == file.parent() && path.extension() == file.extension())
        };
        // The changed files come first, so that one of the others takes a place only when each of them keeps one.
        let mut pairs = paired(changed.len() + same.len(), files.len(), &|at, place| {
            let (file, wanted) = files[place];
            let Some((path, bytes)) = changed.get(at) else { return same[at - changed.len()] == file };
            can_be(path, file) && bytes.is_some_and(|bytes| app.is_complete(writer, wanted, bytes))
        });
        for (at, (path, bytes)) in changed.iter().enumerate() {
            if pairs.contains(&Some(at)) {
                continue;
            }
            let free = |place: usize| pairs[place].is_none_or(|other| other >= changed.len());
            let place = (0..files.len()).find(|place| free(*place) && can_be(path, files[*place].0));
            match (place, bytes) {
                (Some(place), Some(bytes)) => {
                    pairs[place] = Some(at);
                    let (file, wanted) = files[place];
                    let what = format!("{} has {} bytes, and a whole {} has {}", path.display(), bytes.len(), file.display(), wanted.len());
                    self.fail(COMPLETE, state, &what);
                }
                (_, None) if whole.get(*path) == Some(&None) => {}
                _ if before.contains_key(*path) => self.fail(OTHERS, state, &format!("{} changed", path.display())),
                _ => self.fail(LEFTOVER, state, &format!("{} stays", path.display())),
            }
        }
        let missing = files.iter().zip(&pairs).filter(|(_, at)| at.is_none());
        missing.map(|((path, _), _)| *path).collect()
    }
}

/// Puts as many of `files` files as it can into `places` places, each one into a place that it `fits`. A file that has a
/// place keeps one when a later file gets its own. Gives the file in each place.
fn paired(files: usize, places: usize, fits: &dyn Fn(usize, usize) -> bool) -> Vec<Option<usize>> {
    let mut taken = vec![None; places];
    for file in 0..files {
        gets_place(file, fits, &mut taken, &mut vec![false; places]);
    }
    taken
}

/// Puts `file` into one of the places that are not `tried` yet, and the file that is there into another one that it fits.
/// Whether that was possible.
fn gets_place(file: usize, fits: &dyn Fn(usize, usize) -> bool, taken: &mut [Option<usize>], tried: &mut [bool]) -> bool {
    (0..taken.len()).any(|place| {
        if tried[place] || !fits(file, place) {
            return false;
        }
        tried[place] = true;
        let free = taken[place].is_none_or(|other| gets_place(other, fits, taken, tried));
        if free {
            taken[place] = Some(file);
        }
        free
    })
}

/// A folder in which no file can be made, until this is dropped.
struct Locked(Option<(PathBuf, fs::Permissions)>);

impl Locked {
    /// Takes the permission to make files in `folder`, when `lock`. `None` where that does not stop this user: for a
    /// superuser, and on a system whose folders have no such permission.
    fn new(folder: &Path, lock: bool) -> io::Result<Option<Self>> {
        if !lock {
            return Ok(Some(Self(None)));
        }
        let permissions = fs::metadata(folder)?.permissions();
        let mut locked = permissions.clone();
        locked.set_readonly(true);
        fs::set_permissions(folder, locked)?;
        let guard = Self(Some((folder.to_path_buf(), permissions)));
        // A new file under a name that is free, so that the files in the folder stay as they are.
        match tempfile::NamedTempFile::new_in(folder) {
            Ok(probe) => probe.close().map(|()| None),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(Some(guard)),
            Err(e) => Err(e),
        }
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        if let Some((folder, permissions)) = self.0.take() {
            // The folder is a test's own and goes next. When this fails, removing it says so.
            let _ = fs::set_permissions(folder, permissions);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{COMPLETE, LEFTOVER, Locked, Report, Stop, Stopped, Suite, TempDir, Tree, Writer, WritesFiles, paired};

    /// An app whose files before and after a write a test gives.
    struct Files;

    impl WritesFiles for Files {
        type Saved = ();

        fn writers(&self) -> Vec<Writer> {
            vec![Writer { name: "package".into(), file: None }]
        }

        fn failures(&self) -> Vec<String> {
            vec![]
        }

        fn saved(&self, _: &Path, _: &Path, _: &Writer) {}

        fn write(&self, (): &mut (), _: &Writer, _: &Path) -> Result<(), String> {
            Ok(())
        }

        fn write_stopped(&self, (): &mut (), _: &Writer, _: &Path, _: Stop) -> Stopped {
            Stopped::Before
        }
    }

    /// Files by their name, with their text.
    type Texts<'a> = &'a [(&'a str, &'a str)];

    /// The rules that a package breaks which is done and turns the files `before` into `after`. It makes the files `whole`
    /// in an empty folder.
    fn broken(whole: Texts, before: Texts, after: Texts) -> Vec<&'static str> {
        let tree = |files: Texts| files.iter().map(|(name, text)| (PathBuf::from(name), Some(text.as_bytes().to_vec()))).collect::<Tree>();
        let (writer, mut report) = (Files.writers().remove(0), Report::default());
        let mut suite = Suite { app: &Files, writer: &writer, report: &mut report };
        suite.compare("other-file", &Ok(()), (&tree(before), &tree(after)), &tree(whole));
        report.failures().iter().map(|f| f.rule).collect()
    }

    #[test]
    fn a_file_that_has_the_bytes_to_write_already_is_written() {
        // Two texts of which each could be the other one, by their size and their start.
        const RED: &str = "red, green, blue";
        const ROSE: &str = "red, rose, blue";
        let (one, two) = (("one.txt", RED), ("two.txt", ROSE));
        // The files in an empty folder, those that are there, those that are new after the write, and the broken rules.
        let rows: [(&str, Texts, Texts, Texts, &[&str]); _] = [
            ("the same bytes", &[one], &[one], &[], &[]),
            ("only a file like it", &[one], &[("one.txt", ROSE)], &[], &[COMPLETE]),
            ("the other one under another name", &[one, two], &[one, ("two.txt", "old")], &[("two 2.txt", ROSE)], &[]),
            ("both under other names", &[one, two], &[one, two], &[("one 2.txt", RED), ("two 2.txt", ROSE)], &[]),
            ("twice under other names", &[one], &[one], &[("one 2.txt", RED), ("one 3.txt", RED)], &[LEFTOVER]),
            ("a part of it under another name", &[one], &[one], &[("one 2.txt", "red")], &[COMPLETE]),
        ];
        for (what, whole, before, new, rules) in rows {
            assert_eq!(broken(whole, before, &[before, new].concat()), rules, "{what}");
        }
    }

    #[test]
    fn a_folder_that_is_locked_keeps_its_files() {
        let folder = TempDir::new("locked").unwrap();
        let file = folder.file("probe").unwrap();
        fs::write(&file, "text").unwrap();
        drop(Locked::new(folder.path(), true).unwrap());
        let names: Vec<OsString> = fs::read_dir(folder.path()).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        assert_eq!(names, ["probe"]);
        assert_eq!(fs::read_to_string(&file).unwrap(), "text");
    }

    #[test]
    fn a_file_moves_when_another_one_fits_only_in_its_place() {
        let fits = |file: usize, place: usize| [[true, true, false], [true, false, true], [true, false, false]][file][place];
        assert_eq!(paired(3, 3, &fits), [Some(2), Some(0), Some(1)]);
        assert_eq!(paired(2, 2, &|_, place| place == 0), [Some(0), None]);
    }
}
