//! The subsets of the preview service.
//!
//! The rows on screen ask for their face's sample subset first, then the rows one screen above and two below; rows
//! that leave that window are cancelled. Once the screen's samples are in, its Latin rows also get the ASCII subset, so
//! typed ASCII and the presets draw at once. Other typed text asks for its characters and composed letters for rows
//! on screen once typing pauses. Without a service nothing is asked and the list keeps its whole-family
//! previews; with the previews setting off, only subsets in the disk cache are shown.
//!
//! The details sheet asks for each file it shows, before the list's rows: a static file's subset as the list would, a
//! variable file's at the `var` instance, which keeps every axis.
//!
//! Drawing only looks subsets up ([`Subsets::font`], [`Subsets::detail_font`]). What the pass showed is taken in once,
//! after the real run of the list ([`Subsets::request`]) and of the sheet ([`Subsets::request_detail`]).
//!
//! The service holds the built-in sources' files only, and asking it for another file would tell it the file's hash: a
//! family of a source the user added is never asked for (`key_of`).

use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use craft_font_catalog::{composition_characters, is_hidden};
use craft_font_store::SERVICE_PAUSED;
use craft_font_store::preview::{Codepoints, Instance, MAX_CODEPOINTS, PreviewError, PreviewKey, Previews, SampleHash, Subset};
use craft_host::Wake;
use skrifa::{FontRef, GlyphId, MetadataProvider as _};
use unicode_segmentation::UnicodeSegmentation as _;

use super::{PreviewText, Row, SubsetFont};
use crate::index::{Family, FontFile, Index};
use crate::panel::app::list_file;
use crate::picker::rank::shown_characters;
use crate::store::{Installer, PreviewStore};

/// Rows on screen.
const VISIBLE: u32 = 3;
/// Rows one screen above and two below.
const WINDOW: u32 = 2;
/// ASCII subsets for the rows on screen, once their samples are in.
const BACKGROUND: u32 = 1;
/// The files of the family the details sheet shows.
const DETAIL: u32 = 4;

/// How long typing pauses before its characters are asked for.
const PAUSE_SECS: f64 = 0.25;
/// A failed subset is asked for again after this long, not every frame.
const RETRY_SECS: f64 = 30.0;
/// Decoded subsets kept in memory, more while more are in use; the disk cache holds more.
const MAX_HELD: usize = 256;
/// A subset wanted within this many passes is in use.
const IN_USE: u64 = 2;

/// A decoded subset and the pass it was last wanted in.
struct Held {
    bytes: Arc<[u8]>,
    used: u64,
    /// The most recent selection checked against this subset.
    selection_coverage: Mutex<Option<(String, bool)>>,
}

impl Held {
    fn covers_selection(&self, text: &str) -> bool {
        let mut coverage = self.selection_coverage.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, covers)) = coverage.as_ref().filter(|(selection, _)| selection == text) {
            return *covers;
        }
        let covers = FontRef::from_index(&self.bytes, 0).is_ok_and(|font| {
            let map = font.charmap();
            text.graphemes(true)
                .filter(|cluster| glyph_chars(cluster).next().is_some())
                .all(|cluster| shown_characters(cluster, |c| map.map(c).is_some_and(|glyph| glyph != GlyphId::NOTDEF)).is_some())
        });
        *coverage = Some((text.to_owned(), covers));
        covers
    }
}

