//! On-demand font registration: a face for a script is read and added to the stack the
//! first time a visible character of that script has no glyph, instead of every candidate face
//! being installed up front. CJK copies can be fitted to each family's rows.

#[cfg(not(target_arch = "wasm32"))]
mod files;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};

use craft_host::Wake;
#[cfg(not(target_arch = "wasm32"))]
use craft_host::target::Runtime;
use craft_i18n::Han;
use egui::{Context, FontData, FontDefinitions, FontFamily, Shape};
use skrifa::MetadataProvider as _;
use skrifa::raw::{FileRef, TableProvider as _};

use super::CjkRows;
use super::faces::{baseline_fallback, font_is_drawable_at_weight, has_char, is_text_face, set_weight};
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

/// The loader that registers faces on demand, kept in the context's runtime store. A host installs one with
/// [`OnDemandFonts::install`].
///
/// After each pass it looks at the shapes drawn for a missing glyph, picks the script of the first such
/// character, reads that script's candidates until one covers it, and registers that face after
/// the craft faces of every family (lowest priority, so it follows the stack's own chain). It keeps
/// the registration until the definitions drop the face and refits CJK copies when their rows change.
///
/// The baseline copies used to refit CJK faces share their font bytes with egui. Memory is bounded by
/// `MAX_FONT_BYTES` per file and [`MAX_SCRIPT_READS`] files per script. In a collection the face is chosen by
/// character-map coverage, then by the Han region's family, and a face whose tables are malformed is skipped.
pub struct OnDemandFonts {
    candidates: Arc<dyn FontCandidates>,
    han: Option<Han>,
    /// Scripts tried so far and how many files each has read. A script that ran out of
    /// candidates counts [`MAX_SCRIPT_READS`].
    reads: Vec<(String, usize)>,
    registered: Vec<RegisteredFace>,
    /// Face counts learned when reading candidate files, so a path is skipped once all its faces are registered.
    face_counts: Vec<(PathBuf, u32)>,
    /// Skips scanning a pass whose shapes may have used the previous definitions after an install or refit.
    skip_pass: bool,
    /// A face was registered by the last pass; egui adds it at the start of the next one.
    adding: bool,
    /// The candidates were asked to wake the UI when their running lookup ends.
    waiting: Arc<AtomicBool>,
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
        OnDemandFonts {
            candidates,
            han,
            reads: Vec::new(),
            registered: Vec::new(),
            face_counts: Vec::new(),
            skip_pass: false,
            adding: false,
            waiting: Arc::default(),
            cjk_rows: CjkRows::default(),
        }
    }

    fn is_registered(&self, path: &Path, index: u32) -> bool {
        self.registered.iter().any(|face| face.path == path && face.index == index)
    }

    fn all_faces_registered(&self, path: &Path) -> bool {
        let Some((_, total)) = self.face_counts.iter().find(|(p, _)| p == path) else {
            return false;
        };
        let registered = self.registered.iter().filter(|face| face.path == path && face.index < *total).count();
        registered >= usize::try_from(*total).unwrap_or(usize::MAX)
    }

    fn record_face_count(&mut self, path: &Path, count: u32) {
        match self.face_counts.iter_mut().find(|(p, _)| p == path) {
            Some((_, total)) => *total = count,
            None => self.face_counts.push((path.to_path_buf(), count)),
        }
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
            if let Some(mut old) = loader.active.take()
                && old.adding
                && let Some(face) = old.registered.pop()
                && face.baseline.is_some()
                && (self.cjk_rows == CjkRows::Fit || !face.rows.is_empty())
            {
                self.registered.push(face);
                self.adding = true;
            }
            loader.coverage = Some(self.unread());
            loader.active = Some(self);
        });
        egui_fonts::ensure_plugin(ctx);
    }

    fn reads_of(&self, script: &str) -> usize {
        self.reads.iter().find(|(s, _)| s == script).map_or(0, |(_, n)| *n)
    }

    fn wanted(&self, script: &str) -> bool {
        self.reads_of(script) < MAX_SCRIPT_READS
    }

    fn count_read(&mut self, script: &str) {
        match self.reads.iter_mut().find(|(s, _)| s == script) {
            Some((_, n)) => *n += 1,
            None => self.reads.push((script.to_owned(), 1)),
        }
    }

    fn set_reads(&mut self, script: &str, reads: usize) {
        match self.reads.iter_mut().find(|(s, _)| s == script) {
            Some((_, n)) => *n = reads,
            None => self.reads.push((script.to_owned(), reads)),
        }
    }

    fn exhaust(&mut self, script: &str) {
        self.set_reads(script, MAX_SCRIPT_READS);
    }

    /// The first character with no glyph among `shapes`, if any: what the next pass loads for.
    /// Only characters of scripts that still have candidates to read count.
    fn missing_char(&self, ctx: &Context, shapes: &[egui::epaint::ClippedShape]) -> Option<char> {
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
        let wanted = |c: char| face_script(c).is_some_and(|script| self.wanted(script));
        let mut chars = Vec::new();
        for shape in shapes {
            collect(&shape.shape, &mut chars, &wanted);
        }
        egui_fonts::first_without_glyph(ctx, chars)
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
    fn next_face(&mut self, ctx: &Context, c: char, script: &'static str) -> Option<(PathBuf, FontData)> {
        let cjk = is_cjk(script);
        let pending = cjk && self.candidates.pending();
        // Paint and coverage queries share a subscription for this install. Only the
        // callback knows when it ends: the next frame may already see another lookup.
        if pending && !self.waiting.swap(true, Ordering::Relaxed) {
            let waiting = Arc::clone(&self.waiting);
            let ctx = ctx.clone();
            self.candidates.wake_when_ready(Wake::new(move || {
                waiting.store(false, Ordering::Relaxed);
                egui_fonts::wake(&ctx);
            }));
        }
        let reads_before = self.reads_of(script);
        let region = match script {
            "Kana" => Some(Han::Japanese),
            "Hang" => Some(Han::Korean),
            "Bopo" => Some(Han::Traditional),
            _ => self.han,
        };
        for path in self.candidates.files(script, self.han) {
            if self.reads_of(script) >= MAX_SCRIPT_READS {
                break;
            }
            if self.all_faces_registered(&path) {
                continue;
            }
            let Some(bytes) = read_font(&path) else { continue };
            // A file with a registered face is read again only for its other faces; like the skip
            // it replaces, that read uses up none of the script's bound.
            if !self.registered.iter().any(|face| face.path == path) {
                self.count_read(script);
            }
            let Some(face_count) = file_face_count(&bytes) else {
                continue;
            };
            self.record_face_count(&path, face_count);
            let Some(mut index) = self.candidates.covers(&bytes, c) else { continue };
            if let Some(region) = region.filter(|_| cjk)
                && let Some(regional) = regional_face(&bytes, c, region)
            {
                index = regional;
            }
            if self.is_registered(&path, index) {
                continue;
            }
            if !face_is_readable(&bytes, index) {
                continue;
            }
            let mut data = FontData::from_owned(bytes);
            data.index = index;
            return Some((path, data));
        }
        if pending {
            // The lookup may add a better candidate: try again, reading the same files.
            self.set_reads(script, reads_before);
            return None;
        }
        log::info!("UI font fallback: no installed font covers {script}");
        self.exhaust(script);
        None
    }
}

