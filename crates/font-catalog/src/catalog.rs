//! The catalog: every installed face, found by any of its names, loaded once.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, Weak};
use std::time::{Duration, SystemTime};

use crate::confined::{Confinement, FoundIn, is_refused, open_font};
use crate::env::is_store_working_folder;
use crate::saved::{self, SavedList};
use crate::scan::{self, Face, FaceInfo, IndexedStamp, Source, norm, style_italic, style_weight, style_width};
use crate::watch::{self, Notice, Watch, WatchedFolders};
use crate::work::{Work, Working};
use crate::{FaceData, FontEnv, Os, font_dirs, font_store_dir};

#[cfg(test)]
mod saved_list_tests;

/// Lists font files that the platform's font service knows outside the font folders. Called by
/// every scan.
pub type Lister = Arc<dyn Fn() -> Vec<PathBuf> + Send + Sync>;

/// How deep the scan goes below a font folder.
const MAX_DEPTH: usize = 12;
/// The most folder entries one scan looks at.
const MAX_ENTRIES: usize = 200_000;
/// The most bytes the scan reads from one file (its tables, or a suitcase's resource fork).
const MAX_SCAN_READ: u64 = 256 << 20;
/// The largest font file loaded.
const MAX_LOAD: u64 = 512 << 20;
/// The most bytes read of the font store's manifest; a larger one, cut off, doesn't parse and lists nothing.
const MAX_STORE_MANIFEST: u64 = 16 << 20;
/// The most font files a change check compares one by one ([`Catalog::installed_fonts_changed`]). Files in the app's
/// folders and the font store come first.
const MAX_STAMPED_FILES: usize = 8192;

/// The bytes of the file at `path`, at most `max`: the size was checked before, but a file can
/// grow between that check and the read, so the read itself stops one byte past the limit. A path that names something
/// other than a regular file (a FIFO) is not a font, and the open does not wait for a writer.
/// The opened file must match `expected` before and after the read.
pub(crate) fn read_capped(path: &Path, max: u64, expected: FileStamp) -> Result<Vec<u8>, FontFileError> {
    read_opened(&open_font(path, None)?, max, expected)
}

/// [`read_capped`] of a file opened already ([`open_font`]).
fn read_opened(file: &std::fs::File, max: u64, expected: FileStamp) -> Result<Vec<u8>, FontFileError> {
    use std::io::Read as _;
    let changed = || std::io::Error::other("the font file changed while it was being loaded");
    if FileStamp::of(&file.metadata()?) != expected {
        return Err(changed().into());
    }
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    let size = bytes.len() as u64;
    if size > max {
        return Err(FontFileError::TooLarge { size, max });
    }
    if FileStamp::of(&file.metadata()?) != expected {
        return Err(changed().into());
    }
    Ok(bytes)
}

/// Face `index` of the font file (a single font or a collection) at `path` as a single font at index 0 of at most
/// `max` bytes, read from only the face's table directory and tables, so a face of a collection hundreds of megabytes
/// large costs the size of its own tables. The file is opened without waiting for a writer and must be a regular file;
/// one that changes while it is read is an error. For a face the catalog lists, [`Catalog::load_single`] also handles
/// suitcases and fonts added as bytes.
///
/// # Errors
///
/// When the file can't be opened or read, isn't a plain sfnt font or collection (a WOFF file, a suitcase), has no face
/// `index`, its face's tables are larger than `max`, or it changes while it is read.
pub fn read_single_face(path: &Path, index: u32, max: u64) -> Result<Vec<u8>, FontFileError> {
    single_face_of(&open_font(path, None)?, index, max)
}

/// [`read_single_face`] of a file opened already ([`open_font`]).
fn single_face_of(file: &std::fs::File, index: u32, max: u64) -> Result<Vec<u8>, FontFileError> {
    let meta = file.metadata()?;
    let font = crate::single_face::read(&mut &*file, meta.len(), index, max)?;
    if FileStamp::of(&file.metadata()?) != FileStamp::of(&meta) {
        return Err(std::io::Error::other("the font file changed while it was being loaded").into());
    }
    Ok(font)
}

/// Why a font file or font data wasn't added or loaded.
#[derive(Debug, thiserror::Error)]
pub enum FontFileError {
    /// Reading the file failed.
    #[error("the font file can't be read: {0}")]
    Io(#[from] std::io::Error),
    /// The file is larger than the limit.
    #[error("the font file is {size} bytes, more than the {max} allowed")]
    TooLarge {
        /// The file's size.
        size: u64,
        /// The limit.
        max: u64,
    },
    /// No face in it could be read.
    #[error("not a font file, or a damaged one")]
    NotAFont,
    /// Adding it would pass the limit on added faces.
    #[error("more than {max} added font faces")]
    TooManyFaces {
        /// The limit.
        max: usize,
    },
    /// The face is no longer in the catalog (its data was removed).
    #[error("the font is no longer available")]
    Gone,
}

impl FontFileError {
    /// The same error once more, for another face of the file one failed read was for.
    fn again(&self) -> Self {
        match self {
            Self::Io(error) => Self::Io(match error.raw_os_error() {
                Some(code) => std::io::Error::from_raw_os_error(code),
                None => std::io::Error::new(error.kind(), error.to_string()),
            }),
            Self::TooLarge { size, max } => Self::TooLarge { size: *size, max: *max },
            Self::NotAFont => Self::NotAFont,
            Self::TooManyFaces { max } => Self::TooManyFaces { max: *max },
            Self::Gone => Self::Gone,
        }
    }
}

/// Limits on fonts added from files or bytes ([`Catalog::add_bytes`], [`Catalog::add_file`]),
/// which may come from documents or downloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest file accepted.
    pub max_file_bytes: u64,
    /// The most faces read from one file (a collection).
    pub max_faces_per_file: u32,
    /// The most added faces the catalog holds in all, excluding static fonts.
    pub max_added_faces: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self { max_file_bytes: 256 << 20, max_faces_per_file: 256, max_added_faces: 1000 }
    }
}

/// How [`Catalog::resolve`] matched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Match {
    /// The family and style asked for, by any of their names.
    Exact,
    /// The family, in the style nearest to the one asked for.
    NearestStyle,
}

/// A face's data: the whole file (or a suitcase font's resource) and the face's index in it.
#[derive(Clone, Debug)]
pub struct FontData {
    /// The file's bytes, shared by every face loaded from it.
    pub bytes: Arc<[u8]>,
    /// The index to pass to a font parser.
    pub index: u32,
}

/// A loaded face ([`Catalog::load_family`]).
#[derive(Clone, Debug)]
pub struct LoadedFace {
    /// The face.
    pub info: FaceInfo,
    /// Its data.
    pub data: FontData,
}

/// A face the scan can't find again, as an alias records it.
#[derive(Clone, Debug)]
enum Alias {
    /// The family of this face.
    Family(usize),
    /// A legacy family name: this face, under this legacy style.
    Legacy(usize, String),
    /// A full or PostScript name: this face.
    Face(usize),
}

/// One state of the catalog: what lookups read while a scan builds the next one.
#[derive(Default)]
struct Index {
    faces: Vec<Face>,
    infos: Arc<[FaceInfo]>,
    families: Arc<[String]>,
    /// `families` without private families and families with only hidden faces ([`Catalog::listed_families`]).
    listed: Arc<[String]>,
    by_family: HashMap<String, Vec<usize>>,
    aliases: HashMap<String, Vec<Alias>>,
    postscript: HashMap<String, usize>,
    /// The faces left out of `faces` for having a listed face's family, style, PostScript name
    /// and variations (another file's version of it), by the listed face.
    versions: HashMap<usize, Vec<FaceInfo>>,
    /// A hash of each family's faces by lowercase name, for [`Catalog::changes_since`].
    signatures: HashMap<String, u64>,
}

impl Index {
    /// Added faces first: a document's or the app's own face wins over an installed face of the
    /// same family and style. Among scanned duplicates the font store's face wins, so a store
    /// font copied into the OS font folder stays the store's wherever the folders sort, then a file
    /// the store's manifest lists wins over an earlier build left beside it, then a face the
    /// platform lists wins over a hidden one ([`FaceInfo::is_hidden`]).
    fn build(added: &[Face], scanned: &[Face]) -> Self {
        let all: Vec<&Face> = added.iter().chain(scanned).collect();
        // How a scanned face ranks among its versions: lower wins.
        let rank = |f: &Face| (f.info.source != Source::Store, f.unlisted, f.info.hidden);
        // The positions in `all` of each face's versions, the listed one first.
        let mut groups: HashMap<_, Vec<usize>> = HashMap::new();
        for (i, f) in all.iter().enumerate() {
            let variations: Vec<(u32, u32)> = f.info.variations.iter().map(|(t, v)| (u32::from_be_bytes(*t), v.to_bits())).collect();
            let key = (f.info.family.to_ascii_lowercase(), norm(&f.info.style), f.keys.postscript.first().cloned(), variations);
            match groups.entry(key) {
                Entry::Vacant(e) => {
                    e.insert(vec![i]);
                }
                Entry::Occupied(mut e) => {
                    let group = e.get_mut();
                    let outranked = group.first().is_some_and(|held| *held >= added.len() && all.get(*held).is_some_and(|h| rank(f) < rank(h)));
                    if outranked {
                        group.insert(0, i);
                    } else {
                        group.push(i);
                    }
                }
            }
        }
        let mut groups: Vec<Vec<usize>> = groups.into_values().collect();
        groups.sort_unstable();
        let mut faces: Vec<Face> = Vec::new();
        let mut versions = HashMap::new();
        for group in &groups {
            let mut group = group.iter().filter_map(|i| all.get(*i));
            let Some(listed) = group.next() else { continue };
            let others: Vec<_> = group.map(|f| f.info.clone()).collect();
            if !others.is_empty() {
                versions.insert(faces.len(), others);
            }
            faces.push((*listed).clone());
        }
        let mut by_family: HashMap<String, Vec<usize>> = HashMap::new();
        let mut aliases: HashMap<String, Vec<Alias>> = HashMap::new();
        let mut postscript: HashMap<String, usize> = HashMap::new();
        let mut families: Vec<String> = Vec::new();
        for (i, f) in faces.iter().enumerate() {
            let entry = by_family.entry(f.info.family.to_ascii_lowercase()).or_default();
            if entry.is_empty() {
                families.push(f.info.family.clone());
            }
            entry.push(i);
            for k in &f.keys.families {
                let list = aliases.entry(k.clone()).or_default();
                if !list
                    .iter()
                    .any(|a| matches!(a, Alias::Family(j) if faces.get(*j).is_some_and(|g| g.info.family.eq_ignore_ascii_case(&f.info.family))))
                {
                    list.push(Alias::Family(i));
                }
            }
            for (family, style) in &f.keys.legacy {
                aliases.entry(family.clone()).or_default().push(Alias::Legacy(i, style.clone()));
            }
            for k in f.keys.full_names.iter().chain(&f.keys.postscript) {
                aliases.entry(k.clone()).or_default().push(Alias::Face(i));
            }
            for k in &f.keys.postscript {
                postscript.entry(k.clone()).or_insert(i);
            }
        }
        // Narrow to wide, light to heavy, upright first. The sort is stable, so of two faces alike
        // the added one stays first and wins a tie in `pick_style`.
        for list in by_family.values_mut() {
            list.sort_by(|a, b| {
                let (Some(a), Some(b)) = (faces.get(*a), faces.get(*b)) else { return std::cmp::Ordering::Equal };
                (a.info.width.total_cmp(&b.info.width)).then(a.info.weight.total_cmp(&b.info.weight)).then(a.info.italic.cmp(&b.info.italic))
            });
        }
        families.sort_by_cached_key(|f| (f.to_lowercase(), f.clone()));
        // A family is listed when any copy of any of its faces is, the versions left out of `faces` included.
        let shown: HashSet<String> = all.iter().filter(|f| !f.info.hidden).map(|f| f.info.family.to_ascii_lowercase()).collect();
        let listed: Arc<[String]> = families.iter().filter(|f| !is_private_family(f) && shown.contains(&f.to_ascii_lowercase())).cloned().collect();
        let infos: Arc<[FaceInfo]> = faces.iter().map(|f| f.info.clone()).collect();
        let mut index =
            Self { faces, infos, families: families.into(), listed, by_family, aliases, postscript, versions, signatures: HashMap::new() };
        index.signatures = index.family_signatures();
        index
    }

    fn family_signatures(&self) -> HashMap<String, u64> {
        self.by_family
            .iter()
            .map(|(key, faces)| {
                let mut h = DefaultHasher::new();
                for (at, f) in faces.iter().filter_map(|i| Some((i, self.face(*i)?))) {
                    let i = &f.info;
                    (&i.family, &i.style, &i.postscript_name, &i.path, i.index, i.blob, i.source, i.italic, i.indexed_stamp.observed()).hash(&mut h);
                    (i.weight.to_bits(), i.width.to_bits(), i.confinement()).hash(&mut h);
                    // What a font read without one of its tables, or without its file's size, gets from a later read of the
                    // same file.
                    (i.fs_type, i.code_pages, i.weight_class, i.family_class, i.panose, i.fixed_pitch).hash(&mut h);
                    (i.variable, i.file_bytes, &f.keys).hash(&mut h);
                    for (tag, value) in &i.variations {
                        (tag, value.to_bits()).hash(&mut h);
                    }
                    // The confined files among the face's other versions, which are in path order.
                    for v in self.versions.get(at).into_iter().flatten().filter(|v| v.confinement().is_some()) {
                        (&v.path, v.index, v.confinement()).hash(&mut h);
                    }
                }
                (key.clone(), h.finish())
            })
            .collect()
    }

    /// The name of the family with lowercase name `key`.
    fn family_named(&self, key: &str) -> Option<&str> {
        let i = *self.by_family.get(key)?.first()?;
        self.face(i).map(|f| f.info.family.as_str())
    }

    fn face(&self, i: usize) -> Option<&Face> {
        self.faces.get(i)
    }

    fn file_stamp(&self, face: &FaceInfo) -> Option<u64> {
        let expected = face.indexed_stamp.for_fallback()?;
        self.faces
            .iter()
            .map(|f| &f.info)
            .chain(self.versions.values().flatten())
            .any(|info| info == face && info.indexed_stamp.for_fallback() == Some(expected))
            .then_some(expected)
    }

    /// The family `name` names: a family name ignoring ASCII case, else any family name of a face
    /// (another language, legacy) ignoring case and everything but letters and digits.
    fn family_of(&self, name: &str) -> Option<&[usize]> {
        if let Some(faces) = self.by_family.get(&name.to_ascii_lowercase()) {
            return Some(faces);
        }
        let aliases = self.aliases.get(&norm(name))?;
        let i = aliases.iter().find_map(|a| match a {
            Alias::Family(i) => Some(*i),
            _ => None,
        })?;
        self.by_family.get(&self.face(i)?.info.family.to_ascii_lowercase()).map(Vec::as_slice)
    }

    fn resolve(&self, name: &str, style: &str) -> Option<(usize, Match)> {
        if let Some(faces) = self.family_of(name) {
            return self.pick_style(faces, style);
        }
        let aliases = self.aliases.get(&norm(name))?;
        let legacy: Vec<(usize, &str)> = aliases
            .iter()
            .filter_map(|a| match a {
                Alias::Legacy(i, s) => Some((*i, s.as_str())),
                _ => None,
            })
            .collect();
        if !legacy.is_empty() {
            let ns = style_key(style);
            if let Some((i, _)) = legacy.iter().find(|(_, s)| *s == ns) {
                return Some((*i, Match::Exact));
            }
            let faces: Vec<usize> = legacy.iter().map(|(i, _)| *i).collect();
            return self.pick_style(&faces, style).map(|(i, _)| (i, Match::NearestStyle));
        }
        aliases.iter().find_map(|a| match a {
            Alias::Face(i) => Some((*i, Match::Exact)),
            _ => None,
        })
    }