pub(crate) struct Subsets {
    installer: Arc<dyn Installer>,
    /// `None` only while it is being given its wake.
    pool: Option<Previews>,
    woken: bool,
    /// A service is set, so rows draw from subsets; and previews are on, so subsets not in the disk cache are fetched.
    available: bool,
    fetching: bool,
    /// The effective service the last settings read saw; another one starts afresh.
    service: Option<String>,
    /// The settings are read on the next pass.
    settings_stale: bool,
    fonts: HashMap<PreviewKey, Held>,
    /// Subsets that didn't load, and when; kept until one loads, so a family whose subset is asked for again still
    /// offers a session preview meanwhile. One whose load panicked has no time: it would panic again and add to the
    /// app's crash log each time, so it is asked for again only once the failures are forgotten or the settings change.
    failed: HashMap<PreviewKey, Option<f64>>,
    /// Sample subsets the service doesn't have for the text this index gives (HTTP 404), so those faces draw from a
    /// subset of the sample text's characters. Keyed by the sample's hash too, so another sample text asks for the
    /// sample again.
    sample_missing: HashSet<PreviewKey>,
    /// Asked for and not back yet, at this priority.
    asked: HashMap<PreviewKey, u32>,
    /// The last subset each face (by sha256 and instance) drew for ordinary text, reused while the next one loads.
    shown: HashMap<(String, Instance), PreviewKey>,
    /// Asked for by the details sheet; the list leaves them be.
    detail: HashSet<PreviewKey>,
    /// The text setting as last seen, and since when.
    typed: (String, f64),
    /// The details sheet or the list shows typed characters that are asked for once typing pauses.
    waits: bool,
    /// The service and the error of its last failed request, until a preview loads from it: the page tells the user the
    /// server can't be reached instead of showing no previews silently.
    unreachable: Option<(String, String)>,
    pass: u64,
    now: f64,
}

impl Subsets {
    /// Subsets fetched with `installer`'s own client and cache.
    pub(crate) fn new(installer: Arc<dyn Installer>) -> Subsets {
        let store: Arc<dyn PreviewStore> = Arc::clone(&installer) as Arc<dyn PreviewStore>;
        Subsets::with_pool(installer, Previews::new(store))
    }

    fn with_pool(installer: Arc<dyn Installer>, pool: Previews) -> Subsets {
        Subsets {
            installer,
            pool: Some(pool),
            woken: false,
            available: false,
            fetching: false,
            service: None,
            settings_stale: true,
            fonts: HashMap::new(),
            failed: HashMap::new(),
            sample_missing: HashSet::new(),
            asked: HashMap::new(),
            shown: HashMap::new(),
            detail: HashSet::new(),
            typed: (String::new(), f64::NEG_INFINITY),
            waits: false,
            unreachable: None,
            pass: 0,
            now: 0.0,
        }
    }

    /// Fetches through `pool` instead.
    pub(crate) fn replace(&mut self, pool: Previews) {
        *self = Subsets::with_pool(Arc::clone(&self.installer), pool);
    }

    /// Reads the service and previews settings again on the next pass.
    pub(crate) fn read_settings_soon(&mut self) {
        self.settings_stale = true;
    }

    /// Whether rows draw from subsets: a service is set.
    pub(crate) fn available(&self) -> bool {
        self.available
    }

    /// Whether the details sheet draws the styles of `family` from subsets: a service is set, which holds its files.
    pub(crate) fn serves(&self, family: &Family) -> bool {
        self.available && family.is_curated()
    }

    /// Whether rows and the details sheet get their previews from the service: a service is set and previews are on.
    /// Otherwise a session download is the only way to see a font.
    fn previewing(&self) -> bool {
        self.available && self.fetching
    }

    /// Whether the service draws the selection or ordinary sample, or can still load either.
    pub(crate) fn draws(&self, index: &Index, (family, ordinary, selected): &Row<'_>) -> bool {
        self.previewing()
            && list_file(family).is_some_and(|file| {
                self.can_draw(self.selection_key(index, family, file, Instance::List, *selected, false))
                    || self.can_draw(self.ordinary_key(index, family, file, Instance::List, ordinary))
            })
    }

    /// Whether the service draws every file of `family` in the details sheet with `text`, or is still loading them: for
    /// each, at least one of its preview subsets hasn't failed.
    pub(crate) fn draws_detail(&self, index: &Index, family: &Family, text: PreviewText<'_>) -> bool {
        self.previewing()
            && family.files.iter().all(|file| {
                let instance = detail_instance(file);
                self.can_draw(self.selection_key(index, family, file, instance, text.selected, false))
                    || self.can_draw(self.ordinary_key(index, family, file, instance, text.ordinary))
                    || self.can_draw(self.sample_key(index, family, file, instance))
            })
    }

    fn can_draw(&self, key: Option<PreviewKey>) -> bool {
        key.is_some_and(|key| !self.failed.contains_key(&key))
    }

