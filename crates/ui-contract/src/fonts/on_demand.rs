//! On-demand font registration: a face for a script is read and added to the stack the
//! first time a visible character of that script has no glyph, instead of every candidate face
//! being installed up front. CJK copies can be fitted to each family's rows.

#[cfg(not(target_arch = "wasm32"))]
pub(super) mod files;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, TryLockError, Weak};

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
#[derive(Clone)]
pub struct OnDemandFaces(Arc<Shelf>);

struct Shelf {
    /// Stands for this shelf, in this run of the app.
    id: u64,
    candidates: Arc<dyn FontCandidates>,
    read: Mutex<FilesRead>,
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
struct ShelfFace {
    path: PathBuf,
    data: FontData,
}

impl ShelfFace {
    fn is(&self, path: &Path, index: u32) -> bool {
        self.path == path && self.data.index == index
    }
}

impl OnDemandFaces {
    /// No faces yet, to be read from `candidates`.
    pub fn new(candidates: Arc<dyn FontCandidates>) -> Self {
        OnDemandFaces(Arc::new(Shelf { id: unique(), candidates, read: Mutex::default() }))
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

impl FilesRead {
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
}

/// The loader that registers faces on demand, kept in the context's runtime store. A host installs one with
/// [`OnDemandFonts::install`].
///
/// After each pass it looks for a missing glyph among the shapes drawn and the texts measured
/// ([`FontsMeasure`](crate::primitives::FontsMeasure)), picks the script of the first such
/// character, reads that script's candidates until one covers it, and registers that face after
/// the craft faces of every family (lowest priority, so it follows the stack's own chain). It keeps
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
    /// Skips scanning a pass whose shapes may have used the previous definitions after an install or refit.
    skip_pass: bool,
    /// A face was registered by the last pass; egui adds it at the start of the next one.
    adding: bool,
    /// The candidates were asked to wake the UI when their running lookup ends.
    waiting: bool,
    /// How rows treat the CJK faces it registers ([`OnDemandFonts::cjk_rows`]).
    cjk_rows: CjkRows,
}

/// A registered file and the font copies added to the context.
struct RegisteredFace {
    name: String,
    base_name: String,
    path: PathBuf,
    index: u32,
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
        OnDemandFonts {
            shelf,
            han,
            registered: Vec::new(),
            own_order: None,
            taken: None,
            measured: Vec::new(),
            generation: 0,
            used: Arc::new(ShelfUse { id: 0, faces: Vec::new() }),
            skip_pass: false,
            adding: false,
            waiting: false,
            cjk_rows: CjkRows::default(),
        }
    }

    /// Notes that `registered` changed.
    fn changed(&mut self) {
        let of = self.own_order.unwrap_or(self.shelf.0.id);
        let id = stable_id([&of.to_le_bytes()[..], format!("{:?}", self.cjk_rows).as_bytes()]);
        self.used = Arc::new(ShelfUse { id, faces: self.registered.iter().map(|face| face.copies.clone()).collect() });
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
    }

    /// What stands for the order of the faces when `face`, which is `data` before it is fitted, comes first: `None` where
    /// that is the shelf's order. A shelf without a face takes it.
    fn order_with(&self, face: &RegisteredFace, data: &FontData) -> Option<u64> {
        let Some(mut read) = self.shelf.try_read() else { return Some(unique()) };
        if read.faces.is_empty() {
            read.faces.push(ShelfFace { path: face.path.clone(), data: data.clone() });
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

    /// The next face to register for `c`: the first unread candidate of its script whose
    /// character map has it. `None` when nothing is left, or while a background lookup may still
    /// add candidates for the preferred script.
    fn next_face(&mut self, ctx: &Context, read: &mut FilesRead, c: char, script: &'static str) -> Option<ShelfFace> {
        let candidates = Arc::clone(&self.shelf.0.candidates);
        let cjk = is_cjk(script);
        let pending = cjk && candidates.pending();
        if pending && !self.waiting {
            self.waiting = true;
            let ctx = ctx.clone();
            candidates.wake_when_ready(Wake::new(move || egui_fonts::wake(&ctx)));
        } else if !pending {
            self.waiting = false;
        }
        let reads_before = read.reads_of(script);
        let region = match script {
            "Kana" => Some(Han::Japanese),
            "Hang" => Some(Han::Korean),
            "Bopo" => Some(Han::Traditional),
            _ => self.han,
        };
        for path in candidates.files(script, self.han) {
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
            let mut data = FontData::from_owned(bytes);
            data.index = index;
            set_weight(&mut data, REGISTER_WEIGHT);
            return Some(ShelfFace { path, data: baseline_fallback(data) });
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
        let shelf = self.shelf.clone();
        let Some(mut read) = shelf.try_read() else {
            egui_fonts::wake(ctx);
            return;
        };
        let lacks = |face: &&ShelfFace| !self.registered.iter().any(|known| face.is(&known.path, known.index));
        if let Some(face) = read.faces.iter().find(lacks) {
            self.add(ctx, face);
            return;
        }
        let Some(c) = self.missing_char(ctx, &read, shapes) else { return };
        let Some(script) = face_script(c) else { return };
        let pending = is_cjk(script) && self.shelf.0.candidates.pending();
        match self.next_face(ctx, &mut read, c, script) {
            Some(face) => {
                self.add(ctx, &face);
                read.faces.push(face);
            }
            // The lookup's wake requests the next frame.
            None if pending => {}
            // The script ran out of candidates for this character; another script may still load.
            None => egui_fonts::wake(ctx),
        }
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
        let face = register(ctx, name, face.path.clone(), face.data.clone(), self.cjk_rows, None);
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
                *face = updated;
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
        let loader = loader.0.as_ref()?;
        Some((loader.generation, Some(Arc::clone(&loader.used))))
    });
    own.unwrap_or_else(|| memory::with::<Given, _>(ctx, |given| given.0.clone()))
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
    RegisteredFace { name, base_name, path, index, copies, baseline: ink.map(|_| data), rows: fitted_rows }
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
