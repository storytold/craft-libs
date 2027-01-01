//! The folders of the store: one for each installed model, and one for each download that is not complete.
//!
//! `models/<id>` has the files of an installed model and [`MARKER`], which names the files that were
//! checked. `parts/<id>` has the files of a download, and there the marker names the files that it is for. It
//! becomes `models/<id>` in one step, after the size and the SHA-256 of every file were right.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use craft_atomic::{RenameRetry, atomic_write, retry_rename, written_but_not_flushed};
use craft_guard::read_text;
use craft_owner_only::{create_private_dir_all_where_kept, restrict_to_owner_where_kept};

use crate::error::StoreError;
use crate::model::{Model, ModelFile, is_name};

/// The file that names the files of a model.
pub(crate) const MARKER: &str = "model.json";
pub(crate) const LONGEST_MARKER: u64 = 64 << 10;
/// The disk keeps at least this many bytes free.
pub const RESERVE: u64 = 1 << 30;

type Rename = fn(&Path, &Path) -> io::Result<()>;

/// What a store asks the system.
#[derive(Clone, Copy, Debug)]
#[non_exhaustive]
pub struct StoreOptions {
    /// Reads the bytes that are free on the disk of a folder. Tests put a fixed answer here.
    pub free_space: fn(&Path) -> Option<u64>,
    rename: Rename,
}

impl Default for StoreOptions {
    fn default() -> Self {
        Self { free_space: craft_guard::free_space, rename }
    }
}

/// The downloads that are there with all files checked, by the id of the model. Each has a number of its own.
#[derive(Debug, Default)]
struct Checked {
    last: u64,
    downloads: HashMap<String, u64>,
}

/// The models of a program, in a folder of its own.
///
/// One program at a time has the store in a folder. It runs one download at a time in the store because each
/// download checks the free space on its own. It does not remove a model while it is downloaded or used.
///
/// Each function that gets a model takes only one of [`Store::models`].
#[derive(Debug)]
pub struct Store {
    models: PathBuf,
    parts: PathBuf,
    offered: Vec<Model>,
    left_out: usize,
    /// The ids of the models whose files changed, until they are installed again.
    changed: Mutex<HashSet<String>>,
    checked: Mutex<Checked>,
    options: StoreOptions,
}