    /// Reads which service is set and whether previews are on; a change asks for everything again. Returns whether they
    /// changed.
    fn read_settings(&mut self) -> bool {
        let service = self.installer.preview_service();
        let available = service.is_some();
        let fetching = self.pool.as_ref().is_some_and(Previews::available);
        let changed = (available, fetching, &service) != (self.available, self.fetching, &self.service);
        if changed {
            (self.available, self.fetching, self.service) = (available, fetching, service);
            self.failed.clear();
            self.detail.clear();
            self.sample_missing.clear();
            self.unreachable = None;
            self.cancel_all();
        }
        changed
    }

    /// The preview server and the error of its last failed request, while none has loaded since.
    pub(crate) fn unreachable(&self) -> Option<(&str, &str)> {
        self.unreachable.as_ref().map(|(service, error)| (service.as_str(), error.as_str()))
    }

    /// Asks for the failed subsets again from the next pass on, without waiting for their turn.
    pub(crate) fn forget_failures(&mut self) {
        self.failed.clear();
        self.unreachable = None;
    }

    /// The user's Try Again: [`Subsets::forget_failures`], also for the requests still running, and without waiting for
    /// the service's pause after a network failure. Installs share that pause, so nothing else ends it.
    pub(crate) fn retry(&mut self) {
        self.forget_failures();
        self.asked.clear();
        if let Some(pool) = &self.pool {
            pool.retry_service();
        }
    }

    /// Whether subsets are being fetched.
    pub(crate) fn loading(&self) -> bool {
        !self.asked.is_empty()
    }

    /// Takes in what the pool fetched, at the pass time `now`. `wake` asks the UI for a pass when a fetch ends.
    pub(crate) fn begin(&mut self, now: f64, wake: &Wake) {
        self.now = now;
        self.waits = false;
        if !std::mem::replace(&mut self.woken, true) {
            let wake = wake.clone();
            self.pool = self.pool.take().map(|pool| pool.on_ready(move || wake.wake()));
        }
        let changed = std::mem::take(&mut self.settings_stale) && self.read_settings();
        let Some(pool) = &self.pool else { return };
        for preview in pool.poll() {
            // A result for a key no longer asked for still fills the cache in memory.
            self.asked.remove(&preview.key);
            match preview.font {
                Ok(font) => {
                    self.unreachable = None;
                    self.failed.remove(&preview.key);
                    self.fonts.insert(preview.key, Held { bytes: font.into(), used: self.pass, selection_coverage: Mutex::default() });
                }
                // It failed with the settings from before, and the pass asks for it again with the new ones.
                Err(_) if changed => {}
                Err(e) => {
                    log::debug!("preview {}: {e}", preview.key.path());
                    // The first failure of a request that was sent says why; a paused one doesn't.
                    if let (PreviewError::Failed(message), Some(service)) = (&e, &self.service)
                        && self.unreachable.as_ref().is_none_or(|(s, why)| s != service || (why == SERVICE_PAUSED && message != SERVICE_PAUSED))
                    {
                        log::warn!("font preview server {service} didn't answer: {message}");
                        self.unreachable = Some((service.clone(), message.clone()));
                    }
                    if e == PreviewError::NotFound && matches!(preview.key.subset(), Subset::Sample(_)) {
                        self.sample_missing.insert(preview.key);
                    } else {
                        self.failed.insert(preview.key, (e != PreviewError::Stopped).then_some(self.now));
                    }
                }
            }
        }
    }

    /// In how many seconds the next pass asks for something this one waited with: typed characters, or a subset that
    /// failed.
    pub(crate) fn next_wake(&self) -> Option<f64> {
        let typed = self.waits.then_some(PAUSE_SECS - (self.now - self.typed.1));
        let retries = self.failed.values().flatten().map(|at| RETRY_SECS - (self.now - at));
        typed.into_iter().chain(retries).filter(|seconds| *seconds > 0.0).reduce(f64::min)
    }

    /// Takes in the text setting (the sample typed, the preset and the language filtered by) once the controls have
    /// changed it this pass, before anything is asked for: typed characters are asked for once it pauses.
    pub(crate) fn typed(&mut self, typed: String) {
        if typed != self.typed.0 {
            self.typed = (typed, self.now);
        }
    }

    fn paused(&self) -> bool {
        self.now - self.typed.1 >= PAUSE_SECS
    }