    /// The face of `faces` (one family) in `style`: by its style name, then by any other name of
    /// its style, else the nearest weight with italic differing costing 1000, then the nearest
    /// width; the first face wins a tie.
    fn pick_style(&self, faces: &[usize], style: &str) -> Option<(usize, Match)> {
        let ns = style_key(style);
        let cands: Vec<(usize, &Face)> = faces.iter().filter_map(|i| Some((*i, self.face(*i)?))).collect();
        if let Some((i, _)) = cands.iter().find(|(_, f)| norm(&f.info.style) == ns) {
            return Some((*i, Match::Exact));
        }
        if let Some((i, _)) = cands.iter().find(|(_, f)| f.keys.styles.contains(&ns)) {
            return Some((*i, Match::Exact));
        }
        let (tw, ti, twd) = (style_weight(style), style_italic(style), style_width(style));
        let score = |f: &Face| ((f.info.weight - tw).abs() + if f.info.italic != ti { 1000.0 } else { 0.0 }, (f.info.width - twd).abs());
        cands
            .iter()
            .min_by(|(_, a), (_, b)| {
                let (sa, sb) = (score(a), score(b));
                sa.0.total_cmp(&sb.0).then(sa.1.total_cmp(&sb.1))
            })
            .map(|(i, _)| (*i, Match::NearestStyle))
    }
}

/// How many changes of the family set the history keeps ([`Catalog::changes_since`]).
const HISTORY_CHANGES: usize = 64;
/// How many family names the history holds in all. A change naming more (the first scan of a
/// large system) clears the history.
const HISTORY_NAMES: usize = 4096;

/// How a family changed between two indexes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Change {
    Added,
    Removed,
    Changed,
}

/// A family's lowercase name, its name and how it changed.
type FamilyChange = (String, String, Change);

/// The families each recent generation added, removed or changed.
#[derive(Default)]
struct History {
    /// Each generation that changed a family, oldest first.
    changes: VecDeque<(u64, Vec<FamilyChange>)>,
    names: usize,
    /// The oldest generation [`Catalog::changes_since`] can start from: the history holds every
    /// change after it.
    floor: u64,
}

impl History {
    fn record(&mut self, generation: u64, old: &Index, new: &Index) {
        let mut changes = Vec::new();
        for (key, sig) in &new.signatures {
            let change = match old.signatures.get(key) {
                None => Change::Added,
                Some(old) if old != sig => Change::Changed,
                Some(_) => continue,
            };
            changes.push((key.clone(), new.family_named(key).unwrap_or(key).to_owned(), change));
        }
        for key in old.signatures.keys().filter(|k| !new.signatures.contains_key(*k)) {
            changes.push((key.clone(), old.family_named(key).unwrap_or(key).to_owned(), Change::Removed));
        }
        if changes.is_empty() {
            return;
        }
        if changes.len() > HISTORY_NAMES {
            self.changes.clear();
            self.names = 0;
            self.floor = generation;
            return;
        }
        self.names += changes.len();
        self.changes.push_back((generation, changes));
        while self.changes.len() > HISTORY_CHANGES || self.names > HISTORY_NAMES {
            let Some((generation, changes)) = self.changes.pop_front() else { break };
            self.names -= changes.len();
            self.floor = generation;
        }
    }
}

/// The families lookups find differently since a generation ([`Catalog::changes_since`]): what
/// an app re-resolves to know which documents to lay out again. Each list is sorted ignoring
/// case.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// The generation these changes lead to: pass it to the next call.
    pub generation: u64,
    /// The catalog no longer knows what changed since then: re-resolve every family, and the
    /// lists are empty.
    pub full: bool,
    /// Families found now that weren't.
    pub added: Vec<String>,
    /// Families that were found and aren't any more.
    pub removed: Vec<String>,
    /// Families found before and now whose faces changed: a style installed or removed, a file
    /// replaced, a face added over an installed one.
    pub changed: Vec<String>,
}

impl Changes {
    /// Nothing changed.
    pub fn is_empty(&self) -> bool {
        !self.full && self.added.is_empty() && self.removed.is_empty() && self.changed.is_empty()
    }
}

/// A style name as compared: normalized, with no style meaning `Regular`.
fn style_key(style: &str) -> String {
    let ns = norm(style);
    if ns.is_empty() { "regular".into() } else { ns }
}

/// What the catalog reads besides the platform's font folders.
struct Config {
    app_dirs: Vec<PathBuf>,
    /// The folders whose fonts are read only from inside them ([`Catalog::set_confined_dirs`]); `None` without any.
    confinement: Option<Confinement>,
    /// The app's folders that were in a confined folder when either was set.
    held_app_dirs: Vec<PathBuf>,
    listers: Vec<Lister>,
    /// Listers that name every font the platform lists as available ([`Catalog::with_complete_lister`]).
    complete_listers: Vec<Lister>,
    font_service: bool,
    /// Scans on Windows read the fonts the registry lists, and change checks compare them ([`Catalog::with_registry`]).
    registry: bool,
    /// The folder of the saved font list ([`Catalog::set_saved_list_dir`]).
    list_dir: Option<PathBuf>,
}

impl Config {
    /// Finds which app folders are in a confined folder.
    fn hold_app_dirs(&mut self) {
        let held = |dir: &&PathBuf| self.confinement.as_ref().is_some_and(|confinement| confinement.holds_dir(dir));
        self.held_app_dirs = self.app_dirs.iter().filter(held).cloned().collect();
    }
}

/// A file found by a scan, remembered so a rescan reads only files that changed.
struct Cached {
    len: u64,
    modified: Option<SystemTime>,
    faces: Vec<Face>,
    /// The file couldn't be opened, the system failed to read a part of it or it changed while it was read, so it can have
    /// other faces than these and the next scan tries again.
    unread: bool,
    /// The file whose faces this scan took from the saved font list, which its path may not lead to any more.
    recalled: Option<saved::Identity>,
}

impl Cached {
    /// Whether the faces are those of the file with `stamp`, found under `confinement`.
    fn is_of(&self, stamp: FileStamp, confinement: Option<&Confinement>) -> bool {
        let found_so = |face: &Face| face.info.indexed_stamp.for_fallback().is_some() && face.info.confinement() == confinement;
        stamp == FileStamp { len: self.len, modified: self.modified } && self.faces.first().is_none_or(found_so)
    }
}

#[derive(Default)]
struct ScanState {
    files: HashMap<PathBuf, Cached>,
    list: ListState,
}

/// What the scans know of the saved font list.
#[derive(Default)]
struct ListState {
    /// The folder whose list was read.
    dir: Option<PathBuf>,
    /// The list as it was read, without the files found since: a folder the app adds after the first scan, or a drive
    /// that is there later, has its files found by a later scan.
    saved: Option<SavedList>,
    /// Which file the faces of each remembered path were read from.
    reads: HashMap<PathBuf, ReadAs>,
    /// A scan found other fonts than the list has.
    unsaved: bool,
    /// The digest of the list last read or written.
    digest: Option<u64>,
}

/// The file a scan found before it read it.
struct ReadAs {
    identity: saved::Identity,
    /// The file hadn't changed for a while then ([`saved::Identity::settled_by`]), and the faces were read from it: its
    /// path didn't lead to another file, nor did it change, by the time they were.
    settled: bool,
}

impl ScanState {
    /// Before a scan reads the files it `walked`: remembers the faces the saved list in `dir` has for files that are
    /// still the ones it was written for, as if an earlier scan had read them, and notes which file each path leads to.
    /// The scan then looks at every remembered file as in a rescan, confined folders included. Returns whether that
    /// changed what is remembered of a file.
    fn recall(&mut self, dir: &Path, walk: &Walk, walked: &[WalkedFile]) -> bool {
        let scan = saved::now();
        let mut recalled = false;
        if self.list.dir.as_deref() != Some(dir) {
            let saved = saved::read(dir).and_then(|bytes| SavedList::parse(&bytes));
            let digest = saved.as_ref().map(|saved| saved.digest);
            self.list = ListState { dir: Some(dir.to_path_buf()), saved, reads: std::mem::take(&mut self.list.reads), unsaved: true, digest };
        }
        let found = in_parallel(walked, |file| {
            if walk.work.is_stopped() {
                return None;
            }
            #[cfg(test)]
            saved::recalling();
            let meta = std::fs::metadata(&file.path).ok().filter(std::fs::Metadata::is_file)?;
            // Looked up here, where a stopped scan ends early: for a file without a font's extension it asks the file
            // system again.
            let listed = self.list.saved.as_ref().is_some_and(|saved| saved.has(&file.path)) && walk.is_scanned(file).unwrap_or(false);
            Some((saved::Identity::of(&file.path, &meta), meta, listed))
        });
        // A stopped pass says nothing of the files it left out, so what is remembered stays.
        if walk.work.is_stopped() {
            return false;
        }
        let mut reads = HashMap::new();
        for (file, found) in walked.iter().zip(found) {
            let path = &file.path;
            let Some((identity, meta, listed)) = found else { continue };
            let Entry::Vacant(read) = reads.entry(path.clone()) else { continue };
            let remembered = self.files.get(path).is_some_and(|cached| identity.is_version(cached.len, cached.modified));
            if let Some(earlier) = self.list.reads.remove(path).filter(|_| remembered) {
                // The faces are those of the file that was there when they were read, which can be another by now.
                read.insert(earlier);
                continue;
            }
            // Also what a scan without the list read: which file that was is not known.
            recalled |= self.files.remove(path).is_some();
            read.insert(ReadAs { identity, settled: identity.settled_by(scan) });
            let record = self.list.saved.as_mut().filter(|_| listed).and_then(|saved| saved.take(path));
            if let Some(record) = record.filter(|record| record.identity == identity) {
                read_from_list(&mut self.files, walk, file, &meta, record);
                reads.insert(path.clone(), ReadAs { identity, settled: true });
                recalled = true;
            }
        }
        self.list.reads = reads;
        #[cfg(test)]
        saved::recalled();
        recalled
    }

    /// The folder of the saved font list and the list to write there; `None` when it has it already. Leaves out a file
    /// that gave no faces (it may have been unreadable for the moment), that wasn't read whole, or that changed while or
    /// shortly before it was read: the next launch reads those.
    fn list_to_save(&mut self) -> Option<(PathBuf, Vec<u8>)> {
        let dir = self.list.dir.clone().filter(|_| std::mem::take(&mut self.list.unsaved))?;
        let files = self.files.iter().filter_map(|(path, cached)| {
            let read = self.list.reads.get(path).filter(|read| read.settled && read.identity.is_version(cached.len, cached.modified))?;
            let verified = |face: &Face| face.info.indexed_stamp.for_fallback().is_some();
            let whole = !cached.unread && !cached.faces.is_empty() && cached.faces.iter().all(verified);
            whole.then_some((path.as_path(), &read.identity, cached.faces.as_slice()))
        });
        let (bytes, digest) = saved::encode(files)?;
        (self.list.digest.replace(digest) != Some(digest)).then_some((dir, bytes))
    }
}

/// Remembers the faces of `record`, which the saved list has for `file`, as a scan that read the file now would.
fn read_from_list(files: &mut HashMap<PathBuf, Cached>, walk: &Walk, file: &WalkedFile, meta: &std::fs::Metadata, record: saved::Record) {
    let saved::Record { identity, mut faces } = record;
    let stamp = FileStamp::of(meta);
    for face in &mut faces {
        face.info.indexed_stamp = IndexedStamp::Verified(stamp.hash());
        face.info.found_in = FoundIn(walk.confinement.clone().filter(|_| file.confined));
    }
    files.insert(file.path.clone(), Cached { len: stamp.len, modified: stamp.modified, faces, unread: false, recalled: Some(identity) });
}

/// What a change check compares with.
#[derive(Default)]
struct Stamp {
    app_dirs: Vec<PathBuf>,
    /// Every folder the scan listed, and the folders holding the files listers named, with their
    /// modification times (`None`: missing).
    dirs: Vec<(PathBuf, Option<SystemTime>)>,
    /// The font store's folders among `dirs`.
    store_dirs: Vec<(PathBuf, Option<SystemTime>)>,
    /// Font files the scan read, with their sizes and modification times, at most [`MAX_STAMPED_FILES`]: a file
    /// rewritten in place leaves its folder's modification time as it was.
    files: Vec<(PathBuf, FileStamp)>,
    /// The fonts registered with Windows.
    registered: Vec<PathBuf>,
    /// The folders the scan started from, also missing ones.
    roots: Vec<PathBuf>,
    /// The files of the fonts the system had loaded ([`crate::system::loaded_files`]).
    loaded: Vec<PathBuf>,
    /// What the listers named, sorted.
    listed: Named,
}

/// What an app's listers name.
#[derive(Default, PartialEq, Eq)]
struct Named {
    files: Vec<PathBuf>,
    /// A complete lister named a file ([`Catalog::with_complete_lister`]). Without a complete list (none set, or the
    /// platform listed nothing) no face is hidden.
    complete: bool,
}

impl Named {
    /// Asks the listers, then the complete ones. Once `go_on` says no it asks no further one: don't use the result then.
    fn by(listers: &[Lister], complete_listers: &[Lister], go_on: &dyn Fn() -> bool) -> Self {
        let mut files: Vec<PathBuf> = listers.iter().take_while(|_| go_on()).flat_map(|lister| lister()).collect();
        let others = files.len();
        files.extend(complete_listers.iter().take_while(|_| go_on()).flat_map(|lister| lister()));
        Self { complete: files.len() > others, files }
    }

    /// The files in order, each once, to compare with another list.
    fn sorted(mut self) -> Self {
        self.files.sort();
        self.files.dedup();
        self
    }
}

#[derive(Default)]
struct Added {
    faces: Vec<Face>,
    /// How many of `faces` are static fonts' ([`Catalog::add_static`]), which [`Limits::max_added_faces`] doesn't count.
    static_faces: usize,
    blobs: HashMap<u64, Blob>,
    next_blob: u64,
    /// Static blobs ([`Catalog::add_static`]) whose faces have not been read yet, in the order they were added.
    pending: Vec<(u64, Source)>,
    /// The [`Limits`] each file added with [`Catalog::add_file`] was admitted under, by path and source.
    files: HashMap<(PathBuf, Source), AddedFile>,
}

/// The limits a file added with [`Catalog::add_file`] was admitted under, which a scan that reads it again keeps.
#[derive(Clone)]
struct AddedFile {
    /// How many fonts (collection indexes) of the file were admitted.
    fonts: usize,
    /// [`Limits::max_file_bytes`].
    max_file_bytes: u64,
    /// [`Limits::max_added_faces`].
    max_added_faces: usize,
    /// The last read of the file left out faces to stay within `max_added_faces`.
    left_out: bool,
    /// How many faces each time [`Catalog::add_file`] added the file added, in order.
    copies: Vec<usize>,
}

/// The bytes of fonts added as bytes.
enum Blob {
    /// Bytes the catalog holds ([`Catalog::add_bytes`]).
    Shared(Arc<[u8]>),
    /// A static font ([`Catalog::add_static`], [`Catalog::add_unpacked_later`]), and the copy [`Catalog::load`] made of
    /// its file while one is held.
    Static(StaticFont, Option<Weak<[u8]>>),
}