impl Store {
    /// The store in `folder`, which offers `models`. The folder is created when it is missing, and only this
    /// user can open the folders in it. The store tries to remove downloads of models it no longer offers.
    /// Downloads it cannot remove stay until the next start, when it tries again.
    /// The store restores an older revision if it is the only copy, even if the model is no longer offered.
    /// If the move fails, the older revision stays in `parts` until the next start.
    pub fn open(folder: &Path, models: Vec<Model>, options: StoreOptions) -> io::Result<Self> {
        let given = models.len();
        // two models never have one folder, also where `A` is `a`
        let mut ids = HashSet::new();
        let offered: Vec<Model> = models.into_iter().filter(|model| model.is_valid() && ids.insert(model.id.to_ascii_lowercase())).collect();
        let store = Self {
            models: folder.join("models"),
            parts: folder.join("parts"),
            left_out: given.saturating_sub(offered.len()),
            offered,
            changed: Mutex::default(),
            checked: Mutex::default(),
            options,
        };
        for folder in [&store.models, &store.parts] {
            // the store deletes what is in these folders, so they must not be links to other ones
            if std::fs::symlink_metadata(folder).is_ok_and(|data| !data.is_dir()) {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            make(folder)?;
        }
        for entry in std::fs::read_dir(&store.parts)?.flatten() {
            let (name, path) = (entry.file_name(), entry.path());
            let is_offered = name.to_str().is_some_and(|id| store.find(id).is_some());
            if !is_offered && !store.waits(&name, &path) {
                let _ = remove(&path);
            }
        }
        Ok(store)
    }

    /// Tries to restore the older revision in `path`. Returns whether it is the only copy and the move failed.
    fn waits(&self, name: &OsStr, path: &Path) -> bool {
        let Some(id) = name.to_str().and_then(|name| name.strip_prefix('.')).filter(|id| is_name(id)) else { return false };
        let id = self.offered.iter().find(|model| model.id.eq_ignore_ascii_case(id)).map_or(id, |model| model.id.as_str());
        let folder = self.models.join(id);
        is_folder(path) && std::fs::symlink_metadata(&folder).is_err() && (self.options.rename)(path, &folder).is_err()
    }

    /// The models that can be installed.
    pub fn models(&self) -> &[Model] {
        &self.offered
    }

    /// How many models of the list are not offered, because they are not valid or have the id of another one.
    pub fn left_out(&self) -> usize {
        self.left_out
    }

    /// The offered model with this id.
    pub fn find(&self, id: &str) -> Option<&Model> {
        self.offered.iter().find(|model| model.id == id)
    }

    /// Whether `model` is one of the store. Another one can have an id that leads out of its folders.
    pub(crate) fn offers(&self, model: &Model) -> Result<(), StoreError> {
        if self.find(&model.id) == Some(model) { Ok(()) } else { Err(StoreError::NotOffered) }
    }

    /// The folder with the files of `model`. `None` when it is not installed.
    pub fn installed_folder(&self, model: &Model) -> Option<PathBuf> {
        self.is_installed(model).then(|| self.folder(model))
    }

    fn folder(&self, model: &Model) -> PathBuf {
        self.models.join(&model.id)
    }

    /// The folder with the files of a download.
    pub(crate) fn part(&self, model: &Model) -> PathBuf {
        self.parts.join(&model.id)
    }

    /// Whether the files that are there are the ones that were checked, by their names and sizes. The program
    /// checks the content when it opens them, and calls [`Store::forget`] when it is another one.
    pub fn is_installed(&self, model: &Model) -> bool {
        if self.offers(model).is_err() {
            return false;
        }
        let folder = self.folder(model);
        // a link could lead to files outside the store
        if self.changed().contains(&model.id) || !is_folder(&folder) {
            return false;
        }
        let checked = read_marker(&folder);
        checked.len() == model.files.len()
            && model.files.iter().all(|file| checked.iter().any(|old| old.is_same(file)) && length(&folder.join(&file.name)) == Some(file.bytes))
    }

    /// Gets ready for a download, and gives its folder. What an earlier download left of the same files stays.
    pub(crate) fn prepare(&self, model: &Model) -> Result<PathBuf, StoreError> {
        self.offers(model)?;
        self.checked().downloads.remove(&model.id);
        let folder = self.part(model);
        // a link could lead out of the store
        if std::fs::symlink_metadata(&folder).is_ok_and(|data| !data.is_dir()) {
            remove(&folder)?;
        }
        make(&folder)?;
        // an older revision can have had other files, and other content in a file with the same name
        let before = read_marker(&folder);
        let goes_on = |name: &OsStr| model.files.iter().any(|file| name == file.name.as_str() && before.iter().any(|old| old.is_same(file)));
        for entry in std::fs::read_dir(&folder)? {
            let entry = entry?;
            // the marker stays until the new one takes its place, or a crash here would lose what there is
            if !goes_on(&entry.file_name()) && entry.file_name() != MARKER {
                remove(&entry.path())?;
            }
        }
        write_marker(&folder, &model.files)?;
        let mut there = 0u64;
        for file in &model.files {
            let path = folder.join(&file.name);
            match std::fs::symlink_metadata(&path) {
                Ok(data) if data.is_file() && data.len() <= file.bytes => there = there.saturating_add(data.len()),
                Ok(_) => remove(&path)?,
                Err(_) => {}
            }
        }
        let missing = model.bytes().saturating_sub(there);
        let free = (self.options.free_space)(&folder).ok_or(StoreError::SpaceUnknown)?;
        if free < missing.saturating_add(RESERVE) {
            return Err(StoreError::TooLittleSpace { missing, reserve: RESERVE });
        }
        Ok(folder)
    }

    /// Whether the disk has so little space left that a download has to stop.
    pub(crate) fn is_full(&self) -> bool {
        (self.options.free_space)(&self.parts).is_some_and(|free| free < RESERVE)
    }

    /// Remembers that all files of the download are checked, and gives the number of the download.
    pub(crate) fn check(&self, model: &Model) -> u64 {
        let mut checked = self.checked();
        checked.last = checked.last.wrapping_add(1);
        let number = checked.last;
        checked.downloads.insert(model.id.clone(), number);
        number
    }

    /// Makes an installed model of the download with this number from [`Store::check`].
    pub(crate) fn finish(&self, model: &Model, number: u64) -> Result<(), StoreError> {
        // held to the end, so that no other download of the model starts in the folder that is moved
        let mut checked = self.checked();
        if checked.downloads.get(&model.id) != Some(&number) {
            return Err(StoreError::DownloadGone);
        }
        let parts = self.part(model);
        if !is_folder(&parts) || !model.files.iter().all(|file| length(&parts.join(&file.name)) == Some(file.bytes)) {
            return Err(StoreError::DownloadGone);
        }
        write_marker(&parts, &model.files)?;
        replace(&self.folder(model), &parts, &self.old(model), self.options.rename)?;
        checked.downloads.remove(&model.id);
        self.changed().remove(&model.id);
        Ok(())
    }

    fn checked(&self) -> MutexGuard<'_, Checked> {
        self.checked.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where the older revision is while the new one takes its place. Opening the store restores it if it is
    /// the only copy and removes it if the model already has its folder.
    fn old(&self, model: &Model) -> PathBuf {
        self.parts.join(old_name(model))
    }

    fn changed(&self) -> MutexGuard<'_, HashSet<String>> {
        self.changed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Deletes what there is of a download.
    pub fn discard(&self, model: &Model) -> Result<(), StoreError> {
        self.offers(model)?;
        self.checked().downloads.remove(&model.id);
        Ok(remove(&self.part(model))?)
    }

    /// Makes a model whose files changed one that is not installed. Its files stay until it is installed again
    /// or removed.
    pub fn forget(&self, model: &Model) {
        if self.offers(model).is_err() {
            return;
        }
        self.changed().insert(model.id.clone());
        let folder = self.folder(model);
        // when this fails, the model is not installed until the program ends, and the next job checks it again
        if is_folder(&folder) {
            let _ = remove(&folder.join(MARKER));
        }
    }

    /// Deletes an installed model, its older revision and what there is of its download.
    pub fn remove(&self, model: &Model) -> Result<(), StoreError> {
        self.offers(model)?;
        // held to the end, so that no install of a finished download brings the model back meanwhile
        let mut checked = self.checked();
        checked.downloads.remove(&model.id);
        // first, because the next start would bring it back when the model is gone
        for entry in std::fs::read_dir(&self.parts)? {
            let entry = entry?;
            if old_name(model).eq_ignore_ascii_case(entry.file_name()) {
                remove(&entry.path())?;
            }
        }
        remove(&self.folder(model))?;
        Ok(remove(&self.part(model))?)
    }
}

/// The name of the folder with the older revision of a model.
fn old_name(model: &Model) -> std::ffi::OsString {
    format!(".{}", model.id).into()
}

/// Makes a folder that only this user can open. One that exists is made private too, and a link is an error.
/// A disk that keeps no access rights, such as one with FAT32, has an ordinary folder.
fn make(folder: &Path) -> io::Result<()> {
    create_private_dir_all_where_kept(folder)?;
    restrict_to_owner_where_kept(folder)
}

/// The files that the marker in `folder` names. None when there is no marker that can be read.
fn read_marker(folder: &Path) -> Vec<ModelFile> {
    // reading a named pipe would wait
    let marker = Some(folder.join(MARKER)).filter(|marker| length(marker).is_some());
    let text = marker.and_then(|marker| read_text(&marker, LONGEST_MARKER).ok());
    text.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Writes the marker in one step. An older one is there until then.
fn write_marker(folder: &Path, files: &[ModelFile]) -> io::Result<()> {
    let marker = folder.join(MARKER);
    // the write would follow a link
    if length(&marker).is_none() {
        remove(&marker)?;
    }
    // the marker is in place also when only its folder could not be flushed
    atomic_write(&marker, &serde_json::to_vec(files)?).or_else(|e| if written_but_not_flushed(&e) { Ok(()) } else { Err(e) })
}

/// The length of a file that is not a link.
fn length(path: &Path) -> Option<u64> {
    std::fs::symlink_metadata(path).ok().filter(std::fs::Metadata::is_file).map(|data| data.len())
}

fn is_folder(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|data| data.is_dir())
}

/// Renames with a few tries: on Windows another program can have a file open for a moment.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    retry_rename(RenameRetry::platform(), || std::fs::rename(from, to))
}