    /// The list face and whether it draws the selected text.
    pub(crate) fn font(&self, index: &Index, (family, ordinary, selected): &Row<'_>) -> Option<(SubsetFont, bool)> {
        if !self.available {
            return None;
        }
        let text = PreviewText { ordinary, selected: *selected };
        let (key, selected) = self.preview_drawn(index, family, list_file(family)?, Instance::List, text)?;
        self.subset_font(&key).map(|font| (font, selected))
    }

    /// The detail face and whether it draws the selected text.
    pub(crate) fn detail_font(&self, index: &Index, family: &Family, file: &FontFile, text: PreviewText<'_>) -> Option<(SubsetFont, bool)> {
        if !self.available {
            return None;
        }
        let (key, selected) = self.detail_drawn(index, family, file, text)?;
        self.subset_font(&key).map(|font| (font, selected))
    }

    fn detail_drawn(&self, index: &Index, family: &Family, file: &FontFile, text: PreviewText<'_>) -> Option<(PreviewKey, bool)> {
        let instance = detail_instance(file);
        self.preview_drawn(index, family, file, instance, text).or_else(|| {
            let sample = self.sample_key(index, family, file, instance)?;
            self.drawn(&sample).cloned().map(|key| (key, false))
        })
    }

    fn preview_drawn(
        &self,
        index: &Index,
        family: &Family,
        file: &FontFile,
        instance: Instance,
        text: PreviewText<'_>,
    ) -> Option<(PreviewKey, bool)> {
        if let Some(key) = self.selection_key(index, family, file, instance, text.selected, true) {
            return Some((key, true));
        }
        let ordinary = self.ordinary_key(index, family, file, instance, text.ordinary)?;
        self.drawn(&ordinary).cloned().map(|key| (key, false))
    }

    /// Draws the ordinary subset, or the last subset while it loads.
    fn drawn<'a>(&'a self, want: &'a PreviewKey) -> Option<&'a PreviewKey> {
        if self.has_failed(want) {
            return None;
        }
        if self.fonts.contains_key(want) {
            return Some(want);
        }
        self.shown.get(&face_of(want)).filter(|last| self.fonts.contains_key(*last))
    }

    fn subset_font(&self, key: &PreviewKey) -> Option<SubsetFont> {
        self.fonts.get(key).map(|held| SubsetFont { key: key.path(), bytes: Arc::clone(&held.bytes) })
    }

    /// Marks the drawn subset as used and remembers it for ordinary text when it drew that text.
    fn note_drawn(&mut self, key: PreviewKey, selected: bool) {
        if let Some(held) = self.fonts.get_mut(&key) {
            held.used = self.pass;
            if !selected {
                self.shown.insert(face_of(&key), key);
            }
        }
    }

