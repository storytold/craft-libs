//! The catalog: every installed face, found by any of its names, loaded once.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, Weak};
use std::time::{Duration, SystemTime};

use crate::scan::{self, Face, FaceInfo, IndexedStamp, Source, norm, style_italic, style_weight, style_width};
use crate::{FaceData, FontEnv, Os, font_dirs, font_store_dir};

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
/// The most font files a change check compares one by one ([`Catalog::installed_fonts_changed`]). Files in the app's
/// folders and the font store come first.
const MAX_STAMPED_FILES: usize = 8192;

/// The bytes of the file at `path`, at most `max`: the size was checked before, but a file can
/// grow between that check and the read, so the read itself stops one byte past the limit. A path that names something
/// other than a regular file (a FIFO) is not a font, and the open does not wait for a writer.
/// The opened file must match `expected` before and after the read.
pub(crate) fn read_capped(path: &Path, max: u64, expected: FileStamp) -> Result<Vec<u8>, FontFileError> {
    use std::io::Read as _;
    let file = scan::open_nonblocking(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(FontFileError::NotAFont);
    }
    let changed = || std::io::Error::other("the font file changed while it was being loaded");
    if FileStamp::of(&meta) != expected {
        return Err(changed().into());
    }
    let mut bytes = Vec::new();
    (&file).take(max.saturating_add(1)).read_to_end(&mut bytes)?;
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
    let file = scan::open_nonblocking(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(FontFileError::NotAFont);
    }
    let font = crate::single_face::read(&mut &file, meta.len(), index, max)?;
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

/// Limits on fonts added from files or bytes ([`Catalog::add_bytes`], [`Catalog::add_file`]),
/// which may come from documents or downloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// The largest file accepted.
    pub max_file_bytes: u64,
    /// The most faces read from one file (a collection).
    pub max_faces_per_file: u32,
    /// The most added faces the catalog holds in all, excluding static fonts and scoped faces; also the most faces one
    /// scope holds ([`Catalog::add_scoped_bytes`]).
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

/// A set of added faces that only the scope's [`CatalogView`] sees: one document's fonts ([`Catalog::new_scope`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScopeId(u64);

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
    /// The faces of each WWS family by its normalized name, in face order, each with its normalized WWS style.
    wws: HashMap<String, Vec<(usize, String)>>,
    /// The faces left out of `faces` for having a listed face's family, style, PostScript name
    /// and variations (another file's version of it), by the listed face.
    versions: HashMap<usize, Vec<FaceInfo>>,
    /// A hash of each family's faces by lowercase name, for [`Catalog::changes_since`].
    signatures: HashMap<String, u64>,
}