/// A font file in the app's binary.
#[derive(Clone)]
enum StaticFont {
    /// The whole file.
    File(&'static [u8]),
    /// A font with the tables its faces are listed from, and what gives the whole file.
    Later(&'static [u8], Arc<dyn Fn() -> Option<&'static [u8]> + Send + Sync>),
}

impl StaticFont {
    /// A font file with the tables the faces are listed from.
    fn listed(&self) -> &'static [u8] {
        match self {
            Self::File(bytes) | Self::Later(bytes, _) => bytes,
        }
    }

    /// The whole file, which may be unpacked now: call it without holding the catalog's locks.
    fn file(&self) -> Result<&'static [u8], FontFileError> {
        match self {
            Self::File(bytes) => Ok(bytes),
            Self::Later(_, file) => file().ok_or(FontFileError::NotAFont),
        }
    }
}

/// A family's faces, loaded once ([`Catalog::load_family`]).
type FamilyLoad = Arc<OnceLock<LoadedFamily>>;

/// What [`Catalog::load_family`] loaded of a family.
struct LoadedFamily {
    faces: Arc<[LoadedFace]>,
    /// When a face was left out because its data couldn't be read: the count of scans done as the load began.
    incomplete_at: Option<u64>,
}

/// The installed fonts: the platform's font folders, the files its font service knows, the font
/// store and the app's own folders, plus faces added from files or bytes.
///
/// The first scan runs on the first lookup or on a background thread ([`Catalog::scan_in_background`];
/// on this thread where threads are unsupported); lookups wait for it. Lookups read an immutable
/// snapshot, so they never wait for a rescan.
/// Each family's files load once ([`Catalog::load_family`]): other threads asking for the same
/// family wait for that load, other families load at the same time.
pub struct Catalog {
    id: u64,
    env: FontEnv,
    config: RwLock<Config>,
    index: RwLock<Arc<Index>>,
    ready: OnceLock<()>,
    /// The first scan was started by [`Catalog::scan_in_background`] (on a background thread, or on
    /// this thread where threads are unsupported).
    scanning: AtomicBool,
    scan: Mutex<ScanState>,
    /// Locked while the saved font list is written, before `scan` ([`Catalog::save_list`]).
    list_writes: Mutex<()>,
    /// The faces the last scan found, by path: what an added face is indexed with, read without waiting for a
    /// running scan.
    scanned: Mutex<Arc<[Face]>>,
    stamp: Mutex<Stamp>,
    generation: AtomicU64,
    scans: AtomicU64,
    /// Locked while [`Catalog::publish`] moves the generation on, so it and the history agree.
    history: Mutex<History>,
    added: Mutex<Added>,
    /// `added` holds static blobs whose faces have not been read. Changed only while `added` is locked.
    pending: AtomicBool,
    loaded: Mutex<HashMap<String, FamilyLoad>>,
    /// The bytes of each file read, while a face of it is loaded. A file's own lock is held while it is read, so faces of
    /// one collection loading on several threads read it once and share the bytes. Bytes are shared only among faces
    /// found under the same confined folders, so a confined face never gets bytes read without the check.
    files: Mutex<HashMap<(PathBuf, Option<Confinement>), FileSlot>>,
    on_ready: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    on_scan_failure: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    /// The watches to tell of each scan and of new app folders ([`Catalog::watch`]).
    watches: Mutex<Vec<(Weak<()>, Sender<Notice>)>>,
    /// The scans, change checks and watches that run, for [`Catalog::stop`].
    work: Arc<Work>,
}

/// One file's shared bytes while any face of it is loaded, with the file's size and modification time when it was
/// read, behind the lock held while the file is read.
type FileSlot = Arc<Mutex<Option<(Weak<[u8]>, FileStamp)>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// A file's size and modification time.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq)]
pub(crate) struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
}

impl FileStamp {
    pub(crate) fn record_parse(self, path: &Path, faces: &mut [Face]) {
        if faces.is_empty() {
            return;
        }
        let stamp = self.hash();
        let indexed = if Self::now(path) == Some(self) { IndexedStamp::Verified(stamp) } else { IndexedStamp::Changed(stamp) };
        for face in faces {
            face.info.indexed_stamp = indexed;
        }
    }

    pub(crate) fn of(meta: &std::fs::Metadata) -> Self {
        Self { len: meta.len(), modified: meta.modified().ok() }
    }

    /// The stamp of the file at `path` now; `None` when it can't be read.
    pub(crate) fn now(path: &Path) -> Option<Self> {
        std::fs::metadata(path).ok().map(|m| Self::of(&m))
    }

    pub(crate) fn hash(&self) -> u64 {
        let mut h = DefaultHasher::new();
        Hash::hash(self, &mut h);
        h.finish()
    }
}

/// Adds faces from `new` for collection indexes missing from `faces`, including partial reads. The faces of a partly read
/// font are replaced with those of a whole read in `new`, or with those that both partial reads give together.
fn add_missing_faces(faces: &mut Vec<Face>, new: Vec<Face>) {
    let previous: HashMap<_, _> = faces.iter().map(|face| (face.info.index, face.partly_read.clone())).collect();
    let mut accepted = HashSet::new();
    let mut added = Vec::new();
    for read in new.chunk_by(|a, b| a.info.index == b.info.index) {
        let Some(first) = read.first() else { continue };
        let better = match (previous.get(&first.info.index), &first.partly_read) {
            (Some(None), _) => None,
            (Some(Some(earlier)), Some(later)) => earlier.joined(later, first),
            (None, _) | (_, None) => Some(read.to_vec()),
        };
        if let Some(better) = better {
            accepted.insert(first.info.index);
            added.extend(better);
        }
    }
    faces.retain(|face| !accepted.contains(&face.info.index));
    faces.extend(added);
    faces.sort_by_key(|face| face.info.index);
}

/// Whether two reads of a file gave the same: its faces in the same order, with what they say and the names they answer
/// to.
fn are_same_faces(a: &[Face], b: &[Face]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| (&a.info, &a.keys, a.unlisted) == (&b.info, &b.keys, b.unlisted))
}

/// Keeps the faces of at most `fonts` fonts of a file (collection indexes), as [`Catalog::add_file`] does.
fn keep_fonts(faces: &mut Vec<Face>, fonts: usize) {
    let mut indexes: Vec<u32> = faces.iter().map(|f| f.info.index).collect();
    indexes.dedup();
    if let Some(&keep) = indexes.get(fonts) {
        faces.retain(|f| f.info.index < keep);
    }
}

/// The size of the file the faces were read from, as the read found it; `None` when it wasn't recorded.
fn read_size(faces: &[Face]) -> Option<u64> {
    faces.iter().filter_map(|f| f.info.file_bytes).max()
}

/// Keeps at most `n` of a file's faces, in their order: each font's own face first, then named instances.
fn keep_faces(faces: &mut Vec<Face>, n: usize) {
    if faces.len() <= n {
        return;
    }
    let mut keep: Vec<bool> = faces.iter().map(|f| f.info.variations.is_empty()).collect();
    let mut kept = 0;
    for k in &mut keep {
        if *k {
            *k = kept < n;
            kept += usize::from(*k);
        }
    }
    for (k, f) in keep.iter_mut().zip(faces.iter()) {
        if !f.info.variations.is_empty() && kept < n {
            *k = true;
            kept += 1;
        }
    }
    let mut keep = keep.into_iter();
    faces.retain(|_| keep.next().unwrap_or(false));
}

/// Reads again the faces added from a file ([`Catalog::add_file`]) whose file changed size or modification time since
/// they were read, as a scan reads a file, so they carry the new file's names and flags and their family's signature
/// changes. The file is read within the [`Limits`] it was added with ([`AddedFile`]): it keeps at most as many fonts
/// as [`Catalog::add_file`] admitted, however many of them the faces held now, so a font that one save left unreadable
/// comes back once the file is complete. A file now larger than its `max_file_bytes` is not read. A file keeps as many
/// faces as it had when its new faces hold that many; faces beyond those are added only while the added faces stay
/// within its `max_added_faces`, counted after every file read again in the same scan has given up the faces it lost.
/// A file that left out faces for that limit is read again by a later scan that has room for them, even when the file
/// did not change. A file that keeps fewer faces than it holds keeps each font's own face before named instances. A
/// file added more than once is read once, and its new faces replace the faces of each time it was added. A file that
/// can't be read, or not all of it, that holds no font now (one being written), whose path no longer names a regular
/// file, or that grew past its `max_file_bytes` while it was read, keeps its faces and its stamp, so a later scan tries
/// again. Returns whether any file was read again.
fn refresh_added_files(added: &mut Added) -> bool {
    type Key = (PathBuf, Source);
    /// A file read again.
    struct Read {
        key: Key,
        /// Its faces now.
        new: Vec<Face>,
        /// How many faces each time it was added had, in order.
        old: Vec<usize>,
        /// Its stamp changed.
        changed: bool,
    }
    fn key(f: &Face) -> Option<(&Path, Source)> {
        f.info.path.as_deref().filter(|_| f.info.blob.is_none()).map(|p| (p, f.info.source))
    }
    let Added { faces, static_faces, files, .. } = added;
    // The added faces Limits::max_added_faces counts.
    let counted = faces.len() - *static_faces;
    // Each added file in the order of its first face, with that face's stamp, and how many faces it has.
    let mut order: Vec<((&Path, Source), IndexedStamp)> = Vec::new();
    let mut counts: HashMap<(&Path, Source), usize> = HashMap::new();
    for f in faces.iter() {
        let Some(k) = key(f) else { continue };
        *counts.entry(k).or_insert_with(|| {
            order.push((k, f.info.indexed_stamp));
            0
        }) += 1;
    }
    let mut read: Vec<Read> = Vec::new();
    for ((path, source), file_stamp) in order {
        let k: Key = (path.to_path_buf(), source);
        let had = counts.get(&(path, source)).copied().unwrap_or(0);
        let file = match files.get(&k) {
            Some(file) => file.clone(),
            None => AddedFile {
                fonts: faces.iter().filter(|g| key(g) == Some((path, source))).map(|g| g.info.index).collect::<HashSet<_>>().len(),
                max_file_bytes: MAX_SCAN_READ,
                max_added_faces: usize::MAX,
                left_out: false,
                copies: vec![had],
            },
        };
        // A path that now names a FIFO or a device keeps its faces: opening a FIFO waits for a writer.
        let Some(meta) = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file) else { continue };
        let stamp = FileStamp::of(&meta);
        let changed = Some(stamp.hash()) != file_stamp.observed() || file_stamp.for_fallback().is_none();
        if !(changed || file.left_out && counted < file.max_added_faces) || stamp.len > file.max_file_bytes {
            continue;
        }
        let Ok(mut new) = scan::file_faces(path, file.max_file_bytes, source) else { continue };
        keep_fonts(&mut new, file.fonts);
        // A file that grew past its limit after the check above keeps its faces too.
        if new.is_empty() || read_size(&new).is_some_and(|s| s > file.max_file_bytes) {
            continue;
        }
        stamp.record_parse(path, &mut new);
        // Each time the file was added keeps its own count; counts that don't add up to its faces are taken as one.
        let old = if file.copies.iter().sum::<usize>() == had { file.copies } else { vec![had] };
        read.push(Read { key: k, new, old, changed });
    }
    // Each time a file was added keeps up to as many faces as it had; then, in order, they get the faces beyond those
    // that fit. Only a file whose faces are replaced gives up the faces it lost.
    let lost = |r: &Read| r.old.iter().map(|o| o - r.new.len().min(*o)).sum::<usize>();
    let mut total = counted - read.iter().filter(|r| r.changed).map(lost).sum::<usize>();
    // Each time a file was added, last first: how many faces it had, and its new faces.
    type Copies = Vec<(usize, Vec<Face>)>;
    // For each file whose faces are replaced: its copies, and how many old faces of the one being replaced are still to
    // come.
    let mut fresh: HashMap<Key, (Copies, usize)> = HashMap::new();
    for Read { key: k, new, old, changed } in read {
        let all = new.len();
        let file = files.get_mut(&k);
        // An unchanged file that now reads fewer faces than it had keeps its faces.
        if !changed && old.iter().any(|o| all < *o) {
            if let Some(file) = file {
                file.left_out = false;
            }
            continue;
        }
        let limit = file.as_ref().map_or(usize::MAX, |f| f.max_added_faces);
        let mut copies: Vec<Vec<Face>> = Vec::with_capacity(old.len());
        for o in &old {
            let extra = all.saturating_sub(*o).min(limit.saturating_sub(total));
            let mut copy = new.clone();
            keep_faces(&mut copy, all.min(*o) + extra);
            total += extra;
            copies.push(copy);
        }
        // An unchanged file read again for room it was waiting for, that got none, keeps its faces.
        let replaced = changed || copies.iter().zip(&old).any(|(c, o)| c.len() > *o);
        if let Some(file) = file {
            file.left_out = copies.iter().any(|c| c.len() < all);
            if replaced {
                file.copies = copies.iter().map(Vec::len).collect();
            }
        }
        if replaced {
            fresh.insert(k, (old.into_iter().zip(copies).rev().collect(), 0));
        }
    }
    if fresh.is_empty() {
        return false;
    }
    let mut out = Vec::with_capacity(faces.len());
    for f in std::mem::take(faces) {
        match key(&f).and_then(|(p, s)| fresh.get_mut(&(p.to_path_buf(), s))) {
            // Each time the file was added, its new faces take the place of the first of its old faces there, and its
            // other old faces go.
            Some((copies, left)) => {
                if *left == 0
                    && let Some((old, new)) = copies.pop()
                {
                    out.extend(new);
                    *left = old;
                }
                *left = left.saturating_sub(1);
            }
            None => out.push(f),
        }
    }
    *faces = out;
    true
}

/// The faces of the font file at `path` as a scan reads them, named instances included, with
/// `source` as their source. Empty when it isn't a font or can't be read now; when only a part of it can't be read, the
/// faces read from the rest.
pub fn read_faces(path: &Path, source: Source) -> Vec<FaceInfo> {
    let stamp = FileStamp::now(path);
    let mut faces = scan::confined_faces(path, MAX_SCAN_READ, source, None, false).unwrap_or_default().faces;
    if let Some(stamp) = stamp {
        stamp.record_parse(path, &mut faces);
    }
    faces.into_iter().map(|face| face.info).collect()
}