    /// Asks for the subsets of the files (by position) of `shown`'s family that the sheet draws with its text, before
    /// the list's rows; called at the end of each pass, also when the sheet is closed. What it no longer wants goes back
    /// to the list, which cancels what it doesn't want either.
    pub(crate) fn request_detail(&mut self, shown: Option<(&Index, &Family, PreviewText<'_>)>, files: &[usize]) {
        self.pass += 1;
        let Some((index, family, text)) = shown.filter(|_| self.available) else {
            self.detail.clear();
            self.trim();
            return;
        };
        let mut asking = HashMap::new();
        for file in files.iter().filter_map(|n| family.files.get(*n)) {
            let instance = detail_instance(file);
            if let Some(sample) = self.sample_key(index, family, file, instance) {
                self.want(&mut asking, sample, DETAIL);
            }
            if let Some(key) = self.selection_key(index, family, file, instance, text.selected, false) {
                self.want(&mut asking, key, DETAIL);
            }
            if let Some(want) = self.ordinary_key(index, family, file, instance, text.ordinary) {
                if matches!(want.subset(), Subset::Codepoints(_)) && !self.paused() {
                    self.waits = true;
                } else {
                    self.want(&mut asking, want, DETAIL);
                }
            }
            if let Some((key, selected)) = self.detail_drawn(index, family, file, text) {
                self.note_drawn(key, selected);
            }
        }
        self.detail = asking.keys().cloned().collect();
        self.ask(asking);
        // Both the list and the sheet have now marked the subsets they drew.
        self.trim();
    }

    /// The rows to pass to [`Subsets::request`] when `visible` of `count` rows are on screen: those and one screen above
    /// and two below.
    pub(crate) fn window(visible: &Range<usize>, count: usize) -> Range<usize> {
        let screen = visible.len();
        visible.start.saturating_sub(screen)..visible.end.saturating_add(2 * screen).min(count)
    }

    /// Asks for the subsets of the list's rows from `start` on (`None` for a row drawn without the service, such as an
    /// installed family), `visible` of them on screen, and cancels those no longer wanted.
    pub(crate) fn request(&mut self, index: &Index, start: usize, rows: &[Option<Row<'_>>], visible: Range<usize>) {
        if !self.available {
            return;
        }
        let row = |n: usize| rows.get(n.checked_sub(start)?)?.as_ref();
        let mut wanted: HashMap<PreviewKey, u32> = HashMap::new();
        let screen = visible.len();
        let paused = self.paused();
        let mut settled = true;
        let mut latin = Vec::new();
        for (family, ordinary, selected) in visible.clone().filter_map(row) {
            let Some(file) = list_file(family) else { continue };
            // A family without a sample text still gets the subset its row's text needs.
            if let Some(sample) = self.sample_key(index, family, file, Instance::List) {
                settled &= self.fonts.contains_key(&sample) || self.has_failed(&sample);
                self.want(&mut wanted, sample, VISIBLE);
            }
            if covers_latin(family)
                && let Some(ascii) = key_of(family, file, Instance::List, Subset::Ascii)
            {
                latin.push(ascii);
            }
            let text = PreviewText { ordinary, selected: *selected };
            if let Some((key, selected)) = self.preview_drawn(index, family, file, Instance::List, text) {
                self.note_drawn(key, selected);
            }
            if let Some(key) = self.selection_key(index, family, file, Instance::List, *selected, false) {
                self.want(&mut wanted, key, VISIBLE);
            }
            let Some(key) = self.ordinary_key(index, family, file, Instance::List, ordinary) else { continue };
            if matches!(key.subset(), Subset::Codepoints(_)) && !paused {
                self.waits = true;
            } else {
                self.want(&mut wanted, key, VISIBLE);
            }
        }
        if settled {
            for ascii in latin {
                self.want(&mut wanted, ascii, BACKGROUND);
            }
        }
        let above = visible.start.saturating_sub(screen)..visible.start;
        let below = visible.end..visible.end.saturating_add(2 * screen);
        for (family, ..) in above.chain(below).filter_map(row) {
            if let Some(sample) =
                list_file(family).and_then(|f| sample_subset(index, family, f, Instance::List)).filter(|k| !self.sample_missing.contains(k))
            {
                self.want(&mut wanted, sample, WINDOW);
            }
        }

        let detail = &self.detail;
        let keep = |k: &PreviewKey| wanted.contains_key(k) || detail.contains(k);
        if let Some(pool) = &self.pool
            && self.asked.keys().any(|k| !keep(k))
        {
            pool.retain(&keep);
            self.asked.retain(|k, _| keep(k));
        }
        wanted.retain(|key, _| !detail.contains(key));
        self.ask(wanted);
    }

    /// Sends `wanted` to the pool, where it does not know them at this priority.
    fn ask(&mut self, wanted: HashMap<PreviewKey, u32>) {
        let Some(pool) = &self.pool else { return };
        for (key, priority) in wanted {
            if self.asked.get(&key) != Some(&priority) {
                pool.request(key.clone(), priority);
                self.asked.insert(key, priority);
            }
        }
    }

    /// The sample subset of `file` at `instance`, or when the service doesn't have it for this text its
    /// [`sample_fallback`]. `None` when there is neither.
    fn sample_key(&self, index: &Index, family: &Family, file: &FontFile, instance: Instance) -> Option<PreviewKey> {
        let sample = sample_subset(index, family, file, instance)?;
        if self.sample_missing.contains(&sample) { sample_fallback(index, family, file, instance, "") } else { Some(sample) }
    }

    /// The stock subset for the selection, allowing one that can still load unless drawing now.
    fn selection_key(
        &self,
        index: &Index,
        family: &Family,
        file: &FontFile,
        instance: Instance,
        selected: Option<&str>,
        loaded_only: bool,
    ) -> Option<PreviewKey> {
        let selected = selected?;
        let usable = |key: &PreviewKey| match self.fonts.get(key) {
            Some(held) => held.covers_selection(selected),
            None => !loaded_only && !self.sample_missing.contains(key) && !self.has_failed(key) && self.can_load(key),
        };
        if let Some(sample) = index.sample_text(family, file)
            && glyph_chars(selected).all(|c| sample.contains(c) || family.family.contains(c))
            && let Some(key) = sample_subset(index, family, file, instance).filter(usable)
        {
            return Some(key);
        }
        if covers_latin(family) && glyph_chars(selected).all(|c| c.is_ascii_graphic()) {
            return key_of(family, file, instance, Subset::Ascii).filter(usable);
        }
        None
    }

    /// Uses the sample subset, ASCII, or the typed and composed characters.
    fn ordinary_key(&self, index: &Index, family: &Family, file: &FontFile, instance: Instance, ordinary: &str) -> Option<PreviewKey> {
        let sample = index.sample_text(family, file);
        let in_sample = |c: char| c == ' ' || sample.is_some_and(|s| s.contains(c)) || family.family.contains(c);
        if sample == Some(ordinary) || (sample.is_some() && ordinary.chars().all(in_sample)) {
            let key = sample_subset(index, family, file, instance)?;
            if !self.sample_missing.contains(&key) {
                return Some(key);
            }
            if let Some(fallback) = sample_fallback(index, family, file, instance, ordinary) {
                return Some(fallback);
            }
        }
        let subset =
            if covers_latin(family) && ordinary.chars().all(|c| matches!(c, ' '..='~')) { Subset::Ascii } else { text_subset(&[ordinary], true) };
        key_of(family, file, instance, subset)
    }

    /// Adds `key` to `wanted` at `priority` unless it is here, failed lately, or can't load: with previews off, only
    /// what the disk cache has.
    fn want(&mut self, wanted: &mut HashMap<PreviewKey, u32>, key: PreviewKey, priority: u32) {
        if let Some(held) = self.fonts.get_mut(&key) {
            held.used = self.pass;
            return;
        }
        if self.has_failed(&key) || wanted.get(&key).is_some_and(|p| *p >= priority) {
            return;
        }
        if self.can_load(&key) {
            wanted.insert(key, priority);
        }
    }

    fn can_load(&self, key: &PreviewKey) -> bool {
        self.fetching || self.asked.contains_key(key) || self.pool.as_ref().and_then(Previews::cache).is_some_and(|c| c.contains(&key.path()))
    }

    fn has_failed(&self, key: &PreviewKey) -> bool {
        self.failed.get(key).is_some_and(|at| at.is_none_or(|at| self.now - at < RETRY_SECS))
    }

    /// Cancels everything the list asked for, as when it isn't shown.
    pub(crate) fn cancel_all(&mut self) {
        if self.asked.keys().all(|k| self.detail.contains(k)) {
            return;
        }
        let detail = &self.detail;
        if let Some(pool) = &self.pool {
            pool.retain(|k| detail.contains(k));
        }
        self.asked.retain(|k, _| detail.contains(k));
    }

    /// Drops the subsets wanted least recently past [`MAX_HELD`], but none in use.
    fn trim(&mut self) {
        if self.fonts.len() <= MAX_HELD {
            return;
        }
        let mut by_use: Vec<(u64, PreviewKey)> =
            self.fonts.iter().filter(|(_, held)| held.used + IN_USE < self.pass).map(|(k, held)| (held.used, k.clone())).collect();
        by_use.sort_by_key(|(used, _)| *used);
        for (_, key) in by_use.into_iter().take(self.fonts.len() - MAX_HELD) {
            self.fonts.remove(&key);
        }
        self.shown.retain(|_, k| self.fonts.contains_key(k));
    }
}

/// The face a subset is of, and the instance.
fn face_of(key: &PreviewKey) -> (String, Instance) {
    (key.sha256().to_owned(), key.instance())
}

/// The instance the details sheet draws `file` at: every axis for a variable file.
fn detail_instance(file: &FontFile) -> Instance {
    if file.is_variable() { Instance::Var } else { Instance::List }
}

/// The key of `subset` of `file` at `instance`; `None` for a family of a source the user added.
fn key_of(family: &Family, file: &FontFile, instance: Instance, subset: Subset) -> Option<PreviewKey> {
    family.is_curated().then(|| PreviewKey::new(&file.sha256, instance, subset)).flatten()
}

fn covers_latin(family: &Family) -> bool {
    family.scripts.iter().any(|s| s == "Latn")
}

/// The sample subset of `file` at `instance` for the text `index` gives it.
fn sample_subset(index: &Index, family: &Family, file: &FontFile, instance: Instance) -> Option<PreviewKey> {
    let text = index.sample_text(family, file)?;
    key_of(family, file, instance, Subset::Sample(SampleHash::of(text)))
}

/// The characters of `text` that a subset has to draw: white space, controls and hidden characters show nothing. A
/// hidden character that picks the form of its neighbours (a joiner, a variation selector, the Mongolian vowel separator)
/// counts, as it needs its rules.
fn glyph_chars(text: &str) -> impl Iterator<Item = char> + '_ {
    let picks_form = |c| matches!(c, '\u{180B}'..='\u{180F}' | '\u{200C}' | '\u{200D}' | '\u{FE00}'..='\u{FE0F}' | '\u{E0100}'..='\u{E01EF}');
    text.chars().filter(move |c| !c.is_whitespace() && !c.is_control() && (!is_hidden(*c) || picks_form(*c)))
}

/// The characters of `parts` plus the composition characters of each part, or the original
/// characters alone if the expanded set exceeds the request limit. Includes spaces if `keep_space`.
fn text_subset(parts: &[&str], keep_space: bool) -> Subset {
    let chars = parts.iter().flat_map(|part| part.chars());
    let composed = parts.iter().flat_map(|part| composition_characters(part));
    let keep = |&c: &char| keep_space || c != ' ';
    let expanded: Codepoints = chars.clone().chain(composed).filter(keep).collect();
    Subset::Codepoints(if expanded.len() <= MAX_CODEPOINTS { expanded } else { chars.filter(keep).collect() })
}

/// The subset for the sample, family name, and ordinary text, omitting spaces unique to ordinary text
/// from the request. Composition uses each part as written.
fn sample_fallback(index: &Index, family: &Family, file: &FontFile, instance: Instance, ordinary: &str) -> Option<PreviewKey> {
    let sample = index.sample_text(family, file)?;
    let name = &family.family;
    key_of(family, file, instance, text_subset(&[sample, name, ordinary], sample.contains(' ') || name.contains(' ')))
}

#[cfg(feature = "suite")]
impl Subsets {
    /// Whether a held subset with the font `bytes` draws the selection `text`.
    pub(crate) fn check_selection_coverage(bytes: Arc<[u8]>, text: &str) -> bool {
        Held { bytes, used: 0, selection_coverage: Mutex::default() }.covers_selection(text)
    }