impl Index {
    /// Added faces first: a document's or the app's own face wins over an installed face of the
    /// same family and style. Among scanned duplicates the font store's face wins, so a store
    /// font copied into the OS font folder stays the store's wherever the folders sort, then a
    /// face the platform lists wins over a hidden one ([`FaceInfo::is_hidden`]).
    fn build(added: &[Face], scanned: &[Face]) -> Self {
        let all: Vec<&Face> = added.iter().chain(scanned).collect();
        // How a scanned face ranks among its versions: lower wins.
        let rank = |f: &Face| (f.info.source != Source::Store, f.info.hidden);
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
        let mut wws: HashMap<String, Vec<(usize, String)>> = HashMap::new();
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
            if let Some((family, style)) = &f.keys.wws {
                wws.entry(family.clone()).or_default().push((i, style.clone()));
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
            Self { faces, infos, families: families.into(), listed, by_family, aliases, postscript, wws, versions, signatures: HashMap::new() };
        index.signatures = index.family_signatures();
        index
    }

    /// The index a scope's view reads: the scope's faces first, then the catalog's added and scanned faces that none of
    /// them supersedes. A scoped face supersedes a face with its PostScript name, or with its family and style when
    /// either has no PostScript name.
    fn build_scoped(own: &[Face], added: &[Face], scanned: &[Face]) -> Self {
        let postscript = |f: &Face| f.info.postscript_name.as_deref().map(norm);
        let family_style = |f: &Face| (f.info.family.to_ascii_lowercase(), norm(&f.info.style));
        let names: HashSet<String> = own.iter().filter_map(postscript).collect();
        // Each scoped face's family and style, with whether one of that family and style has no PostScript name.
        let mut styles: HashMap<(String, String), bool> = HashMap::new();
        for f in own {
            *styles.entry(family_style(f)).or_default() |= f.info.postscript_name.is_none();
        }
        let kept = |f: &&Face| {
            let f: &Face = f;
            let unnamed = styles.get(&family_style(f)).map(|none| *none || f.info.postscript_name.is_none());
            !postscript(f).is_some_and(|n| names.contains(&n)) && unnamed != Some(true)
        };
        let first: Vec<Face> = own.iter().chain(added.iter().filter(kept)).cloned().collect();
        let rest: Vec<Face> = scanned.iter().filter(kept).cloned().collect();
        Self::build(&first, &rest)
    }

    /// The name of the family `name` names ([`Catalog::family`]).
    fn family_name(&self, name: &str) -> Option<String> {
        let i = *self.family_of(name)?.first()?;
        self.face(i).map(|f| f.info.family.clone())
    }

    /// The faces of the family `family` names ([`Catalog::styles`]).
    fn styles_of(&self, family: &str) -> Vec<FaceInfo> {
        self.family_of(family).unwrap_or_default().iter().filter_map(|i| self.face(*i)).map(|f| f.info.clone()).collect()
    }

    /// Every version of `face` ([`Catalog::versions`]).
    fn versions_of(&self, face: &FaceInfo) -> Vec<FaceInfo> {
        let same = |f: &FaceInfo| {
            f.path == face.path && f.blob == face.blob && f.index == face.index && f.style == face.style && f.variations == face.variations
        };
        for i in self.by_family.get(&face.family.to_ascii_lowercase()).map(Vec::as_slice).unwrap_or_default() {
            let Some(listed) = self.face(*i) else { continue };
            let others = self.versions.get(i).into_iter().flatten();
            if same(&listed.info) || others.clone().any(same) {
                return std::iter::once(&listed.info).chain(others).cloned().collect();
            }
        }
        Vec::new()
    }

    /// [`Catalog::resolve`]'s rules over this index's faces.
    fn resolve_face(&self, name: &str, style: &str) -> Option<(FaceInfo, Match)> {
        let (i, matched) = self.resolve(name, style)?;
        Some((self.face(i)?.info.clone(), matched))
    }

    /// [`Catalog::by_postscript_name`]'s rules over this index's faces.
    fn postscript_face(&self, name: &str) -> Option<FaceInfo> {
        let i = self.postscript.get(&norm(name)).copied().or_else(|| self.postscript_suffixed(name))?;
        self.face(i).map(|f| f.info.clone())
    }

    fn family_signatures(&self) -> HashMap<String, u64> {
        self.by_family
            .iter()
            .map(|(key, faces)| {
                let mut h = DefaultHasher::new();
                for f in faces.iter().filter_map(|i| self.face(*i)) {
                    let i = &f.info;
                    (&i.family, &i.style, &i.postscript_name, &i.path, i.index, i.blob, i.source, i.italic, i.indexed_stamp.observed()).hash(&mut h);
                    (i.weight.to_bits(), i.width.to_bits()).hash(&mut h);
                    for (tag, value) in &i.variations {
                        (tag, value.to_bits()).hash(&mut h);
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
        indexed_stamp(self.faces.iter().map(|f| &f.info).chain(self.versions.values().flatten()), face)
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

    /// The face for `name` in `style`: the name rules ([`Index::resolve_by_name`]), then, for a name they find nothing
    /// for, a WWS family, then a name with a format suffix.
    fn resolve(&self, name: &str, style: &str) -> Option<(usize, Match)> {
        self.resolve_by_name(name, style).or_else(|| self.resolve_wws(name, style)).or_else(|| self.resolve_suffixed(name, style))
    }

    /// A WWS family (name ID 21) with its WWS style: the face of that WWS style, else the nearest of the WWS family's
    /// faces.
    fn resolve_wws(&self, name: &str, style: &str) -> Option<(usize, Match)> {
        let faces = self.wws.get(&norm(name))?;
        let ns = style_key(style);
        if let Some((i, _)) = faces.iter().find(|(_, s)| *s == ns) {
            return Some((*i, Match::Exact));
        }
        let faces: Vec<usize> = faces.iter().map(|(i, _)| *i).collect();
        self.pick_style(&faces, style).map(|(i, _)| (i, Match::NearestStyle))
    }

    /// A name with a format suffix (`F (OTF)`): a family's faces of that technology, else the whole family; a name of
    /// some other kind, resolved without the suffix, then its family's face of that technology in its style. A face of
    /// another technology is never [`Match::Exact`].
    fn resolve_suffixed(&self, name: &str, style: &str) -> Option<(usize, Match)> {
        let (base, suffix) = scan::split_format_suffix(name)?;
        if let Some(faces) = self.family_of(base) {
            let same = of_technology(faces.iter().filter_map(|i| Some((*i, &self.face(*i)?.info))), suffix);
            if same.is_empty() {
                return self.pick_style(faces, style).map(|(i, _)| (i, Match::NearestStyle));
            }
            return self.pick_style(&same, style);
        }
        let (i, matched) = self.resolve_by_name(base, style).or_else(|| self.resolve_wws(base, style))?;
        let (j, picked) = self.with_technology(i, suffix);
        Some((j, if picked == Match::Exact { matched } else { Match::NearestStyle }))
    }

    /// Face `i`, or when it isn't of the technology `suffix` names, its family's face of that technology in its style
    /// (else the nearest), and how that matched; face `i` as [`Match::NearestStyle`] when the family has none.
    fn with_technology(&self, i: usize, suffix: &str) -> (usize, Match) {
        let Some(face) = self.face(i) else { return (i, Match::NearestStyle) };
        if scan::has_technology(&face.info, suffix) {
            return (i, Match::Exact);
        }
        let family = self.by_family.get(&face.info.family.to_ascii_lowercase()).map(Vec::as_slice).unwrap_or_default();
        let same = of_technology(family.iter().filter_map(|j| Some((*j, &self.face(*j)?.info))), suffix);
        self.pick_style(&same, &face.info.style).unwrap_or((i, Match::NearestStyle))
    }

    /// The face a PostScript name with a format suffix names: the face of the name without it, or its family's face
    /// of that technology ([`Index::with_technology`]).
    fn postscript_suffixed(&self, name: &str) -> Option<usize> {
        let (base, suffix) = scan::split_format_suffix(name)?;
        let i = *self.postscript.get(&norm(base))?;
        Some(self.with_technology(i, suffix).0)
    }

    /// The face for `name` in `style` by a family, legacy family, full or PostScript name.
    fn resolve_by_name(&self, name: &str, style: &str) -> Option<(usize, Match)> {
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

/// The stamp of the file `face` was read from, when `infos` hold it as read from that file.
fn indexed_stamp<'a>(infos: impl IntoIterator<Item = &'a FaceInfo>, face: &FaceInfo) -> Option<u64> {
    let expected = face.indexed_stamp.for_fallback()?;
    infos.into_iter().any(|info| info == face && info.indexed_stamp.for_fallback() == Some(expected)).then_some(expected)
}

/// The faces of `cands` of the technology a format suffix names ([`scan::has_technology`]).
fn of_technology<'a>(cands: impl IntoIterator<Item = (usize, &'a FaceInfo)>, suffix: &str) -> Vec<usize> {
    cands.into_iter().filter(|(_, f)| scan::has_technology(f, suffix)).map(|(i, _)| i).collect()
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
    /// Folders a link inside is followed from only when it leads inside one of them ([`Catalog::set_confined_dirs`]).
    confined_dirs: Vec<PathBuf>,
    listers: Vec<Lister>,
    /// Listers that name every font the platform lists as available ([`Catalog::with_complete_lister`]).
    complete_listers: Vec<Lister>,
    font_service: bool,
    /// Scans on Windows read the fonts the registry lists, and change checks compare them ([`Catalog::with_registry`]).
    registry: bool,
}

/// A file found by a scan, remembered so a rescan reads only files that changed.
struct Cached {
    len: u64,
    modified: Option<SystemTime>,
    faces: Vec<Face>,
}

#[derive(Default)]
struct ScanState {
    files: HashMap<PathBuf, Cached>,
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
    /// The faces added to each scope ([`Catalog::add_scoped_bytes`]). A removed scope keeps its entry, with no faces,
    /// so its view's generation never goes back.
    scopes: HashMap<ScopeId, Scoped>,
    /// Counts every scope's changes, so a scope's stamp only grows.
    scope_changes: u64,
}

impl Added {
    /// Records a change of `scope`'s faces: a new stamp, and a view index to build again.
    fn changed(&mut self, scope: ScopeId) -> &mut Scoped {
        self.scope_changes += 1;
        let stamp = self.scope_changes;
        let scoped = self.scopes.entry(scope).or_default();
        scoped.stamp = stamp;
        scoped.view = None;
        scoped
    }

    /// Drops the bytes no added face, scoped or not, and no unread static font uses.
    fn drop_unused_blobs(&mut self) {
        let used: HashSet<u64> = self
            .faces
            .iter()
            .chain(self.scopes.values().flat_map(|s| &s.faces))
            .filter_map(|f| f.info.blob)
            .chain(self.pending.iter().map(|(b, _)| *b))
            .collect();
        self.blobs.retain(|b, _| used.contains(b));
    }
}

/// A scope's faces and the index its view reads.
#[derive(Default)]
struct Scoped {
    faces: Vec<Face>,
    /// [`Added::scope_changes`] at the scope's last change ([`CatalogView::generation`]).
    stamp: u64,
    /// The global index the view's index was built over, and the view's index; built on the first lookup after a
    /// change of either.
    view: Option<(Arc<Index>, Arc<Index>)>,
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
    /// Static bytes ([`Catalog::add_static`]), and the copy [`Catalog::load`] made of them while one is held.
    Static(&'static [u8], Option<Weak<[u8]>>),
}

/// A family's faces, loaded once ([`Catalog::load_family`]).
type FamilyLoad = Arc<OnceLock<Arc<[LoadedFace]>>>;

/// The installed fonts: the platform's font folders, the files its font service knows, the font
/// store and the app's own folders, plus faces added from files or bytes.
///
/// The first scan runs on the first lookup or on a background thread ([`Catalog::scan_in_background`]);
/// lookups wait for it. Lookups read an immutable snapshot, so they never wait for a rescan.
/// Each family's files load once ([`Catalog::load_family`]): other threads asking for the same
/// family wait for that load, other families load at the same time.
pub struct Catalog {
    id: u64,
    env: FontEnv,
    config: RwLock<Config>,
    index: RwLock<Arc<Index>>,
    ready: OnceLock<()>,
    /// The first scan was started on a background thread.
    scanning: AtomicBool,
    scan: Mutex<ScanState>,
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
    /// one collection loading on several threads read it once and share the bytes.
    files: Mutex<HashMap<PathBuf, FileSlot>>,
    on_ready: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
    on_scan_failure: Mutex<Vec<Box<dyn FnOnce() + Send>>>,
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

    fn of(meta: &std::fs::Metadata) -> Self {
        Self { len: meta.len(), modified: meta.modified().ok() }
    }

    /// The stamp of the file at `path` now; `None` when it can't be read.
    pub(crate) fn now(path: &Path) -> Option<Self> {
        std::fs::metadata(path).ok().map(|m| Self::of(&m))
    }

    fn hash(&self) -> u64 {
        let mut h = DefaultHasher::new();
        Hash::hash(self, &mut h);
        h.finish()
    }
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
/// can't be read, that holds no font now (one being written), whose path no longer names a regular file, or that grew
/// past its `max_file_bytes` while it was read, keeps its faces and its stamp, so a later scan tries again. Returns
/// whether any file was read again.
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
        let mut new = scan::file_faces(path, file.max_file_bytes, source);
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
/// `source` as their source. Empty when it isn't a font.
pub fn read_faces(path: &Path, source: Source) -> Vec<FaceInfo> {
    let stamp = FileStamp::now(path);
    let mut faces = scan::file_faces(path, MAX_SCAN_READ, source);
    if let Some(stamp) = stamp {
        stamp.record_parse(path, &mut faces);
    }
    faces.into_iter().map(|face| face.info).collect()
}

/// The faces of a font file's `bytes` as [`Catalog::add_bytes`] admits them.
fn bytes_faces(bytes: &[u8], source: Source, limits: &Limits) -> Result<Vec<Face>, FontFileError> {
    let size = bytes.len() as u64;
    if size > limits.max_file_bytes {
        return Err(FontFileError::TooLarge { size, max: limits.max_file_bytes });
    }
    let faces = scan::data_faces(bytes, limits.max_faces_per_file, None, source);
    if faces.is_empty() {
        return Err(FontFileError::NotAFont);
    }
    Ok(faces)
}

/// The faces of the font file at `path` as [`Catalog::add_file`] admits them, stamped.
fn file_faces_within(path: &Path, source: Source, limits: &Limits) -> Result<Vec<Face>, FontFileError> {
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
    let mut faces = scan::file_faces(path, limits.max_file_bytes, source);
    // The file can grow between the check above and the read.
    if let Some(size) = read_size(&faces).filter(|s| *s > limits.max_file_bytes) {
        return Err(FontFileError::TooLarge { size, max: limits.max_file_bytes });
    }
    keep_fonts(&mut faces, limits.max_faces_per_file as usize);
    if faces.is_empty() {
        return Err(FontFileError::NotAFont);
    }
    stamp.record_parse(path, &mut faces);
    Ok(faces)
}

/// Whether `scope` has room for `more` faces within [`Limits::max_added_faces`].
fn check_scope_room(added: &Added, scope: ScopeId, more: usize, limits: &Limits) -> Result<(), FontFileError> {
    let held = added.scopes.get(&scope).map_or(0, |s| s.faces.len());
    if held + more > limits.max_added_faces {
        return Err(FontFileError::TooManyFaces { max: limits.max_added_faces });
    }
    Ok(())
}

/// Adds `faces` to `scope`, marked as the scope's. Returns them.
fn push_scoped(added: &mut Added, scope: ScopeId, mut faces: Vec<Face>) -> Vec<FaceInfo> {
    for f in &mut faces {
        f.info.scope = Some(scope);
    }
    let infos = faces.iter().map(|f| f.info.clone()).collect();
    added.changed(scope).faces.extend(faces);
    infos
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
                confined_dirs: Vec::new(),
                listers: Vec::new(),
                complete_listers: Vec::new(),
                font_service: cfg!(feature = "system"),
                registry: cfg!(feature = "system"),
            }),
            index: RwLock::new(Arc::new(Index::default())),
            ready: OnceLock::new(),
            scanning: AtomicBool::new(false),
            scan: Mutex::new(ScanState::default()),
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
        self.write_config().app_dirs = dirs;
    }

    /// Folders in which a link is followed only when it stays inside a confined folder, from the next scan on: a link
    /// in one of them (or in a folder below) that leads outside all of them is skipped, so a folder the user picked
    /// reads no fonts from elsewhere.
    pub fn set_confined_dirs(&self, dirs: Vec<PathBuf>) {
        self.write_config().confined_dirs = dirs;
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
    /// it. Does nothing once it has started or run, or when no thread can be started (the first
    /// lookup then scans).
    pub fn scan_in_background(self: &Arc<Self>) {
        drop(self.start_background_scan());
    }

    /// [`Catalog::scan_in_background`], returning the thread it started, if it started one.
    pub(crate) fn start_background_scan(self: &Arc<Self>) -> Option<std::thread::JoinHandle<()>> {
        if self.ready.get().is_some() || self.scanning.swap(true, Ordering::AcqRel) {
            return None;
        }
        let me = Arc::clone(self);
        let thread = std::thread::Builder::new().name("font-catalog-scan".into()).spawn(move || me.background_scan());
        if thread.is_err() {
            self.scanning.store(false, Ordering::Release);
            self.drain_on_scan_failure();
        }
        thread.ok()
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
        let mut first = false;
        self.ready.get_or_init(|| {
            first = true;
            self.scan_now(false);
        });
        if first {
            self.drain_on_ready();
        }
    }

    /// Whether the first scan has finished: lookups won't wait.
    pub fn is_ready(&self) -> bool {
        self.ready.get().is_some()
    }

    /// Scan again, for fonts installed or removed since; only new and changed files are read.
    /// Families loaded before load again on their next [`Catalog::load_family`]. Returns the
    /// number of faces cataloged: the faces [`Catalog::faces`] lists, added faces included, each
    /// face once however many files have it ([`Catalog::versions`]).
    pub fn rescan(&self) -> usize {
        let mut first = false;
        self.ready.get_or_init(|| {
            first = true;
            self.scan_now(false);
        });
        if first {
            self.drain_on_ready();
        } else {
            self.scan_now(true);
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
    /// Fonts a font service registers from a folder no scan has seen are found by the next
    /// [`Catalog::rescan`] only.
    pub fn installed_fonts_changed(&self) -> bool {
        if !self.is_ready() {
            return false;
        }
        let stamp = lock(&self.stamp);
        if stamp.app_dirs != self.read_config().app_dirs {
            return true;
        }
        if stamp.dirs.iter().any(|(p, t)| modified(p) != *t) {
            return true;
        }
        if stamp.files.iter().any(|(p, s)| FileStamp::now(p) != Some(*s)) {
            return true;
        }
        self.read_config().registry && self.env.os == Os::Windows && stamp.registered != crate::registry::registered_font_files()
    }

    /// Whether the font store's folders ([`font_store_dir`]) changed since the last scan: the
    /// suite's font store installed or removed a font. It reads only the store's folders, so it
    /// costs far less than [`Catalog::installed_fonts_changed`] and can be polled often.
    /// `false` before the first scan.
    pub fn store_changed(&self) -> bool {
        self.is_ready() && lock(&self.stamp).store_dirs.iter().any(|(p, t)| modified(p) != *t)
    }

    /// Poll for installed and removed fonts every `interval` on a background thread: when
    /// [`Catalog::installed_fonts_changed`], rescan and call `on_change`. Stops when the returned
    /// [`Watch`] or the catalog is dropped.
    pub fn watch(self: &Arc<Self>, interval: Duration, on_change: impl Fn(&Catalog) + Send + 'static) -> Watch {
        let stop = Arc::new(AtomicBool::new(false));
        let (me, flag) = (Arc::downgrade(self), Arc::clone(&stop));
        let _ = std::thread::Builder::new().name("font-catalog-watch".into()).spawn(move || {
            loop {
                std::thread::sleep(interval);
                if flag.load(Ordering::Relaxed) {
                    return;
                }
                let Some(catalog) = me.upgrade() else { return };
                if catalog.rescan_if_changed() {
                    on_change(&catalog);
                }
            }
        });
        Watch { stop }
    }

    /// The catalog's identity: unique among the catalogs of the process, fixed at construction. Clones of the `Arc`
    /// share it. A holder of derived data keys it by the id and the [`generation`](Catalog::generation), which counts
    /// changes of this catalog only.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Counts the catalog's changes: each scan, and each face added or removed without a scope (scoped changes count in
    /// [`CatalogView::generation`] only, so other documents don't lay out again). After the first scan, it first reads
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
            let Some(&Blob::Static(bytes, _)) = added.blobs.get(&blob) else { continue };
            let mut faces = scan::data_faces(bytes, u32::MAX, None, source);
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

    /// The family `name` names: its own name ignoring ASCII case, or any other of its names
    /// (another language, a legacy name) ignoring case and everything but letters and digits.
    pub fn family(&self, name: &str) -> Option<String> {
        self.snapshot().family_name(name)
    }

    /// The faces of the family `name` names ([`Catalog::family`]).
    pub fn styles(&self, family: &str) -> Vec<FaceInfo> {
        self.snapshot().styles_of(family)
    }

    /// Every cataloged version of `face`: the faces with its family, style, PostScript name and
    /// variations, from every file that has it. The one the catalog lists ([`Catalog::faces`])
    /// comes first, then the others: added faces, then installed files by path. Empty when `face`
    /// is no longer cataloged.
    pub fn versions(&self, face: &FaceInfo) -> Vec<FaceInfo> {
        self.snapshot().versions_of(face)
    }

    /// The face for `name` in `style`, and how it matched. `name` is a family name (any of its
    /// names, as [`Catalog::family`]), a legacy family name (`Roboto Light`, matched with its
    /// legacy style), a full name or a PostScript name (which name one face; `style` is then
    /// ignored). Within the family, `style` matches by name; otherwise the nearest weight wins,
    /// italic differing counting as 1000, then the nearest width. An empty style is `Regular`.
    /// A name none of these find is tried as a WWS family with its WWS style (name IDs 21 and 22),
    /// then as a name with a format suffix (`Minion Pro (OTF)`, [`crate::split_format_suffix`]):
    /// the family's faces of that technology, else the whole family, whose face of another
    /// technology only stands in for the font ([`Match::NearestStyle`]).
    /// `None` when nothing has that name.
    pub fn resolve(&self, name: &str, style: &str) -> Option<(FaceInfo, Match)> {
        self.snapshot().resolve_face(name, style)
    }

    /// The face with this PostScript name (a named instance's too), ignoring case and everything
    /// but letters and digits. A name no face has, with a format suffix (`MinionPro-Regular (TT)`,
    /// [`crate::split_format_suffix`]), names the face of the name without it, or that face's
    /// family's face of that technology in its style.
    pub fn by_postscript_name(&self, name: &str) -> Option<FaceInfo> {
        self.snapshot().postscript_face(name)
    }

    /// The data of `face`, read from its file (shared with other faces of the file still loaded). A face added with
    /// [`Catalog::add_static`] gets a copy of its static bytes, shared while it is held; [`Catalog::face_data`] uses
    /// them without copying.
    pub fn load(&self, face: &FaceInfo) -> Result<FontData, FontFileError> {
        self.load_within(face, u64::MAX)
    }

    /// Like [`Catalog::load`], with a byte limit on the actual file, resource fork or shared bytes.
    /// Reads at most one byte past `max` even if the file has grown or been replaced since the scan.
    /// `u64::MAX` is [`Catalog::load`]: a resource fork past its 256 MiB read cap gives the fonts of that prefix.
    ///
    /// # Errors
    ///
    /// [`Catalog::load`]'s, and [`FontFileError::TooLarge`] when the face's bytes are more than `max`.
    pub fn load_within(&self, face: &FaceInfo, max: u64) -> Result<FontData, FontFileError> {
        let within = |bytes: Arc<[u8]>| match bytes.len() as u64 {
            size if size > max => Err(FontFileError::TooLarge { size, max }),
            _ => Ok(bytes),
        };
        if let Some(blob) = face.blob {
            let mut added = lock(&self.added);
            let bytes = match added.blobs.get_mut(&blob).ok_or(FontFileError::Gone)? {
                Blob::Shared(bytes) => Arc::clone(bytes),
                Blob::Static(bytes, copy) => copy.as_ref().and_then(Weak::upgrade).unwrap_or_else(|| {
                    let held: Arc<[u8]> = Arc::from(*bytes);
                    *copy = Some(Arc::downgrade(&held));
                    held
                }),
            };
            return Ok(FontData { bytes: within(bytes)?, index: face.index });
        }
        let path = face.path.as_deref().ok_or(FontFileError::Gone)?;
        if crate::suitcase::is_suitcase(path) {
            // Without a limit, a fork keeps the legacy read of its first 256 MiB; a limit refuses a larger fork.
            let fonts = if max == u64::MAX { crate::suitcase::read_fonts(path) } else { crate::suitcase::read_fonts_within(path, max)? };
            let font = fonts.into_iter().nth(face.index as usize).ok_or(FontFileError::NotAFont)?;
            return Ok(FontData { bytes: within(font.into())?, index: 0 });
        }
        Ok(FontData { bytes: within(self.file_bytes(path, face, max.min(MAX_LOAD))?)?, index: face.index })
    }

    /// `face` as a single font in bytes of its own, for a caller that keeps only a part of it (a subset). For a face of
    /// a font file, only the face's table directory and tables are read, rebuilt as a font of their own at index 0, so
    /// a face of a collection hundreds of megabytes large costs the size of its own tables, at most the 512 MiB
    /// [`Catalog::load`] reads. The file is opened without waiting for a writer (a path that names a FIFO is not a font), and one that
    /// changes while it is read is an error. A suitcase font's face and a face added as bytes are [`Catalog::load`]'s.
    pub fn load_single(&self, face: &FaceInfo) -> Result<FontData, FontFileError> {
        let Some(path) = face.path.as_deref().filter(|_| face.blob.is_none()) else { return self.load(face) };
        if crate::suitcase::is_suitcase(path) {
            return self.load(face);
        }
        Ok(FontData { bytes: read_single_face(path, face.index, MAX_LOAD)?.into(), index: 0 })
    }

    /// [`Catalog::load`] as [`FaceData`]: a face added with [`Catalog::add_static`] uses its static bytes, without
    /// a copy.
    pub fn face_data(&self, face: &FaceInfo) -> Result<FaceData, FontFileError> {
        if let Some(blob) = face.blob
            && let Some(&Blob::Static(bytes, _)) = lock(&self.added).blobs.get(&blob)
        {
            return Ok(FaceData::from_static(bytes, face.index));
        }
        self.load(face).map(FaceData::from)
    }

    fn file_bytes(&self, path: &Path, face: &FaceInfo, max: u64) -> Result<Arc<[u8]>, FontFileError> {
        let slot = {
            let mut files = lock(&self.files);
            // A slot another thread holds (it reads the file) stays; the others go once their bytes are dropped.
            files.retain(|_, slot| {
                Arc::strong_count(slot) > 1 || slot.try_lock().ok().is_none_or(|held| held.as_ref().is_some_and(|(w, _)| w.strong_count() > 0))
            });
            Arc::clone(files.entry(path.to_path_buf()).or_default())
        };
        let mut held = lock(&slot);
        // Bytes read before the file was saved again are not shared: the file is read again. When the file can't be
        // inspected or read now (removed, or a FIFO), the bytes still held are used if the face was indexed from them.
        let indexed_bytes = || {
            let (bytes, stamp) = held.as_ref()?;
            let bytes = bytes.upgrade()?;
            // A scope's face is indexed only in its scope, and a removed scope holds none.
            let indexed = match face.scope() {
                Some(scope) => lock(&self.added).scopes.get(&scope).and_then(|s| indexed_stamp(s.faces.iter().map(|f| &f.info), face)),
                None => self.index.read().unwrap_or_else(PoisonError::into_inner).file_stamp(face),
            };
            (indexed == Some(stamp.hash())).then_some(bytes)
        };
        let stamp = std::fs::metadata(path)
            .map_err(FontFileError::Io)
            .and_then(|meta| meta.is_file().then(|| FileStamp::of(&meta)).ok_or(FontFileError::NotAFont));
        let stamp = match stamp {
            Ok(stamp) => stamp,
            Err(error) => return indexed_bytes().ok_or(error),
        };
        if let Some(bytes) = held.as_ref().filter(|(_, s)| *s == stamp).and_then(|(w, _)| w.upgrade()) {
            return Ok(bytes);
        }
        let size = stamp.len;
        if size > max {
            return Err(FontFileError::TooLarge { size, max });
        }
        let bytes: Arc<[u8]> = match read_capped(path, max, stamp) {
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
    /// read are left out. After a rescan, the next call reads the files again.
    pub fn load_family(&self, family: &str) -> Arc<[LoadedFace]> {
        let Some(name) = self.family(family) else { return Arc::from([]) };
        let cell = Arc::clone(lock(&self.loaded).entry(name.to_ascii_lowercase()).or_default());
        Arc::clone(
            cell.get_or_init(|| self.styles(&name).into_iter().filter_map(|info| Some(LoadedFace { data: self.load(&info).ok()?, info })).collect()),
        )
    }

    /// Add the faces of a font file's `bytes` (a font or a collection) for this session, as
    /// `source`. Returns the faces added. Doesn't wait for or start the first scan: the installed
    /// faces join them when a lookup scans.
    pub fn add_bytes(&self, bytes: Vec<u8>, source: Source, limits: &Limits) -> Result<Vec<FaceInfo>, FontFileError> {
        let mut faces = bytes_faces(&bytes, source, limits)?;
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
        if scan::face_count(bytes) == 0 {
            return Err(FontFileError::NotAFont);
        }
        let mut added = lock(&self.added);
        let blob = added.next_blob;
        added.next_blob += 1;
        added.blobs.insert(blob, Blob::Static(bytes, None));
        added.pending.push((blob, source));
        self.pending.store(true, Ordering::Release);
        Ok(())
    }

    /// Add the faces of the font file at `path` for this session, as `source`, read in place.
    /// Returns the faces added. Like [`Catalog::add_bytes`], it doesn't scan.
    pub fn add_file(&self, path: &Path, source: Source, limits: &Limits) -> Result<Vec<FaceInfo>, FontFileError> {
        let faces = file_faces_within(path, source, limits)?;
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
        added.drop_unused_blobs();
        let removed = before - added.faces.len();
        if removed > 0 {
            let scanned = self.scanned();
            self.publish(Index::build(&added.faces, &scanned));
        }
        removed
    }

    /// A new scope with no faces, for one document's fonts. Faces added to it ([`Catalog::add_scoped_bytes`],
    /// [`Catalog::add_scoped_file`]) are seen only through its view ([`Catalog::view`]); every other method of the
    /// catalog ignores them, except [`Catalog::load`] and [`Catalog::face_data`], which load any face.
    pub fn new_scope(&self) -> ScopeId {
        // Numbered across every catalog, so a scope of one catalog never names a scope of another.
        static NEXT_SCOPE: AtomicU64 = AtomicU64::new(1);
        ScopeId(NEXT_SCOPE.fetch_add(1, Ordering::Relaxed))
    }

    /// [`Catalog::add_bytes`] into `scope`: only the scope's view sees the faces, and [`Catalog::generation`] stays.
    /// [`Limits::max_added_faces`] counts the scope's faces alone.
    pub fn add_scoped_bytes(&self, scope: ScopeId, bytes: Vec<u8>, source: Source, limits: &Limits) -> Result<Vec<FaceInfo>, FontFileError> {
        let mut faces = bytes_faces(&bytes, source, limits)?;
        let mut added = lock(&self.added);
        check_scope_room(&added, scope, faces.len(), limits)?;
        let blob = added.next_blob;
        added.next_blob += 1;
        added.blobs.insert(blob, Blob::Shared(bytes.into()));
        for f in &mut faces {
            f.info.blob = Some(blob);
        }
        Ok(push_scoped(&mut added, scope, faces))
    }

    /// [`Catalog::add_file`] into `scope`: only the scope's view sees the faces, and [`Catalog::generation`] stays.
    /// [`Limits::max_added_faces`] counts the scope's faces alone. The file is read once: a scan doesn't read it again
    /// when it is saved.
    pub fn add_scoped_file(&self, scope: ScopeId, path: &Path, source: Source, limits: &Limits) -> Result<Vec<FaceInfo>, FontFileError> {
        let faces = file_faces_within(path, source, limits)?;
        let mut added = lock(&self.added);
        check_scope_room(&added, scope, faces.len(), limits)?;
        Ok(push_scoped(&mut added, scope, faces))
    }

    /// Removes `scope`'s faces (its document closed). Returns how many. Other scopes, the catalog's own lookups and
    /// [`Catalog::generation`] don't change.
    pub fn remove_scope(&self, scope: ScopeId) -> usize {
        let mut added = lock(&self.added);
        let removed = added.scopes.get(&scope).map_or(0, |s| s.faces.len());
        if removed > 0 {
            added.changed(scope).faces.clear();
            added.drop_unused_blobs();
        }
        removed
    }

    /// The catalog as `scope` sees it: the scope's faces first, then the catalog's.
    pub fn view(self: &Arc<Self>, scope: ScopeId) -> CatalogView {
        CatalogView { catalog: Arc::clone(self), scope }
    }

    /// The index lookups in `scope` read: the catalog's own while the scope has no faces.
    fn scoped_index(&self, scope: ScopeId) -> Arc<Index> {
        // Scans first, and reads the pending static fonts, which need `added` unlocked.
        drop(self.snapshot());
        // The faces the index is built from, copied with `added` locked: every publish and every store of the scanned
        // faces happens with it locked, so they match the global index read here.
        let (base, stamp, own, faces, scanned) = {
            let added = lock(&self.added);
            let base = Arc::clone(&self.index.read().unwrap_or_else(PoisonError::into_inner));
            let Some(scoped) = added.scopes.get(&scope).filter(|s| !s.faces.is_empty()) else { return base };
            if let Some((built_on, index)) = &scoped.view
                && Arc::ptr_eq(built_on, &base)
            {
                return Arc::clone(index);
            }
            (base, scoped.stamp, scoped.faces.clone(), added.faces.clone(), self.scanned())
        };
        // Built with `added` unlocked, so loads and fonts added meanwhile don't wait for it.
        let index = Arc::new(Index::build_scoped(&own, &faces, &scanned));
        let mut added = lock(&self.added);
        let current = Arc::clone(&self.index.read().unwrap_or_else(PoisonError::into_inner));
        // Kept only while neither the scope nor the catalog has changed since the copy.
        if Arc::ptr_eq(&current, &base)
            && let Some(scoped) = added.scopes.get_mut(&scope).filter(|s| s.stamp == stamp)
        {
            scoped.view = Some((base, Arc::clone(&index)));
        }
        index
    }

    /// The faces the last scan found.
    fn scanned(&self) -> Arc<[Face]> {
        Arc::clone(&lock(&self.scanned))
    }

    fn scan_now(&self, refresh: bool) {
        let mut state = lock(&self.scan);
        let (app_dirs, confined_dirs, listers, complete_listers, service, registry) = {
            let c = self.read_config();
            (c.app_dirs.clone(), c.confined_dirs.clone(), c.listers.clone(), c.complete_listers.clone(), c.font_service, c.registry)
        };
        let ignore_case = self.env.os == Os::Windows;
        let mut roots: Vec<(PathBuf, Source)> = font_dirs(&self.env).into_iter().map(|d| (d, Source::System)).collect();
        roots.extend(font_store_dir(&self.env).map(|d| (d, Source::Store)));
        roots.extend(app_dirs.iter().map(|d| (d.clone(), Source::App)));

        let mut named: Vec<PathBuf> = Vec::new();
        let mut registered = Vec::new();
        if service {
            named.extend(crate::system::font_files(refresh));
        }
        if registry && self.env.os == Os::Windows {
            registered = crate::registry::registered_font_files();
            named.extend(registered.iter().cloned());
        }
        for lister in &listers {
            named.extend(lister());
        }
        let complete: Vec<PathBuf> = complete_listers.iter().flat_map(|lister| lister()).collect();
        // Without a complete list (none set, or the platform listed nothing) no face is hidden.
        let hide_unnamed = !complete.is_empty();
        named.extend(complete);

        let mut walk = Walk {
            ignore_case,
            confined: Vec::new(),
            first: Vec::new(),
            seen_dirs: HashSet::new(),
            seen_files: HashSet::new(),
            named_files: HashSet::new(),
            explicitly_named_files: HashSet::new(),
            named_dirs: HashSet::new(),
            named_roots: Vec::new(),
            entries: 0,
            dirs: Vec::new(),
            files: Vec::new(),
        };
        walk.confined = confined_dirs.iter().map(|dir| walk.key(dir)).collect();
        // By path as well as by source: an app folder inside a system folder walked first has its files found as system
        // files.
        walk.first = roots.iter().filter(|(_, source)| *source != Source::System).map(|(dir, _)| walk.key(dir)).collect();
        let mut store_dirs = Vec::new();
        for (root, source) in &roots {
            let first = walk.dirs.len();
            walk.dir(root, *source, 0, false);
            if *source == Source::Store {
                store_dirs.extend(walk.dirs.iter().skip(first).cloned());
            }
        }
        let mut parents = HashSet::new();
        for file in named {
            if file.is_dir() {
                let key = walk.key(&file);
                walk.named_roots.push(key);
                walk.dir(&file, Source::System, 0, true);
                continue;
            }
            if let Some(parent) = file.parent()
                && parents.insert(parent.to_path_buf())
            {
                walk.dirs.push((parent.to_path_buf(), modified(parent)));
            }
            walk.file(file, Source::System, true, true);
        }

        let mut files = HashMap::new();
        let mut read = false;
        // A cached file whose faces became hidden or listed.
        let mut relisted = false;
        // The font files to compare one by one, the app's folders and the font store first.
        let mut stamped: Vec<(bool, PathBuf, FileStamp)> = Vec::new();
        let walked = std::mem::take(&mut walk.files);
        for (path, key, source, first) in walked {
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            // Only regular files: opening a FIFO named like a font blocks until something writes to it.
            if !meta.is_file() {
                continue;
            }
            let hidden = hide_unnamed && source == Source::System && !walk.is_named(&key);
            let stamp = FileStamp::of(&meta);
            let (len, mtime) = (stamp.len, stamp.modified);
            let cached = state.files.remove(&path).filter(|c| {
                c.len == len && c.modified == mtime && c.faces.first().is_none_or(|face| face.info.indexed_stamp.for_fallback().is_some())
            });
            read |= cached.is_none();
            let mut faces = match cached {
                Some(c) => {
                    relisted |= c.faces.iter().any(|f| f.info.hidden != hidden);
                    c.faces
                }
                None if walk.explicitly_named_files.contains(&key) || scan::is_font_file(&path) || crate::suitcase::is_suitcase(&path) => {
                    let mut faces = scan::file_faces(&path, MAX_SCAN_READ, source);
                    stamp.record_parse(&path, &mut faces);
                    faces
                }
                None => continue,
            };
            for f in &mut faces {
                f.info.source = source;
                f.info.hidden = hidden;
            }
            // Also a file with no faces: one read while it was being written is read again once it changes.
            stamped.push((source == Source::System && !first, path.clone(), stamp));
            files.insert(path, Cached { len, modified: mtime, faces });
        }
        stamped.sort_by_key(|(later, ..)| *later);
        let stamped_files: Vec<(PathBuf, FileStamp)> = stamped.into_iter().take(MAX_STAMPED_FILES).map(|(_, p, s)| (p, s)).collect();
        // A rescan that read no file, lost none and hid or listed none keeps the index and its generation, so the
        // caches keyed on the generation (the picker's family infos and samples) stay.
        let unchanged = !read && !relisted && state.files.is_empty() && self.generation.load(Ordering::Acquire) > 0;
        let scanned: Option<Arc<[Face]>> = (!unchanged).then(|| {
            let mut by_path: Vec<(&PathBuf, &Cached)> = files.iter().collect();
            by_path.sort_by(|a, b| a.0.cmp(b.0));
            by_path.into_iter().flat_map(|(_, c)| c.faces.iter().cloned()).collect()
        });
        state.files = files;
        *lock(&self.stamp) = Stamp { app_dirs, dirs: walk.dirs, store_dirs, files: stamped_files, registered };
        let mut added = lock(&self.added);
        // Stored with `added` locked, as the publish below, so a view's index reads the scanned faces of the index it
        // is built over; and with the scan still locked, so a later scan's faces are never replaced by these.
        if let Some(scanned) = scanned {
            *lock(&self.scanned) = scanned;
        }
        drop(state);
        let read = self.read_pending(&mut added);
        let refreshed = refresh_added_files(&mut added);
        if !unchanged || read || refreshed {
            let scanned = self.scanned();
            self.publish(Index::build(&added.faces, &scanned));
        }
        self.pending.store(false, Ordering::Release);
        self.scans.fetch_add(1, Ordering::Release);
    }
}

/// The catalog as one scope sees it ([`Catalog::view`]): the scope's faces first, then the catalog's. A scoped face
/// supersedes a face of the catalog with its PostScript name, or with its family and style when either has no
/// PostScript name. Lookups follow [`Catalog`]'s rules over that set of faces.
#[derive(Clone)]
pub struct CatalogView {
    catalog: Arc<Catalog>,
    scope: ScopeId,
}

impl std::fmt::Debug for CatalogView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CatalogView").field("catalog", &self.catalog.id).field("scope", &self.scope).finish()
    }
}

impl CatalogView {
    fn index(&self) -> Arc<Index> {
        self.catalog.scoped_index(self.scope)
    }

    /// The scope it shows.
    pub fn scope(&self) -> ScopeId {
        self.scope
    }

    /// The [`Catalog::id`] of the catalog it shows.
    pub fn catalog_id(&self) -> u64 {
        self.catalog.id()
    }

    /// [`Catalog::is_ready`].
    pub fn is_ready(&self) -> bool {
        self.catalog.is_ready()
    }

    /// [`Catalog::families`] with the scope's families.
    pub fn families(&self) -> Arc<[String]> {
        Arc::clone(&self.index().families)
    }

    /// [`Catalog::listed_families`] with the scope's families.
    pub fn listed_families(&self) -> Arc<[String]> {
        Arc::clone(&self.index().listed)
    }

    /// Every face, the scope's first.
    pub fn faces(&self) -> Arc<[FaceInfo]> {
        Arc::clone(&self.index().infos)
    }

    /// [`Catalog::family`] in the scope.
    pub fn family(&self, name: &str) -> Option<String> {
        self.index().family_name(name)
    }

    /// [`Catalog::styles`] in the scope: the scope's faces of the family and the catalog's faces they don't supersede.
    pub fn styles(&self, family: &str) -> Vec<FaceInfo> {
        self.index().styles_of(family)
    }

    /// [`Catalog::versions`] in the scope.
    pub fn versions(&self, face: &FaceInfo) -> Vec<FaceInfo> {
        self.index().versions_of(face)
    }

    /// [`Catalog::resolve`] in the scope.
    pub fn resolve(&self, name: &str, style: &str) -> Option<(FaceInfo, Match)> {
        self.index().resolve_face(name, style)
    }

    /// [`Catalog::by_postscript_name`] in the scope.
    pub fn by_postscript_name(&self, name: &str) -> Option<FaceInfo> {
        self.index().postscript_face(name)
    }

    /// [`Catalog::load`].
    pub fn load(&self, face: &FaceInfo) -> Result<FontData, FontFileError> {
        self.catalog.load(face)
    }

    /// [`Catalog::load_within`].
    pub fn load_within(&self, face: &FaceInfo, max: u64) -> Result<FontData, FontFileError> {
        self.catalog.load_within(face, max)
    }

    /// [`Catalog::load_single`].
    pub fn load_single(&self, face: &FaceInfo) -> Result<FontData, FontFileError> {
        self.catalog.load_single(face)
    }

    /// [`Catalog::face_data`].
    pub fn face_data(&self, face: &FaceInfo) -> Result<FaceData, FontFileError> {
        self.catalog.face_data(face)
    }

    /// [`Catalog::load_family`] in the scope: the faces [`CatalogView::styles`] gives, loaded. A family the scope
    /// changes nothing of shares the catalog's load; one with faces of the scope, or with faces of the catalog a scoped
    /// face supersedes, is read on each call.
    pub fn load_family(&self, family: &str) -> Arc<[LoadedFace]> {
        let Some(name) = self.family(family) else { return Arc::from([]) };
        let styles = self.styles(&name);
        if styles == self.catalog.styles(&name) {
            return self.catalog.load_family(&name);
        }
        styles.into_iter().filter_map(|info| Some(LoadedFace { data: self.load(&info).ok()?, info })).collect()
    }

    /// Counts the changes lookups in the scope see: [`Catalog::generation`] plus a stamp of the scope's last change.
    /// It changes when either does and never goes back, [`Catalog::remove_scope`] included.
    pub fn generation(&self) -> u64 {
        let global = self.catalog.generation();
        global + lock(&self.catalog.added).scopes.get(&self.scope).map_or(0, |s| s.stamp)
    }
}

/// Stops a [`Catalog::watch`] when dropped.
#[must_use = "dropping a Watch stops it"]
pub struct Watch {
    stop: Arc<AtomicBool>,
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The files of one scan: each folder and file once, however links lead back to it.
struct Walk {
    ignore_case: bool,
    /// The keys of the confined folders ([`Catalog::set_confined_dirs`]).
    confined: Vec<PathBuf>,
    /// The keys of the app's folders and the font store, whose files a change check compares first.
    first: Vec<PathBuf>,
    seen_dirs: HashSet<PathBuf>,
    seen_files: HashSet<PathBuf>,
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
    /// Each file with its key, where it was found and whether it is in one of the `first`
    /// folders.
    files: Vec<(PathBuf, PathBuf, Source, bool)>,
}

impl Walk {
    fn key(&self, path: &Path) -> PathBuf {
        let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        if self.ignore_case { PathBuf::from(real.to_string_lossy().to_lowercase()) } else { real }
    }

    /// Whether the folder or file with `key` is inside a confined folder.
    fn confined(&self, key: &Path) -> bool {
        self.confined.iter().any(|dir| key.starts_with(dir))
    }

    /// Walks `dir` and its subfolders. With `named` (a folder a lister or the font service named) every file found in
    /// it counts as named, a link's target outside the folder included, and a folder the walk of the font folders
    /// already listed is listed again to mark its files.
    fn dir(&mut self, dir: &Path, source: Source, depth: usize, named: bool) {
        let key = self.key(dir);
        let confined = self.confined(&key);
        let new = self.seen_dirs.insert(key.clone());
        let newly_named = named && self.named_dirs.insert(key);
        if !new && !newly_named {
            return;
        }
        // Stamped before it is listed: a font installed meanwhile changes it after this.
        if new {
            self.dirs.push((dir.to_path_buf(), modified(dir)));
        }
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut paths: Vec<(PathBuf, bool)> = Vec::new();
        for e in entries.flatten() {
            // Listing a folder again to mark its files counts nothing more toward the limit.
            if new {
                self.entries += 1;
            }
            if self.entries > MAX_ENTRIES {
                break;
            }
            let path = e.path();
            let link = e.file_type().is_ok_and(|t| t.is_symlink());
            if link && confined && !self.confined(&self.key(&path)) {
                continue;
            }
            let is_dir = e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && path.is_dir()));
            paths.push((path, is_dir));
        }
        paths.sort();
        for (path, is_dir) in paths {
            if is_dir {
                if depth < MAX_DEPTH {
                    self.dir(&path, source, depth + 1, named);
                }
            } else {
                self.file(path, source, false, named);
            }
        }
    }

    /// Records the file at `path` once. `by_name` is a file a lister named, read whatever its name; `named` is one
    /// found in a folder a lister named.
    fn file(&mut self, path: PathBuf, source: Source, by_name: bool, named: bool) {
        let key = self.key(&path);
        let first = self.first.iter().any(|dir| key.starts_with(dir));
        if by_name || named {
            self.named_files.insert(key.clone());
        }
        if by_name {
            self.explicitly_named_files.insert(key.clone());
        }
        if self.seen_files.insert(key.clone()) {
            self.files.push((path, key, source, first));
        }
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