/// Opens the font file at `path` for reading only the parts a caller needs. On Unix, opening a named pipe
/// does not wait for a writer. The opened file must be a regular file.
/// It isn't checked against confined folders: [`FaceInfo::open_file`] opens a cataloged face's file with that check.
pub fn open_font_file(path: &Path) -> std::io::Result<std::fs::File> {
    let file = scan::open_nonblocking(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file")) }
}

/// Up to 256 fonts from the Mac suitcase at `path`, from one read of its resource fork: [`FaceInfo::index`] is a face's
/// place in the list. Empty when the file isn't a suitcase, and off macOS. A fork past the 256 MiB read cap gives the
/// fonts of that prefix. An error when the file or its fork can't be read now, which a later call may be able to.
/// It isn't checked against confined folders: [`FaceInfo::read_suitcase_fonts`] reads the suitcase of a cataloged face with
/// that check, and [`Catalog::load_faces_within`] loads the cataloged faces of one.
pub fn read_suitcase_fonts(path: &Path) -> std::io::Result<Vec<Vec<u8>>> {
    let meta = std::fs::metadata(path)?;
    if crate::suitcase::check_suitcase_of(path, &meta)? { crate::suitcase::read_fonts(path, None) } else { Ok(Vec::new()) }
}

/// `bytes`, or an error when they are more than `max`.
fn within(bytes: Arc<[u8]>, max: u64) -> Result<Arc<[u8]>, FontFileError> {
    match bytes.len() as u64 {
        size if size > max => Err(FontFileError::TooLarge { size, max }),
        _ => Ok(bytes),
    }
}

impl Catalog {
    /// A catalog of the fonts installed on the system `env` describes, the font store, and the
    /// files the platform's font service lists (with the `system` feature).
    pub fn new(env: FontEnv) -> Self {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            env,
            config: RwLock::new(Config {
                app_dirs: Vec::new(),
                confinement: None,
                held_app_dirs: Vec::new(),
                listers: Vec::new(),
                complete_listers: Vec::new(),
                font_service: cfg!(feature = "system"),
                registry: cfg!(feature = "system"),
                list_dir: None,
            }),
            index: RwLock::new(Arc::new(Index::default())),
            ready: OnceLock::new(),
            scanning: AtomicBool::new(false),
            scan: Mutex::new(ScanState::default()),
            list_writes: Mutex::new(()),
            scanned: Mutex::new(Arc::from([])),
            stamp: Mutex::new(Stamp::default()),
            generation: AtomicU64::new(0),
            scans: AtomicU64::new(0),
            history: Mutex::new(History::default()),
            added: Mutex::new(Added::default()),
            pending: AtomicBool::new(false),
            loaded: Mutex::new(HashMap::new()),
            files: Mutex::new(HashMap::new()),
            on_ready: Mutex::new(Vec::new()),
            on_scan_failure: Mutex::new(Vec::new()),
            watches: Mutex::new(Vec::new()),
            work: Arc::default(),
        }
    }

    /// A catalog of exactly `files`, built on the existing scan with no font folders and no store.
    pub fn of_files(files: Vec<PathBuf>) -> Catalog {
        Catalog::new(FontEnv { os: Os::None, ..FontEnv::default() }).with_font_service(false).with_lister(Arc::new(move || files.clone()))
    }

    /// The process's catalog, for [`FontEnv::from_process`].
    pub fn global() -> &'static Arc<Catalog> {
        static GLOBAL: OnceLock<Arc<Catalog>> = OnceLock::new();
        GLOBAL.get_or_init(|| Arc::new(Catalog::new(FontEnv::from_process())))
    }

    /// Whether scans ask the platform's font service (CoreText, DirectWrite, fontconfig) for the
    /// font files it knows: on by default with the `system` feature, which provides it. It also
    /// turns the registry's font list on or off ([`Catalog::with_registry`]).
    #[must_use]
    pub fn with_font_service(self, on: bool) -> Self {
        {
            let mut config = self.write_config();
            config.font_service = on && cfg!(feature = "system");
            config.registry = config.font_service;
        }
        self
    }

    /// Whether scans on Windows read the font files the registry lists, and
    /// [`Catalog::installed_fonts_changed`] reports a change to that list. An app that lists the
    /// font service's files itself ([`Catalog::with_lister`]) and turns the font service off turns
    /// this back on after [`Catalog::with_font_service`], so a font registered from a folder no
    /// scan has read is still picked up by the next check.
    #[must_use]
    pub fn with_registry(self, on: bool) -> Self {
        self.write_config().registry = on;
        self
    }

    /// Have every scan also read the files `lister` names (any file name; a folder is read with
    /// its subfolders), as fonts of the system.
    #[must_use]
    pub fn with_lister(self, lister: Lister) -> Self {
        self.write_config().listers.push(lister);
        self
    }

    /// [`Catalog::with_lister`] for a lister that names every font the platform lists as available, such as
    /// CoreText's `CTFontManagerCopyAvailableFontURLs` on macOS. Each scan then marks the system faces found in the
    /// font folders that no lister or font service named as hidden ([`FaceInfo::is_hidden`]): fonts the system keeps
    /// for documents only, and fonts the user turned off. [`Catalog::listed_families`] leaves them out, while
    /// [`Catalog::resolve`], [`Catalog::styles`] and the other lookups still find them, so a document that names one
    /// still draws with it. A scan in which the complete listers name no file marks no face hidden.
    #[must_use]
    pub fn with_complete_lister(self, lister: Lister) -> Self {
        self.write_config().complete_listers.push(lister);
        self
    }

    /// The app's own font folders (its Fonts folder, Office's, folders the user picked), read
    /// with their subfolders from the next scan on. A change shows in
    /// [`Catalog::installed_fonts_changed`].
    pub fn set_app_dirs(&self, dirs: Vec<PathBuf>) {
        {
            let mut config = self.write_config();
            config.app_dirs = dirs;
            config.hold_app_dirs();
        }
        self.tell_watches(|| Notice::Folders { paths: Vec::new(), lost: false });
    }

    /// Folders in which a link is followed only when it stays inside a confined folder, from the next scan on: a link
    /// in one of them (or in a folder below) that leads outside all of them is skipped, so a folder the user picked
    /// reads no fonts from elsewhere.
    ///
    /// The folders are the ones the paths lead to during this call. One that is replaced by a link later doesn't take
    /// the link's target in: call this again to read a folder that moved, or one made after the call under a name of
    /// other letter case. Each font file found in a confined folder is checked again once it is open, by the scan, by the
    /// catalog's loads and by [`FaceInfo::open_file`], so a file or folder replaced by a link after the scan listed it
    /// gives no font from outside: a load gives an error, or the bytes read from inside the folder while a caller still
    /// holds them. On Windows, a confined folder on a volume without a drive letter or share name, which can't name the
    /// opened file, gives no fonts.
    pub fn set_confined_dirs(&self, dirs: Vec<PathBuf>) {
        let confinement = (!dirs.is_empty()).then(|| Confinement::new(&dirs));
        let mut config = self.write_config();
        config.confinement = confinement;
        config.hold_app_dirs();
    }

    /// Keeps a list of the scanned fonts in `dir`, from the next scan on, so the first scan of the next launch reads
    /// only new and changed font files. `None`, as a new catalog has it, keeps no list and leaves a list that is there.
    /// Call this before the first scan: that scan reads every file otherwise, and the next one reads again those the
    /// list doesn't have. Without effect on wasm, which has no font folders.
    ///
    /// The font folders are listed at every launch as without a list. What the list says of a file counts only while
    /// the file has the same size, modification time, change time where the file system keeps one (on Windows with the
    /// `system` feature), and file number (creation time on Windows); otherwise the file is read. The faces of a
    /// removed file go, and the checks of confined folders ([`Catalog::set_confined_dirs`]) are the same as for a file
    /// that is read. A list that is damaged, too large or from another build of the app is not used: the scan then
    /// reads every file and replaces it. When a list can't be written, the one before it stays.
    ///
    /// On Windows a scan compares a file's change time once. A file rewritten later in that scan with its old size and
    /// modification time keeps the faces of the list until the next launch, which reads it.
    ///
    /// The list has the paths and names of the installed fonts, and paths can hold the user's name. Give a folder of
    /// the app's own data on this computer (the app's data folder in a portable copy). On Unix only the user can read
    /// the file, except on a drive that keeps no permissions; on Windows it has the folder's permissions. A missing
    /// `dir` is made. Apps with their own font folders each need their own `dir`; several copies of one app can share
    /// it. The list is written after a scan that found a change, on the thread that scanned, once lookups no longer
    /// wait for the scan. Nothing is written through a link in the list's place, and no list is written in a folder
    /// whose real path the system can't give, as on some virtual drives on Windows.
    pub fn set_saved_list_dir(&self, dir: Option<PathBuf>) {
        let dir = dir.filter(|_| !cfg!(target_arch = "wasm32")).inspect(|_| {
            saved::build();
        });
        self.write_config().list_dir = dir;
    }

    fn write_config(&self) -> std::sync::RwLockWriteGuard<'_, Config> {
        self.config.write().unwrap_or_else(PoisonError::into_inner)
    }

    fn read_config(&self) -> std::sync::RwLockReadGuard<'_, Config> {
        self.config.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether scans ask the platform's font service ([`Catalog::with_font_service`]).
    pub(crate) fn uses_font_service(&self) -> bool {
        self.read_config().font_service
    }

    /// The environment the catalog was made for.
    pub fn env(&self) -> &FontEnv {
        &self.env
    }

    /// Start the first scan on a background thread, so the first lookup doesn't wait for all of
    /// it. Does nothing once it has started or run. On a target without threads (wasm32) it scans
    /// on this thread instead, so the catalog becomes ready: there are no font folders there, so
    /// that scan finds only the added faces. When a thread could not be started for another
    /// reason, the next call tries again (or the first lookup scans).
    ///
    /// A scan that panics on this thread (no threads) unwinds into the caller instead of ending a
    /// scan thread. The catalog is left as after a failed scan thread: not scanning, the
    /// `notify_scan_failure` waiters run, and the next call or lookup scans again.
    pub fn scan_in_background(self: &Arc<Self>) {
        drop(self.start_background_scan());
    }

    /// [`Catalog::scan_in_background`], returning the thread it started, if it started one.
    pub(crate) fn start_background_scan(self: &Arc<Self>) -> Option<std::thread::JoinHandle<()>> {
        self.start_scan_with(|scan| std::thread::Builder::new().name("font-catalog-scan".into()).spawn(scan))
    }

    /// [`Catalog::start_background_scan`] with `spawn` starting the scan's thread.
    pub(crate) fn start_scan_with(
        self: &Arc<Self>,
        spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<std::thread::JoinHandle<()>>,
    ) -> Option<std::thread::JoinHandle<()>> {
        if self.ready.get().is_some() {
            return None;
        }
        // Counted before the thread starts, so that `stop` also waits for one that has not run yet.
        let work = self.begin_work()?;
        if self.scanning.swap(true, Ordering::AcqRel) {
            return None;
        }
        let me = Arc::clone(self);
        let scan = move || {
            let _work = work;
            me.background_scan();
        };
        match spawn(Box::new(scan)) {
            Ok(thread) => Some(thread),
            // No thread will ever start here, so waiting for one would leave the catalog unready for good.
            Err(error) if error.kind() == std::io::ErrorKind::Unsupported => {
                self.background_scan();
                None
            }
            Err(_) => {
                self.scanning.store(false, Ordering::Release);
                self.drain_on_scan_failure();
                None
            }
        }
    }

    /// For the end of the process: tells the running scans, change checks and watches ([`Catalog::watch`]) of this
    /// catalog to stop, and waits at most `limit` for them to end. Returns whether all have ended. Call it before
    /// `main` returns, once nothing lays out text any more. When a process ends on Windows, the system ends its other
    /// threads where they are, also in the middle of a call of the font service, and then runs the end code of each
    /// library.
    ///
    /// A scan stops between two fonts and keeps nothing it read: the catalog has the faces of the last finished scan and
    /// the added ones, and the saved font list stays as it was. One that has read all its files finishes. A single call
    /// of the font service or of a lister is not interrupted, and neither is [`crate::app::AppFonts::on_change`], which is
    /// what `limit` is for: with `false`, a thread can still be inside one of them when the process ends. From then on
    /// the catalog starts no scan and no watch, a lookup doesn't scan, and the change checks give `false`.
    ///
    /// Don't call it from a lister or from a function that the catalog calls after a change or a scan: it would wait for
    /// its own end until `limit`.
    pub fn stop(&self, limit: Duration) -> bool {
        self.work.stop();
        self.tell_watches(|| Notice::Stop);
        self.work.wait(limit)
    }

    /// Counts work that [`Catalog::stop`] waits for until the result is dropped. `None` once the catalog was stopped.
    pub(crate) fn begin_work(&self) -> Option<Working> {
        self.work.begin()
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.work.is_stopped()
    }

    /// Runs `f` once the initial background scan is ready (immediately if already ready).
    #[doc(hidden)]
    pub fn notify_when_ready(&self, f: impl FnOnce() + Send + 'static) {
        if self.is_ready() {
            f();
            return;
        }
        let mut waiters = lock(&self.on_ready);
        if self.is_ready() {
            drop(waiters);
            f();
            return;
        }
        waiters.push(Box::new(f));
    }

    /// Runs `f` if a running background scan ends without setting readiness (for retry wakeups).
    #[doc(hidden)]
    pub fn notify_scan_failure(&self, f: impl FnOnce() + Send + 'static) {
        if self.is_ready() {
            return;
        }
        let mut waiters = lock(&self.on_scan_failure);
        if self.is_ready() {
            return;
        }
        waiters.push(Box::new(f));
    }

    fn drain_on_ready(&self) {
        if !self.is_ready() {
            return;
        }
        lock(&self.on_scan_failure).clear();
        let waiters = std::mem::take(&mut *lock(&self.on_ready));
        for waiter in waiters {
            waiter();
        }
    }

    fn drain_on_scan_failure(&self) {
        if self.is_ready() {
            return;
        }
        let waiters = std::mem::take(&mut *lock(&self.on_scan_failure));
        for waiter in waiters {
            waiter();
        }
    }

    /// The background thread's scan. A scan that panics leaves the catalog unscanned and not
    /// scanning, so the next [`Catalog::scan_in_background`] or lookup scans again.
    fn background_scan(&self) {
        struct Done<'a>(&'a Catalog);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                if self.0.is_ready() {
                    self.0.drain_on_ready();
                } else {
                    self.0.scanning.store(false, Ordering::Release);
                    self.0.drain_on_scan_failure();
                }
            }
        }
        let _done = Done(self);
        self.ensure();
    }

    fn ensure(&self) {
        if !self.is_ready() {
            let _work = self.begin_work();
            self.scan_first();
        }
    }

    /// Runs the first scan and saves its list, unless it has run. Returns whether this call ran it. The catalog is
    /// ready afterwards, also when the scan was stopped.
    fn scan_first(&self) -> bool {
        let mut finished = None;
        self.ready.get_or_init(|| finished = Some(self.scan_now(false)));
        if finished.is_some() {
            self.drain_on_ready();
        }
        if finished == Some(true) {
            self.save_list();
        }
        finished.is_some()
    }

    /// The files that the last scan couldn't read whole, which the saved font list leaves out.
    #[cfg(all(test, windows, feature = "system"))]
    pub(crate) fn files_not_read_whole(&self) -> HashSet<PathBuf> {
        lock(&self.scan).files.iter().filter(|(_, cached)| cached.unread).map(|(path, _)| path.clone()).collect()
    }

    /// Writes the saved font list when the last scan found other fonts than it has. Called once the scan's fonts are
    /// published, so no lookup waits for the write. A list that can't be written is left out, and the next scan tries
    /// again.
    fn save_list(&self) {
        if self.read_config().list_dir.is_none() {
            return;
        }
        // Held through the write, so the list of a later scan is written later.
        let _writing = lock(&self.list_writes);
        let list = lock(&self.scan).list_to_save();
        if let Some((dir, bytes)) = list
            && saved::write(&dir, &bytes).is_err()
        {
            let mut state = lock(&self.scan);
            state.list.digest = None;
            state.list.unsaved = true;
        }
    }

    /// Whether the first scan has finished: lookups won't wait.
    pub fn is_ready(&self) -> bool {
        self.ready.get().is_some()
    }

    /// Scan again, for fonts installed or removed since; only new and changed files are read.
    /// When it finds a change, families loaded before load again on their next
    /// [`Catalog::load_family`], as one loaded without all its faces always does. Returns the
    /// number of faces cataloged: the faces [`Catalog::faces`] lists, added faces included, each
    /// face once however many files have it ([`Catalog::versions`]).
    pub fn rescan(&self) -> usize {
        let _work = self.begin_work();
        if !self.scan_first() && self.scan_now(true) {
            self.save_list();
        }
        self.snapshot().faces.len()
    }

    /// [`Catalog::rescan`] when [`Catalog::installed_fonts_changed`] says so, for an app to call
    /// when its window is activated. Returns whether it rescanned.
    pub fn rescan_if_changed(&self) -> bool {
        let changed = self.installed_fonts_changed();
        if changed {
            self.rescan();
        }
        changed
    }

    /// Whether fonts were installed, removed or rewritten since the last scan: a folder the scan read (or
    /// the folder of a file the font service named) changed, a missing one appeared, a font file the scan read changed
    /// size or modification time (a font saved again under the same name), the app's
    /// folders changed, or on Windows the registry's font list changed ([`Catalog::with_registry`]). It reads the
    /// folders' and files' metadata, not the files, so it costs far less than a scan. It compares at most 8,192 font
    /// files one by one, those in the app's folders and the font store first. `false` before the first scan.
    ///
    /// It doesn't ask the font service, so it doesn't see a font that a font manager turns on or off without installing
    /// it: [`Catalog::font_services_changed`] does.
    pub fn installed_fonts_changed(&self) -> bool {
        let Some(_work) = self.begin_work().filter(|_| self.is_ready()) else { return false };
        let stamp = lock(&self.stamp);
        let go_on = || !self.is_stopped();
        let registered_others =
            || self.read_config().registry && self.env.os == Os::Windows && stamp.registered != crate::registry::registered_font_files();
        let changed = stamp.app_dirs != self.read_config().app_dirs
            || stamp.dirs.iter().take_while(|_| go_on()).any(|(p, t)| modified(p) != *t)
            || stamp.files.iter().take_while(|_| go_on()).any(|(p, s)| FileStamp::now(p) != Some(*s))
            || go_on() && registered_others();
        changed && go_on()
    }

    /// Whether the font service or a lister ([`Catalog::with_lister`], [`Catalog::with_complete_lister`]) names other
    /// files than at the last scan: a font manager turned a font on or off for the login session, which changes no font
    /// folder. It asks them for their whole lists, which takes tens of milliseconds with a few thousand fonts, so call it
    /// off the interface's thread. Of the font services it asks macOS and Windows; fontconfig's fonts are all in
    /// folders, which [`Catalog::installed_fonts_changed`] compares. It waits for a running scan. `false` before the
    /// first scan.
    pub fn font_services_changed(&self) -> bool {
        let Some(_work) = self.begin_work().filter(|_| self.is_ready()) else { return false };
        // Held so that no scan asks the listers meanwhile: one can keep what it named for the next.
        let _scan = lock(&self.scan);
        let go_on = || !self.is_stopped();
        // The catalog can have been stopped while this waited for a scan.
        if !go_on() {
            return false;
        }
        let (service, listers, complete_listers) = {
            let c = self.read_config();
            (c.font_service, c.listers.clone(), c.complete_listers.clone())
        };
        let loaded = if service { crate::system::loaded_files(&go_on) } else { Vec::new() };
        let listed = Named::by(&listers, &complete_listers, &go_on).sorted();
        let stamp = lock(&self.stamp);
        // A stopped check has no whole list to compare.
        go_on() && (stamp.loaded != loaded || stamp.listed != listed)
    }

    /// Whether a notice of the system's font service can tell something: scans ask the service, a lister or the
    /// registry.
    pub(crate) fn asks_the_system(&self) -> bool {
        let c = self.read_config();
        c.font_service || c.registry || !c.listers.is_empty() || !c.complete_listers.is_empty()
    }

    /// The folders the last scan read, or found missing.
    pub(crate) fn watched_folders(&self) -> WatchedFolders {
        let stamp = lock(&self.stamp);
        WatchedFolders { roots: stamp.roots.clone(), all: stamp.dirs.iter().map(|(dir, _)| dir.clone()).collect() }
    }

    /// The font store's folders among [`Catalog::watched_folders`].
    pub(crate) fn store_folders(&self) -> WatchedFolders {
        let stamp = lock(&self.stamp);
        WatchedFolders { roots: font_store_dir(&self.env).into_iter().collect(), all: stamp.store_dirs.iter().map(|(dir, _)| dir.clone()).collect() }
    }

    /// Tells `inbox` of each scan and of new app folders until the watch is dropped.
    pub(crate) fn add_watch(&self, alive: Weak<()>, inbox: Sender<Notice>) {
        let mut watches = lock(&self.watches);
        watches.retain(|(alive, _)| alive.strong_count() != 0);
        watches.push((alive, inbox));
    }

    pub(crate) fn tell_watches(&self, notice: impl Fn() -> Notice) {
        lock(&self.watches).retain(|(alive, inbox)| alive.strong_count() != 0 && inbox.send(notice()).is_ok());
    }

    #[cfg(test)]
    pub(crate) fn watch_count(&self) -> usize {
        lock(&self.watches).len()
    }

    /// Whether the font store's folders ([`font_store_dir`]) changed since the last scan: the
    /// suite's font store installed or removed a font. It reads only the store's folders, so it
    /// costs far less than [`Catalog::installed_fonts_changed`] and can be polled often.
    /// `false` before the first scan.
    pub fn store_changed(&self) -> bool {
        self.is_ready() && !self.is_stopped() && lock(&self.stamp).store_dirs.iter().any(|(p, t)| modified(p) != *t)
    }

    /// Watch for fonts installed, removed, turned on or turned off, on a background thread: when
    /// [`Catalog::installed_fonts_changed`] or [`Catalog::font_services_changed`], rescan and call `on_change`. Stops
    /// when the returned [`Watch`] is dropped, or at its next look once the catalog is dropped.
    ///
    /// With the `system` feature the thread looks when the system says that something changed:
    ///
    /// - in a font folder, one made later included (on macOS the thread checks for missing folders every `interval`),
    /// - on macOS, in the fonts registered for the login session. macOS tells only a process whose main thread runs its
    ///   run loop, as an app with a window does,
    /// - on Windows, in the registry's font lists, or in the fonts loaded for the session when the program that loads
    ///   one broadcasts `WM_FONTCHANGE`.
    ///
    /// It also looks without a notice, for changes the system doesn't tell of, as on a network drive: every 30 seconds,
    /// or every `interval` when that is longer. While a font folder can't be watched, on systems with kqueue and without
    /// the `system` feature it looks at the folders every `interval`.
    pub fn watch(self: &Arc<Self>, interval: Duration, on_change: impl Fn(&Catalog) + Send + 'static) -> Watch {
        watch::start(self, interval, on_change)
    }

    /// The catalog's identity: unique among the catalogs of the process, fixed at construction. Clones of the `Arc`
    /// share it. A holder of derived data keys it by the id and the [`generation`](Catalog::generation), which counts
    /// changes of this catalog only.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Counts the catalog's changes: each scan, and each face added or removed. After the first scan, it first reads
    /// the static fonts added since ([`Catalog::add_static`]), so a change check sees them.
    pub fn generation(&self) -> u64 {
        if self.is_ready() {
            self.publish_pending();
        }
        self.generation.load(Ordering::Acquire)
    }

    /// Number of completed scans, including scans that found no index changes. A caller
    /// caching a failed file read can retry after a rescan even if the revision is unchanged.
    pub fn completed_scans(&self) -> u64 {
        self.scans.load(Ordering::Acquire)
    }

    /// What changed since `generation` (a value of [`Catalog::generation`]): the families added,
    /// removed and changed, so an app re-resolves only the names those affect and lays out only
    /// the documents that use them. Take the generation before resolving a document's fonts, so a
    /// change during that shows in the next call. `full` when the history no longer reaches back
    /// that far (it keeps the last 64 changes of the family set, and the first scan of a large
    /// system clears it): re-resolve everything then.
    pub fn changes_since(&self, generation: u64) -> Changes {
        if self.is_ready() {
            self.publish_pending();
        }
        let history = lock(&self.history);
        let now = self.generation.load(Ordering::Acquire);
        if generation >= now {
            return Changes { generation: now, ..Changes::default() };
        }
        if generation < history.floor {
            return Changes { generation: now, full: true, ..Changes::default() };
        }
        // Each family's state before the first change and after the last, with its latest name.
        let mut net: HashMap<&str, (bool, bool, &str)> = HashMap::new();
        for (key, name, change) in history.changes.iter().filter(|(g, _)| *g > generation).flat_map(|(_, c)| c) {
            let entry = net.entry(key.as_str()).or_insert((*change != Change::Added, false, name.as_str()));
            entry.1 = *change != Change::Removed;
            entry.2 = name.as_str();
        }
        let mut changes = Changes { generation: now, ..Changes::default() };
        for (before, after, name) in net.into_values() {
            match (before, after) {
                (false, true) => changes.added.push(name.to_owned()),
                (true, false) => changes.removed.push(name.to_owned()),
                (true, true) => changes.changed.push(name.to_owned()),
                (false, false) => {}
            }
        }
        for list in [&mut changes.added, &mut changes.removed, &mut changes.changed] {
            list.sort_by_cached_key(|f| (f.to_lowercase(), f.clone()));
        }
        changes
    }

    fn snapshot(&self) -> Arc<Index> {
        self.ensure();
        self.publish_pending();
        Arc::clone(&self.index.read().unwrap_or_else(PoisonError::into_inner))
    }

    /// Read and publish the static fonts added since the last scan ([`Catalog::add_static`]), if any.
    fn publish_pending(&self) {
        if self.pending.load(Ordering::Acquire) {
            let mut added = lock(&self.added);
            if self.read_pending(&mut added) {
                let scanned = self.scanned();
                self.publish(Index::build(&added.faces, &scanned));
            }
            self.pending.store(false, Ordering::Release);
        }
    }

    /// Read the faces of the static blobs not read yet ([`Catalog::add_static`]) into the added faces. Returns
    /// whether any face was added. The caller clears [`Catalog::pending`] once it has published them, so a lookup that
    /// sees the flag waits for them.
    fn read_pending(&self, added: &mut Added) -> bool {
        let before = added.faces.len();
        for (blob, source) in std::mem::take(&mut added.pending) {
            let Some(Blob::Static(font, _)) = added.blobs.get(&blob) else { continue };
            let mut faces = scan::data_faces(font.listed(), u32::MAX, None, source);
            if faces.is_empty() {
                added.blobs.remove(&blob);
                continue;
            }
            for f in &mut faces {
                f.info.blob = Some(blob);
            }
            added.static_faces += faces.len();
            added.faces.extend(faces);
        }
        added.faces.len() > before
    }

    fn publish(&self, index: Index) {
        let mut history = lock(&self.history);
        let new = Arc::new(index);
        let old = std::mem::replace(&mut *self.index.write().unwrap_or_else(PoisonError::into_inner), Arc::clone(&new));
        lock(&self.loaded).clear();
        let generation = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        history.record(generation, &old, &new);
    }

    /// Every face the last scan found, in path order, with the faces [`Catalog::faces`] drops as
    /// duplicates of another of the same family, style and PostScript name. Faces added from
    /// files or bytes aren't in it. For telling apart copies of one font in different places.
    pub fn scanned_faces(&self) -> Vec<FaceInfo> {
        self.ensure();
        self.scanned().iter().map(|f| f.info.clone()).collect()
    }

    /// The family names, sorted ignoring case. Private system families are among them ([`is_private_family`]): a
    /// document may name one, while font lists leave them out.
    pub fn families(&self) -> Arc<[String]> {
        Arc::clone(&self.snapshot().families)
    }

    /// The families font lists show, sorted ignoring case: [`Catalog::families`] without private families
    /// ([`is_private_family`]) and without families whose every face is hidden ([`FaceInfo::is_hidden`]). Lookups
    /// still find the families left out.
    pub fn listed_families(&self) -> Arc<[String]> {
        Arc::clone(&self.snapshot().listed)
    }

    /// Every face, added faces first.
    pub fn faces(&self) -> Arc<[FaceInfo]> {
        Arc::clone(&self.snapshot().infos)
    }

    /// Every cataloged face from one snapshot, including versions omitted from [`Catalog::faces`].
    /// The listed faces come first in their usual order, followed by their other versions.
    pub fn faces_with_versions(&self) -> Vec<FaceInfo> {
        let index = self.snapshot();
        let others = (0..index.infos.len()).filter_map(|i| index.versions.get(&i)).flatten();
        index.infos.iter().chain(others).cloned().collect()
    }

    /// The family `name` names: its own name ignoring ASCII case, or any other of its names
    /// (another language, a legacy name) ignoring case and everything but letters and digits.
    pub fn family(&self, name: &str) -> Option<String> {
        let index = self.snapshot();
        let i = *index.family_of(name)?.first()?;
        index.face(i).map(|f| f.info.family.clone())
    }

    /// The faces of the family `name` names ([`Catalog::family`]).
    pub fn styles(&self, family: &str) -> Vec<FaceInfo> {
        let index = self.snapshot();
        index.family_of(family).unwrap_or_default().iter().filter_map(|i| index.face(*i)).map(|f| f.info.clone()).collect()
    }

    /// Every cataloged version of `face`: the faces with its family, style, PostScript name and
    /// variations, from every file that has it. The one the catalog lists ([`Catalog::faces`])
    /// comes first, then the others: added faces, then installed files by path. Empty when `face`
    /// is no longer cataloged.
    pub fn versions(&self, face: &FaceInfo) -> Vec<FaceInfo> {
        let index = self.snapshot();
        let same = |f: &FaceInfo| {
            f.path == face.path && f.blob == face.blob && f.index == face.index && f.style == face.style && f.variations == face.variations
        };
        for i in index.by_family.get(&face.family.to_ascii_lowercase()).map(Vec::as_slice).unwrap_or_default() {
            let Some(listed) = index.face(*i) else { continue };
            let others = index.versions.get(i).into_iter().flatten();
            if same(&listed.info) || others.clone().any(same) {
                return std::iter::once(&listed.info).chain(others).cloned().collect();
            }
        }
        Vec::new()
    }

    /// The face for `name` in `style`, and how it matched. `name` is a family name (any of its
    /// names, as [`Catalog::family`]), a legacy family name (`Roboto Light`, matched with its
    /// legacy style), a full name or a PostScript name (which name one face; `style` is then
    /// ignored). Within the family, `style` matches by name; otherwise the nearest weight wins,
    /// italic differing counting as 1000, then the nearest width. An empty style is `Regular`.
    /// `None` when nothing has that name.
    pub fn resolve(&self, name: &str, style: &str) -> Option<(FaceInfo, Match)> {
        let index = self.snapshot();
        let (i, matched) = index.resolve(name, style)?;
        Some((index.face(i)?.info.clone(), matched))
    }

    /// The face with this PostScript name (a named instance's too), ignoring case and everything
    /// but letters and digits.
    pub fn by_postscript_name(&self, name: &str) -> Option<FaceInfo> {
        let index = self.snapshot();
        let i = *index.postscript.get(&norm(name))?;
        index.face(i).map(|f| f.info.clone())
    }

    /// The data of `face`, read from its file (shared with other faces of the file still loaded). A face added with
    /// [`Catalog::add_static`] gets a copy of its static bytes, shared while it is held; [`Catalog::face_data`] uses
    /// them without copying.
    pub fn load(&self, face: &FaceInfo) -> Result<FontData, FontFileError> {
        self.load_within(face, u64::MAX)
    }

    /// Like [`Catalog::load`], with a byte limit on the actual file, resource fork or shared bytes.
    /// Reads at most one byte past `max` of a file even if it has grown or been replaced since the scan.
    /// `u64::MAX` is [`Catalog::load`]: a resource fork past its 256 MiB read cap gives the fonts of that prefix.
    /// With any other `max`, a Mac suitcase font's resource fork of more than `max` bytes, or of more than 256 MiB, is
    /// refused before it is read. Only the list of the fork's fonts and the face's own font are read, and a fork that
    /// changes meanwhile is an error.
    ///
    /// # Errors
    ///
    /// [`Catalog::load`]'s, and [`FontFileError::TooLarge`] when the face's bytes are more than `max`.
    pub fn load_within(&self, face: &FaceInfo, max: u64) -> Result<FontData, FontFileError> {
        if let Some(blob) = face.blob {
            return Ok(FontData { bytes: within(self.blob_bytes(blob)?, max)?, index: face.index });
        }
        let path = face.path.as_deref().ok_or(FontFileError::Gone)?;
        if crate::suitcase::check_suitcase(path)? {
            let mut fonts = crate::suitcase::fonts_at(path, face.confinement(), max, &HashSet::from([face.index]))?;
            return Ok(FontData { bytes: fonts.remove(&face.index).ok_or(FontFileError::NotAFont)?, index: 0 });
        }
        self.load_from_file(path, face, max)
    }

    /// The bytes of the font added as `blob`; a static font's are a copy, shared while it is held.
    fn blob_bytes(&self, blob: u64) -> Result<Arc<[u8]>, FontFileError> {
        let font = match lock(&self.added).blobs.get(&blob).ok_or(FontFileError::Gone)? {
            Blob::Shared(bytes) => return Ok(Arc::clone(bytes)),
            Blob::Static(font, copy) => match copy.as_ref().and_then(Weak::upgrade) {
                Some(held) => return Ok(held),
                None => font.clone(),
            },
        };
        let file = font.file()?;
        let mut added = lock(&self.added);
        // Another thread may have made the copy meanwhile, or removed the font.
        let Some(Blob::Static(_, copy)) = added.blobs.get_mut(&blob) else { return Err(FontFileError::Gone) };
        Ok(copy.as_ref().and_then(Weak::upgrade).unwrap_or_else(|| {
            let held: Arc<[u8]> = Arc::from(file);
            *copy = Some(Arc::downgrade(&held));
            held
        }))
    }

    /// [`Catalog::load_within`] of `face`, whose file at `path` isn't a suitcase.
    fn load_from_file(&self, path: &Path, face: &FaceInfo, max: u64) -> Result<FontData, FontFileError> {
        Ok(FontData { bytes: within(self.file_bytes(path, face, max.min(MAX_LOAD))?, max)?, index: face.index })
    }

    /// [`Catalog::load_within`] of each of `faces`, in their order. The resource fork of a Mac suitcase font is opened and
    /// read once for all its faces in `faces`, where loading them one by one opens it and reads its list of fonts for
    /// each, and named instances of one of its fonts share their bytes. When that one read fails, each of those faces
    /// gets its error.
    /// `max` is the limit for each file, not for all of them together.
    pub fn load_faces_within(&self, faces: &[FaceInfo], max: u64) -> Vec<Result<FontData, FontFileError>> {
        fn file_of(face: &FaceInfo) -> Option<(&Path, Option<&Confinement>)> {
            Some((face.path.as_deref().filter(|_| face.blob.is_none())?, face.confinement()))
        }
        let mut asked: HashMap<_, HashSet<u32>> = HashMap::new();
        for face in faces {
            if let Some(file) = file_of(face) {
                asked.entry(file).or_default().insert(face.index);
            }
        }
        // Each file's fonts when it is a suitcase, else `None`.
        let mut suitcases = HashMap::new();
        let read = |path: &Path, confinement: Option<&Confinement>, indexes: &HashSet<u32>| {
            if !crate::suitcase::check_suitcase(path)? {
                return Ok(None);
            }
            crate::suitcase::fonts_at(path, confinement, max, indexes).map(Some)
        };
        faces
            .iter()
            .map(|face| {
                let Some((file, indexes)) = file_of(face).and_then(|file| Some((file, asked.get(&file)?))) else {
                    return self.load_within(face, max);
                };
                match suitcases.entry(file).or_insert_with(|| read(file.0, file.1, indexes)) {
                    Ok(Some(fonts)) => {
                        let bytes = Arc::clone(fonts.get(&face.index).ok_or(FontFileError::NotAFont)?);
                        Ok(FontData { bytes, index: 0 })
                    }
                    Ok(None) => self.load_from_file(file.0, face, max),
                    Err(error) => Err(error.again()),
                }
            })
            .collect()
    }

    /// `face` as a single font in bytes of its own, for a caller that keeps only a part of it (a subset). For a face of
    /// a font file, only the face's table directory and tables are read, rebuilt as a font of their own at index 0, so
    /// a face of a collection hundreds of megabytes large costs the size of its own tables, at most the 512 MiB
    /// [`Catalog::load`] reads. The file is opened without waiting for a writer (a path that names a FIFO is not a font), and one that
    /// changes while it is read is an error. A suitcase font's face and a face added as bytes are [`Catalog::load`]'s.
    pub fn load_single(&self, face: &FaceInfo) -> Result<FontData, FontFileError> {
        let Some(path) = face.path.as_deref().filter(|_| face.blob.is_none()) else { return self.load(face) };
        if crate::suitcase::check_suitcase(path)? {
            return self.load(face);
        }
        Ok(FontData { bytes: single_face_of(&open_font(path, face.confinement())?, face.index, MAX_LOAD)?.into(), index: 0 })
    }

    /// [`Catalog::load`] as [`FaceData`]: a face added with [`Catalog::add_static`] or
    /// [`Catalog::add_unpacked_later`] uses its static bytes, without a copy.
    pub fn face_data(&self, face: &FaceInfo) -> Result<FaceData, FontFileError> {
        let font = face.blob.and_then(|blob| match lock(&self.added).blobs.get(&blob)? {
            Blob::Static(font, _) => Some(font.clone()),
            Blob::Shared(_) => None,
        });
        match font {
            Some(font) => Ok(FaceData::from_static(font.file()?, face.index)),
            None => self.load(face).map(FaceData::from),
        }
    }

    fn file_bytes(&self, path: &Path, face: &FaceInfo, max: u64) -> Result<Arc<[u8]>, FontFileError> {
        let slot = {
            let mut files = lock(&self.files);
            // A slot another thread holds (it reads the file) stays; the others go once their bytes are dropped.
            files.retain(|_, slot| {
                Arc::strong_count(slot) > 1 || slot.try_lock().ok().is_none_or(|held| held.as_ref().is_some_and(|(w, _)| w.strong_count() > 0))
            });
            Arc::clone(files.entry((path.to_path_buf(), face.confinement().cloned())).or_default())
        };
        let mut held = lock(&slot);
        // Bytes read before the file was saved again are not shared: the file is read again. When the file can't be
        // inspected or read now (removed, or a FIFO), the bytes still held are used if the face was indexed from them.
        let indexed_bytes = || {
            let (bytes, stamp) = held.as_ref()?;
            let bytes = bytes.upgrade()?;
            let index = self.index.read().unwrap_or_else(PoisonError::into_inner);
            (index.file_stamp(face) == Some(stamp.hash())).then_some(bytes)
        };
        // A face found in a confined folder has its file opened and checked first, also when its bytes are still held.
        let inspected = match face.confinement() {
            Some(confinement) => open_font(path, Some(confinement)).and_then(|file| {
                let stamp = FileStamp::of(&file.metadata()?);
                Ok((Some(file), stamp))
            }),
            None => std::fs::metadata(path)
                .map_err(FontFileError::Io)
                .and_then(|meta| meta.is_file().then(|| (None, FileStamp::of(&meta))).ok_or(FontFileError::NotAFont)),
        };
        let (opened, stamp) = match inspected {
            Ok(inspected) => inspected,
            Err(error) => return indexed_bytes().ok_or(error),
        };
        if let Some(bytes) = held.as_ref().filter(|(_, s)| *s == stamp).and_then(|(w, _)| w.upgrade()) {
            return Ok(bytes);
        }
        let size = stamp.len;
        if size > max {
            return Err(FontFileError::TooLarge { size, max });
        }
        let read = match opened {
            Some(file) => read_opened(&file, max, stamp),
            None => read_capped(path, max, stamp),
        };
        let bytes: Arc<[u8]> = match read {
            Ok(bytes) => bytes.into(),
            Err(error @ (FontFileError::Io(_) | FontFileError::NotAFont)) => return indexed_bytes().ok_or(error),
            Err(error) => return Err(error),
        };
        *held = Some((Arc::downgrade(&bytes), stamp));
        Ok(bytes)
    }

    /// Every face of the family `family` names ([`Catalog::family`]) with its data. The first
    /// call reads the family's files; calls for the same family on other threads wait for it and
    /// share the result, while other families load at the same time. Faces whose files can't be
    /// read are left out. The next call reads the files again after a rescan that found a change, and
    /// after any rescan when a face was left out.
    pub fn load_family(&self, family: &str) -> Arc<[LoadedFace]> {
        let Some(name) = self.family(family) else { return Arc::from([]) };
        let key = name.to_ascii_lowercase();
        let scans = || self.scans.load(Ordering::Acquire);
        let load = || {
            let began = scans();
            let infos = self.styles(&name);
            let all = infos.len();
            let data = self.load_faces_within(&infos, u64::MAX);
            let faces: Arc<[LoadedFace]> =
                infos.into_iter().zip(data).filter_map(|(info, data)| Some(LoadedFace { data: data.ok()?, info })).collect();
            LoadedFamily { incomplete_at: (faces.len() < all).then_some(began), faces }
        };
        let asked = scans();
        loop {
            let cell = Arc::clone(lock(&self.loaded).entry(key.clone()).or_default());
            let family = cell.get_or_init(load);
            if family.incomplete_at.is_none_or(|began| began >= asked) {
                return Arc::clone(&family.faces);
            }
            // A load that began before the last rescan left a face out, so the family loads once more.
            let mut loaded = lock(&self.loaded);
            if loaded.get(&key).is_some_and(|held| Arc::ptr_eq(held, &cell)) {
                loaded.remove(&key);
            }
        }
    }

    /// Add the faces of a font file's `bytes` (a font or a collection) for this session, as
    /// `source`. Returns the faces added. Doesn't wait for or start the first scan: the installed
    /// faces join them when a lookup scans.
    pub fn add_bytes(&self, bytes: Vec<u8>, source: Source, limits: &Limits) -> Result<Vec<FaceInfo>, FontFileError> {
        self.add_bytes_impl(bytes, source, limits, false)
    }

    /// Like [`Catalog::add_bytes`], also include faces with color bitmap strikes (`sbix` or
    /// `CBDT`/`CBLC`). Apps that render color bitmap glyphs may opt in for session fonts. Glyph
    /// rendering remains the caller's responsibility.
    pub fn add_bytes_with_color_bitmaps(&self, bytes: Vec<u8>, source: Source, limits: &Limits) -> Result<Vec<FaceInfo>, FontFileError> {
        self.add_bytes_impl(bytes, source, limits, true)
    }

    fn add_bytes_impl(&self, bytes: Vec<u8>, source: Source, limits: &Limits, color_bitmaps: bool) -> Result<Vec<FaceInfo>, FontFileError> {
        let size = bytes.len() as u64;
        if size > limits.max_file_bytes {
            return Err(FontFileError::TooLarge { size, max: limits.max_file_bytes });
        }
        let mut faces = scan::data_faces_with_color_bitmaps(&bytes, limits.max_faces_per_file, None, source, color_bitmaps);
        if faces.is_empty() {
            return Err(FontFileError::NotAFont);
        }
        let mut added = lock(&self.added);
        if added.faces.len() - added.static_faces + faces.len() > limits.max_added_faces {
            return Err(FontFileError::TooManyFaces { max: limits.max_added_faces });
        }
        let blob = added.next_blob;
        added.next_blob += 1;
        added.blobs.insert(blob, Blob::Shared(bytes.into()));
        for f in &mut faces {
            f.info.blob = Some(blob);
        }
        Ok(self.push_added(added, faces))
    }

    /// Add the faces of a font file the app carries in its binary (a font or a collection) for this session, as
    /// `source`, without copying its bytes. The faces are not read here. The catalog reads pending faces on the next of
    /// these calls: a lookup that searches the faces, [`Catalog::faces`] or [`Catalog::families`], a scan (including
    /// one already running, and the first scan on its own thread when [`Catalog::scan_in_background`] started it), a
    /// [`Catalog::rescan`], a successful [`Catalog::add_bytes`] or [`Catalog::add_file`] call, and
    /// [`Catalog::generation`] or [`Catalog::changes_since`] once the first scan has finished. Until one of
    /// these happens, the faces stay unread. Faces added later with [`Catalog::add_bytes`] or [`Catalog::add_file`] come
    /// after these. Returns
    /// [`FontFileError::NotAFont`] when `bytes` is neither a font nor a collection; [`Limits`] do not apply.
    pub fn add_static(&self, bytes: &'static [u8], source: Source) -> Result<(), FontFileError> {
        self.add_static_font(StaticFont::File(bytes), source)
    }

    /// [`Catalog::add_static`] for a font the app stores compressed: its faces are listed from `metadata`, and `file`
    /// gives the whole font file when a face is loaded ([`Catalog::load`], [`Catalog::face_data`] and the others).
    /// `metadata` is a font file whose table directory names every table of the font and which has at least its
    /// `name`, `OS/2` and `fvar` tables, such as craft-fonts-build's `PackedFont::metadata`. `file` runs on the
    /// thread that loads the face, for every [`Catalog::face_data`] and for every [`Catalog::load`] that finds no copy
    /// of the file still held, and it can run on several threads at once, so it should keep what it unpacks. When it
    /// gives `None`, the load is [`FontFileError::NotAFont`].
    pub fn add_unpacked_later(
        &self,
        metadata: &'static [u8],
        file: impl Fn() -> Option<&'static [u8]> + Send + Sync + 'static,
        source: Source,
    ) -> Result<(), FontFileError> {
        self.add_static_font(StaticFont::Later(metadata, Arc::new(file)), source)
    }

    fn add_static_font(&self, font: StaticFont, source: Source) -> Result<(), FontFileError> {
        if scan::face_count(font.listed()) == 0 {
            return Err(FontFileError::NotAFont);
        }
        let mut added = lock(&self.added);
        let blob = added.next_blob;
        added.next_blob += 1;
        added.blobs.insert(blob, Blob::Static(font, None));
        added.pending.push((blob, source));
        self.pending.store(true, Ordering::Release);
        Ok(())
    }

    /// Add the faces of the font file at `path` for this session, as `source`, read in place.
    /// Returns the faces added. Like [`Catalog::add_bytes`], it doesn't scan. A file that can't be opened, or that the
    /// system fails to read a needed part of, is [`FontFileError::Io`], and none of its faces are added.
    pub fn add_file(&self, path: &Path, source: Source, limits: &Limits) -> Result<Vec<FaceInfo>, FontFileError> {
        // Stamped before it is read: a file saved again meanwhile changes its stamp after this, so a scan reads it again.
        let meta = std::fs::metadata(path)?;
        // A FIFO or a device isn't a font, and opening a FIFO waits for a writer.
        if !meta.is_file() {
            return Err(FontFileError::NotAFont);
        }
        let stamp = FileStamp::of(&meta);
        let size = stamp.len;
        if size > limits.max_file_bytes {
            return Err(FontFileError::TooLarge { size, max: limits.max_file_bytes });
        }
        let mut faces = scan::file_faces(path, limits.max_file_bytes, source)?;
        // The file can grow between the check above and the read.
        if let Some(size) = read_size(&faces).filter(|s| *s > limits.max_file_bytes) {
            return Err(FontFileError::TooLarge { size, max: limits.max_file_bytes });
        }
        keep_fonts(&mut faces, limits.max_faces_per_file as usize);
        if faces.is_empty() {
            return Err(FontFileError::NotAFont);
        }
        stamp.record_parse(path, &mut faces);
        let mut added = lock(&self.added);
        if added.faces.len() - added.static_faces + faces.len() > limits.max_added_faces {
            return Err(FontFileError::TooManyFaces { max: limits.max_added_faces });
        }
        let fonts = faces.iter().map(|f| f.info.index).collect::<HashSet<_>>().len();
        let n = faces.len();
        let file =
            AddedFile { fonts, max_file_bytes: limits.max_file_bytes, max_added_faces: limits.max_added_faces, left_out: false, copies: vec![n] };
        // The same file added again keeps the larger of the limits it was added with.
        added
            .files
            .entry((path.to_path_buf(), source))
            .and_modify(|f| {
                f.copies.push(n);
                f.fonts = f.fonts.max(file.fonts);
                f.max_file_bytes = f.max_file_bytes.max(file.max_file_bytes);
                f.max_added_faces = f.max_added_faces.max(file.max_added_faces);
            })
            .or_insert(file);
        Ok(self.push_added(added, faces))
    }

    fn push_added(&self, mut added: MutexGuard<'_, Added>, faces: Vec<Face>) -> Vec<FaceInfo> {
        let infos = faces.iter().map(|f| f.info.clone()).collect();
        // Faces added before these come before them.
        self.read_pending(&mut added);
        added.faces.extend(faces);
        let scanned = self.scanned();
        self.publish(Index::build(&added.faces, &scanned));
        self.pending.store(false, Ordering::Release);
        infos
    }

    /// Remove every added face of `source` (a closed document's fonts). Returns how many. Static fonts of `source`
    /// whose faces were not read yet ([`Catalog::add_static`]) are removed too, and not counted.
    pub fn remove_added(&self, source: Source) -> usize {
        let mut added = lock(&self.added);
        let before = added.faces.len();
        added.faces.retain(|f| f.info.source != source);
        added.files.retain(|(_, s), _| *s != source);
        added.static_faces =
            added.faces.iter().filter(|f| f.info.blob.is_some_and(|b| matches!(added.blobs.get(&b), Some(Blob::Static(..))))).count();
        added.pending.retain(|(_, s)| *s != source);
        if added.pending.is_empty() {
            self.pending.store(false, Ordering::Release);
        }
        let blobs: HashSet<u64> = added.faces.iter().filter_map(|f| f.info.blob).chain(added.pending.iter().map(|(b, _)| *b)).collect();
        added.blobs.retain(|b, _| blobs.contains(b));
        let removed = before - added.faces.len();
        if removed > 0 {
            let scanned = self.scanned();
            self.publish(Index::build(&added.faces, &scanned));
        }
        removed
    }

    /// The faces the last scan found.
    fn scanned(&self) -> Arc<[Face]> {
        Arc::clone(&lock(&self.scanned))
    }

    /// Returns whether the scan finished. One that [`Catalog::stop`] stopped changes nothing that lookups and the saved
    /// font list use.
    fn scan_now(&self, refresh: bool) -> bool {
        let go_on = || !self.is_stopped();
        let mut state = lock(&self.scan);
        if !go_on() {
            return false;
        }
        let (app_dirs, held_app_dirs, confinement, listers, complete_listers, service, registry) = {
            let c = self.read_config();
            (
                c.app_dirs.clone(),
                c.held_app_dirs.clone(),
                c.confinement.clone(),
                c.listers.clone(),
                c.complete_listers.clone(),
                c.font_service,
                c.registry,
            )
        };
        let ignore_case = self.env.os == Os::Windows;
        let mut roots: Vec<(PathBuf, Source)> = font_dirs(&self.env).into_iter().map(|d| (d, Source::System)).collect();
        roots.extend(font_store_dir(&self.env).map(|d| (d, Source::Store)));
        roots.extend(app_dirs.iter().map(|d| (d.clone(), Source::App)));

        let mut named: Vec<PathBuf> = Vec::new();
        let mut registered = Vec::new();
        let mut loaded = Vec::new();
        if service {
            let listed = crate::system::list_fonts(refresh, &go_on);
            named.extend(listed.files);
            loaded = listed.loaded;
        }
        if registry && self.env.os == Os::Windows {
            registered = crate::registry::registered_font_files();
            named.extend(registered.iter().cloned());
        }
        let by_listers = Named::by(&listers, &complete_listers, &go_on);
        let hide_unnamed = by_listers.complete;
        named.extend(by_listers.files.iter().cloned());

        let store = roots.iter().find(|(_, source)| *source == Source::Store).map(|(dir, _)| dir.clone());
        let mut walk = Walk::new(ignore_case, store);
        walk.work = Arc::clone(&self.work);
        walk.confinement = confinement;
        // By path as well as by source: an app folder inside a system folder walked first has its files found as system
        // files.
        walk.first = roots.iter().filter(|(_, source)| *source != Source::System).map(|(dir, _)| walk.key(dir)).collect();
        let mut store_confined = false;
        for (root, source) in &roots {
            let held = *source == Source::App && held_app_dirs.contains(root);
            let in_store = *source == Source::Store;
            let confined = walk.dir(root, *source, 0, Found { named: false, held, in_store });
            store_confined |= in_store && confined;
        }
        #[cfg(test)]
        crate::confined::walked();
        // After the store's folders were stamped: writing the manifest later changes the store's folder. A store that was
        // confined during the walk stays so here: its path can lead elsewhere since.
        let listed = font_store_dir(&self.env).and_then(|dir| {
            let confinement = walk.confinement.as_ref().filter(|confinement| store_confined || confinement.holds_dir(&dir));
            store_manifest_files(&dir, confinement)
        });
        let mut parents = HashSet::new();
        for file in named {
            if !go_on() {
                return false;
            }
            if file.is_dir() {
                let key = walk.key(&file);
                walk.named_roots.push(key);
                walk.dir(&file, Source::System, 0, Found { named: true, ..Found::default() });
                continue;
            }
            if let Some(parent) = file.parent()
                && parents.insert(parent.to_path_buf())
            {
                walk.dirs.push((parent.to_path_buf(), modified(parent)));
            }
            walk.file(file, Source::System, true, Found { named: true, ..Found::default() });
        }

        let mut files = HashMap::new();
        let mut read = false;
        // A cached file whose faces became hidden or listed, by the platform or the store's manifest, or that is now found
        // as another source's.
        let mut relisted = false;
        // A file that an earlier scan couldn't read whole and this one did, which the saved font list can take now.
        let mut mended = false;
        // The font files to compare one by one, the app's folders and the font store first.
        let mut stamped: Vec<(bool, PathBuf, FileStamp)> = Vec::new();
        let walked = std::mem::take(&mut walk.files);
        let listed = listed.map(|files| walk.store_file_keys(&files, &walked));
        let list_dir = self.read_config().list_dir.clone();
        if let Some(dir) = &list_dir {
            // Faces from the list are new to the index, as ones read from the file are.
            read = state.recall(dir, &walk, &walked);
            walk.keeps_list = true;
        }
        let mut looks = in_parallel(&walked, |file| go_on().then(|| walk.look_at(file, state.files.get(&file.path), hide_unnamed)).flatten());
        // Looked at again, now that no other thread has files open: a file that couldn't be opened (the process may have
        // been out of file handles).
        for (file, look) in walked.iter().zip(&mut looks) {
            if let Some(look) = look.as_mut().filter(|look| go_on() && matches!(look.found, Faces::Failed { .. })) {
                match walk.look_at(file, state.files.get(&file.path), hide_unnamed) {
                    Some(again) => *look = again,
                    None => look.found = Faces::None,
                }
            }
        }
        // A stopped walk or look leaves files out. From here on the scan finishes, also when it is told to stop: a file
        // that the loop below leaves out would count as removed.
        if !go_on() {
            return false;
        }
        for (file, look) in walked.into_iter().zip(looks) {
            let Some(mut look) = look else { continue };
            let mut cached = state.files.remove(&file.path);
            // Looked at again: a path the walk found twice, by two keys (a link moved meanwhile). The first entry took what
            // the last scan remembers, and the later one must be read after it.
            let twice = files.contains_key(&file.path) || cached.is_none() && matches!(look.found, Faces::Unchanged);
            if twice {
                match walk.look_at(&file, cached.as_ref(), hide_unnamed) {
                    Some(again) => look = again,
                    None => look.found = Faces::None,
                }
            }
            let Look { stamp, hidden, mut found } = look;
            let WalkedFile { path, key, source, first, confined } = file;
            let confinement = walk.confinement.as_ref().filter(|_| confined);
            let unlisted = source == Source::Store && listed.as_ref().is_some_and(|keys| !keys.contains(&key));
            let unread = matches!(found, Faces::Failed { refused: false } | Faces::Read { whole: false, .. });
            // Not when the file changed while it was read: its faces can be another version's. Faces say so themselves; a
            // read that gave none is checked here.
            let verified = match &found {
                Faces::Read { faces, .. } => {
                    faces.first().map_or_else(|| FileStamp::now(&path) == Some(stamp), |face| face.info.indexed_stamp.for_fallback().is_some())
                }
                _ => true,
            };
            // After an earlier failed read of the same file, only faces that differ from the ones it gave are news, so a
            // file with a part that can't be read doesn't change the index at every rescan.
            let mut earlier = None;
            if verified && let Some(c) = cached.as_mut().filter(|c| c.unread && c.is_of(stamp, confinement)) {
                if matches!(found, Faces::Read { .. }) {
                    earlier = Some(c.faces.clone());
                }
                if unread && let Faces::Read { faces, .. } = std::mem::replace(&mut found, Faces::Unchanged) {
                    add_missing_faces(&mut c.faces, faces);
                }
            }
            mended |= !unread && earlier.is_some();
            let mut faces = match (found, cached) {
                (Faces::Unchanged, Some(c)) => {
                    relisted |= c.faces.iter().any(|f| (f.info.source, f.info.hidden, f.unlisted) != (source, hidden, unlisted));
                    c.faces
                }
                (Faces::Read { faces, from, .. }, _) => {
                    read |= earlier.is_none();
                    if let Some(noted) = state.list.reads.get_mut(&path) {
                        noted.settled &= from == Some(noted.identity);
                    }
                    faces
                }
                (Faces::Failed { refused: false }, cached) => {
                    read |= cached.is_none_or(|c| !c.unread || !c.faces.is_empty());
                    vec![]
                }
                // Not a font, or outside the confined folders: a change only when the last scan had it.
                (_, cached) => {
                    read |= cached.is_some();
                    continue;
                }
            };
            for f in &mut faces {
                f.info.source = source;
                f.info.hidden = hidden;
                f.info.found_in = FoundIn(confinement.cloned());
                f.unlisted = unlisted;
            }
            read |= earlier.is_some_and(|earlier| !are_same_faces(&earlier, &faces));
            let (len, mtime) = (stamp.len, stamp.modified);
            // Also a file with no faces: one read while it was being written is read again once it changes.
            stamped.push((source == Source::System && !first, path.clone(), stamp));
            // What was read of a file that changed meanwhile says nothing of the one with `stamp`, which can come back.
            files.insert(path, Cached { len, modified: mtime, faces, unread: unread || !verified, recalled: None });
        }
        stamped.sort_by_key(|(later, ..)| *later);
        let stamped_files: Vec<(PathBuf, FileStamp)> = stamped.into_iter().take(MAX_STAMPED_FILES).map(|(_, p, s)| (p, s)).collect();
        // A rescan that read nothing new, lost no file and relisted none keeps the index and its generation, so the
        // caches keyed on the generation (the picker's family infos and samples) stay.
        let unchanged = !read && !relisted && state.files.is_empty() && self.generation.load(Ordering::Acquire) > 0;
        if !unchanged {
            let mut by_path: Vec<(&PathBuf, &Cached)> = files.iter().collect();
            by_path.sort_by(|a, b| a.0.cmp(b.0));
            // Only the next scan needs what a partial read gave, so the faces that the catalog lists don't keep it.
            let listed = |face: &Face| Face { partly_read: None, ..face.clone() };
            *lock(&self.scanned) = by_path.into_iter().flat_map(|(_, c)| c.faces.iter().map(listed)).collect();
        }
        state.files = files;
        state.list.unsaved |= list_dir.is_some() && (!unchanged || mended);
        *lock(&self.stamp) = Stamp {
            app_dirs,
            dirs: walk.dirs,
            store_dirs: walk.store_dirs,
            files: stamped_files,
            registered,
            roots: roots.into_iter().map(|(dir, _)| dir).collect(),
            loaded,
            listed: by_listers.sorted(),
        };
        // After the stamp is set, so a change check that waited for this scan compares with it.
        drop(state);
        let mut added = lock(&self.added);
        let read = self.read_pending(&mut added);
        let refreshed = refresh_added_files(&mut added);
        if !unchanged || read || refreshed {
            let scanned = self.scanned();
            self.publish(Index::build(&added.faces, &scanned));
        } else if mended {
            // A family loaded while the file couldn't be read whole can have the bytes of another file that was there.
            lock(&self.loaded).clear();
        }
        self.pending.store(false, Ordering::Release);
        self.scans.fetch_add(1, Ordering::Release);
        self.tell_watches(|| Notice::Scanned);
        true
    }
}

