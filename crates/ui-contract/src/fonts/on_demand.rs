//! On-demand font registration: a face for a script is read and added to the stack the
//! first time a visible character of that script has no glyph, instead of every candidate face
//! being installed up front. CJK copies can be fitted to each family's rows.

#[cfg(not(target_arch = "wasm32"))]
pub(super) mod files;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, TryLockError, Weak};

use craft_behavior::stable_id;
use craft_host::Wake;
#[cfg(not(target_arch = "wasm32"))]
use craft_host::target::Runtime;
use craft_i18n::Han;
use egui::{Context, FontData, FontDefinitions, FontFamily, Shape};
use skrifa::MetadataProvider as _;
use skrifa::raw::{FileRef, TableProvider as _};

use super::CjkRows;
use super::digest::unique;
use super::faces::{baseline_fallback, font_is_drawable_at_weight, is_text_face, set_weight};
use super::script::{EMOJI, MATH, SYMBOLS, script_of};
use super::stack::{cjk_ink_extent, fitted_name, into_row, is_cjk, row_face};
use crate::runtime::egui::fonts as egui_fonts;
use crate::runtime::egui::memory;
use crate::runtime::env::Env;
use crate::runtime::frame;

/// Candidate font files per script, most preferred first. Each is read only when a character of
/// that script is missing, at most [`MAX_SCRIPT_READS`] files per script and one face per pass.
/// Apps and tests plug in their own source: the system's fonts ([`SystemCandidates`]), a fixed
/// list, or none ([`NoCandidates`]) so a test never depends on the machine.
///
/// Scripts are ISO 15924 codes: `Hani` (ideographs, CJK punctuation and full-width forms), `Kana`,
/// `Hang`, `Bopo`, and the other scripts of [`craft_i18n::Script`] that need a face beyond the
/// Latin, Cyrillic and Greek of the app's own (`Thai`, `Arab`, `Deva`, ...).
pub trait FontCandidates: Send + Sync {
    /// Files that may cover `script` (ISO 15924), most preferred first. For Han the `han`
    /// preference orders the regional faces (Japanese before Simplified for a `ja` locale).
    fn files(&self, script: &str, han: Option<Han>) -> Vec<PathBuf>;
    /// The face index in `data` that maps `c` to a drawable glyph (or any mapped glyph for
    /// whitespace or invisible format characters); `None` when none covers it.
    fn covers(&self, data: &[u8], c: char) -> Option<u32>;
    /// A background lookup (fontconfig's CJK scan) is still running: the loader waits for the
    /// preferred script instead of falling through to another one.
    fn pending(&self) -> bool {
        false
    }
    /// Call `wake` once when the lookup that [`pending`](FontCandidates::pending) reports ends;
    /// at once when none is running. The loader asks once per lookup and requests a frame from
    /// it, so a pending lookup costs no timer.
    fn wake_when_ready(&self, wake: Wake) {
        wake.wake();
    }
}

/// The installed fonts as candidates: fontconfig on Linux, the font directories on macOS and
/// Windows (`craft_font_catalog::font_dirs`). Not on the web.
#[derive(Clone, Debug, Default)]
pub struct SystemCandidates;

impl FontCandidates for SystemCandidates {
    fn files(&self, script: &str, han: Option<Han>) -> Vec<PathBuf> {
        #[cfg(not(target_arch = "wasm32"))]
        if Runtime::current() != Runtime::Web {
            return files::files(script, han);
        }
        let _ = (script, han);
        Vec::new()
    }

    fn covers(&self, data: &[u8], c: char) -> Option<u32> {
        covering_face(data, c)
    }

    fn pending(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return Runtime::current() == Runtime::Native && files::pending();
        #[cfg(target_arch = "wasm32")]
        false
    }

    fn wake_when_ready(&self, wake: Wake) {
        #[cfg(not(target_arch = "wasm32"))]
        if Runtime::current() != Runtime::Web {
            return files::wake_when_ready(wake);
        }
        wake.wake();
    }
}

/// No candidates: text draws with the installed stack only (tests, the web build).
#[derive(Clone, Debug, Default)]
pub struct NoCandidates;

impl FontCandidates for NoCandidates {
    fn files(&self, _script: &str, _han: Option<Han>) -> Vec<PathBuf> {
        Vec::new()
    }

    fn covers(&self, _data: &[u8], _c: char) -> Option<u32> {
        None
    }
}

/// How many candidate files a script may read before the loader gives up on it (PhotoCraft's cap).
pub const MAX_SCRIPT_READS: usize = 6;

/// Skip absurdly large files: a corrupt or non-font path must not eat memory.
const MAX_FONT_BYTES: u64 = 128 << 20;

/// Weight applied to variable on-demand faces when registered (regular).
const REGISTER_WEIGHT: u16 = 400;

/// The faces read so far from a set of [`FontCandidates`], in the order they were needed. Every context whose fonts were
/// installed with a clone of it ([`super::UiFonts::on_demand_from`]) gets the same faces in the same order, whichever
/// context needed them, so a text has one size in all of them once they have caught up.
///
/// A character that several of the faces have is drawn by the first one read, so what a text looks like rests on their
/// order. An app that keeps the heights of rows between its runs keeps the order with them ([`to_bytes`](Self::to_bytes),
/// [`restore`](Self::restore)): then a text is as large in the next run as it was in this one.
#[derive(Clone)]
pub struct OnDemandFaces(Arc<Shelf>);

struct Shelf {
    name: Mutex<ShelfName>,
    candidates: Arc<dyn FontCandidates>,
    read: Mutex<FilesRead>,
}

/// What stands for the faces of a shelf. It has a lock of its own, as another thread can hold the faces for as long as it
/// takes to read a file.
#[derive(Clone, Copy, PartialEq)]
struct ShelfName {
    /// Stands for the faces and their order. In another run only a shelf that was restored from this one has it.
    id: u64,
    /// How many faces there are.
    count: u32,
    /// Stands for the Han preference of the loader made last with the shelf; `None` before there was one.
    han: Option<u64>,
}

/// What a shelf has read. A face stays at its place.
#[derive(Default)]
struct FilesRead {
    faces: Vec<ShelfFace>,
    /// Scripts tried so far and how many files each has read. A script that ran out of
    /// candidates counts [`MAX_SCRIPT_READS`].
    reads: Vec<(String, usize)>,
    /// Face counts learned when reading candidate files, so a path is skipped once all its faces are there.
    face_counts: Vec<(PathBuf, u32)>,
}