/// Moves `new` to `folder`. What was in `folder` waits in `old`, and comes back when the move fails.
fn replace(folder: &Path, new: &Path, old: &Path, rename: Rename) -> io::Result<()> {
    let replaces = std::fs::symlink_metadata(folder).is_ok();
    if replaces {
        remove(old)?;
        rename(folder, old)?;
    }
    if let Err(e) = rename(new, folder) {
        if replaces {
            let _ = rename(old, folder);
        }
        return Err(e);
    }
    let _ = remove(old);
    Ok(())
}

/// Deletes a file, a link or a folder. A link's target stays.
fn remove(path: &Path) -> io::Result<()> {
    let data = match std::fs::symlink_metadata(path) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let removed = if data.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    // Windows deletes a link to a folder as a folder
    removed.or_else(|e| std::fs::remove_dir(path).map_err(|_| e))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::{
        LONGEST_MARKER, MARKER, Model, ModelFile, Path, RESERVE, Store, StoreError, StoreOptions, io, length, make, read_text, rename, replace,
    };
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use tempfile::TempDir;

    pub(crate) fn place() -> TempDir {
        tempfile::tempdir().unwrap()
    }

    pub(crate) fn open(place: &TempDir, models: &[&Model], free_space: fn(&Path) -> Option<u64>) -> Store {
        Store::open(place.path(), models.iter().map(|model| (*model).clone()).collect(), StoreOptions { free_space, rename }).unwrap()
    }

    /// A model with one file of 10 bytes.
    pub(crate) fn model(id: &str, file: &str) -> Model {
        Model::new(id, vec![ModelFile::new(file, "https://localhost/", 10, "0".repeat(64))])
    }

    pub(crate) fn plenty(_: &Path) -> Option<u64> {
        Some(RESERVE + 10)
    }

    fn little(_: &Path) -> Option<u64> {
        Some(RESERVE + 9)
    }

    /// Installs a model whose file has the right size.
    fn install(store: &Store, model: &Model) {
        let parts = store.prepare(model).unwrap();
        std::fs::write(parts.join(&model.files[0].name), [0; 10]).unwrap();
        finish(store, model);
    }

    /// Installs a download as if a worker had checked its files.
    fn finish(store: &Store, model: &Model) {
        store.finish(model, store.check(model)).unwrap();
    }

    #[test]
    fn a_model_of_another_store_is_not_touched() {
        let place = place();
        let store = open(&place, &[&model("a", "a.bin")], plenty);
        let outside = place.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join(MARKER), "[]").unwrap();
        let other = model("../outside", "a.bin");
        assert!(matches!(store.prepare(&other), Err(StoreError::NotOffered)));
        assert!(matches!(store.discard(&other), Err(StoreError::NotOffered)));
        assert!(matches!(store.remove(&other), Err(StoreError::NotOffered)));
        store.forget(&other);
        assert_eq!(store.installed_folder(&other), None);
        assert!(outside.join(MARKER).exists());
    }

    #[test]
    fn a_name_cannot_lead_out_of_the_store() {
        let place = place();
        for (id, file) in [
            ("..", "a"),
            (".a", "a"),
            ("a/b", "a"),
            ("a\\b", "a"),
            ("/a", "a"),
            ("c:", "a"),
            ("nul", "a"),
            ("", "a"),
            ("a", "../b"),
            ("a", "b."),
            ("a", "Con.bin"),
            ("a", ""),
            ("a", "Model.json"),
        ] {
            let store = open(&place, &[&model(id, file)], plenty);
            assert!(store.models().is_empty(), "{id:?} {file:?}");
            assert_eq!(store.left_out(), 1, "{id:?} {file:?}");
        }
        let mut twice = model("a", "a.bin");
        twice.files.extend(model("a", "A.bin").files);
        assert!(open(&place, &[&twice], plenty).models().is_empty());
        assert_eq!(open(&place, &[&model("a", "a"), &model("A", "a")], plenty).models().len(), 1);
        assert_eq!(open(&place, &[&model("a-1.5_b", "a.bin")], plenty).models().len(), 1);
    }

    #[test]
    fn a_model_that_could_never_be_installed_is_left_out() {
        let place = place();
        let mut no_digits = model("a", "a.bin");
        no_digits.files[0].sha256 = "x".repeat(64);
        let mut too_big = model("a", "a.bin");
        too_big.files[0].bytes = u64::MAX;
        too_big.files.extend(model("a", "b.bin").files);
        for wrong in [no_digits, Model::new("a", Vec::new()), too_big] {
            assert_eq!(open(&place, &[&wrong], plenty).left_out(), 1, "{wrong:?}");
        }
    }

    #[test]
    fn a_model_is_installed_when_its_files_are_the_ones_that_were_checked() {
        let place = place();
        let a = model("a", "a.bin");
        let store = open(&place, &[&a], plenty);
        let parts = store.prepare(&a).unwrap();
        std::fs::write(parts.join("a.bin"), [0; 10]).unwrap();
        assert!(!store.is_installed(&a));
        assert!(matches!(store.finish(&a, 0), Err(StoreError::DownloadGone)), "nobody checked the files");
        finish(&store, &a);
        assert!(store.is_installed(&a));
        assert_eq!(store.installed_folder(&a), Some(store.folder(&a)));
        assert!(!parts.exists());

        // another revision of the same model
        let mut other = a.clone();
        other.files[0].sha256 = "1".repeat(64);
        assert!(!open(&place, &[&other], plenty).is_installed(&other));
        // the same files from another address
        let mut moved = a.clone();
        moved.files[0].url = "https://127.0.0.1/".into();
        assert!(open(&place, &[&moved], plenty).is_installed(&moved));

        std::fs::write(store.folder(&a).join("a.bin"), [0; 9]).unwrap();
        assert!(!store.is_installed(&a));
        std::fs::write(store.folder(&a).join("a.bin"), [0; 10]).unwrap();
        assert!(store.is_installed(&a));
        let marker = store.folder(&a).join(MARKER);
        let text = read_text(&marker, LONGEST_MARKER).unwrap();
        store.forget(&a);
        assert!(!marker.exists());
        // as if the marker could not be deleted
        std::fs::write(&marker, text).unwrap();
        assert!(!store.is_installed(&a));
        install(&store, &a);
        assert!(store.is_installed(&a));
        store.remove(&a).unwrap();
        assert!(!store.folder(&a).exists());
    }

    #[test]
    fn an_older_revision_stays_until_the_new_one_is_there() {
        let place = place();
        let [folder, new, old] = ["folder", "new", "old"].map(|name| place.path().join(name));
        for (path, text) in [(&folder, "1"), (&old, "0")] {
            make(path).unwrap();
            std::fs::write(path.join("a"), text).unwrap();
        }
        // there is nothing that can be moved
        assert!(replace(&folder, &new, &old, rename).is_err());
        assert_eq!(read_text(&folder.join("a"), 10).unwrap(), "1");

        make(&new).unwrap();
        std::fs::write(new.join("a"), "2").unwrap();
        replace(&folder, &new, &old, rename).unwrap();
        assert_eq!(read_text(&folder.join("a"), 10).unwrap(), "2");
        assert!(!new.exists() && !old.exists());
    }

    #[test]
    fn a_failed_move_keeps_the_only_copy_of_the_older_revision() {
        let place = place();
        let [folder, new, old] = ["folder", "new", "old"].map(|name| place.path().join(name));
        make(&old).unwrap();
        std::fs::write(old.join("a"), "old").unwrap();
        assert!(replace(&folder, &new, &old, rename).is_err());
        assert_eq!(read_text(&old.join("a"), 10).unwrap(), "old");

        make(&new).unwrap();
        replace(&folder, &new, &old, rename).unwrap();
        assert!(folder.is_dir());
        assert!(!old.exists());
    }

    #[test]
    fn a_download_with_a_missing_or_resized_file_keeps_the_installed_revision() {
        let place = place();
        let old = model("a", "old.bin");
        install(&open(&place, &[&old], plenty), &old);
        let new = model("a", "new.bin");
        let store = open(&place, &[&new], plenty);
        let file = store.prepare(&new).unwrap().join("new.bin");
        std::fs::write(&file, [0; 10]).unwrap();
        let number = store.check(&new);
        std::fs::write(&file, [0; 9]).unwrap();
        assert!(matches!(store.finish(&new, number), Err(StoreError::DownloadGone)));
        std::fs::remove_file(file).unwrap();
        assert!(matches!(store.finish(&new, number), Err(StoreError::DownloadGone)));
        assert!(open(&place, &[&old], plenty).is_installed(&old));
    }

    #[test]
    fn no_download_of_a_model_starts_while_its_files_move() {
        thread_local! {
            static MOVING: RefCell<Option<Rc<Store>>> = const { RefCell::new(None) };
            static FREE: Cell<Option<bool>> = const { Cell::new(None) };
        }

        let place = place();
        let a = model("a", "a.bin");
        // a download starts with the lock that is looked at here
        let looks = StoreOptions {
            free_space: plenty,
            rename: |from, to| {
                FREE.set(MOVING.with_borrow(|store| store.as_ref().map(|store| store.checked.try_lock().is_ok())));
                rename(from, to)
            },
        };
        let store = Rc::new(Store::open(place.path(), vec![a.clone()], looks).unwrap());
        MOVING.set(Some(Rc::clone(&store)));
        install(&store, &a);
        assert_eq!(FREE.get(), Some(false), "the next download waits");
        assert!(store.is_installed(&a));
        store.prepare(&a).unwrap();
    }

    /// A removal that fails half way leaves no download that can still be installed.
    #[test]
    fn a_download_is_not_installed_after_a_removal_has_started() {
        let place = place();
        let a = model("a", "a.bin");
        let store = open(&place, &[&a], plenty);
        std::fs::write(store.prepare(&a).unwrap().join("a.bin"), [0; 10]).unwrap();
        let number = store.check(&a);
        let kept = place.path().join("kept");
        std::fs::rename(&store.parts, &kept).unwrap();
        assert!(store.remove(&a).is_err(), "the folder of the downloads cannot be read");
        std::fs::rename(&kept, &store.parts).unwrap();
        assert!(matches!(store.finish(&a, number), Err(StoreError::DownloadGone)));
        assert!(!store.is_installed(&a));
    }

    /// The program ended while it replaced the model, and the disk has the name of the waiting copy in the letters of
    /// the id or in other ones.
    #[test]
    fn the_only_copy_of_a_model_waits_until_it_can_come_back() {
        for letters in [".a", ".A"] {
            let place = place();
            let a = model("a", "a.bin");
            let store = open(&place, &[&a], plenty);
            install(&store, &a);
            let old = store.parts.join(letters);
            std::fs::rename(store.folder(&a), &old).unwrap();
            assert!(!store.is_installed(&a));

            let refuses = StoreOptions { free_space: plenty, rename: |_, _| Err(io::ErrorKind::PermissionDenied.into()) };
            let store = Store::open(place.path(), vec![a.clone()], refuses).unwrap();
            assert!(!store.is_installed(&a), "{letters}");
            assert_eq!(length(&old.join("a.bin")), Some(10), "{letters}");

            let store = open(&place, &[&a], plenty);
            assert!(store.is_installed(&a), "{letters}");
            assert!(!old.exists(), "{letters}");
        }
    }

    #[test]
    fn the_only_copy_of_a_model_that_is_no_longer_offered_is_restored() {
        let place = place();
        let a = model("A", "a.bin");
        let store = open(&place, &[&a], plenty);
        install(&store, &a);
        let (folder, old) = (store.folder(&a), store.old(&a));
        std::fs::rename(&folder, &old).unwrap();

        let refuses = StoreOptions { free_space: plenty, rename: |_, _| Err(io::ErrorKind::PermissionDenied.into()) };
        Store::open(place.path(), Vec::new(), refuses).unwrap();
        assert!(!folder.exists());
        assert_eq!(length(&old.join("a.bin")), Some(10));

        open(&place, &[], plenty);
        assert!(!old.exists());
        assert_eq!(length(&folder.join("a.bin")), Some(10));
        assert!(open(&place, &[&a], plenty).is_installed(&a));
    }

    #[test]
    fn a_removed_model_does_not_come_back() {
        for letters in [".a", ".A"] {
            let place = place();
            let a = model("a", "a.bin");
            let store = open(&place, &[&a], plenty);
            for folder in [store.folder(&a), store.parts.join(letters)] {
                make(&folder).unwrap();
            }
            store.remove(&a).unwrap();
            let store = open(&place, &[&a], plenty);
            assert!(!store.folder(&a).exists(), "{letters}");
        }
    }

    #[test]
    fn a_download_goes_on_only_with_what_there_is_of_the_same_file() {
        let place = place();
        let a = model("a", "new.bin");
        let store = open(&place, &[&a], plenty);
        let parts = store.prepare(&a).unwrap();
        let there = |file: &str| length(&parts.join(file));
        let start = || {
            for file in ["old.bin", "new.bin"] {
                std::fs::write(parts.join(file), [0; 5]).unwrap();
            }
        };
        start();
        let mut moved = a.clone();
        moved.files[0].url = "https://127.0.0.1/".into();
        open(&place, &[&moved], plenty).prepare(&moved).unwrap();
        assert_eq!((there("old.bin"), there("new.bin")), (None, Some(5)), "the same file from another address");

        let mut other = a.clone();
        other.files[0].sha256 = "1".repeat(64);
        open(&place, &[&other], plenty).prepare(&other).unwrap();
        assert_eq!(there("new.bin"), None, "another content");

        start();
        std::fs::remove_file(parts.join(MARKER)).unwrap();
        store.prepare(&a).unwrap();
        assert_eq!(there("new.bin"), None, "nobody knows what it is of");
    }

    #[test]
    fn a_download_starts_again_when_the_name_of_its_file_changed_in_upper_and_lower_case() {
        let place = place();
        let (before, now) = (model("a", "File.bin"), model("a", "file.bin"));
        let store = open(&place, &[&before], plenty);
        let parts = store.prepare(&before).unwrap();
        std::fs::write(parts.join("File.bin"), [0; 5]).unwrap();
        open(&place, &[&now], plenty).prepare(&now).unwrap();
        for name in ["File.bin", "file.bin"] {
            assert_eq!(length(&parts.join(name)), None, "{name}");
        }
    }

    #[test]
    fn a_download_needs_free_space_for_what_is_missing() {
        let place = place();
        let a = model("a", "a.bin");
        assert!(open(&place, &[&a], plenty).prepare(&a).is_ok());
        let store = open(&place, &[&a], little);
        let error = store.prepare(&a).unwrap_err();
        assert!(matches!(error, StoreError::TooLittleSpace { missing: 10, .. }), "{error}");
        std::fs::write(store.part(&a).join("a.bin"), [0; 1]).unwrap();
        assert!(store.prepare(&a).is_ok(), "one byte is there");
        // a file that is too long is not a part of the download
        std::fs::write(store.part(&a).join("a.bin"), [0; 11]).unwrap();
        assert!(store.prepare(&a).is_err());
        assert!(matches!(open(&place, &[&a], |_| None).prepare(&a), Err(StoreError::SpaceUnknown)));
    }

    #[test]
    fn a_download_of_a_model_that_is_gone_is_removed() {
        let place = place();
        let (a, b) = (model("a", "a.bin"), model("b", "b.bin"));
        let store = open(&place, &[&a, &b], plenty);
        let (parts_a, parts_b) = (store.prepare(&a).unwrap(), store.prepare(&b).unwrap());
        open(&place, &[&b], plenty);
        assert!(!parts_a.exists());
        assert!(parts_b.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_store_is_not_followed() {
        use std::os::unix::fs::symlink;

        let place = place();
        let a = model("a", "a.bin");
        let store = open(&place, &[&a], plenty);
        let outside = place.path().join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("a.bin"), [0; 5]).unwrap();

        symlink(&outside, store.part(&a)).unwrap();
        let parts = store.prepare(&a).unwrap();
        assert!(std::fs::symlink_metadata(&parts).unwrap().is_dir());
        symlink(outside.join("a.bin"), parts.join("a.bin")).unwrap();
        store.prepare(&a).unwrap();
        assert!(std::fs::symlink_metadata(parts.join("a.bin")).is_err());

        let target = outside.join(MARKER);
        std::fs::write(&target, b"outside").unwrap();
        std::fs::write(parts.join("a.bin"), [0; 10]).unwrap();
        std::fs::remove_file(parts.join(MARKER)).unwrap();
        symlink(&target, parts.join(MARKER)).unwrap();
        finish(&store, &a);
        assert!(store.is_installed(&a));
        assert_eq!(read_text(&target, 1024).unwrap(), "outside");
        assert!(std::fs::symlink_metadata(store.folder(&a).join(MARKER)).unwrap().is_file());
        // a marker that is not a file does not count
        let marker = store.folder(&a).join(MARKER);
        let kept = outside.join("marker");
        std::fs::rename(&marker, &kept).unwrap();
        symlink(&kept, &marker).unwrap();
        assert!(!store.is_installed(&a));
        std::fs::remove_file(&marker).unwrap();
        std::fs::rename(&kept, &marker).unwrap();
        assert!(store.is_installed(&a));
        // the same files behind a link are not an installed model
        let elsewhere = outside.join("elsewhere");
        std::fs::rename(store.folder(&a), &elsewhere).unwrap();
        symlink(&elsewhere, store.folder(&a)).unwrap();
        assert!(!store.is_installed(&a));
        store.forget(&a);
        assert!(elsewhere.join(MARKER).is_file());
        store.remove(&a).unwrap();
        assert!(elsewhere.join("a.bin").exists());

        symlink(&outside, store.folder(&a)).unwrap();
        store.remove(&a).unwrap();
        assert!(outside.join("a.bin").exists());

        // the whole folder is a link
        let kept = outside.join("kept");
        std::fs::create_dir(&kept).unwrap();
        for folder in [&store.parts, &store.models] {
            std::fs::remove_dir_all(folder).unwrap();
            symlink(&outside, folder).unwrap();
            assert!(Store::open(place.path(), Vec::new(), StoreOptions::default()).is_err());
            assert!(kept.exists());
            std::fs::remove_file(folder).unwrap();
            make(folder).unwrap();
        }
    }
}