/// The font files that `manifest.json` in the font store `dir` lists; `None` when there is none to read. A store in a
/// confined folder passes its `confinement`: a manifest that is a link out of the confined folders is not read.
fn store_manifest_files(dir: &Path, confinement: Option<&Confinement>) -> Option<HashSet<PathBuf>> {
    use std::io::Read as _;
    let file = open_font(&dir.join("manifest.json"), confinement).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_STORE_MANIFEST).read_to_end(&mut bytes).ok()?;
    let manifest: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    let mut files = HashSet::new();
    for family in manifest.get("families")?.as_array()? {
        let folder = dir.join(family.get("dir")?.as_str()?);
        for file in family.get("files")?.as_array()? {
            files.insert(folder.join(file.get("name")?.as_str()?));
        }
    }
    Some(files)
}

/// The real path of `path`, or `path` as given when it can't be found.
fn real_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// How the walk came to a folder or file.
#[derive(Clone, Copy, Default)]
pub(crate) struct Found {
    /// A lister or the font service named it, or a folder holding it.
    named: bool,
    /// Its place is inside a confined folder, so it is skipped when it leads outside them.
    held: bool,
    /// The store's own walk reached it: it is the font store, or is reached through it.
    in_store: bool,
}

/// A file the walk found.
pub(crate) struct WalkedFile {
    pub(crate) path: PathBuf,
    key: PathBuf,
    source: Source,
    /// It is in one of the [`Walk::first`] folders.
    first: bool,
    /// It is in a confined folder.
    confined: bool,
}