    /// Checks the subsets that typed text asks for. `None` when the test's index cannot be read.
    pub(crate) fn check_preview_request_keys() -> Option<()> {
        let index = Index::from_json(
            br#"{"schema":1,"version":"1.2","source":"google/fonts","commit":"45e3d5269e4a17d823f6d84470bc084dc5ae46f6",
            "base_url":"https://cdn.jsdelivr.net/gh/google/fonts@45e3d5269e4a17d823f6d84470bc084dc5ae46f6/",
            "languages":[],"scripts":[],"samples":{},"families":[{"family":"Example","categories":["SANS_SERIF"],
            "languages":[],"scripts":[],"license":"OFL","files":[{"path":"ofl/example/Example-Regular.ttf","size":1000,
            "sha256":"abababababababababababababababababababababababababababababababab","style":"normal",
            "weight":400,"axes":[],"postscript":[],"sample_text":"o\u0301"}]}]}"#,
        )
        .ok()?;
        let family = index.families().first()?;
        let file = family.files.first()?;
        let store = Arc::new(crate::store::FakeStore::new(std::env::temp_dir(), HashMap::new()));
        let mut subsets = Subsets::new(store);
        let ordinary = |text: &str| subsets.ordinary_key(&index, family, file, Instance::List, text);
        let expected = |text: &str| key_of(family, file, Instance::List, Subset::Codepoints(Codepoints::from_text(text)));