/// A face as it is before it is fitted to a context's rows. Its bytes are shared with every context that has it.
#[derive(Clone)]
struct ShelfFace {
    path: PathBuf,
    data: FontData,
    /// `None` for a face taken over from another shelf.
    choice: Option<Choice>,
}

/// Why a face was read. While this and its file are the same, the face would be read again for the same character.
#[derive(Clone, PartialEq)]
struct Choice {
    script: String,
    /// Stands for the Han preference.
    han: u64,
    /// Stands for the candidates of the script that come before the file.
    before: u64,
}

impl Choice {
    fn new(candidates: &[PathBuf], path: &Path, script: &str, han: Option<Han>) -> Self {
        let before = candidates.iter().take_while(|candidate| *candidate != path);
        Choice { script: script.to_owned(), han: han_id(han), before: stable_id(before.map(|path| path.as_os_str().as_encoded_bytes())) }
    }
}

fn han_id(han: Option<Han>) -> u64 {
    stable_id([format!("{han:?}")])
}

impl ShelfFace {
    fn is(&self, path: &Path, index: u32) -> bool {
        self.path == path && self.data.index == index
    }
}

impl OnDemandFaces {
    /// No faces yet, to be read from `candidates`.
    pub fn new(candidates: Arc<dyn FontCandidates>) -> Self {
        let name = Mutex::new(ShelfName { id: unique(), count: 0, han: None });
        OnDemandFaces(Arc::new(Shelf { name, candidates, read: Mutex::default() }))
    }

    /// Which faces were read and in which order, for [`restore`](Self::restore) in a later run. It names their files and has
    /// none of their data. Empty where there is nothing to restore: no face, or some that were chosen for another language
    /// of the interface.
    pub fn to_bytes(&self) -> Vec<u8> {
        let read = self.0.read.lock().unwrap_or_else(PoisonError::into_inner);
        let name = self.name();
        let saved = |face: &ShelfFace| {
            let choice = face.choice.clone().filter(|choice| name.han == Some(choice.han))?;
            Some(SavedFace { path: face.path.to_str()?.to_owned(), index: face.data.index, stamp: file_stamp(&face.path)?, choice })
        };
        let faces: Option<Vec<SavedFace>> = read.faces.iter().map(saved).collect();
        faces.filter(|faces| !faces.is_empty()).map_or_else(Vec::new, |faces| order::to_bytes(name.id, &faces))
    }

    /// Reads the faces of an earlier run, in their order, from what [`to_bytes`](Self::to_bytes) gave there. It reads the
    /// files, so call it from a job. Whether the shelf is now the one of that run: it is not where the bytes are damaged,
    /// where another face would be read now (a font was changed, removed or installed, or the interface has another
    /// language), or where this shelf has read a face already that was not the next one there. Then nothing is changed.
    pub fn restore(&self, bytes: &[u8]) -> bool {
        let Some((id, saved)) = order::from_bytes(bytes) else { return false };
        let han = self.name().han;
        if saved.iter().any(|face| han.is_some_and(|han| han != face.choice.han)) {
            return false;
        }
        let Some(faces) = saved.iter().map(|face| face.read(&*self.0.candidates)).collect::<Option<Vec<_>>>() else { return false };
        let mut read = self.0.read.lock().unwrap_or_else(PoisonError::into_inner);
        let goes_on = read.faces.len() <= faces.len() && read.faces.iter().zip(&faces).all(|(own, (face, _))| own.is(&face.path, face.data.index));
        if !goes_on {
            return false;
        }
        let there = read.faces.len();
        for (face, count) in faces.into_iter().skip(there) {
            read.record_face_count(&face.path, count);
            read.faces.push(face);
        }
        let mut name = self.0.name.lock().unwrap_or_else(PoisonError::into_inner);
        name.id = id;
        name.count = read.count();
        true
    }

    fn name(&self) -> ShelfName {
        *self.0.name.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Notes that a loader with the preference `han` uses the shelf. Faces that were restored for another one, and that no
    /// loader has used, are not what it would read.
    fn used_for(&self, han: Option<Han>) {
        let han = han_id(han);
        let is_first = self.name().han.is_none();
        if is_first {
            let mut read = self.0.read.lock().unwrap_or_else(PoisonError::into_inner);
            if read.faces.iter().any(|face| face.choice.as_ref().is_some_and(|choice| choice.han != han)) {
                *read = FilesRead::default();
                let mut name = self.0.name.lock().unwrap_or_else(PoisonError::into_inner);
                (name.id, name.count) = (unique(), 0);
            }
        }
        self.0.name.lock().unwrap_or_else(PoisonError::into_inner).han = Some(han);
    }

    /// Adds `face` to `read`, which is what this shelf has read.
    fn push(&self, read: &mut FilesRead, face: ShelfFace) {
        read.faces.push(face);
        self.0.name.lock().unwrap_or_else(PoisonError::into_inner).count = read.count();
    }

    /// What was read, or `None` while another context reads a file.
    fn try_read(&self) -> Option<MutexGuard<'_, FilesRead>> {
        match self.0.read.try_lock() {
            Ok(read) => Some(read),
            Err(TryLockError::Poisoned(read)) => Some(read.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }
}

impl std::fmt::Debug for OnDemandFaces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let paths = self.try_read().map(|read| read.faces.iter().map(|face| face.path.clone()).collect::<Vec<_>>());
        f.debug_tuple("OnDemandFaces").field(&paths).finish()
    }
}

/// A face as [`OnDemandFaces::to_bytes`] names it.
struct SavedFace {
    path: String,
    index: u32,
    /// The length of the file and when it was changed.
    stamp: [u64; 2],
    choice: Choice,
}

