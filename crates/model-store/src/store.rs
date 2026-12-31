//! The model store: a folder for each installed model, and one for each download that is not complete.
//!
//! `models/<id>` has the files of an installed model and [`MARKER`], which names the files that were
//! checked. `parts/<id>` has the files of a download. It becomes `models/<id>` in one step, after the size
//! and the SHA-256 of every file were right.

use std::collections::HashSet;
use std::fs::File;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};

use craft_atomic::{RenameRetry, retry_rename};
use craft_runner::protocol::{JobType, ModelInfo};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};
use sidecraft_guard::read_text;

use crate::folder;
use crate::settings::Settings;

/// The file that says which files were checked.
const MARKER: &str = "model.json";
const LONGEST_MARKER: u64 = 64 << 10;
/// The disk keeps at least this much free space.
pub const RESERVE: u64 = 1 << 30;

/// A model that can be installed.
#[derive(Clone, Debug, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub license: String,
    pub files: Vec<ModelFile>,
}

/// One file of a model, in one exact revision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelFile {
    pub name: String,
    pub url: String,
    pub bytes: u64,
    /// 64 hex digits.
    pub sha256: String,
}

impl ModelFile {
    /// Whether the name can only be a file in the folder that it is put in.
    pub fn is_valid(&self) -> bool {
        // Windows and macOS do not tell `A` from `a`
        is_name(&self.name) && !self.name.eq_ignore_ascii_case(MARKER) && self.sha256.len() == 64
    }

    /// Whether `sum` over the content of a file is the one of this file.
    pub fn has_sum(&self, sum: Sha256) -> bool {
        let sum: String = sum.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        sum.eq_ignore_ascii_case(&self.sha256)
    }
}

impl Model {
    fn is_valid(&self) -> bool {
        let names: HashSet<String> = self.files.iter().map(|file| file.name.to_ascii_lowercase()).collect();
        is_name(&self.id)
            && self.files.iter().all(ModelFile::is_valid)
            && names.len() == self.files.len()
            && serde_json::to_vec(&self.files).is_ok_and(|marker| marker.len() as u64 <= LONGEST_MARKER)
    }
}

/// Whether `name` is letters, digits, `-`, `_` and single dots inside, so it cannot lead to another folder.
fn is_name(name: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(plain)
        && !name.starts_with('.')
        && !name.ends_with('.')
        && !name.contains("..")
}

pub struct Store {
    models: PathBuf,
    parts: PathBuf,
    offered: Vec<Model>,
    /// How many models of the list are not valid, or have the id of another one. They are not offered.
    pub left_out: usize,
    /// The ids of the models whose files changed, until they are installed again.
    changed: Mutex<HashSet<String>>,
    free_space: fn(&Path) -> Option<u64>,
}