/// What a scan sees of a file the walk found.
struct Look {
    stamp: FileStamp,
    hidden: bool,
    found: Faces,
}

enum Faces {
    /// The file is the one the last scan read.
    Unchanged,
    /// The faces read, and with [`Walk::keeps_list`] the file they came from, where the system tells. Not `whole` when the
    /// system failed to read a part of the file.
    Read { faces: Vec<Face>, from: Option<saved::Identity>, whole: bool },
    /// The file couldn't be opened, or its resource fork couldn't be read, or with `refused` it is outside the confined
    /// folders. A refused one is not remembered: the next scan looks at the file that is there then.
    Failed { refused: bool },
    /// Not a font file. Not remembered either.
    None,
}

/// The most threads that read font files in one scan. Opening files is most of the work, and more threads than this
/// gain little on it.
const SCAN_THREADS: usize = 8;
/// Fewer files than this for a thread cost less to read than starting it.
const FILES_PER_THREAD: usize = 32;

/// `f` of each of `items`, in their order, worked out on up to [`SCAN_THREADS`] threads. The calling thread is one of
/// them and does all the work where no other can be started.
fn in_parallel<T: Sync, R: Send>(items: &[T], f: impl Fn(&T) -> R + Sync) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(SCAN_THREADS).min(items.len() / FILES_PER_THREAD);
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        while let Some(i) = Some(next.fetch_add(1, Ordering::Relaxed)).filter(|i| *i < items.len()) {
            done.extend(items.get(i).map(|item| (i, f(item))));
        }
        done
    };
    let mut done = std::thread::scope(|scope| {
        let spawn = || std::thread::Builder::new().name("font-catalog-read".into()).spawn_scoped(scope, work).ok();
        let others: Vec<_> = (1..threads).map_while(|_| spawn()).collect();
        let mut done = work();
        for other in others {
            done.extend(other.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic)));
        }
        done
    });
    done.sort_unstable_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, r)| r).collect()
}