impl SavedFace {
    /// The face with the number of faces in its file, if it would be read now as it was then.
    fn read(&self, candidates: &dyn FontCandidates) -> Option<(ShelfFace, u32)> {
        let path = PathBuf::from(&self.path);
        let Choice { script, han, .. } = &self.choice;
        let han = [None, Some(Han::Simplified), Some(Han::Traditional), Some(Han::HongKong), Some(Han::Japanese), Some(Han::Korean)]
            .into_iter()
            .find(|known| han_id(*known) == *han)?;
        // While a lookup runs, the list can lack files that it has later.
        let is_chosen = || Choice::new(&candidates.files(script, han), &path, script, han) == self.choice;
        if file_stamp(&path)? != self.stamp || !(is_chosen() || (is_cjk(script) && candidates.pending())) {
            return None;
        }
        let bytes = read_font(&path)?;
        let count = file_face_count(&bytes).filter(|count| self.index < *count)?;
        if !face_is_readable(&bytes, self.index) {
            return None;
        }
        Some((ShelfFace { data: registered_data(bytes, self.index), path, choice: Some(self.choice.clone()) }, count))
    }
}

/// The length of a file and when it was changed, in nanoseconds since 1970.
fn file_stamp(path: &Path) -> Option<[u64; 2]> {
    let meta = std::fs::metadata(path).ok()?;
    let changed = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?;
    Some([meta.len(), u64::try_from(changed.as_nanos()).ok()?])
}

/// The data that a face is registered with.
fn registered_data(bytes: Vec<u8>, index: u32) -> FontData {
    let mut data = FontData::from_owned(bytes);
    data.index = index;
    set_weight(&mut data, REGISTER_WEIGHT);
    baseline_fallback(data)
}

/// The saved form of a shelf's order: a magic, a version, the shelf's number, the faces with their lengths before each part,
/// and a digest of all before it. It is little-endian.
mod order {
    use super::{Choice, SavedFace};
    use sha2::{Digest as _, Sha256};

    const MAGIC: [u8; 10] = *b"CRFTFACES\x01";
    const DIGEST: usize = 32;

    pub(super) fn to_bytes(id: u64, faces: &[SavedFace]) -> Vec<u8> {
        let mut bytes = Vec::from(MAGIC);
        bytes.extend(id.to_le_bytes());
        for SavedFace { path, index, stamp, choice } in faces {
            for text in [path, &choice.script] {
                bytes.extend((text.len() as u64).to_le_bytes());
                bytes.extend(text.as_bytes());
            }
            for number in [u64::from(*index), stamp[0], stamp[1], choice.han, choice.before] {
                bytes.extend(number.to_le_bytes());
            }
        }
        let digest: [u8; DIGEST] = Sha256::digest(&bytes).into();
        bytes.extend(digest);
        bytes
    }

    /// `None` for bytes that are not whole. Any are safe to give.
    pub(super) fn from_bytes(bytes: &[u8]) -> Option<(u64, Vec<SavedFace>)> {
        let (body, digest) = bytes.split_last_chunk::<DIGEST>()?;
        if <[u8; DIGEST]>::from(Sha256::digest(body)) != *digest {
            return None;
        }
        let mut rest = body.strip_prefix(&MAGIC)?;
        let id = number(&mut rest)?;
        let mut faces = Vec::new();
        while !rest.is_empty() {
            let (path, script) = (text(&mut rest)?, text(&mut rest)?);
            let index = u32::try_from(number(&mut rest)?).ok()?;
            let stamp = [number(&mut rest)?, number(&mut rest)?];
            let choice = Choice { script, han: number(&mut rest)?, before: number(&mut rest)? };
            faces.push(SavedFace { path, index, stamp, choice });
        }
        Some((id, faces))
    }

    fn number(rest: &mut &[u8]) -> Option<u64> {
        let (number, after) = rest.split_first_chunk::<8>()?;
        *rest = after;
        Some(u64::from_le_bytes(*number))
    }

    fn text(rest: &mut &[u8]) -> Option<String> {
        let length = usize::try_from(number(rest)?).ok()?;
        let (text, after) = rest.split_at_checked(length)?;
        *rest = after;
        String::from_utf8(text.to_vec()).ok()
    }
}

impl FilesRead {
    fn count(&self) -> u32 {
        u32::try_from(self.faces.len()).unwrap_or(u32::MAX)
    }

    fn has(&self, path: &Path, index: u32) -> bool {
        self.faces.iter().any(|face| face.is(path, index))
    }

    fn has_all_of(&self, path: &Path) -> bool {
        let Some((_, total)) = self.face_counts.iter().find(|(p, _)| p == path) else {
            return false;
        };
        let there = self.faces.iter().filter(|face| face.path == path && face.data.index < *total).count();
        there >= usize::try_from(*total).unwrap_or(usize::MAX)
    }

    fn record_face_count(&mut self, path: &Path, count: u32) {
        match self.face_counts.iter_mut().find(|(p, _)| p == path) {
            Some((_, total)) => *total = count,
            None => self.face_counts.push((path.to_path_buf(), count)),
        }
    }

    fn reads_of(&self, script: &str) -> usize {
        self.reads.iter().find(|(s, _)| s == script).map_or(0, |(_, n)| *n)
    }

    /// Whether a face for `c` may still be found.
    fn wants(&self, c: char) -> bool {
        face_script(c).is_some_and(|script| self.reads_of(script) < MAX_SCRIPT_READS)
    }

    fn count_read(&mut self, script: &str) {
        self.set_reads(script, self.reads_of(script) + 1);
    }

    fn set_reads(&mut self, script: &str, reads: usize) {
        match self.reads.iter_mut().find(|(s, _)| s == script) {
            Some((_, n)) => *n = reads,
            None => self.reads.push((script.to_owned(), reads)),
        }
    }
}

/// The faces a context has from its shelf, as its text layout uses them.
pub(crate) struct ShelfUse {
    /// Stands for the faces and their order. Two contexts with one `id` have the same faces as far as both have them.
    pub(crate) id: u64,
    /// The names of each face's copies.
    pub(crate) faces: Vec<Vec<String>>,
    /// How many faces the shelf has, whose order `id` stands for in every run; `None` where the context has another order.
    pub(crate) coming: Option<u32>,
}