impl Store {
    /// The store in `folder`. Downloads of models that are not offered any more are removed.
    pub fn open(folder: &Path, settings: &Settings) -> io::Result<Self> {
        // two models never have one folder, also where `A` is `a`
        let mut ids = HashSet::new();
        let valid =
            settings.models.iter().filter(|model| model.is_valid() && ids.insert(model.id.to_ascii_lowercase()));
        let offered: Vec<Model> = valid.cloned().collect();
        let store = Self {
            models: folder.join("models"),
            parts: folder.join("parts"),
            left_out: settings.models.len().saturating_sub(offered.len()),
            offered,
            changed: Mutex::default(),
            free_space: settings.free_space,
        };
        for folder in [&store.models, &store.parts] {
            // the store deletes what is in these folders, so they must not be links to other ones
            if std::fs::symlink_metadata(folder).is_ok_and(|data| !data.is_dir()) {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            folder::make(folder)?;
        }
        // the program ended while it replaced a model
        let mut kept = Vec::new();
        for model in &store.offered {
            let (folder, old) = (store.folder(model), store.old(model));
            let is_there = |path: &Path| std::fs::symlink_metadata(path).is_ok_and(|data| data.is_dir());
            if std::fs::symlink_metadata(&folder).is_err() && is_there(&old) && rename(&old, &folder).is_err() {
                // the only copy waits for the next start
                kept.extend(old.file_name().map(std::ffi::OsStr::to_owned));
            }
        }
        for entry in std::fs::read_dir(&store.parts)?.flatten() {
            let name = entry.file_name();
            let is_offered = name.to_str().is_some_and(|id| store.find(id).is_some());
            // the disk can have the name in other letters: `A` for `a`
            if !is_offered && !kept.iter().any(|old| old.eq_ignore_ascii_case(&name)) {
                let _ = remove(&entry.path());
            }
        }
        Ok(store)
    }

    pub fn find(&self, id: &str) -> Option<&Model> {
        self.offered.iter().find(|model| model.id == id)
    }

    pub fn list(&self) -> Vec<ModelInfo> {
        let info = |model: &Model| {
            let mut info = ModelInfo::new(&model.id, &model.name, self.is_installed(model));
            info.jobs = vec![JobType::Segment];
            info.download_bytes = Some(total(model));
            info.license = Some(model.license.clone());
            info
        };
        self.offered.iter().map(info).collect()
    }

    /// The folder with the files of an installed model.
    pub fn folder(&self, model: &Model) -> PathBuf {
        self.models.join(&model.id)
    }

    /// Whether the files that are there are the ones that were checked, by their names and sizes. A worker
    /// checks the content when it opens them, and [`Store::forget`] follows when it is another one.
    pub fn is_installed(&self, model: &Model) -> bool {
        let folder = self.folder(model);
        // a link could lead to files outside the store
        if self.changed().contains(&model.id) || !std::fs::symlink_metadata(&folder).is_ok_and(|data| data.is_dir()) {
            return false;
        }
        // reading a named pipe would wait
        let marker = Some(folder.join(MARKER)).filter(|marker| length(marker).is_some());
        let checked = marker
            .and_then(|marker| read_text(&marker, LONGEST_MARKER).ok())
            .and_then(|text| serde_json::from_str::<Vec<ModelFile>>(&text).ok());
        checked.is_some_and(|files| files == model.files)
            && model.files.iter().all(|file| length(&folder.join(&file.name)) == Some(file.bytes))
    }

    /// Gets ready for a download, and gives its folder. An error is a text for a person.
    pub fn prepare(&self, model: &Model) -> Result<PathBuf, String> {
        let folder = self.parts.join(&model.id);
        // a link could lead out of the store
        if std::fs::symlink_metadata(&folder).is_ok_and(|data| !data.is_dir()) {
            remove(&folder)?;
        }
        folder::make(&folder).map_err(|e| failed(&e))?;
        // an older revision can have had other files
        for entry in std::fs::read_dir(&folder).map_err(|e| failed(&e))? {
            let entry = entry.map_err(|e| failed(&e))?;
            if !model.files.iter().any(|file| entry.file_name() == file.name.as_str()) {
                remove(&entry.path())?;
            }
        }
        let mut there = 0u64;
        for file in &model.files {
            let path = folder.join(&file.name);
            match std::fs::symlink_metadata(&path) {
                Ok(data) if data.is_file() && data.len() <= file.bytes => there = there.saturating_add(data.len()),
                Ok(_) => remove(&path)?,
                Err(_) => {}
            }
        }
        let missing = total(model).saturating_sub(there);
        let free = (self.free_space)(&folder).ok_or("The system does not say how much space the disk has.")?;
        if free < missing.saturating_add(RESERVE) {
            return Err(format!(
                "There is not enough free space on the disk. The download needs {} MB, and {} MB have to stay free.",
                missing / 1_000_000,
                RESERVE / 1_000_000
            ));
        }
        Ok(folder)
    }

    /// Whether the disk has so little space left that a download has to stop.
    pub fn is_full(&self) -> bool {
        (self.free_space)(&self.parts).is_some_and(|free| free < RESERVE)
    }

    /// Makes an installed model of a download whose files were all checked.
    pub fn finish(&self, model: &Model) -> Result<(), String> {
        let (parts, folder) = (self.parts.join(&model.id), self.folder(model));
        let marker = parts.join(MARKER);
        let bytes = serde_json::to_vec(&model.files).map_err(|e| failed(&io::Error::other(e)))?;
        remove(&marker)?;
        File::options()
            .write(true)
            .create_new(true)
            .open(marker)
            .and_then(|mut file| file.write_all(&bytes).and_then(|()| file.sync_all()))
            .map_err(|e| failed(&e))?;
        replace(&folder, &parts, &self.old(model))?;
        self.changed().remove(&model.id);
        Ok(())
    }

    /// Where the older revision is while the new one takes its place. No id starts with a dot, so what is left
    /// of it is removed when the store opens.
    fn old(&self, model: &Model) -> PathBuf {
        self.parts.join(format!(".{}", model.id))
    }

    fn changed(&self) -> MutexGuard<'_, HashSet<String>> {
        self.changed.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Deletes what there is of a download.
    pub fn discard(&self, model: &Model) -> Result<(), String> {
        remove(&self.parts.join(&model.id))
    }

    /// Makes a model whose files changed one that is not installed. Its files stay until it is installed again
    /// or removed.
    pub fn forget(&self, model: &Model) {
        self.changed().insert(model.id.clone());
        // when this fails, the model is not installed until the program ends, and the next job checks it again
        let _ = remove(&self.folder(model).join(MARKER));
    }

    /// Deletes an installed model, its older revision and what there is of its download.
    pub fn remove(&self, model: &Model) -> Result<(), String> {
        // first, because the next start would bring it back when the model is gone
        remove(&self.old(model))?;
        remove(&self.folder(model))?;
        self.discard(model)
    }
}

fn total(model: &Model) -> u64 {
    model.files.iter().fold(0, |sum, file| sum.saturating_add(file.bytes))
}

/// The length of a file that is not a link.
fn length(path: &Path) -> Option<u64> {
    std::fs::symlink_metadata(path).ok().filter(std::fs::Metadata::is_file).map(|data| data.len())
}

/// Renames with a few tries: on Windows another program can have a file open for a moment.
fn rename(from: &Path, to: &Path) -> io::Result<()> {
    retry_rename(RenameRetry::platform(), || std::fs::rename(from, to))
}

/// Moves `new` to `folder`. What was in `folder` waits in `old`, and comes back when the move fails.
fn replace(folder: &Path, new: &Path, old: &Path) -> Result<(), String> {
    remove(old)?;
    let replaces = std::fs::symlink_metadata(folder).is_ok();
    if replaces {
        rename(folder, old).map_err(|e| failed(&e))?;
    }
    if let Err(e) = rename(new, folder) {
        if replaces {
            let _ = rename(old, folder);
        }
        return Err(failed(&e));
    }
    let _ = remove(old);
    Ok(())
}

/// Deletes a file, a link or a folder. A link's target stays.
fn remove(path: &Path) -> Result<(), String> {
    let data = match std::fs::symlink_metadata(path) {
        Ok(data) => data,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(failed(&e)),
    };
    let removed = if data.is_dir() { std::fs::remove_dir_all(path) } else { std::fs::remove_file(path) };
    // Windows deletes a link to a folder as a folder
    removed.or_else(|e| std::fs::remove_dir(path).map_err(|_| e)).map_err(|e| failed(&e))
}

/// The text for a person. The kind of an error has no path in it.
fn failed(e: &io::Error) -> String {
    format!("The model's files could not be changed: {}.", e.kind())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A store in a folder of its own, which goes away at the end.
    pub struct Place(pub PathBuf);

    impl Place {
        pub fn new(name: &str) -> Self {
            let folder = std::env::temp_dir().join(format!("scstore-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            Self(folder)
        }

        pub fn store(&self, models: Vec<Model>, free_space: fn(&Path) -> Option<u64>) -> Store {
            let settings = Settings { models, free_space, ..Settings::read() };
            Store::open(&self.0, &settings).unwrap()
        }
    }

    impl Drop for Place {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub fn model(id: &str, file: &str) -> Model {
        let file = ModelFile { name: file.into(), url: "https://localhost/".into(), bytes: 10, sha256: "0".repeat(64) };
        Model { id: id.into(), name: "A model".into(), license: "None".into(), files: vec![file] }
    }

    pub fn plenty(_: &Path) -> Option<u64> {
        Some(RESERVE + 10)
    }

    fn little(_: &Path) -> Option<u64> {
        Some(RESERVE + 9)
    }

    #[test]
    fn a_name_cannot_lead_out_of_the_store() {
        let place = Place::new("names");
        for (id, file) in [
            ("..", "a"),
            (".a", "a"),
            ("a/b", "a"),
            ("a\\b", "a"),
            ("/a", "a"),
            ("c:", "a"),
            ("", "a"),
            ("a", "../b"),
            ("a", "b."),
            ("a", ""),
            ("a", "Model.json"),
        ] {
            let store = place.store(vec![model(id, file)], plenty);
            assert!(store.list().is_empty(), "{id:?} {file:?}");
            assert_eq!(store.left_out, 1, "{id:?} {file:?}");
        }
        let mut twice = model("a", "a.bin");
        twice.files.extend(model("a", "A.bin").files);
        assert!(place.store(vec![twice], plenty).list().is_empty());
        assert_eq!(place.store(vec![model("a", "a"), model("A", "a")], plenty).list().len(), 1);
        assert_eq!(place.store(vec![model("a-1.5_b", "a.bin")], plenty).list().len(), 1);
    }

    #[test]
    fn all_models_of_the_product_are_valid() {
        let place = Place::new("product");
        assert_eq!(Store::open(&place.0, &Settings::product()).unwrap().left_out, 0);
    }

    #[test]
    fn a_model_is_installed_when_its_files_are_the_ones_that_were_checked() {
        let place = Place::new("installed");
        let a = model("a", "a.bin");
        let store = place.store(vec![a.clone()], plenty);
        let parts = store.prepare(&a).unwrap();
        std::fs::write(parts.join("a.bin"), [0; 10]).unwrap();
        assert!(!store.is_installed(&a));
        store.finish(&a).unwrap();
        assert!(store.is_installed(&a));
        assert!(!parts.exists());

        // another revision of the same model
        let mut other = a.clone();
        other.files[0].sha256 = "1".repeat(64);
        assert!(!store.is_installed(&other));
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
        let parts = store.prepare(&a).unwrap();
        std::fs::write(parts.join("a.bin"), [0; 10]).unwrap();
        store.finish(&a).unwrap();
        assert!(store.is_installed(&a));
        store.remove(&a).unwrap();
        assert!(!store.folder(&a).exists());
    }

    #[test]
    fn an_older_revision_stays_until_the_new_one_is_there() {
        let place = Place::new("revision");
        let [folder, new, old] = ["folder", "new", "old"].map(|name| place.0.join(name));
        for (path, text) in [(&folder, "1"), (&old, "0")] {
            folder::make(path).unwrap();
            std::fs::write(path.join("a"), text).unwrap();
        }
        // there is nothing that can be moved
        assert!(replace(&folder, &new, &old).is_err());
        assert_eq!(read_text(&folder.join("a"), 10).unwrap(), "1");

        folder::make(&new).unwrap();
        std::fs::write(new.join("a"), "2").unwrap();
        replace(&folder, &new, &old).unwrap();
        assert_eq!(read_text(&folder.join("a"), 10).unwrap(), "2");
        assert!(!new.exists() && !old.exists());
    }

    #[test]
    fn a_model_comes_back_when_the_program_ended_while_it_was_replaced() {
        let place = Place::new("replaced");
        let a = model("a", "a.bin");
        let store = place.store(vec![a.clone()], plenty);
        let parts = store.prepare(&a).unwrap();
        std::fs::write(parts.join("a.bin"), [0; 10]).unwrap();
        store.finish(&a).unwrap();
        std::fs::rename(store.folder(&a), store.old(&a)).unwrap();
        assert!(!store.is_installed(&a));
        let store = place.store(vec![a.clone()], plenty);
        assert!(store.is_installed(&a));
        assert!(!store.old(&a).exists());
    }

    #[test]
    fn a_removed_model_does_not_come_back() {
        let place = Place::new("removed");
        let a = model("a", "a.bin");
        let store = place.store(vec![a.clone()], plenty);
        for folder in [store.folder(&a), store.old(&a)] {
            folder::make(&folder).unwrap();
        }
        store.remove(&a).unwrap();
        let store = place.store(vec![a.clone()], plenty);
        assert!(!store.folder(&a).exists());
    }

    /// A folder that its owner cannot write to cannot move to another folder, but can be deleted when it is empty.
    #[cfg(unix)]
    #[test]
    fn the_only_copy_of_a_model_stays_when_it_cannot_come_back() {
        use std::os::unix::fs::PermissionsExt as _;

        let place = Place::new("only");
        let a = model("a", "a.bin");
        let old = place.store(vec![a.clone()], plenty).old(&a);
        let allow = |mode| std::fs::set_permissions(&old, std::fs::Permissions::from_mode(mode)).unwrap();
        std::fs::create_dir(&old).unwrap();
        allow(0o500);
        let store = place.store(vec![a.clone()], plenty);
        assert!(!store.folder(&a).exists(), "the test needs a rename that fails");
        assert!(old.exists());
        allow(0o700);
        let store = place.store(vec![a.clone()], plenty);
        assert!(store.folder(&a).exists() && !old.exists());
    }

    #[test]
    fn a_download_does_not_keep_the_files_of_another_revision() {
        let place = Place::new("oldfiles");
        let a = model("a", "new.bin");
        let store = place.store(vec![a.clone()], plenty);
        let parts = store.prepare(&a).unwrap();
        std::fs::write(parts.join("old.bin"), [0; 5]).unwrap();
        std::fs::write(parts.join("new.bin"), [0; 5]).unwrap();
        store.prepare(&a).unwrap();
        assert!(!parts.join("old.bin").exists());
        assert!(parts.join("new.bin").exists());
    }

    #[test]
    fn a_download_needs_free_space_for_what_is_missing() {
        let place = Place::new("space");
        let a = model("a", "a.bin");
        assert!(place.store(vec![a.clone()], plenty).prepare(&a).is_ok());
        let store = place.store(vec![a.clone()], little);
        assert!(store.prepare(&a).unwrap_err().contains("not enough free space"));
        std::fs::write(store.parts.join("a").join("a.bin"), [0; 1]).unwrap();
        assert!(store.prepare(&a).is_ok(), "one byte is there");
        // a file that is too long is not a part of the download
        std::fs::write(store.parts.join("a").join("a.bin"), [0; 11]).unwrap();
        assert!(store.prepare(&a).is_err());
    }

    #[test]
    fn a_download_of_a_model_that_is_gone_is_removed() {
        let place = Place::new("gone");
        let (a, b) = (model("a", "a.bin"), model("b", "b.bin"));
        let store = place.store(vec![a.clone(), b.clone()], plenty);
        let (parts_a, parts_b) = (store.prepare(&a).unwrap(), store.prepare(&b).unwrap());
        place.store(vec![b], plenty);
        assert!(!parts_a.exists());
        assert!(parts_b.exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_in_the_store_is_not_followed() {
        use std::os::unix::fs::symlink;

        let place = Place::new("links");
        let a = model("a", "a.bin");
        let store = place.store(vec![a.clone()], plenty);
        let outside = place.0.join("outside");
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(outside.join("a.bin"), [0; 5]).unwrap();

        symlink(&outside, store.parts.join("a")).unwrap();
        let parts = store.prepare(&a).unwrap();
        assert!(std::fs::symlink_metadata(&parts).unwrap().is_dir());
        symlink(outside.join("a.bin"), parts.join("a.bin")).unwrap();
        store.prepare(&a).unwrap();
        assert!(std::fs::symlink_metadata(parts.join("a.bin")).is_err());

        let target = outside.join(MARKER);
        std::fs::write(&target, b"outside").unwrap();
        std::fs::write(parts.join("a.bin"), [0; 10]).unwrap();
        symlink(&target, parts.join(MARKER)).unwrap();
        store.finish(&a).unwrap();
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
            assert!(Store::open(&place.0, &Settings::read()).is_err());
            assert!(kept.exists());
            std::fs::remove_file(folder).unwrap();
            folder::make(folder).unwrap();
        }
    }
}
