//! Matching the faces the library data names to the fonts of a [`Catalog`].

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use craft_font_catalog::{Catalog, FaceInfo, FontFileError};

use crate::{FaceId, FileKey, Sfnt, Stamp};

/// What tells the faces of one file apart: the face's index, its named instance and its
/// PostScript name.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FaceKey {
    index: u32,
    variations: Vec<([u8; 4], u32)>,
    postscript: Option<String>,
}

impl FaceKey {
    fn of(face: &FaceInfo) -> Self {
        Self {
            index: face.index,
            variations: face.variations.iter().map(|(tag, value)| (*tag, value.to_bits())).collect(),
            postscript: face.postscript_name.clone(),
        }
    }
}

/// The fonts one read of a file gave, by face index; `None` for one that isn't a usable font.
pub(crate) type FileFonts = Vec<(u32, Option<Sfnt>)>;

/// Reads the font of a face, as [`read_fonts`] does.
pub(crate) type ReadFonts<'a> = &'a mut dyn FnMut(&FaceInfo, &FileKey) -> Result<FileFonts, FontFileError>;

/// What was read of one font file, by face index: the named instances of a face share it.
#[derive(Default)]
pub(crate) struct FileFaces {
    read: HashMap<u32, Option<Sfnt>>,
    /// The one read of a suitcase was made, whatever it gave.
    suitcase_read: bool,
    io_error: bool,
}

/// A file that opened but failed while it was read. Opening it again doesn't tell whether it can be read now, so
/// while the catalog stays the same it is read again after 1, 2, 4 and so on up to 1024 calls.
#[derive(Debug)]
struct FailedRead {
    key: FileKey,
    faces: Vec<FaceInfo>,
    /// How many times in a row it failed.
    failures: u32,
    /// The calls until the next try.
    wait: u32,
}

impl FailedRead {
    fn new(key: FileKey, faces: Vec<FaceInfo>, earlier_failures: u32) -> Self {
        Self { key, faces, failures: earlier_failures.saturating_add(1), wait: 1 << earlier_failures.min(10) }
    }
}

/// Whether a file that wasn't read can be opened now and is the version the catalog scanned.
fn is_back(face: &FaceInfo) -> bool {
    face.is_file_current() && face.open_file().is_ok()
}

/// The catalog state an index was made from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CatalogState {
    id: u64,
    generation: u64,
    scans: u64,
}

impl CatalogState {
    fn of(catalog: &Catalog) -> Self {
        Self { id: catalog.id(), generation: catalog.generation(), scans: catalog.completed_scans() }
    }
}

/// The faces of a [`Catalog`] by [`FaceId`], for finding the faces that collections, tags and
/// favorites name.
#[derive(Debug, Default)]
pub struct FaceIndex {
    state: Option<CatalogState>,
    /// Every face of a path that was unavailable or changed during the last update, and the faces whose
    /// path had another version of the file.
    retry_files: Vec<FaceInfo>,
    /// The files that could be opened but had an I/O error, by path and whether their faces are confined.
    failed_reads: HashMap<(PathBuf, bool), FailedRead>,
    /// The ids successfully read for each file version, reused on later updates. Those of confined faces
    /// ([`FaceInfo::is_confined`], the `true` ones) are kept apart, so none was read outside the folder.
    files: HashMap<(FileKey, bool), HashMap<FaceKey, FaceId>>,
    faces: HashMap<FaceId, Arc<FaceInfo>>,
    reads: u64,
}

impl FaceIndex {
    /// An index without faces, until [`FaceIndex::update`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Brings the index up to date with `catalog`. Returns true when it looks at the catalog's faces.
    /// An unchanged catalog is skipped unless a file that was unavailable, replaced, changed, or had an
    /// I/O error can now be opened and matches the version the catalog scanned. A file that opens but
    /// keeps failing while it is read is tried less and less often, at least once in 1024 calls.
    ///
    /// The first call reads the table directory and `name` table of every font file, and waits for the
    /// catalog's first scan, so it belongs on a background thread. Later rebuilds reuse ids already
    /// read for the same file version. A file saved between the last scan and this call has no faces
    /// here until the catalog scans again or the scanned version is back. A save after this call shows
    /// up only after the catalog scans again.
    ///
    /// Each rebuild opens the file of a face found in a confined folder ([`Catalog::set_confined_dirs`]),
    /// and leaves the face out when its path leads out of the confined folders at that time.
    pub fn update(&mut self, catalog: &Catalog) -> bool {
        self.update_with(catalog, &mut read_fonts)
    }