/// The loader that registers faces on demand, kept in the context's runtime store. A host installs one with
/// [`OnDemandFonts::install`].
///
/// After each pass it looks for a missing glyph among the shapes drawn and the texts measured
/// ([`FontsMeasure`](crate::primitives::FontsMeasure)), picks the script of the first such
/// character, has a job ([`InstallSpec::jobs`](crate::runtime::InstallSpec::jobs)) read that script's candidates until one
/// covers it, and registers that face after the craft faces of every family (lowest priority, so it follows the stack's own chain). It keeps
/// the registration until the definitions drop the face and refits CJK copies when their rows change.
///
/// The baseline copies used to refit CJK faces share their font bytes with egui. Memory is bounded by
/// `MAX_FONT_BYTES` per file and [`MAX_SCRIPT_READS`] files per script. In a collection the face is chosen by
/// character-map coverage, then by the Han region's family, and a face whose tables are malformed is skipped.
pub struct OnDemandFonts {
    shelf: OnDemandFaces,
    han: Option<Han>,
    registered: Vec<RegisteredFace>,
    /// Stands for the order of `registered` where it is not the shelf's, for a face carried over from another loader.
    own_order: Option<u64>,
    /// The name of a face from another loader that egui still adds.
    taken: Option<String>,
    /// Characters without a face in measured texts.
    measured: Vec<char>,
    /// Goes to another number with each change of `used`.
    generation: u64,
    used: Arc<ShelfUse>,
    /// The name of the shelf in `used`.
    named: ShelfName,
    /// Skips scanning a pass whose shapes may have used the previous definitions after an install or refit.
    skip_pass: bool,
    /// A face was registered by the last pass; egui adds it at the start of the next one.
    adding: bool,
    /// The candidates were asked to wake the UI when their running lookup ends.
    waiting: bool,
    /// Whether a job looks for a face.
    reading: Arc<AtomicBool>,
    /// How rows treat the CJK faces it registers ([`OnDemandFonts::cjk_rows`]).
    cjk_rows: CjkRows,
}

/// A registered file and the font copies added to the context.
struct RegisteredFace {
    name: String,
    base_name: String,
    path: PathBuf,
    index: u32,
    /// The script it was read for.
    script: Option<String>,
    copies: Vec<String>,
    /// The CJK face on the baseline before fitting, sharing its bytes with the installed copies.
    baseline: Option<FontData>,
    /// The row faces used to place the CJK copies, without retaining their data.
    rows: Vec<(FontFamily, Option<Weak<FontData>>)>,
}

impl RegisteredFace {
    /// Whether an installed copy needs different rows or must return to the baseline as the family lead.
    fn stale(&self, definitions: &FontDefinitions, cjk_rows: CjkRows) -> bool {
        if !self.copies.iter().any(|name| definitions.font_data.contains_key(name)) {
            return false;
        }
        if self.rows.is_empty() {
            return cjk_rows == CjkRows::Fit;
        }
        cjk_rows != CjkRows::Fit
            || definitions.families.len() != self.rows.len()
            || self.rows.iter().any(|(family, old)| {
                let Some(chain) = definitions.families.get(family) else {
                    return true;
                };
                if chain.first().is_some_and(|name| self.copies.contains(name)) {
                    return old.is_some();
                }
                let active = row_face(definitions, family);
                match old {
                    Some(old) => active.is_none_or(|row| !std::ptr::eq(old.as_ptr(), Arc::as_ptr(row))),
                    None => active.is_some(),
                }
            })
    }
}

impl OnDemandFonts {
    /// A loader over `candidates`, with the Han preference of the effective locale.
    pub fn new(candidates: Arc<dyn FontCandidates>, han: Option<Han>) -> Self {
        OnDemandFonts::from_shelf(OnDemandFaces::new(candidates), han)
    }

    /// A loader that takes the faces of `shelf` and adds those it needs beyond them.
    pub(super) fn from_shelf(shelf: OnDemandFaces, han: Option<Han>) -> Self {
        shelf.used_for(han);
        OnDemandFonts {
            named: shelf.name(),
            shelf,
            han,
            registered: Vec::new(),
            own_order: None,
            taken: None,
            measured: Vec::new(),
            generation: 0,
            used: Arc::new(ShelfUse { id: 0, faces: Vec::new(), coming: None }),
            skip_pass: false,
            adding: false,
            waiting: false,
            reading: Arc::default(),
            cjk_rows: CjkRows::default(),
        }
    }

    /// Notes that `registered` or the shelf changed.
    fn changed(&mut self) {
        self.named = self.shelf.name();
        let of = self.own_order.unwrap_or(self.named.id);
        let id = stable_id([&of.to_le_bytes()[..], format!("{:?}", self.cjk_rows).as_bytes()]);
        // The copy on the baseline, which documents use, is called by the base name.
        let names = |face: &RegisteredFace| {
            let base = (!face.copies.contains(&face.base_name)).then(|| face.base_name.clone());
            face.copies.iter().cloned().chain(base).collect()
        };
        let faces = self.registered.iter().map(names).collect();
        self.used = Arc::new(ShelfUse { id, faces, coming: self.own_order.is_none().then_some(self.named.count) });
        self.generation = unique();
    }

    /// Sets whether CJK text fallbacks try to fit each family's first face's rows
    /// ([`CjkRows::Fit`], the default) or keep their own metrics ([`CjkRows::Grow`]).
    /// [`super::UiFonts::install`] passes the stack's setting.
    pub fn cjk_rows(mut self, rows: CjkRows) -> Self {
        self.cjk_rows = rows;
        self
    }

    /// Installs the loader on `ctx`, carrying over a queued CJK face that may need to be refitted.
    pub fn install(mut self, ctx: &Context) {
        self.skip_pass = true;
        memory::with::<Loader, _>(ctx, |loader| {
            // egui applies a queued insertion after the replacement definitions.
            if let Some(mut old) = loader.0.take()
                && old.adding
                && let Some(face) = old.registered.pop()
            {
                match &face.baseline {
                    Some(data) if self.cjk_rows == CjkRows::Fit || !face.rows.is_empty() => {
                        self.own_order = self.order_with(&face, data);
                        self.registered.push(face);
                        self.adding = true;
                    }
                    _ => self.taken = Some(face.base_name),
                }
            }
            self.changed();
            loader.0 = Some(self);
        });
        egui_fonts::ensure_plugin(ctx);
        // Text on screen keeps its look when a face comes, through faces that are served.
        egui_fonts::ensure_served(ctx);
    }

    /// What stands for the order of the faces when `face`, which is `data` before it is fitted, comes first: `None` where
    /// that is the shelf's order. A shelf without a face takes it.
    fn order_with(&self, face: &RegisteredFace, data: &FontData) -> Option<u64> {
        let Some(mut read) = self.shelf.try_read() else { return Some(unique()) };
        if read.faces.is_empty() {
            self.shelf.push(&mut read, ShelfFace { path: face.path.clone(), data: data.clone(), choice: None });
        }
        (!read.faces.first().is_some_and(|first| first.is(&face.path, face.index))).then(unique)
    }