impl OnDemandFonts {
    /// A loader over the same candidates that has read nothing yet, as after an install.
    fn unread(&self) -> Self {
        OnDemandFonts { waiting: Arc::clone(&self.waiting), ..OnDemandFonts::new(Arc::clone(&self.candidates), self.han) }
    }

    /// Whether this loader finds a face for each of `letters`. It goes through them as [`Self::scan`] does, one after the
    /// other, but egui gets none of the faces: only an [`Self::unread`] copy is asked.
    fn finds(&mut self, ctx: &Context, letters: &[char]) -> bool {
        let mut found: Vec<FontData> = Vec::new();
        letters.iter().all(|c| {
            if found.iter().any(|face| has_char(face, *c)) {
                return true;
            }
            let Some((path, mut data)) = face_script(*c).and_then(|script| self.next_face(ctx, *c, script)) else { return false };
            set_weight(&mut data, REGISTER_WEIGHT);
            let (name, base_name, index) = (String::new(), String::new(), data.index);
            self.registered.push(RegisteredFace { name, base_name, path, index, copies: Vec::new(), baseline: None, rows: Vec::new() });
            found.push(data);
            true
        })
    }

    /// What a pass leaves to do: registers one face for the first drawn character without a glyph.
    fn scan(&mut self, ctx: &Context, shapes: &[egui::epaint::ClippedShape]) {
        if std::mem::take(&mut self.skip_pass) {
            egui_fonts::wake(ctx);
            return;
        }
        if self.faces_dropped(ctx) {
            *self = OnDemandFonts::new(self.candidates.clone(), self.han).cjk_rows(self.cjk_rows);
            egui_fonts::wake(ctx);
            return;
        }
        let Some(c) = self.missing_char(ctx, shapes) else { return };
        let Some(script) = face_script(c) else { return };
        let pending = is_cjk(script) && self.candidates.pending();
        match self.next_face(ctx, c, script) {
            Some((path, mut data)) => {
                // A queued face carried over from a replaced loader can still use a later slot.
                let mut slot = self.registered.len();
                let mut name = format!("on-demand-{slot}");
                while self.registered.iter().any(|face| face.base_name == name) {
                    slot += 1;
                    name = format!("on-demand-{slot}");
                }
                set_weight(&mut data, REGISTER_WEIGHT);
                let face = register(ctx, name, path, baseline_fallback(data), self.cjk_rows, None);
                log::info!("UI font fallback: registered {} (face {}) for {script} as {}", face.path.display(), face.index, face.name);
                self.registered.push(face);
                self.adding = true;
                egui_fonts::wake(ctx);
            }
            // The lookup's wake requests the next frame.
            None if pending => {}
            // The script ran out of candidates for this character; another script may still load.
            None => egui_fonts::wake(ctx),
        }
    }
}