        assert_eq!(ordinary("i\u{301}")?, expected("i\u{301}í")?);
        assert_eq!(ordinary("è ")?, expected("è ")?);
        let jamo = "\u{1112}\u{1161}\u{11AB}";
        assert_eq!(ordinary(jamo)?, expected(&format!("{jamo}한"))?);
        let fallback = expected("o\u{301}óExample")?;
        assert_eq!(sample_fallback(&index, family, file, Instance::List, "")?, fallback);
        assert_eq!(ordinary("o\u{301}"), sample_subset(&index, family, file, Instance::List));

        let mut text = String::from("e\u{301}");
        text.extend((0xE000..).filter_map(char::from_u32).take(MAX_CODEPOINTS - 3));
        assert_eq!(ordinary(&text)?, expected(&format!("{text}é"))?);
        text.push('\u{E100}');
        assert_eq!(ordinary(&text)?, expected(&text)?);

        subsets.sample_missing.insert(sample_subset(&index, family, file, Instance::List)?);
        assert_eq!(subsets.ordinary_key(&index, family, file, Instance::List, "Example")?, fallback);
        assert_eq!(subsets.ordinary_key(&index, family, file, Instance::List, "Example Example")?, fallback);
        assert_eq!(subsets.ordinary_key(&index, family, file, Instance::List, "e\u{301}")?, expected("o\u{301}óExampleé")?);
        for text in ["\u{301}", "e \u{301}"] {
            assert_eq!(subsets.ordinary_key(&index, family, file, Instance::List, text)?, fallback);
        }

