//! Matching the faces the library data names to the fonts of a [`Catalog`].

use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Cursor, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

use craft_font_catalog::{Catalog, FaceInfo, open_font_file, read_suitcase_fonts};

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

/// What was read of one font file, by face index: the named instances of a face share it.
#[derive(Default)]
struct FileFaces {
    read: HashMap<u32, Option<Sfnt>>,
    io_error: bool,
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
    /// Every face of a path that was unavailable, changed, or had an I/O error during the last update,
    /// and the faces whose path had another version of the file.
    retry_files: Vec<FaceInfo>,
    /// The ids successfully read for each file version, reused on later updates.
    files: HashMap<FileKey, HashMap<FaceKey, FaceId>>,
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
    /// I/O error can now be opened and matches the version the catalog scanned.
    ///
    /// The first call reads the table directory and `name` table of every font file, and waits for the
    /// catalog's first scan, so it belongs on a background thread. Later rebuilds reuse ids already
    /// read for the same file version. A file saved between the last scan and this call has no faces
    /// here until the catalog scans again or the scanned version is back. A save after this call shows
    /// up only after the catalog scans again.
    pub fn update(&mut self, catalog: &Catalog) -> bool {
        // Finish the first scan and static font loading before recording the state.
        drop(catalog.faces());
        // Taken before the faces: a change in between shows in the next call.
        let state = CatalogState::of(catalog);
        if self.state == Some(state)
            && !self.retry_files.iter().any(|face| face.is_file_current() && face.path.as_deref().is_some_and(|path| open_font_file(path).is_ok()))
        {
            return false;
        }
        let faces = catalog.faces_with_versions();
        let mut ids: Vec<Option<FaceId>> = vec![None; faces.len()];
        // File by file, so what is read of one is dropped before the next.
        let mut by_path: HashMap<&Path, Vec<usize>> = HashMap::new();
        for (i, face) in faces.iter().enumerate() {
            match &face.path {
                Some(path) => by_path.entry(path).or_default().push(i),
                // Added as bytes: a bundled font, or one of a document.
                None => {
                    let sfnt = catalog.face_data(face).ok().and_then(|data| Sfnt::read(&mut Cursor::new(data.bytes()), data.index()));
                    ids[i] = sfnt.map(|sfnt| sfnt.face_id(&face.variations, face.postscript_name.as_deref()));
                }
            }
        }
        let mut before = std::mem::take(&mut self.files);
        self.retry_files.clear();
        for (path, indexes) in by_path {
            let Some(key) = FileKey::at(path) else {
                self.retry_files.extend(indexes.into_iter().map(|i| faces[i].clone()));
                continue;
            };
            let mut known = before.remove(&key).unwrap_or_default();
            let mut read = FileFaces::default();
            let mut replaced = Vec::new();
            for &i in &indexes {
                let face = &faces[i];
                // The names and settings that go into the id are from the catalog's scan. A file saved
                // again since then would mix two versions in it.
                if !face.is_file_current() {
                    replaced.push(i);
                    continue;
                }
                let which = FaceKey::of(face);
                ids[i] = known.get(&which).copied().or_else(|| read.id(face, &key, &mut self.reads));
                known.extend(ids[i].map(|id| (which, id)));
            }
            // If the file changed or disappeared during the update, discard its ids.
            let changed = FileKey::at(path).as_ref() != Some(&key);
            if changed {
                for &i in &indexes {
                    ids[i] = None;
                }
            } else {
                self.files.insert(key, known);
            }
            // The catalog can have two versions of one path. Only the faces of the other version are tried
            // again: the current ones would rebuild the index on every call.
            let retry = if changed || read.io_error { indexes } else { replaced };
            self.retry_files.extend(retry.into_iter().map(|i| faces[i].clone()));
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

    /// How many times this index has opened a font file (once per face of a collection, once for a
    /// suitcase), for a test or a log that shows known files aren't read again.
    pub fn reads(&self) -> u64 {
        self.reads
    }
}

impl FileFaces {
    /// The id of `face`, a face of the file `key` names.
    fn id(&mut self, face: &FaceInfo, key: &FileKey, reads: &mut u64) -> Option<FaceId> {
        if !self.read.contains_key(&face.index) {
            *reads += 1;
            match read_fonts(face.index, key) {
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

/// Reads font `index` of the file `key` names, and what comes with it: every font of a suitcase.
fn read_fonts(index: u32, key: &FileKey) -> io::Result<Vec<(u32, Option<Sfnt>)>> {
    let file = open_font_file(&key.path)?;
    // Retry if the opened file no longer matches the catalog stamp.
    if Stamp::of(&file.metadata()?) != key.stamp {
        return Err(io::Error::other("opened font file does not match the catalog stamp"));
    }
    // An empty file the catalog has faces of is a Mac suitcase: its fonts are in the resource fork,
    // read once for all of them, and each is identified by all its bytes.
    if key.stamp.len == 0 {
        return Ok((0..).zip(read_suitcase_fonts(&key.path).iter().map(|font| Sfnt::of_bytes(font))).collect());
    }
    let mut reader = FontReader { file, error: None };
    let sfnt = Sfnt::read(&mut reader, index);
    match reader.error {
        Some(error) => Err(error),
        None => Ok(vec![(index, sfnt)]),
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