/// The context's loader, if one is installed.
#[derive(Default)]
struct Loader {
    active: Option<OnDemandFonts>,
    // A frame takes the mutable loader out of the store. Coverage queries still need its
    // candidates, Han preference and wake subscription, without its per-frame state.
    coverage: Option<OnDemandFonts>,
}

fn with_loader(ctx: &Context, run: impl FnOnce(&mut OnDemandFonts)) {
    let Some(mut loader) = memory::with::<Loader, _>(ctx, |loader| loader.active.take()) else { return };
    run(&mut loader);
    memory::with::<Loader, _>(ctx, |slot| {
        if slot.active.is_none() {
            slot.active = Some(loader);
        }
    });
}

/// Whether the loader installed in `ctx` finds a face for each of `letters` once the stack is installed again and text
/// draws them. `false` without a loader. A copy looks, so that a pass on another thread still has the loader meanwhile. A
/// background lookup is started as for drawn text: what it may still add doesn't count until it ends, and then a frame is
/// requested.
pub(super) fn finds(ctx: &Context, letters: &[char]) -> bool {
    let Some(mut copy) = memory::with::<Loader, _>(ctx, |loader| loader.coverage.as_ref().map(OnDemandFonts::unread)) else { return false };
    copy.finds(ctx, letters)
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

/// The proportional copy's name for the last registration if egui still has its insertion queued.
pub(crate) fn queued_name(ctx: &Context) -> Option<String> {
    let name = memory::with::<Loader, _>(ctx, |slot| {
        let loader = slot.active.as_ref().filter(|loader| loader.adding)?;
        loader.registered.last().map(|face| face.name.clone())
    })?;
    // egui can apply an insertion immediately when the pass has yet to lay out text.
    (!egui_fonts::has_face(ctx, &name)).then_some(name)
}

/// One record per registered file face (proportional copy's name, file, face index), for the font list in Preferences.
/// Copies for other families have no separate records.
pub fn on_demand_registered(ctx: &Context) -> Vec<(String, PathBuf, u32)> {
    memory::with::<Loader, _>(ctx, |loader| {
        loader.active.iter().flat_map(|loader| &loader.registered).map(|face| (face.name.clone(), face.path.clone(), face.index)).collect()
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