/// The most bytes the readers of one scan hold at once: what reading one suitcase font at the cap takes (its fork and
/// the fonts copied out of it), as a scan on one thread held at most.
const MAX_READ_HELD: u64 = 2 * MAX_SCAN_READ;

/// The bytes the threads of one scan may hold in memory at once while they read files, so that several large files
/// read together stay within what one read at a time held.
pub(crate) struct ReadBudget {
    limit: u64,
    pub(crate) held: Mutex<u64>,
    freed: Condvar,
}

impl Default for ReadBudget {
    fn default() -> ReadBudget {
        ReadBudget::with_limit(MAX_READ_HELD)
    }
}

impl ReadBudget {
    pub(crate) fn with_limit(limit: u64) -> ReadBudget {
        ReadBudget { limit, held: Mutex::new(0), freed: Condvar::new() }
    }

    /// Waits until `bytes` more fit within the limit, then holds them until the grant is dropped. A read holding
    /// nothing else always goes ahead, whatever it takes, so that no read waits forever; `bytes` past the limit count
    /// as the limit.
    pub(crate) fn take(&self, bytes: u64) -> ReadGrant<'_> {
        let bytes = bytes.min(self.limit);
        let mut held = lock(&self.held);
        while *held > 0 && *held + bytes > self.limit {
            held = self.freed.wait(held).unwrap_or_else(PoisonError::into_inner);
        }
        *held += bytes;
        ReadGrant { budget: self, bytes }
    }
}