    /// [`FaceIndex::update`], reading the font files with `read_fonts`.
    pub(crate) fn update_with(&mut self, catalog: &Catalog, read_fonts: ReadFonts<'_>) -> bool {
        // Finish the first scan and static font loading before recording the state.
        drop(catalog.faces());
        // Taken before the faces: a change in between shows in the next call.
        let state = CatalogState::of(catalog);
        if self.state == Some(state) {
            for failed in self.failed_reads.values_mut() {
                failed.wait = failed.wait.saturating_sub(1);
            }
            let due = self.failed_reads.values().filter(|failed| failed.wait == 0).flat_map(|failed| &failed.faces);
            if !self.retry_files.iter().chain(due).any(is_back) {
                return false;
            }
        } else {
            self.failed_reads.clear();
        }
        let faces = catalog.faces_with_versions();
        let mut ids: Vec<Option<FaceId>> = vec![None; faces.len()];
        // File by file, so what is read of one is dropped before the next.
        let mut by_path: HashMap<(&Path, bool), Vec<usize>> = HashMap::new();
        for (i, face) in faces.iter().enumerate() {
            match &face.path {
                Some(path) => by_path.entry((path, face.is_confined())).or_default().push(i),
                // Added as bytes: a bundled font, or one of a document.
                None => {
                    let sfnt = catalog.face_data(face).ok().and_then(|data| Sfnt::read(&mut Cursor::new(data.bytes()), data.index()));
                    ids[i] = sfnt.map(|sfnt| sfnt.face_id(&face.variations, face.postscript_name.as_deref()));
                }
            }
        }
        let mut before = std::mem::take(&mut self.files);
        self.retry_files.clear();
        let mut failed_before = std::mem::take(&mut self.failed_reads);
        for ((path, confined), indexes) in by_path {
            // A confined file is opened also when its ids are known: its folder can have moved out since.
            let Some(key) = FileKey::at(path).filter(|_| !confined || faces[indexes[0]].open_file().is_ok()) else {
                self.retry_files.extend(indexes.into_iter().map(|i| faces[i].clone()));
                continue;
            };
            let version = (key.clone(), confined);
            let mut known = before.remove(&version).unwrap_or_default();
            let place = (path.to_path_buf(), confined);
            let failed = failed_before.remove(&place).filter(|failed| failed.key == key);
            // Another file brought this update about: this one isn't read before its own next try.
            let waits = failed.as_ref().is_some_and(|failed| failed.wait > 0);
            let mut read = FileFaces::default();
            let (mut current, mut replaced) = (Vec::new(), Vec::new());
            for &i in &indexes {
                let face = &faces[i];
                // The names and settings that go into the id are from the catalog's scan. A file saved
                // again since then would mix two versions in it.
                if !face.is_file_current() {
                    replaced.push(i);
                    continue;
                }
                current.push(i);
                let which = FaceKey::of(face);
                ids[i] = known.get(&which).copied();
                if ids[i].is_none() && !waits {
                    ids[i] = read.id(face, &key, &mut self.reads, read_fonts);
                }
                known.extend(ids[i].map(|id| (which, id)));
            }
            // If the file changed or disappeared during the update, discard its ids.
            let changed = FileKey::at(path).as_ref() != Some(&key);
            if changed {
                for &i in &indexes {
                    ids[i] = None;
                }
            } else {
                self.files.insert(version, known);
            }
            let faces_at = |indexes: &[usize]| -> Vec<FaceInfo> { indexes.iter().map(|&i| faces[i].clone()).collect() };
            // A file that can't be opened is tried again as soon as it can be.
            let opens = || current.first().is_some_and(|&i| faces[i].open_file().is_ok());
            if changed || (read.io_error && !opens()) {
                self.retry_files.extend(faces_at(&indexes));
                continue;
            }
            // The catalog can have two versions of one path. Only the faces of the other version are tried
            // again: the current ones would rebuild the index on every call.
            self.retry_files.extend(faces_at(&replaced));
            if waits {
                self.failed_reads.extend(failed.map(|failed| (place, failed)));
            } else if read.io_error {
                let failures = failed.map_or(0, |failed| failed.failures);
                self.failed_reads.insert(place, FailedRead::new(key, faces_at(&current), failures));
            }
        }
        self.faces.clear();
        for (face, id) in faces.into_iter().zip(ids) {
            if let Some(id) = id {
                self.faces.entry(id).or_insert_with(|| Arc::new(face));
            }
        }
        self.state = Some(state);
        true
    }