    /// The first character with no glyph among `shapes` and the texts measured, if any: what the next pass loads for.
    /// Only characters of scripts that still have candidates to read count.
    fn missing_char(&mut self, ctx: &Context, read: &FilesRead, shapes: &[egui::epaint::ClippedShape]) -> Option<char> {
        fn collect(shape: &Shape, out: &mut Vec<char>, wanted: &dyn Fn(char) -> bool) {
            match shape {
                Shape::Text(t) => {
                    let text = &t.galley.job.text;
                    if !text.is_ascii() {
                        for c in text.chars().filter(|c| wanted(*c)) {
                            if out.len() >= 256 {
                                return;
                            }
                            if !out.contains(&c) {
                                out.push(c);
                            }
                        }
                    }
                }
                Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out, wanted)),
                Shape::PaintChunk(shapes) => shapes.iter().for_each(|clipped| collect(&clipped.shape, out, wanted)),
                _ => {}
            }
        }
        let mut chars = Vec::new();
        for shape in shapes {
            collect(&shape.shape, &mut chars, &|c| read.wants(c));
        }
        // Those that were measured stay until they have a glyph or nothing is left to read for them.
        self.measured.retain(|c| read.wants(*c) && egui_fonts::first_without_glyph(ctx, [*c]).is_some());
        egui_fonts::first_without_glyph(ctx, chars).or_else(|| self.measured.first().copied())
    }

    /// Whether the stack was reinstalled since the last face was registered: egui's definitions
    /// no longer hold it.
    fn faces_dropped(&self, ctx: &Context) -> bool {
        let Some(face) = self.registered.first() else { return false };
        !self.adding && !egui_fonts::has_face(ctx, &face.name)
    }

    /// Starts a job that looks for a face for `c`, so no pass waits for a font file. It puts the face on the shelf and wakes
    /// the UI.
    fn look_for(&mut self, ctx: &Context, c: char, script: &'static str) {
        let candidates = &self.shelf.0.candidates;
        let pending = is_cjk(script) && candidates.pending();
        if pending && !self.waiting {
            let ctx = ctx.clone();
            candidates.wake_when_ready(Wake::new(move || egui_fonts::wake(&ctx)));
        }
        self.waiting = pending;
        self.reading.store(true, Ordering::Release);
        let mut done = Done { reading: Arc::clone(&self.reading), ctx: Some(ctx.clone()) };
        let (shelf, han, known) = (self.shelf.clone(), self.han, self.shelf.name().count);
        let job = move || {
            let mut read = shelf.0.read.lock().unwrap_or_else(PoisonError::into_inner);
            // Another context can have read the face meanwhile.
            if read.count() != known {
                return;
            }
            let face = shelf.next_face(&mut read, c, script, han, pending);
            if let Some(face) = face {
                shelf.push(&mut read, face);
            } else if pending {
                // The lookup's wake requests the next frame.
                done.ctx = None;
            }
            drop(read);
            drop(done);
        };
        Env::jobs_of(ctx).spawn("craft-font", Box::new(job));
    }
}

/// Ends the search of a job, also of one that was never run.
struct Done {
    reading: Arc<AtomicBool>,
    /// Woken at the end.
    ctx: Option<Context>,
}

impl Drop for Done {
    fn drop(&mut self) {
        self.reading.store(false, Ordering::Release);
        if let Some(ctx) = &self.ctx {
            egui_fonts::wake(ctx);
        }
    }
}

impl OnDemandFaces {
    /// The next face to register for `c`: the first unread candidate of its script whose
    /// character map has it. `None` when nothing is left, or while a lookup that is `pending` may still
    /// add candidates for the preferred script.
    fn next_face(&self, read: &mut FilesRead, c: char, script: &'static str, han: Option<Han>, pending: bool) -> Option<ShelfFace> {
        let candidates = &self.0.candidates;
        let cjk = is_cjk(script);
        let reads_before = read.reads_of(script);
        let region = match script {
            "Kana" => Some(Han::Japanese),
            "Hang" => Some(Han::Korean),
            "Bopo" => Some(Han::Traditional),
            _ => han,
        };
        let files = candidates.files(script, han);
        for path in files.iter().cloned() {
            if read.reads_of(script) >= MAX_SCRIPT_READS {
                break;
            }
            if read.has_all_of(&path) {
                continue;
            }
            let Some(bytes) = read_font(&path) else { continue };
            // A file with a registered face is read again only for its other faces; like the skip
            // it replaces, that read uses up none of the script's bound.
            if !read.faces.iter().any(|face| face.path == path) {
                read.count_read(script);
            }
            let Some(face_count) = file_face_count(&bytes) else {
                continue;
            };
            read.record_face_count(&path, face_count);
            let Some(mut index) = candidates.covers(&bytes, c) else { continue };
            if let Some(region) = region.filter(|_| cjk)
                && let Some(regional) = regional_face(&bytes, c, region)
            {
                index = regional;
            }
            if read.has(&path, index) {
                continue;
            }
            if !face_is_readable(&bytes, index) {
                continue;
            }
            let choice = Some(Choice::new(&files, &path, script, han));
            return Some(ShelfFace { path, data: registered_data(bytes, index), choice });
        }
        if pending {
            // The lookup may add a better candidate: try again, reading the same files.
            read.set_reads(script, reads_before);
            return None;
        }
        log::info!("UI font fallback: no installed font covers {script}");
        read.set_reads(script, MAX_SCRIPT_READS);
        None
    }
}

impl OnDemandFonts {
    /// What a pass leaves to do: registers the next face of the shelf that the context lacks, or else reads one for the
    /// first character without a glyph.
    fn scan(&mut self, ctx: &Context, shapes: &[egui::epaint::ClippedShape]) {
        if std::mem::take(&mut self.skip_pass) {
            egui_fonts::wake(ctx);
            return;
        }
        if self.faces_dropped(ctx) {
            self.registered.clear();
            self.own_order = None;
            self.changed();
            egui_fonts::wake(ctx);
            return;
        }
        if self.reading.load(Ordering::Acquire) {
            return;
        }
        let shelf = self.shelf.clone();
        let Some(read) = shelf.try_read() else {
            egui_fonts::wake(ctx);
            return;
        };
        if self.add_next(ctx, &read) {
            return;
        }
        let missing = self.missing_char(ctx, &read, shapes);
        drop(read);
        let Some((c, script)) = missing.and_then(|c| Some((c, face_script(c)?))) else { return };
        self.look_for(ctx, c, script);
        // A job that ran at once has the face by now.
        if !self.reading.load(Ordering::Acquire)
            && let Some(read) = shelf.try_read()
        {
            self.add_next(ctx, &read);
        }
    }