        // The subset of the sample, "o\u{301}", also draws a selection with a word joiner. The Mongolian vowel separator
        // and variation selectors pick the form of the letters beside them, by rules that this subset does not have.
        subsets.sample_missing.clear();
        subsets.fetching = true;
        let selection = |text: &str| subsets.selection_key(&index, family, file, Instance::List, Some(text), false);
        assert_eq!(selection("o\u{2060}\u{301}"), sample_subset(&index, family, file, Instance::List));
        for picks_form in ['\u{180B}', '\u{180E}', '\u{180F}'] {
            assert_eq!(selection(&format!("o{picks_form}\u{301}")), None, "{picks_form:?}");
        }
        Some(())
    }
}

#[cfg(feature = "suite")]
/// Runs a list or details pass with a full subset cache and an older subset that draws the selection.
/// Returns whether the selection survived, the cache reached its limit, and an ordinary fallback was recorded.
pub fn selected_subset_after_trim(index: &Index, in_detail: bool) -> Option<(bool, bool, bool)> {
    let family = index.families().first()?;
    let key = key_of(family, family.files.first()?, Instance::List, Subset::Ascii)?;
    let text = PreviewText { ordinary: "é", selected: Some("A") };

    let installer = Arc::new(crate::store::FakeStore::new(std::env::temp_dir(), HashMap::new()));
    let mut subsets = Subsets::new(installer);
    subsets.pool = None;
    subsets.available = true;
    subsets.pass = IN_USE + 2;
    for n in 0..MAX_HELD {
        let other = PreviewKey::new(&format!("{n:064x}"), Instance::List, Subset::Ascii)?;
        subsets.fonts.insert(other, Held { bytes: Arc::from([]), used: 1, selection_coverage: Mutex::default() });
    }
    subsets.fonts.insert(key.clone(), Held { bytes: Arc::from([]), used: 0, selection_coverage: Mutex::new(Some(("A".to_owned(), true))) });
    if in_detail {
        subsets.request(index, 0, &[], 0..0);
        subsets.request_detail(Some((index, family, text)), &[0]);
    } else {
        subsets.request(index, 0, &[Some((family, text.ordinary.to_owned(), text.selected))], 0..1);
        subsets.request_detail(None, &[]);
    }

    Some((subsets.fonts.contains_key(&key), subsets.fonts.len() == MAX_HELD, !subsets.shown.is_empty()))
}