    /// The face with this id; `None` when the index, as of its last update, doesn't have it.
    ///
    /// Of several copies it is the one the catalog lists. It can be a version of a face that the
    /// catalog lists from another file: [`FaceInfo::path`] is the version the library means.
    pub fn face(&self, id: FaceId) -> Option<&Arc<FaceInfo>> {
        self.faces.get(&id)
    }

    /// Every face with its id, in no order.
    pub fn faces(&self) -> impl Iterator<Item = (FaceId, &Arc<FaceInfo>)> {
        self.faces.iter().map(|(id, face)| (*id, face))
    }

    /// The faces `members` names (a collection's, a tag's or the favorites), in their order, and those
    /// it doesn't find ([`ResolvedMembers::missing`]).
    pub fn resolve(&self, members: &[FaceId]) -> ResolvedMembers {
        let mut resolved = ResolvedMembers::default();
        for &id in members {
            match self.face(id) {
                Some(face) => resolved.installed.push(InstalledMember { id, face: Arc::clone(face) }),
                None => resolved.missing.push(id),
            }
        }
        resolved
    }

    /// How many times this index has opened a font file to read it (once per face of a collection, once
    /// for a suitcase), for a test or a log that shows known files aren't read again.
    pub fn reads(&self) -> u64 {
        self.reads
    }
}

impl FileFaces {
    /// The id of `face`, a face of the file `key` names.
    pub(crate) fn id(&mut self, face: &FaceInfo, key: &FileKey, reads: &mut u64, read_fonts: ReadFonts<'_>) -> Option<FaceId> {
        // One read gives every font of a suitcase, so one that failed isn't made again for its other faces.
        if !self.suitcase_read && !self.read.contains_key(&face.index) {
            self.suitcase_read = key.stamp.len == 0;
            *reads += 1;
            match read_fonts(face, key) {
                Ok(fonts) => self.read.extend(fonts),
                Err(_) => self.io_error = true,
            }
            if !face.is_file_current() {
                self.read.clear();
            }
            self.read.entry(face.index).or_default();
        }
        Some(self.read.get(&face.index)?.as_ref()?.face_id(&face.variations, face.postscript_name.as_deref()))
    }
}

/// Reads the font of `face` from its file, which `key` names, and what comes with it: every font of a suitcase.
/// A face found in a confined folder is read only from inside it.
pub(crate) fn read_fonts(face: &FaceInfo, key: &FileKey) -> Result<FileFonts, FontFileError> {
    let file = face.open_file()?;
    // Retry if the opened file no longer matches the catalog stamp.
    if Stamp::of(&file.metadata()?) != key.stamp {
        return Err(io::Error::other("opened font file does not match the catalog stamp").into());
    }
    // An empty file the catalog has faces of is a Mac suitcase: its fonts are in the resource fork,
    // read once for all of them, and each is identified by all its bytes.
    if key.stamp.len == 0 {
        return Ok((0..).zip(face.read_suitcase_fonts()?.iter().map(|font| Sfnt::of_bytes(font))).collect());
    }
    let mut reader = FontReader { file, error: None };
    let sfnt = Sfnt::read(&mut reader, face.index);
    match reader.error {
        Some(error) => Err(error.into()),
        None => Ok(vec![(face.index, sfnt)]),
    }
}

/// Preserves file errors that `Sfnt::read` would otherwise report as unusable content.
struct FontReader {
    file: File,
    error: Option<io::Error>,
}

impl Read for FontReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        // A short file produces EOF in read_exact, outside this wrapper.
        self.file.read(buf).inspect_err(|error| {
            if error.kind() != io::ErrorKind::Interrupted {
                self.error = Some(io::Error::from(error.kind()));
            }
        })
    }
}

impl Seek for FontReader {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position).inspect_err(|error| self.error = Some(io::Error::from(error.kind())))
    }
}

/// An installed face of a collection, tag or the favorites.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct InstalledMember {
    /// The id the library data has it under.
    pub id: FaceId,
    /// The installed face.
    pub face: Arc<FaceInfo>,
}

/// The members of a collection, tag or the favorites, matched to the installed fonts.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ResolvedMembers {
    /// Those that are installed, in the user's order.
    pub installed: Vec<InstalledMember>,
    /// Those not found: the font was removed, was replaced by another version, is only in a library
    /// folder that isn't one of the catalog's, or its file couldn't be read or didn't match the
    /// catalog's scan in the last update.
    pub missing: Vec<FaceId>,
}

impl ResolvedMembers {
    /// The families of the installed members, each once, in the order of their first member.
    pub fn families(&self) -> Vec<&str> {
        let mut seen = HashSet::new();
        self.installed.iter().map(|m| m.face.family.as_str()).filter(|family| seen.insert(*family)).collect()
    }
}