    /// Registers the first face of the shelf that the context lacks. Whether there was one.
    fn add_next(&mut self, ctx: &Context, read: &FilesRead) -> bool {
        let lacks = |face: &&ShelfFace| !self.registered.iter().any(|known| face.is(&known.path, known.index));
        let next = read.faces.iter().find(lacks);
        if let Some(face) = next {
            self.add(ctx, face);
        }
        next.is_some()
    }

    /// Registers `face` after the others. egui adds it at the start of the next pass.
    fn add(&mut self, ctx: &Context, face: &ShelfFace) {
        // A queued face carried over from a replaced loader can still use a later slot.
        let mut slot = self.registered.len();
        let mut name = format!("on-demand-{slot}");
        while self.taken.as_ref() == Some(&name) || self.registered.iter().any(|face| face.base_name == name) {
            slot += 1;
            name = format!("on-demand-{slot}");
        }
        let script = face.choice.as_ref().map(|choice| choice.script.clone());
        let face = RegisteredFace { script, ..register(ctx, name, face.path.clone(), face.data.clone(), self.cjk_rows, None) };
        log::info!("UI font fallback: registered {} (face {}) as {}", face.path.display(), face.index, face.name);
        self.registered.push(face);
        self.adding = true;
        self.changed();
        egui_fonts::wake(ctx);
    }
}

/// The context's loader, if one is installed.
#[derive(Default)]
struct Loader(Option<OnDemandFonts>);

/// The characters asked for on another thread while the loader is out of the store; `None` while it is not.
#[derive(Default)]
struct Late(Option<Vec<char>>);

/// The faces of the window's shelf in a context that has the window's fonts and no loader.
#[derive(Default)]
struct Given((u64, Option<Arc<ShelfUse>>));

fn with_loader(ctx: &Context, run: impl FnOnce(&mut OnDemandFonts)) {
    // Before the loader is out, so no character that another thread asks for falls between.
    memory::with::<Late, _>(ctx, |late| late.0 = Some(Vec::new()));
    let Some(mut loader) = memory::with::<Loader, _>(ctx, |loader| loader.0.take()) else {
        memory::with::<Late, _>(ctx, |late| late.0 = None);
        return;
    };
    run(&mut loader);
    memory::with::<Loader, _>(ctx, |slot| {
        if slot.0.is_none() {
            slot.0 = Some(loader);
        }
    });
    let late = memory::with::<Late, _>(ctx, |late| late.0.take()).unwrap_or_default();
    ask(ctx, &late);
}

/// Refits stale CJK copies before layout using the registered faces' baseline data, preserving their fallback order.
pub(crate) fn before_pass(ctx: &Context) {
    with_loader(ctx, |loader| {
        // egui applies queued insertions before the begin-pass hook.
        loader.adding = false;
        if !loader.registered.iter().any(|face| face.baseline.is_some()) {
            return;
        }
        let replacement = ctx.fonts(|fonts| {
            let definitions = fonts.definitions();
            let stale: Vec<_> = loader
                .registered
                .iter()
                .enumerate()
                .filter_map(|(slot, face)| Some((slot, face.baseline.as_ref().filter(|_| face.stale(definitions, loader.cjk_rows))?.clone())))
                .collect();
            (!stale.is_empty()).then(|| (definitions.clone(), stale))
        });
        if let Some((mut definitions, stale)) = replacement {
            for (slot, data) in stale {
                let face = &mut loader.registered[slot];
                let updated = register(ctx, face.base_name.clone(), face.path.clone(), data, loader.cjk_rows, Some((&mut definitions, &face.copies)));
                for name in face.copies.iter().filter(|name| !updated.copies.contains(name)) {
                    definitions.font_data.remove(name);
                }
                *face = RegisteredFace { script: face.script.take(), ..updated };
            }
            loader.changed();
            egui_fonts::set_definitions(ctx, definitions);
            loader.skip_pass = true;
            egui_fonts::wake(ctx);
        }
    });
}

/// Runs the installed loader after a pass that painted `shapes`. The loader is out of the store while it runs, so it
/// reads and writes the context without holding the store's lock.
pub(crate) fn after_pass(ctx: &Context, shapes: &[egui::epaint::ClippedShape]) {
    with_loader(ctx, |loader| loader.scan(ctx, shapes));
}

/// The faces the context has from its shelf, with a number that changes with them. `None` and 0 without a loader.
pub(crate) fn shelf_use(ctx: &Context) -> (u64, Option<Arc<ShelfUse>>) {
    let own = memory::with::<Loader, _>(ctx, |loader| {
        let loader = loader.0.as_mut()?;
        // Another context read a face, or the faces of an earlier run were restored.
        if loader.named != loader.shelf.name() {
            loader.changed();
        }
        Some((loader.generation, Some(Arc::clone(&loader.used))))
    });
    own.unwrap_or_else(|| memory::with::<Given, _>(ctx, |given| given.0.clone()))
}

/// Whether the loader of `ctx` reads its faces from `faces`; true without a loader.
pub(crate) fn reads_from(ctx: &Context, faces: &OnDemandFaces) -> bool {
    memory::with::<Loader, _>(ctx, |loader| loader.0.as_ref().is_none_or(|loader| Arc::ptr_eq(&loader.shelf.0, &faces.0)))
}

/// Tells `ctx`, which has the fonts of another context and no loader, what [`shelf_use`] says of that one.
pub(crate) fn give_shelf_use(ctx: &Context, shelf: (u64, Option<Arc<ShelfUse>>)) {
    memory::with::<Given, _>(ctx, |given| given.0 = shelf);
}