/// Bytes held from a [`ReadBudget`], given back when dropped (a panic of the read included).
pub(crate) struct ReadGrant<'a> {
    budget: &'a ReadBudget,
    pub(crate) bytes: u64,
}

impl Drop for ReadGrant<'_> {
    fn drop(&mut self) {
        *lock(&self.budget.held) -= self.bytes;
        self.budget.freed.notify_all();
    }
}

/// The files of one scan: each folder and file once, however links lead back to it.
#[derive(Default)]
pub(crate) struct Walk {
    /// The catalog's work: once it is told to stop, the walk takes no further entry and looks at no further file.
    work: Arc<Work>,
    /// What the threads reading files may hold together.
    reads: ReadBudget,
    ignore_case: bool,
    /// The scan keeps a saved font list ([`Catalog::set_saved_list_dir`]).
    keeps_list: bool,
    /// The confined folders ([`Catalog::set_confined_dirs`]).
    confinement: Option<Confinement>,
    /// The keys of the app's folders and the font store, whose files a change check compares first.
    first: Vec<PathBuf>,
    /// The font store, which a walk of a system folder around it can reach first.
    store: Option<PathBuf>,
    /// The key of the font store, none until the walk finds that the store exists.
    store_key: Option<PathBuf>,
    seen_dirs: HashSet<PathBuf>,
    /// The keys of the folders in `store_dirs`.
    seen_store_dirs: HashSet<PathBuf>,
    /// The place in `files` of each file by its key.
    seen_files: HashMap<PathBuf, usize>,
    /// The keys of the files a lister or the font service named or that were found in a folder one named, also those
    /// the folder walk found first.
    named_files: HashSet<PathBuf>,
    /// Files named directly by a lister, whose names need not end in a font extension.
    explicitly_named_files: HashSet<PathBuf>,
    /// The keys of the folders listed as part of a folder a lister or the font service named.
    named_dirs: HashSet<PathBuf>,
    /// The keys of the folders a lister or the font service named.
    named_roots: Vec<PathBuf>,
    entries: usize,
    dirs: Vec<(PathBuf, Option<SystemTime>)>,
    /// The font store's folders, also those a walk of a system folder listed first.
    store_dirs: Vec<(PathBuf, Option<SystemTime>)>,
    pub(crate) files: Vec<WalkedFile>,
}

impl Walk {
    pub(crate) fn new(ignore_case: bool, store: Option<PathBuf>) -> Walk {
        Walk { ignore_case, store, ..Walk::default() }
    }

    fn key(&self, path: &Path) -> PathBuf {
        self.key_of(&real_path(path))
    }

    /// [`Walk::key`] of a real path.
    fn key_of(&self, real: &Path) -> PathBuf {
        if self.ignore_case { PathBuf::from(real.to_string_lossy().to_lowercase()) } else { real.to_path_buf() }
    }

    /// Whether the file with `key` is inside one of the font store's working folders ([`is_store_working_folder`]).
    fn in_working_folder(&self, key: &Path) -> bool {
        let inside = self.store_key.as_ref().and_then(|store| key.strip_prefix(store).ok());
        inside.and_then(|path| path.iter().next()).is_some_and(is_store_working_folder)
    }

    /// Whether the folder or file with the real path `real` is inside a confined folder.
    fn confined(&self, real: &Path) -> bool {
        self.confinement.as_ref().is_some_and(|confinement| confinement.holds(real))
    }

    /// Whether `path` is in a confined folder as the folders were given, whichever root the walk came from.
    fn given(&self, path: &Path) -> bool {
        self.confinement.as_ref().is_some_and(|confinement| confinement.names(path))
    }

    /// Walks `dir` and its subfolders. With [`Found::named`] (a folder a lister or the font service named) every file
    /// found in it counts as named, a link's target outside the folder included, and a folder the walk of the font
    /// folders already listed is listed again to mark its files. With [`Found::in_store`] the folder is recorded as one of
    /// the store's, and so is a named folder inside the store. A folder inside the store that another walk listed first is
    /// listed again to record the folders in it; one outside the store is not. Tells whether `dir` is a confined folder or in one.
    pub(crate) fn dir(&mut self, dir: &Path, source: Source, depth: usize, found: Found) -> bool {
        let Found { named, in_store, .. } = found;
        // Another program can create the store during the walk.
        if self.store_key.is_none() {
            self.store_key = self.store.as_ref().and_then(|store| std::fs::canonicalize(store).ok()).map(|real| self.key_of(&real));
        }
        let real = real_path(dir);
        let confined = self.confined(&real);
        // A link out of the confined folders, or a confined folder that a link has replaced.
        if !confined && (found.held || self.given(dir)) {
            // An app folder or the font store is stamped, so a change check sees it come back.
            if depth == 0 {
                let stamp = (dir.to_path_buf(), modified(dir));
                if in_store {
                    self.store_dirs.push(stamp.clone());
                }
                self.dirs.push(stamp);
            }
            return true;
        }
        let key = self.key_of(&real);
        let is_store = self.store_key.as_ref() == Some(&key);
        let new = self.seen_dirs.insert(key.clone());
        let inside_store = self.store_key.as_ref().is_some_and(|store| key.starts_with(store));
        let named_in_store = named && inside_store && !self.in_working_folder(&key);
        let newly_in_store = (named_in_store || in_store && (new || inside_store)) && self.seen_store_dirs.insert(key.clone());
        let newly_named = named && self.named_dirs.insert(key);
        if !new && !newly_named && !newly_in_store {
            return confined;
        }
        // Stamped before it is listed: a font installed meanwhile changes it after this.
        let stamp = (dir.to_path_buf(), modified(dir));
        if newly_in_store {
            self.store_dirs.push(stamp.clone());
        }
        if new {
            self.dirs.push(stamp);
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return confined };
        let mut paths: Vec<(PathBuf, bool)> = Vec::new();
        for e in entries.flatten() {
            // Listing a folder again counts nothing more toward the limit.
            if new {
                self.entries += 1;
            }
            if self.entries > MAX_ENTRIES || self.work.is_stopped() {
                break;
            }
            let path = e.path();
            if is_store && is_store_working_folder(&e.file_name()) {
                continue;
            }
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && path.is_dir()));
            paths.push((path, is_dir));
        }
        paths.sort();
        for (path, is_dir) in paths {
            if self.work.is_stopped() {
                break;
            }
            // By where the entry is, not where it leads: also a confined folder that is itself an entry here.
            let held = path.file_name().is_some_and(|name| self.confined(&real.join(name)));
            let found = Found { named, held, in_store };
            if is_dir {
                if depth < MAX_DEPTH {
                    self.dir(&path, source, depth + 1, found);
                }
            } else {
                self.file(path, source, false, found);
            }
        }
        confined
    }

    /// Records the file at `path` once. `by_name` is a file a lister named, read whatever its name; [`Found::named`] is
    /// one found in a folder a lister named. Such a file inside the font store is the store's, also one in a folder too
    /// deep for the walk and one that the walk of a system or app folder recorded before. A file in one of the font store's working folders is left out, also one the font service found
    /// through a link.
    fn file(&mut self, path: PathBuf, source: Source, by_name: bool, found: Found) {
        let real = real_path(&path);
        let confined = self.confined(&real);
        if !confined && (found.held || self.given(&path)) {
            return;
        }
        let key = self.key_of(&real);
        if self.in_working_folder(&key) {
            return;
        }
        let first = self.first.iter().any(|dir| key.starts_with(dir));
        let mut source = source;
        if by_name || found.named {
            self.named_files.insert(key.clone());
            if self.store_key.as_ref().is_some_and(|store| key.starts_with(store)) {
                source = Source::Store;
                if let Some(seen) = self.seen_files.get(&key).and_then(|at| self.files.get_mut(*at)) {
                    seen.source = source;
                }
                // The folder of a file too deep for the store's own walk: for a link, the folder of the file it leads to.
                if let (Some(named_dir), Some(real_dir), Some(dir_key)) = (path.parent(), real.parent(), key.parent())
                    && !self.seen_store_dirs.contains(dir_key)
                {
                    self.seen_store_dirs.insert(dir_key.to_path_buf());
                    let linked = self.key(named_dir) != dir_key;
                    let dir = if linked { real_dir } else { named_dir };
                    let stamp = (dir.to_path_buf(), modified(dir));
                    if linked {
                        self.dirs.push(stamp.clone());
                    }
                    self.store_dirs.push(stamp);
                }
            }
        }
        if by_name {
            self.explicitly_named_files.insert(key.clone());
        }
        if let Entry::Vacant(seen) = self.seen_files.entry(key.clone()) {
            seen.insert(self.files.len());
            self.files.push(WalkedFile { path, key, source, first, confined });
        }
    }

    /// The keys of the files that the font store's manifest lists. Only a file that is not in `walked` by the path in the
    /// manifest is looked up, as when a link led to it first. A path that leaves the store has no key.
    fn store_file_keys(&self, listed: &HashSet<PathBuf>, walked: &[WalkedFile]) -> HashSet<PathBuf> {
        let keys: HashMap<&Path, &PathBuf> = walked.iter().map(|file| (file.path.as_path(), &file.key)).collect();
        let in_store = |file: &Path| {
            let inside = self.store.as_ref().and_then(|store| file.strip_prefix(store).ok());
            inside.is_some_and(|path| path.components().all(|part| matches!(part, std::path::Component::Normal(_))))
        };
        let key = |file: &PathBuf| match keys.get(file.as_path()) {
            Some(key) => Some((*key).clone()),
            None => in_store(file).then(|| self.key(file)),
        };
        listed.iter().filter_map(key).collect()
    }

    /// What is at `file`'s path now: its faces, read unless `cached` (what the last scan remembers of it) still holds.
    /// `None` when nothing or no regular file is there. With `hide_unnamed`, a system file no lister named is hidden.
    fn look_at(&self, file: &WalkedFile, cached: Option<&Cached>, hide_unnamed: bool) -> Option<Look> {
        let WalkedFile { path, key, source, confined, .. } = file;
        let confinement = self.confinement.as_ref().filter(|_| *confined);
        // Only regular files: opening a FIFO named like a font blocks until something writes to it.
        let meta = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
        let mut stamp = FileStamp::of(&meta);
        let hidden = hide_unnamed && *source == Source::System && !self.is_named(key);
        #[cfg(test)]
        saved::looked();
        let unchanged = cached.is_some_and(|c| {
            let is_that_file = |meta: &std::fs::Metadata| {
                FileStamp::of(meta) == FileStamp { len: c.len, modified: c.modified } && c.recalled.is_none_or(|file| file.is_still(meta))
            };
            // A file read only because a lister named it is no font of the folder once no lister does.
            let remembered = !c.unread && is_that_file(&meta) && c.is_of(stamp, confinement) && !matches!(self.is_scanned(file), Ok(false));
            if !remembered || confinement.is_none() {
                return remembered;
            }
            // A confined file is opened again too: its path can lead elsewhere since the walk, also to another file of
            // its folders. That one is then the file to read and remember.
            let opened = open_font(path, confinement).ok().and_then(|file| file.metadata().ok());
            opened.is_some_and(|opened| {
                stamp = FileStamp::of(&opened);
                is_that_file(&opened)
            })
        });
        let found = if unchanged {
            Faces::Unchanged
        } else {
            match self.is_scanned(file) {
                Ok(true) => {
                    // Held while the file is read: a suitcase font's fork is read whole, so a few large ones read at the
                    // same time could hold more than the scan had on one thread. Other files are read in parts, a few
                    // tables each.
                    let _held = self.reads.take(crate::suitcase::read_cost(path));
                    match scan::confined_faces(path, MAX_SCAN_READ, *source, confinement, self.keeps_list) {
                        Ok(scan::FileFaces { mut faces, opened, failed }) => {
                            stamp.record_parse(path, &mut faces);
                            Faces::Read { faces, from: opened, whole: failed.is_none() }
                        }
                        Err(error) => Faces::Failed { refused: is_refused(&error) },
                    }
                }
                Ok(false) => Faces::None,
                Err(_) => Faces::Failed { refused: false },
            }
        };
        Some(Look { stamp, hidden, found })
    }

    /// Whether a scan reads `file` as a font: a lister named it, or it is one by its name or as a suitcase. An error when
    /// it can be a suitcase and its resource fork can't be looked at now.
    fn is_scanned(&self, file: &WalkedFile) -> std::io::Result<bool> {
        if self.explicitly_named_files.contains(&file.key) || scan::is_font_file(&file.path) {
            return Ok(true);
        }
        crate::suitcase::check_suitcase(&file.path)
    }

    /// Whether a lister or the font service named the file with `key`, a folder it was found in or a folder holding it.
    fn is_named(&self, key: &Path) -> bool {
        self.named_files.contains(key) || self.named_roots.iter().any(|dir| key.starts_with(dir))
    }
}

/// Whether `family` is a private system family, which font menus don't list: a name with a leading '.' (macOS's
/// `.SF NS`, `.Aqua Kana`), as Photoshop hides them.
pub fn is_private_family(family: &str) -> bool {
    family.starts_with('.')
}