/// Has the loader read faces for `chars`, which a measured text has and no face draws. Callable from any thread.
pub(crate) fn ask(ctx: &Context, chars: &[char]) {
    if chars.is_empty() {
        return;
    }
    let waits = memory::with::<Late, _>(ctx, |late| {
        let Some(late) = &mut late.0 else { return false };
        late.extend(chars.iter().take(256_usize.saturating_sub(late.len())));
        true
    });
    if waits {
        return;
    }
    let is_new = memory::with::<Loader, _>(ctx, |loader| {
        let Some(loader) = &mut loader.0 else { return false };
        let before = loader.measured.len();
        let shelf = loader.shelf.clone();
        let read = shelf.try_read();
        for c in chars {
            let wants = read.as_ref().map_or_else(|| face_script(*c).is_some(), |read| read.wants(*c));
            if wants && loader.measured.len() < 256 && !loader.measured.contains(c) {
                loader.measured.push(*c);
            }
        }
        loader.measured.len() > before
    });
    if is_new {
        egui_fonts::wake(ctx);
    }
}

/// What stands for the faces on their way to `ctx` for those of `chars` that no face draws in `drawn_in`, a context with the
/// same fonts. They are asked for.
///
/// One for each script, and another one once a face for it came: whoever waits for this one is done then, and can still lack
/// the next. One stands for the system's fonts while the first look at them goes on.
pub(crate) fn awaited(ctx: &Context, drawn_in: &Context, chars: impl IntoIterator<Item = char>) -> Vec<u64> {
    let is_indexing = super::system::is_awaited();
    let can_come = |c: &char| !c.is_ascii() && (face_script(*c).is_some() || (is_indexing && script_of(*c).is_some()));
    let chars: Vec<char> = chars.into_iter().filter(can_come).collect();
    let missing = if chars.is_empty() { chars } else { egui_fonts::without_glyph(drawn_in, chars) };
    if missing.is_empty() {
        return Vec::new();
    }
    ask(ctx, &missing);
    let mut awaited = memory::with::<Loader, _>(ctx, |loader| {
        let Some(loader) = &loader.0 else { return Vec::new() };
        // While a file is read nobody knows what it has.
        let read = loader.shelf.try_read();
        let mut scripts: Vec<(&'static str, char)> = Vec::new();
        for c in &missing {
            if let Some(script) = face_script(*c).filter(|script| scripts.iter().all(|(known, _)| known != script)) {
                scripts.push((script, *c));
            }
        }
        let comes = |(script, c): &(&str, char)| {
            let is_next = |face: &ShelfFace| {
                face.choice.as_ref().is_some_and(|choice| choice.script == *script)
                    && !loader.registered.iter().any(|known| face.is(&known.path, known.index))
            };
            read.as_ref().is_none_or(|read| read.wants(*c) || read.faces.iter().any(is_next))
        };
        let number = |(script, _): (&'static str, char)| {
            let came = loader.registered.iter().filter(|face| face.script.as_deref() == Some(script)).count();
            stable_id([script.as_bytes(), &came.to_le_bytes()])
        };
        scripts.into_iter().filter(comes).map(number).collect()
    });
    if is_indexing {
        awaited.push(stable_id(["the system's fonts"]));
    }
    awaited
}

/// The characters that rows measured by their items lack, each with when it was last of use.
#[derive(Default)]
struct RowsLack(HashMap<u64, (Vec<char>, f64)>);

/// How long, in seconds, what a row lacks is kept: longer than it waits for it.
const LACKS: f64 = 4.0;

/// Keeps that the row `row` lacks faces for `chars`, as [`loading_ahead`] found them.
pub(crate) fn row_lacks(ctx: &Context, row: u64, chars: Vec<char>) {
    if chars.is_empty() {
        return;
    }
    let now = frame::clock(ctx);
    memory::with::<RowsLack, _>(ctx, |rows| {
        rows.0.retain(|_, (_, at)| now - *at < LACKS);
        rows.0.insert(row, (chars, now));
    });
}

/// [`awaited`] for the row `row`, by what it [lacks](row_lacks).
pub(crate) fn awaited_by_row(ctx: &Context, row: u64) -> Vec<u64> {
    let now = frame::clock(ctx);
    let chars = memory::with::<RowsLack, _>(ctx, |rows| {
        let (chars, at) = rows.0.get_mut(&row)?;
        *at = now;
        Some(chars.clone())
    });
    chars.map_or_else(Vec::new, |chars| awaited(ctx, ctx, chars))
}

thread_local! {
    /// The characters that had no face in the texts laid out on this thread, where these are loaded although nothing paints
    /// them yet.
    static AHEAD: RefCell<Option<Vec<char>>> = const { RefCell::new(None) };
}

/// Runs `measure`, and has faces loaded for the characters of the texts laid out in it that have none: before a row that is
/// measured is painted, and not after. Gives these characters too.
pub(crate) fn loading_ahead<R>(measure: impl FnOnce() -> R) -> (R, Vec<char>) {
    struct Before(Option<Vec<char>>);
    impl Drop for Before {
        fn drop(&mut self) {
            AHEAD.set(self.0.take());
        }
    }
    let _before = Before(AHEAD.replace(Some(Vec::new())));
    let measured = measure();
    (measured, AHEAD.take().unwrap_or_default())
}

/// Asks for faces for `text`, which was laid out, in [`loading_ahead`].
pub(crate) fn laid_out(ctx: &Context, text: &str) {
    if text.is_ascii() || AHEAD.with_borrow(Option::is_none) {
        return;
    }
    let mut chars: Vec<char> = text.chars().filter(|c| !c.is_ascii() && script_of(*c).is_some()).collect();
    chars.sort_unstable();
    chars.dedup();
    let missing = egui_fonts::without_glyph(ctx, chars);
    ask(ctx, &missing.iter().copied().filter(|c| face_script(*c).is_some()).collect::<Vec<_>>());
    AHEAD.with_borrow_mut(|lacks| {
        if let Some(lacks) = lacks {
            let new: Vec<char> = missing.into_iter().filter(|c| !lacks.contains(c)).collect();
            lacks.extend(new);
        }
    });
}

/// The proportional copy's name for the last registration if egui still has its insertion queued.
pub(crate) fn queued_name(ctx: &Context) -> Option<String> {
    let name = memory::with::<Loader, _>(ctx, |slot| {
        let loader = slot.0.as_ref().filter(|loader| loader.adding)?;
        loader.registered.last().map(|face| face.name.clone())
    })?;
    // egui can apply an insertion immediately when the pass has yet to lay out text.
    (!egui_fonts::has_face(ctx, &name)).then_some(name)
}

/// One record per registered file face (proportional copy's name, file, face index), for the font list in Preferences.
/// Copies for other families have no separate records.
pub fn on_demand_registered(ctx: &Context) -> Vec<(String, PathBuf, u32)> {
    memory::with::<Loader, _>(ctx, |loader| {
        loader.0.iter().flat_map(|loader| &loader.registered).map(|face| (face.name.clone(), face.path.clone(), face.index)).collect()
    })
}

/// Registers `data` in every family. With Fit, CJK copies fit the first available face's rows when possible and get
/// their own names. Copies that lead a family use the baseline data. Refits reuse the previous copies' slots.
/// New copies have the lowest priority.
fn register(
    ctx: &Context,
    base_name: String,
    path: PathBuf,
    data: FontData,
    cjk_rows: CjkRows,
    replacement: Option<(&mut FontDefinitions, &[String])>,
) -> RegisteredFace {
    let index = data.index;
    let ink = is_text_face(&base_name, &data).then(|| cjk_ink_extent(&data)).flatten();
    let fit = ink.filter(|_| cjk_rows == CjkRows::Fit);
    let rows_in = |definitions: &FontDefinitions| {
        definitions.families.keys().filter_map(|family| Some((family.clone(), Arc::clone(row_face(definitions, family)?)))).collect::<Vec<_>>()
    };
    let rows = fit.map_or_else(Vec::new, |_| match &replacement {
        Some((definitions, copies)) => {
            let mut rows = rows_in(definitions);
            rows.retain(|(family, _)| !definitions.families[family].first().is_some_and(|name| copies.contains(name)));
            rows
        }
        None => ctx.fonts(|fonts| rows_in(fonts.definitions())),
    });
    let mut copies = Vec::new();
    let mut fitted_rows = Vec::new();
    let place = |family: &FontFamily| {
        let mut data = data.clone();
        let mut name = base_name.clone();
        if let Some(ink) = fit {
            let row = rows.iter().find(|(f, _)| f == family).map(|(_, row)| row);
            fitted_rows.push((family.clone(), row.map(Arc::downgrade)));
            if let Some(row) = row
                && into_row(row, &mut data, ink, 1.0)
            {
                name = fitted_name(&base_name, family);
            }
        }
        if !copies.contains(&name) {
            copies.push(name.clone());
        }
        (name, data)
    };
    let name = egui_fonts::add_face_per_family(ctx, replacement, (&base_name, &data), place);
    RegisteredFace { name, base_name, path, index, script: None, copies, baseline: ink.map(|_| data), rows: fitted_rows }
}

/// The ISO 15924 script of a character that may need an on-demand face, or `None` for Latin,
/// Cyrillic, Greek, symbols and everything the stack's own faces are expected to draw. Hiragana
/// is looked up as `Kana`.
fn face_script(c: char) -> Option<&'static str> {
    match script_of(c)? {
        "Hira" => Some("Kana"),
        "Latn" | "Cyrl" | "Grek" | "Syrc" | "Thaa" | "Mong" | EMOJI | SYMBOLS | MATH => None,
        script => Some(script),
    }
}

/// A font file's bytes, or `None` for a missing, empty, oversized or unreadable file.
fn read_font(path: &Path) -> Option<Vec<u8>> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_FONT_BYTES {
        return None;
    }
    std::fs::read(path).ok()
}

/// Face count in `bytes`, or `None` when the text engine cannot parse it or the collection is empty.
fn file_face_count(bytes: &[u8]) -> Option<u32> {
    match FileRef::new(bytes).ok()? {
        FileRef::Font(_) => Some(1),
        FileRef::Collection(collection) => Some(collection.len()).filter(|&n| n > 0),
    }
}

/// Whether face `index` parses and has the tables egui reads; egui panics on a face whose table
/// directory points outside the file, so a face is checked before it is registered.
fn face_is_readable(bytes: &[u8], index: u32) -> bool {
    let Ok(font) = skrifa::FontRef::from_index(bytes, index) else { return false };
    font.head().is_ok() && font.hhea().is_ok() && font.maxp().is_ok() && font.cmap().is_ok()
}

/// The index of the first face in `bytes` (a font or a collection) that maps `c` to a drawable
/// glyph at [`REGISTER_WEIGHT`] supported by the active renderer (or any mapped glyph for
/// whitespace or invisible format characters). `None` for fonts without it and for data that
/// doesn't parse.
fn covering_face(bytes: &[u8], c: char) -> Option<u32> {
    match FileRef::new(bytes).ok()? {
        FileRef::Font(font) => font_is_drawable_at_weight(&font, c, REGISTER_WEIGHT).then_some(0),
        FileRef::Collection(collection) => collection
            .iter()
            .position(|font| font.is_ok_and(|font| font_is_drawable_at_weight(&font, c, REGISTER_WEIGHT)))
            .and_then(|i| u32::try_from(i).ok()),
    }
}

/// In a collection of regional faces (Noto Sans CJK JP, SC, TC, HK, KR), the first face that draws
/// `c` at [`REGISTER_WEIGHT`] and is the `region`'s: its family name ends with the region's code.
/// `None` for a single font or a collection without such a face, which leaves the first covering face.
fn regional_face(bytes: &[u8], c: char, region: Han) -> Option<u32> {
    let FileRef::Collection(collection) = FileRef::new(bytes).ok()? else { return None };
    let suffix = match region {
        Han::Simplified => "SC",
        Han::Traditional => "TC",
        Han::HongKong => "HK",
        Han::Japanese => "JP",
        Han::Korean => "KR",
        _ => return None,
    };
    let index = collection.iter().position(|font| {
        font.is_ok_and(|font| {
            font_is_drawable_at_weight(&font, c, REGISTER_WEIGHT)
                && font
                    .localized_strings(skrifa::string::StringId::FAMILY_NAME)
                    .english_or_first()
                    .is_some_and(|name| name.to_string().ends_with(suffix))
        })
    })?;
    u32::try_from(index).ok()
}

/// The Han preference for the interface: the UI language's when it is Japanese, Korean or Chinese,
/// else the OS locale's, else none (`Hani` falls to the manifest order). PhotoCraft's rule for
/// which regional CJK face wins a shared code point.
pub fn han_for_locale(ui_language: &str, os_locale: Option<&str>) -> Option<Han> {
    craft_i18n::han(ui_language).or_else(|| os_locale.and_then(craft_i18n::han))
}
